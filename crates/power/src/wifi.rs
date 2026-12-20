//! Wi-Fi networks through Windows' own WLAN service (the same one Settings uses): the link in use, scan, list, join
//! (with a password for a new network: Windows keeps it in its own protected store, exactly like Settings), leave and
//! forget. Every call talks to the WLAN service and **may block** for a few milliseconds ([`join`] for up to ~22 s):
//! call them off the UI thread. Windows 11 asks for location access before it gives apps the names of nearby networks:
//! [`needs_location`] says so, and the sheet offers the switch.
//!
//! One connection to the service is shared by everything here; when it goes stale (the service restarted) it is let
//! go, opened again and the call repeated once.

use crate::ffi::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use windows_core::GUID;

/// The Wi-Fi link in use: finer than the 0–4 bars.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WifiLink {
    /// 0..=100.
    pub signal_percent: u8,
    /// "Wi-Fi 4" / "Wi-Fi 5" / "Wi-Fi 6" / "Wi-Fi 7" / "Wi-Fi" (older), when Windows says.
    pub generation: Option<&'static str>,
    /// The rate the link negotiated, in Mbit/s.
    pub rate_mbps: Option<u32>,
}

/// A Wi-Fi network in range, as the sheet shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WifiNet {
    pub ssid: String,
    /// The name's own bytes (a name that isn't UTF-8 still joins).
    pub ssid_raw: Vec<u8>,
    /// 0..=100, or -1 for a saved network Windows wouldn't locate.
    pub signal: i32,
    pub secured: bool,
    pub connected: bool,
    pub saved: bool,
    pub profile_name: Option<String>,
    /// `DOT11_AUTH_ALGORITHM` and `DOT11_CIPHER_ALGORITHM`.
    pub auth: i32,
    pub cipher: i32,
    pub connectable: bool,
}

impl WifiNet {
    /// Joinable with just a password (personal WPA / WPA2 / WPA3), or open.
    pub fn password_works(&self) -> bool {
        !self.secured || matches!(self.auth, 1 | 2 | 4 | 7 | 9 | 10)
    }
    /// Asks for a password to join (Enhanced Open networks are encrypted but have none).
    pub fn needs_password(&self) -> bool {
        self.secured && self.auth != 10
    }
    /// Company networks (a user name and a password, certificates): Windows' own page handles those.
    pub fn enterprise(&self) -> bool {
        self.secured && matches!(self.auth, 3 | 6 | 8 | 11)
    }
    /// 0..=4 bars.
    pub fn bars(&self) -> u8 {
        match self.signal {
            s if s >= 80 => 4,
            s if s >= 60 => 3,
            s if s >= 35 => 2,
            s if s > 0 => 1,
            _ => 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JoinResult {
    Joined,
    WrongPassword,
    Failed,
    /// A company network or a kind Pixo can't write a profile for: open Windows' Wi-Fi page.
    NeedsSettings,
}

struct Wlan {
    client: usize,
}

static WLAN: Mutex<Wlan> = Mutex::new(Wlan { client: 0 });
static NEEDS_LOCATION: AtomicBool = AtomicBool::new(false);
type Listener = Arc<dyn Fn(u32, u32) + Send + Sync>;
static LISTENER: Mutex<Option<Listener>> = Mutex::new(None);

fn gate() -> MutexGuard<'static, Wlan> {
    WLAN.lock().unwrap_or_else(|p| p.into_inner())
}

unsafe extern "system" fn on_notification(data: *const WLAN_NOTIFICATION_DATA, _: *mut std::ffi::c_void) {
    // (a WLAN service thread: never touches the gate, which may be held by a call waiting on this very thread)
    let Some(d) = data.as_ref() else { return };
    let l = LISTENER.lock().unwrap_or_else(|p| p.into_inner()).clone();
    if let Some(l) = l {
        l(d.NotificationSource, d.NotificationCode);
    }
}

/// Has the WLAN service tell `f(source, code)` about connects, disconnects, scans and signal changes (on one of its
/// own threads: `f` must only hand the news on). `None` stops it. May block briefly.
pub(crate) fn listen(f: Option<Listener>) {
    let on = f.is_some();
    *LISTENER.lock().unwrap_or_else(|p| p.into_inner()) = f;
    let mut w = gate();
    if on {
        w.client(); // (registers as it opens)
    } else if w.client != 0 {
        unsafe { WlanRegisterNotification(w.client as Handle, 0, 1, None, std::ptr::null_mut(), std::ptr::null(), std::ptr::null_mut()) };
    }
}

impl Wlan {
    fn client(&mut self) -> Option<Handle> {
        if self.client == 0 {
            let (mut ver, mut h) = (0u32, std::ptr::null_mut());
            let e = unsafe { WlanOpenHandle(2, std::ptr::null(), &mut ver, &mut h) };
            if e != 0 {
                return None; // no Wi-Fi service on this PC (a desktop), or it is stopped
            }
            self.client = h as usize;
            if LISTENER.lock().unwrap_or_else(|p| p.into_inner()).is_some() {
                // ACM (connections, scans) + MSM (signal quality)
                unsafe { WlanRegisterNotification(h, 0x8 | 0x10, 1, Some(on_notification), std::ptr::null_mut(), std::ptr::null(), std::ptr::null_mut()) };
            }
        }
        Some(self.client as Handle)
    }

    /// The connection to Windows' Wi-Fi service went stale (the service restarted): let go of it, open a new one.
    fn reconnect(&mut self) {
        if self.client != 0 {
            unsafe { WlanCloseHandle(self.client as Handle, std::ptr::null()) };
        }
        self.client = 0;
    }

    /// Runs one WLAN call; on a stale connection, reconnects (the listener with it) and runs it once more.
    fn call(&mut self, mut f: impl FnMut(Handle) -> u32) -> u32 {
        let Some(c) = self.client() else { return 1062 };
        let e = f(c);
        if !stale(e) {
            return e;
        }
        pixo_core::log!("wifi: the connection to Windows' Wi-Fi service went stale ({e}); reconnecting");
        self.reconnect();
        match self.client() {
            Some(c) => f(c),
            None => e,
        }
    }

    /// The Wi-Fi adapter to use (the connected one first) and whether it is connected.
    fn interface(&mut self) -> Option<(GUID, bool)> {
        let mut list: *mut u8 = std::ptr::null_mut();
        if self.call(|c| unsafe { WlanEnumInterfaces(c, std::ptr::null(), &mut list) }) != 0 || list.is_null() {
            return None;
        }
        let mut pick = None;
        unsafe {
            let n = rd_u32(list, 0).min(64) as usize;
            const INFO: usize = 16 + 512 + 4; // GUID, description[256], state
            for i in 0..n {
                let info = list.add(8 + i * INFO);
                let g = std::ptr::read_unaligned(info as *const GUID);
                let connected = rd_u32(info, 16 + 512) == 1;
                if connected {
                    pick = Some((g, true));
                    break;
                }
                pick = pick.or(Some((g, false)));
            }
            WlanFreeMemory(list);
        }
        pick
    }

    /// One `WlanQueryInterface` answer, copied out.
    fn query(&mut self, g: &GUID, opcode: i32) -> Result<Vec<u8>, u32> {
        let (mut size, mut data) = (0u32, std::ptr::null_mut::<u8>());
        let e = self.call(|c| unsafe { WlanQueryInterface(c, g, opcode, std::ptr::null(), &mut size, &mut data, std::ptr::null_mut()) });
        if e != 0 || data.is_null() {
            return Err(if e != 0 { e } else { 1 });
        }
        let v = unsafe { std::slice::from_raw_parts(data, size as usize).to_vec() };
        unsafe { WlanFreeMemory(data) };
        Ok(v)
    }

    /// The interface's state and the network it's on.
    fn state(&mut self, g: &GUID) -> (u32, Option<String>) {
        let Ok(st) = self.query(g, 6 /* interface_state */) else { return (0, None) };
        let state = if st.len() >= 4 { u32::from_le_bytes([st[0], st[1], st[2], st[3]]) } else { 0 };
        if state != 1 {
            return (state, None);
        }
        (state, self.connection(g).map(|c| c.0))
    }

    /// The network in use: its name (the SSID, else the profile's name) and the link.
    fn connection(&mut self, g: &GUID) -> Option<(String, WifiLink)> {
        let c = self.query(g, 7 /* current_connection */).ok()?;
        if c.len() < 588 || le32(&c, 0) != 1 {
            return None;
        }
        // WLAN_CONNECTION_ATTRIBUTES: state, mode, profile name[256], then the association's SSID (36), BSS type (4),
        // BSSID (6 + 2 padding), PHY type, PHY index, signal quality, rx rate, tx rate
        const ASSOC: usize = 8 + 512;
        let len = (le32(&c, ASSOC) as usize).min(32);
        let ssid = decode_ssid(&c[ASSOC + 4..ASSOC + 4 + len]);
        let profile = from_wide(&c[8..ASSOC].chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect::<Vec<_>>());
        let name = if !ssid.trim_matches('\0').is_empty() { ssid } else { profile };
        let quality = le32(&c, ASSOC + 56);
        let rate = le32(&c, ASSOC + 60).max(le32(&c, ASSOC + 64)); // kbit/s
        let link = WifiLink {
            signal_percent: quality.min(100) as u8,
            generation: generation(le32(&c, ASSOC + 48)),
            rate_mbps: (rate > 0 && rate < 50_000_000).then_some(rate / 1000),
        };
        (!name.is_empty()).then_some((name, link))
    }
}

// invalid handle, or the service's line went down: the connection is stale
fn stale(err: u32) -> bool {
    matches!(err, 6 | 1722 | 1726 | 1753 | 1717)
}

unsafe fn rd_u32(p: *const u8, off: usize) -> u32 {
    std::ptr::read_unaligned(p.add(off) as *const u32)
}

fn le32(b: &[u8], off: usize) -> u32 {
    b.get(off..off + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]])).unwrap_or(0)
}

// DOT11_PHY_TYPE: ht = 802.11n, vht = ac, he = ax, eht = be
fn generation(phy: u32) -> Option<&'static str> {
    match phy {
        7 => Some("Wi-Fi 4"),
        8 => Some("Wi-Fi 5"),
        10 => Some("Wi-Fi 6"),
        11 => Some("Wi-Fi 7"),
        4 | 6 => Some("Wi-Fi"),
        _ => None,
    }
}

fn decode_ssid(b: &[u8]) -> String {
    match std::str::from_utf8(b) {
        Ok(s) => s.to_string(),
        Err(_) => b.iter().map(|&c| c as char).collect(), // Latin-1
    }
}

/// Windows refused the list (location access is off for desktop apps) the last time [`list`] ran. Instant.
pub fn needs_location() -> bool {
    NEEDS_LOCATION.load(Ordering::SeqCst)
}

/// True when this PC has a Wi-Fi adapter the WLAN service knows. May block briefly.
pub fn has_adapter() -> bool {
    gate().interface().is_some()
}

/// The network in use and its link (signal %, generation, rate), from the WLAN service. `None` when not connected,
/// without Wi-Fi, or when Windows won't say (location off on Windows 11 24H2: see [`current_name`]). May block briefly.
pub fn connection() -> Option<(String, WifiLink)> {
    let mut w = gate();
    let (g, connected) = w.interface()?;
    if !connected {
        return None;
    }
    w.connection(&g)
}

/// Just the link of the network in use. May block briefly.
pub fn link() -> Option<WifiLink> {
    connection().map(|c| c.1)
}

/// Asks the adapter to look around (it answers within about 2–4 seconds; the list is ready right away with what it
/// already knows). May block briefly.
pub fn scan() {
    let mut w = gate();
    if let Some((g, _)) = w.interface() {
        w.call(|c| unsafe { WlanScan(c, &g, std::ptr::null(), std::ptr::null(), std::ptr::null()) });
    }
}

/// Networks in range: the connected one first, then saved ones, then by signal. One entry per name. May block briefly.
pub fn list() -> Vec<WifiNet> {
    let mut w = gate();
    let Some((g, _)) = w.interface() else { return Vec::new() };
    let mut list: *mut u8 = std::ptr::null_mut();
    let err = w.call(|c| unsafe { WlanGetAvailableNetworkList(c, &g, 0x3, std::ptr::null(), &mut list) });
    NEEDS_LOCATION.store(err == 5, Ordering::SeqCst); // ERROR_ACCESS_DENIED: location is off for desktop apps
    if err != 0 || list.is_null() {
        return Vec::new();
    }
    let mut nets: Vec<WifiNet> = Vec::new();
    unsafe {
        let n = rd_u32(list, 0).min(4096) as usize;
        const SIZE: usize = 628; // WLAN_AVAILABLE_NETWORK
        for i in 0..n {
            let e = list.add(8 + i * SIZE);
            let profile = from_wide(std::slice::from_raw_parts(e as *const u16, 256));
            let len = (rd_u32(e, 512) as usize).min(32);
            let raw = std::slice::from_raw_parts(e.add(516), len).to_vec();
            let ssid = decode_ssid(&raw);
            if ssid.is_empty() || ssid.chars().all(|c| c == '\0') {
                continue; // hidden network
            }
            if rd_u32(e, 548) != 1 {
                continue; // infrastructure only (no ad hoc)
            }
            let connectable = rd_u32(e, 556) != 0;
            let signal = rd_u32(e, 604).min(100) as i32;
            let secured = rd_u32(e, 608) != 0;
            let flags = rd_u32(e, 620);
            let (connected, saved) = (flags & 1 != 0, flags & 2 != 0 && !profile.is_empty());
            let net = WifiNet { ssid, ssid_raw: raw, signal, secured, connected, saved, profile_name: saved.then_some(profile), auth: rd_u32(e, 612) as i32, cipher: rd_u32(e, 616) as i32, connectable };
            match nets.iter_mut().find(|x| x.ssid == net.ssid) {
                // one name heard on several bands or saved under several profiles: the best of each
                Some(had) => {
                    *had = WifiNet {
                        signal: had.signal.max(net.signal),
                        connected: had.connected || net.connected,
                        saved: had.saved || net.saved,
                        profile_name: had.profile_name.take().or(net.profile_name.clone()),
                        connectable: had.connectable || net.connectable,
                        ..net
                    }
                }
                None => nets.push(net),
            }
        }
        WlanFreeMemory(list);
    }
    nets.sort_by(|a, b| (b.connected, b.saved && b.signal > 25, b.signal).cmp(&(a.connected, a.saved && a.signal > 25, a.signal)));
    nets
}

/// The networks Windows has saved (no location needed): what the sheet lists when Windows won't name the networks
/// around. The one it's on is marked connected. May block (it can ask Windows' network list for the name in use).
pub fn saved() -> Vec<WifiNet> {
    let (names, mut on) = {
        let mut w = gate();
        let Some((g, connected)) = w.interface() else { return Vec::new() };
        let mut list: *mut u8 = std::ptr::null_mut();
        if w.call(|c| unsafe { WlanGetProfileList(c, &g, std::ptr::null(), &mut list) }) != 0 {
            return Vec::new();
        }
        if list.is_null() {
            return Vec::new();
        }
        let mut names = Vec::new();
        unsafe {
            let n = rd_u32(list, 0).min(4096) as usize;
            for i in 0..n {
                let name = from_wide(std::slice::from_raw_parts(list.add(8 + i * 516) as *const u16, 256)); // WLAN_PROFILE_INFO
                if !name.is_empty() {
                    names.push(name);
                }
            }
            WlanFreeMemory(list);
        }
        // the profile in use (readable where the SSID isn't)
        let on = if connected { w.query(&g, 7).ok().filter(|c| c.len() >= 520 && le32(c, 0) == 1).map(|c| from_wide(&c[8..520].chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect::<Vec<_>>())) } else { None };
        (names, on.filter(|s| !s.is_empty()))
    };
    if on.is_none() {
        on = winrt_current_name();
    }
    let mut nets: Vec<WifiNet> = names
        .into_iter()
        .map(|name| WifiNet { connected: Some(&name) == on.as_ref(), ssid_raw: name.as_bytes().to_vec(), profile_name: Some(name.clone()), ssid: name, signal: -1, secured: true, saved: true, auth: 7, cipher: 4, connectable: true })
        .collect();
    nets.sort_by(|a, b| b.connected.cmp(&a.connected).then_with(|| a.ssid.to_lowercase().cmp(&b.ssid.to_lowercase())));
    nets
}

/// The Wi-Fi network in use: the WLAN service's answer, else the name on Windows' network list (readable without
/// location access). **May block** up to a second or so while Wi-Fi reconnects (Windows' network service is slow then).
pub fn current_name() -> Option<String> {
    connection().map(|c| c.0).or_else(winrt_current_name)
}

pub(crate) fn winrt_current_name() -> Option<String> {
    winrt_connection()?.name
}

pub(crate) struct WifiStatus { pub connected: bool, pub name: Option<String> }

/// A missing permission or a failed enumeration must never masquerade as a disconnect.
pub(crate) fn winrt_connection() -> Option<WifiStatus> {
    use windows::Networking::Connectivity::{NetworkConnectivityLevel, NetworkInformation};
    let profiles = NetworkInformation::GetConnectionProfiles().ok()?;
    for i in 0..profiles.Size().ok()? {
        let p=profiles.GetAt(i).ok()?;
        if p.IsWlanConnectionProfile().ok()? && p.GetNetworkConnectivityLevel().ok()? != NetworkConnectivityLevel::None {
            let ssid = p.WlanConnectionProfileDetails().and_then(|d| d.GetConnectedSsid()).map(|s| s.to_string()).unwrap_or_default();
            let name = if ssid.is_empty() { p.ProfileName().map(|s| s.to_string()).unwrap_or_default() } else { ssid };
            return Some(WifiStatus { connected: true, name: (!name.is_empty()).then_some(name) });
        }
    }
    Some(WifiStatus { connected: false, name: None })
}

/// Leaves the network in use. May block briefly.
pub fn disconnect() {
    let mut w = gate();
    if let Some((g, _)) = w.interface() {
        w.call(|c| unsafe { WlanDisconnect(c, &g, std::ptr::null()) });
    }
}

/// Removes the saved network (Windows forgets its password too). May block briefly.
pub fn forget(profile: &str) -> bool {
    let mut w = gate();
    let Some((g, _)) = w.interface() else { return false };
    let name = wide(profile);
    w.call(|c| unsafe { WlanDeleteProfile(c, &g, name.as_ptr(), std::ptr::null()) }) == 0
}

/// Joins a network: a saved one by its profile (`password` = `None`); a new one with a profile made for it (and the
/// password, given to Windows). **Blocks** until the outcome is known (up to ~22 s; `cancel` set to true ends the wait
/// early). A new profile that doesn't work is removed again.
pub fn join(net: &WifiNet, password: Option<&str>, cancel: &AtomicBool) -> JoinResult {
    let (g, profile, made);
    {
        let mut w = gate();
        let Some((gg, _)) = w.interface() else { return JoinResult::Failed };
        g = gg;
        match (&net.profile_name, password) {
            (Some(p), None) if net.saved => {
                profile = p.clone();
                made = false;
            }
            _ => {
                if net.enterprise() || !net.password_works() {
                    return JoinResult::NeedsSettings;
                }
                let Some(xml) = profile_xml(net, password) else { return JoinResult::NeedsSettings };
                let xml = wide(&xml);
                let mut reason = 0u32;
                let r = w.call(|c| unsafe { WlanSetProfile(c, &g, 0, xml.as_ptr(), std::ptr::null(), 1, std::ptr::null(), &mut reason) });
                if r != 0 {
                    pixo_core::log!("wifi: profile refused ({r}, {reason})");
                    return if r == 1206 /* bad profile */ { JoinResult::WrongPassword } else { JoinResult::Failed };
                }
                profile = net.ssid.clone();
                made = true;
            }
        }
        let name = wide(&profile);
        let p = WLAN_CONNECTION_PARAMETERS { wlanConnectionMode: 0 /* profile */, strProfile: name.as_ptr(), pDot11Ssid: std::ptr::null(), pDesiredBssidList: std::ptr::null(), dot11BssType: 1, dwFlags: 0 };
        let cr = w.call(|c| unsafe { WlanConnect(c, &g, &p, std::ptr::null()) });
        if cr != 0 {
            pixo_core::log!("wifi: connect refused ({cr})");
            drop(w);
            if made {
                forget(&net.ssid);
            }
            return JoinResult::Failed;
        }
    }
    // the outcome: connected to it, or back to disconnected after trying
    let start = Instant::now();
    let mut tried = false;
    let give_up = |made: bool| {
        if made {
            forget(&net.ssid);
        }
        if net.secured { JoinResult::WrongPassword } else { JoinResult::Failed }
    };
    while start.elapsed() < Duration::from_secs(22) && !cancel.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(300));
        let (state, mut on) = gate().state(&g);
        if state == 1 && on.is_none() {
            on = winrt_current_name(); // (location is off: Windows' network list still names it)
        }
        let here = on.as_deref() == Some(net.ssid.as_str()) || on.as_deref() == Some(profile.as_str());
        if state == 1 && here {
            return JoinResult::Joined;
        }
        if matches!(state, 5..=7) {
            tried = true; // associating, discovering, authenticating
        }
        if state == 4 /* disconnected */ && (tried || start.elapsed() > Duration::from_secs(6)) {
            return give_up(made);
        }
        if state == 1 && on.is_some() && !here && start.elapsed() > Duration::from_secs(8) {
            return give_up(made); // Windows fell back to the previous network
        }
    }
    if made && !cancel.load(Ordering::SeqCst) {
        forget(&net.ssid);
    }
    JoinResult::Failed
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

/// Windows' profile for a new network (the password goes into Windows' store, never into Pixo's files). `None` for a
/// kind of network that needs more than a password, or when the password is missing. Instant.
pub fn profile_xml(net: &WifiNet, password: Option<&str>) -> Option<String> {
    let (auth, enc) = if !net.secured {
        ("open", "none")
    } else {
        let pair = match (net.auth, net.cipher) {
            (4, c) => ("WPAPSK", if c == 2 { "TKIP" } else { "AES" }),
            (7, c) => ("WPA2PSK", if c == 2 { "TKIP" } else { "AES" }),
            (9, _) => ("WPA3SAE", "AES"),
            (2, _) => ("open", "WEP"),
            (10, _) => ("OWE", "AES"),
            (1, 1 | 5) => ("open", "WEP"),
            _ => return None,
        };
        if net.needs_password() && password.is_none_or(str::is_empty) {
            return None;
        }
        pair
    };
    let raw: &[u8] = if net.ssid_raw.is_empty() { net.ssid.as_bytes() } else { &net.ssid_raw };
    let hex: String = raw.iter().map(|b| format!("{b:02X}")).collect();
    let name = xml_escape(&net.ssid);
    let mut s = String::from("<?xml version=\"1.0\"?><WLANProfile xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v1\">");
    s += &format!("<name>{name}</name><SSIDConfig><SSID><hex>{hex}</hex><name>{name}</name></SSID></SSIDConfig>");
    s += "<connectionType>ESS</connectionType><connectionMode>auto</connectionMode>";
    s += &format!("<MSM><security><authEncryption><authentication>{auth}</authentication><encryption>{enc}</encryption><useOneX>false</useOneX>");
    if auth == "WPA3SAE" {
        s += "<transitionMode xmlns=\"http://www.microsoft.com/networking/WLAN/profile/v4\">true</transitionMode>";
    }
    s += "</authEncryption>";
    if net.needs_password() {
        s += &format!(
            "<sharedKey><keyType>{}</keyType><protected>false</protected><keyMaterial>{}</keyMaterial></sharedKey>",
            if enc == "WEP" { "networkKey" } else { "passPhrase" },
            xml_escape(password.unwrap_or(""))
        );
    }
    s += "</security></MSM></WLANProfile>";
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net(ssid: &str, secured: bool, auth: i32, cipher: i32) -> WifiNet {
        WifiNet { ssid: ssid.into(), ssid_raw: ssid.as_bytes().to_vec(), signal: 70, secured, auth, cipher, connectable: true, ..Default::default() }
    }

    #[test]
    fn profile_for_wpa2() {
        let x = profile_xml(&net("Caf\u{e9} <1>", true, 7, 4), Some("p&ss\"word")).unwrap();
        assert!(x.contains("<name>Caf\u{e9} &lt;1&gt;</name>"));
        assert!(x.contains("<hex>436166C3A9203C313E</hex>"));
        assert!(x.contains("<authentication>WPA2PSK</authentication><encryption>AES</encryption>"));
        assert!(x.contains("<keyType>passPhrase</keyType><protected>false</protected><keyMaterial>p&amp;ss&quot;word</keyMaterial>"));
        assert!(!x.contains("transitionMode"));
    }

    #[test]
    fn profile_kinds() {
        assert!(profile_xml(&net("Open", false, 1, 0), None).unwrap().contains("<authentication>open</authentication><encryption>none</encryption>"));
        assert!(!profile_xml(&net("Open", false, 1, 0), None).unwrap().contains("sharedKey"));
        assert!(profile_xml(&net("Sae", true, 9, 4), Some("x")).unwrap().contains("transitionMode"));
        assert!(profile_xml(&net("Owe", true, 10, 4), None).unwrap().contains("<authentication>OWE</authentication>"));
        assert!(profile_xml(&net("Wep", true, 1, 1), Some("abcde")).unwrap().contains("<keyType>networkKey</keyType>"));
        assert_eq!(profile_xml(&net("NoPass", true, 7, 4), None), None);
        assert_eq!(profile_xml(&net("NoPass", true, 7, 4), Some("")), None);
        assert_eq!(profile_xml(&net("Corp", true, 6, 4), Some("x")), None);
    }

    #[test]
    fn what_a_network_needs() {
        assert!(net("Corp", true, 6, 4).enterprise() && !net("Corp", true, 6, 4).password_works());
        assert!(net("Owe", true, 10, 4).password_works() && !net("Owe", true, 10, 4).needs_password());
        assert_eq!([0, 1, 34, 35, 60, 80, -1].map(|s| WifiNet { signal: s, ..Default::default() }.bars()), [0, 1, 1, 2, 3, 4, 0]);
        assert_eq!(decode_ssid(&[0x43, 0xE9]), "C\u{e9}");
        assert_eq!(generation(10), Some("Wi-Fi 6"));
    }
}
