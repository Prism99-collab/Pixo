//! Batteries of wireless mice, headsets, keyboards and controllers that aren't Bluetooth (those are in
//! [`crate::bluetooth`]): two devices read straight from their receivers, the same way Battery Monitor does, and every
//! other brand through the optional BatteryHub tool ([`crate::hub`]).
//!
//!  • HyperX Cloud II Core (03F0:0995, vendor usage FF13:0001): asked with output report 66 89 every 30 s (every 2
//!    minutes when nobody looks); byte 4 is the percentage, byte 2 = 0x10 means charging (an idle 0x1F is
//!    double-checked with 66 88: 0x15 / 0x03 = charging). No answer, or an all-zero one: the headset is off.
//!  • Attack Shark X3 (1D57:FA60 receiver, or FA50 on its cable; interface 2, usage 000A:0000): listened to, never
//!    written to. Frames 03 10 40 STATE LEVEL; LEVEL 1..10 = 10..100 %, STATE 01 = on battery, 02 / 03 / 80 =
//!    charging. 15 s without a frame and the last reading is stale.
//!
//! A device whose receiver isn't plugged in simply isn't listed, and costs nothing: the one thread that talks to the
//! receivers ("pixo-hid") only exists while one of them is plugged in, and sleeps between frames. The app says when a
//! device was plugged in or out ([`DeviceBatteryService::device_arrived`], from `WM_DEVICECHANGE`).

use crate::bluetooth::BtDevice;
use crate::ffi::*;
use crate::hid::{self, Read, Reader};
use crate::{hub, worker};
use pixo_core::Wake;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant, SystemTime};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DeviceKind {
    Mouse,
    Headset,
    Keyboard,
    Controller,
    Earbuds,
    Speaker,
    Phone,
    #[default]
    Other,
}

impl DeviceKind {
    pub fn label(self) -> &'static str {
        match self {
            DeviceKind::Mouse => "Mouse",
            DeviceKind::Headset => "Headset",
            DeviceKind::Earbuds => "Earbuds",
            DeviceKind::Keyboard => "Keyboard",
            DeviceKind::Controller => "Controller",
            DeviceKind::Speaker => "Speaker",
            DeviceKind::Phone => "Phone",
            DeviceKind::Other => "Device",
        }
    }
}

/// Live: a fresh reading. Stale: the last reading is too old to trust (the mouse is asleep or off). Off: the receiver
/// is plugged in but the device doesn't answer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BatteryState {
    #[default]
    Live,
    Stale,
    Off,
}

/// One wireless device's battery.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeviceBattery {
    pub kind: DeviceKind,
    pub name: String,
    /// 0..=100; `None` before the first reading (or when the device doesn't say).
    pub level: Option<u8>,
    pub charging: bool,
    pub state: BatteryState,
    /// When it was read.
    pub at: Option<SystemTime>,
}

impl DeviceBattery {
    fn same_reading(&self, other: &DeviceBattery) -> bool {
        (self.kind, &self.name, self.level, self.charging, self.state) == (other.kind, &other.name, other.level, other.charging, other.state)
    }
}

/// Every wireless battery the notch shows: the receivers' and the hub's (without the ones that are switched off: the
/// receiver may still be plugged in), then connected Bluetooth devices that report one. A device already listed under
/// the same name as a receiver (a headset on its receiver and on Bluetooth) appears once. Pure.
pub fn all_batteries(devices: &[DeviceBattery], bluetooth: &[BtDevice]) -> Vec<DeviceBattery> {
    let mut list: Vec<DeviceBattery> = devices.iter().filter(|d| d.state != BatteryState::Off).cloned().collect();
    // BluetoothService has already grouped transports by physical identity.
    // Match each receiver at most once. Two pads may have the exact same name.
    let mut available: Vec<_> = (0..list.len()).collect();
    for b in bluetooth.iter().filter(|b| b.connected) {
        let Some(level @ 0..=100) = b.battery else { continue };
        let reading = DeviceBattery { kind: b.kind(), name: b.name.clone(), level: Some(level), charging: b.charging, state: BatteryState::Live, at: None };
        if let Some(index) = available.iter().position(|&i| list[i].name.trim().eq_ignore_ascii_case(b.name.trim())) {
            let slot = available.remove(index);
            if list[slot].state != BatteryState::Live || list[slot].level.is_none() {
                list[slot] = reading;
            }
        } else {
            list.push(reading);
        }
    }
    list
}

const HYPERX_VID: u16 = 0x03F0;
const HYPERX_PID: u16 = 0x0995;
const SHARK_VID: u16 = 0x1D57;
const SHARK_WIRELESS: u16 = 0xFA60;
const SHARK_WIRED: u16 = 0xFA50;
const MOUSE_NAME: &str = "Attack Shark X3";
const HEADSET_NAME: &str = "HyperX Cloud II Core";
const MOUSE_FRESH: Duration = Duration::from_secs(15);

/// 03 10 40 STATE LEVEL, exactly the frames the official X3 driver accepts: `(level, charging)`.
fn parse_mouse(d: &[u8]) -> Option<(u8, bool)> {
    if d.len() < 5 || d[0] != 0x03 || d[1] != 0x10 || d[2] != 0x40 {
        return None;
    }
    if !matches!(d[3], 0x01 | 0x02 | 0x03 | 0x80) || !(1..=10).contains(&d[4]) {
        return None;
    }
    Some((d[4] * 10, d[3] != 0x01))
}

/// The headset's answer to 66 89: `(level, charging, ask the status command)`.
fn parse_headset(r: &[u8]) -> Option<(u8, bool, bool)> {
    if r.len() < 5 || r[0] != 0x66 || r[1] != 0x89 || r[4] > 100 {
        return None;
    }
    // the receiver answers for a headset that is switched off: all zeros (seen: 66 89 00 00 00). Not "0 %".
    if r[2] == 0 && r[4] == 0 {
        return None;
    }
    Some((r[4], r[2] == 0x10, r[2] == 0x1F))
}

/// Is a hub entry one of the two devices read directly (it would be there twice)?
fn hub_duplicate(key: &str, have_mouse: bool, have_headset: bool) -> bool {
    let k = key.to_uppercase();
    (have_mouse && (k.contains("FA60") || k.contains("FA50"))) || (have_headset && k.contains("0995"))
}

#[derive(Default)]
struct State {
    mouse: Option<DeviceBattery>,
    mouse_report_at: Option<Instant>,
    headset: Option<DeviceBattery>,
    /// Every other brand's devices, from BatteryHub.
    hub: Vec<(String, DeviceBattery)>,
    hub_at: Option<Instant>,
    hub_running: bool,
    hub_timer: u64,
    arrival_at: Option<Instant>,
    not_before: Option<Instant>,
}

struct Inner {
    wake: Wake,
    s: Mutex<State>,
    stop: AtomicBool,
    active: AtomicBool,
    busy: AtomicBool,
    hub_enabled: AtomicBool,
    hid_running: AtomicBool,
    hid_rescan: AtomicBool,
    hid_check_pending: AtomicBool,
    hid_wake: Owned,
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.s.lock().unwrap_or_else(|p| p.into_inner())
    }
    fn kick_hid(&self) {
        if self.hid_wake.ok() {
            unsafe { SetEvent(self.hid_wake.0) };
        }
    }
}

/// Batteries of wireless devices on their own receivers.
pub struct DeviceBatteryService {
    inner: Arc<Inner>,
}

impl DeviceBatteryService {
    /// Looks for the known receivers on the worker; the hub's first run waits 20 s for Pixo to settle. Instant.
    pub fn new(wake: Wake) -> DeviceBatteryService {
        Self::with_hub(wake, true)
    }

    /// Apply the saved preference before scheduling the first device scan.
    pub fn with_hub(wake: Wake, enabled: bool) -> DeviceBatteryService {
        let inner = Arc::new(Inner {
            wake,
            s: Mutex::new(State { not_before: Some(Instant::now() + Duration::from_secs(20)), ..Default::default() }),
            stop: AtomicBool::new(false),
            active: AtomicBool::new(false),
            busy: AtomicBool::new(false),
            hub_enabled: AtomicBool::new(enabled),
            hid_running: AtomicBool::new(false),
            hid_rescan: AtomicBool::new(false),
            hid_check_pending: AtomicBool::new(false),
            hid_wake: Owned(unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) }),
        });
        let weak = Arc::downgrade(&inner);
        worker::run(move || hid_check(&weak));
        hub_consider(&inner);
        DeviceBatteryService { inner }
    }

    /// The devices with a receiver plugged in, mouse first, then the hub's. Instant.
    pub fn snapshot(&self) -> Vec<DeviceBattery> {
        let s = self.inner.lock();
        let mut list: Vec<DeviceBattery> = s.mouse.iter().chain(s.headset.iter()).cloned().collect();
        if self.inner.hub_enabled.load(Ordering::SeqCst) {
            // the hub's devices, without the two read directly above (they'd be there twice)
            list.extend(s.hub.iter().filter(|(key, _)| !hub_duplicate(key, s.mouse.is_some(), s.headset.is_some())).map(|(_, b)| b.clone()));
        }
        list
    }

    /// Something was plugged in or out (a receiver, a cable): call for `WM_DEVICECHANGE` with `wparam` 0x0007,
    /// 0x8000 or 0x8004. The receivers are looked for again and the hub looks in a few seconds (once the device has
    /// settled). Instant.
    pub fn device_arrived(&self) {
        self.inner.lock().arrival_at = Some(Instant::now() + Duration::from_secs(4));
        hub_consider(&self.inner);
        if self.inner.hid_running.load(Ordering::SeqCst) {
            self.inner.hid_rescan.store(true, Ordering::SeqCst);
            self.inner.kick_hid();
        } else if !self.inner.hid_check_pending.swap(true, Ordering::SeqCst) {
            let weak = Arc::downgrade(&self.inner);
            worker::after(1500, move || hid_check(&weak)); // (a moment for Windows to finish setting it up)
        }
    }

    /// While true (the notch is open) the headset is asked every 30 s; otherwise every 2 minutes. Instant.
    pub fn set_active(&self, active: bool) {
        self.inner.active.store(active, Ordering::SeqCst);
    }

    /// Off in Preferences: only the two devices read directly are shown, and the tool is never run. Instant.
    pub fn set_hub_enabled(&self, enabled: bool) {
        if self.inner.hub_enabled.swap(enabled, Ordering::SeqCst) != enabled {
            hub_consider(&self.inner);
            (self.inner.wake)();
        }
    }

    /// True while the PC is busy with something that must win (a game in front): the hub isn't run then. Instant.
    pub fn set_busy(&self, busy: bool) {
        if self.inner.busy.swap(busy, Ordering::SeqCst) && !busy {
            hub_consider(&self.inner);
        }
    }
}

impl Drop for DeviceBatteryService {
    fn drop(&mut self) {
        self.inner.stop.store(true, Ordering::SeqCst);
        self.inner.kick_hid();
        hub::stop_running();
    }
}

// ───────────────────────────── BatteryHub ─────────────────────────────

/// Runs the hub if it is due, else sets one timer for when it will be. Batteries change slowly and a separate program
/// reads them, so: every 5 minutes, every 30 when it found nothing (most PCs), sooner when a device is plugged in (a
/// few seconds after), never during a game, never before Pixo has settled.
fn hub_consider(inner: &Arc<Inner>) {
    if inner.stop.load(Ordering::SeqCst) || !inner.hub_enabled.load(Ordering::SeqCst) || inner.busy.load(Ordering::SeqCst) || !hub::hub_available() {
        return; // enabling it or the game ending comes back here
    }
    let now = Instant::now();
    let wait = {
        let mut s = inner.lock();
        if s.hub_running {
            return;
        }
        let since = s.hub_at.map(|t| now - t);
        let at_least = |d: Duration| since.is_none_or(|e| e >= d);
        let left = |d: Duration| since.map_or(Duration::ZERO, |e| d.saturating_sub(e));
        let every = Duration::from_secs(if s.hub.is_empty() { 30 * 60 } else { 5 * 60 });
        let settle = s.not_before.map_or(Duration::ZERO, |t| t.saturating_duration_since(now));
        let arrival = s.arrival_at.map(|t| t.saturating_duration_since(now).max(left(Duration::from_secs(8))));
        let due = settle.is_zero() && (arrival.is_some_and(|d| d.is_zero()) || at_least(every));
        if due {
            s.hub_running = true;
            s.hub_at = Some(now);
            s.arrival_at = None;
            s.hub_timer += 1;
            None
        } else {
            s.hub_timer += 1;
            let next = [Some(left(every)), arrival].into_iter().flatten().min().unwrap_or(every).max(settle);
            Some((next, s.hub_timer))
        }
    };
    let weak = Arc::downgrade(inner);
    match wait {
        Some((delay, timer)) => worker::after(delay.as_millis() as u64 + 50, move || {
            if let Some(inner) = weak.upgrade() {
                if inner.lock().hub_timer == timer {
                    hub_consider(&inner);
                }
            }
        }),
        None => {
            // a run takes seconds: a thread of its own for that long
            let spawned = std::thread::Builder::new().name("pixo-hub".into()).spawn(move || {
                let found = hub::read();
                let Some(inner) = weak.upgrade() else { return };
                let changed = {
                    let mut s = inner.lock();
                    s.hub_running = false;
                    match found {
                        Some(found) => {
                            let changed = found.len() != s.hub.len() || found.iter().zip(&s.hub).any(|(a, b)| a.0 != b.0 || !a.1.same_reading(&b.1));
                            s.hub = found;
                            changed.then(|| s.hub.iter().map(|(k, b)| format!("{} ({k}) {}", b.name, b.level.map(|l| format!("{l}%")).unwrap_or_else(|| "--".into()))).collect::<Vec<_>>().join(", "))
                        }
                        None => None,
                    }
                };
                if let Some(summary) = changed {
                    pixo_core::log!("batteryhub: {}", if summary.is_empty() { "no devices" } else { &summary });
                    (inner.wake)();
                }
                hub_consider(&inner);
            });
            if spawned.is_err() {
                inner.lock().hub_running = false;
            }
        }
    }
}

// ───────────────────────────── the receivers (HID) ─────────────────────────────

fn find_mouse() -> (Option<hid::Interface>, bool) {
    let all = hid::find(SHARK_VID, &[SHARK_WIRELESS, SHARK_WIRED]);
    let wired = all.iter().any(|i| i.pid == SHARK_WIRED);
    let target = all.into_iter().filter(|i| i.mi == 2 && i.usage_page == 0x0A && i.usage == 0).min_by_key(|i| i.pid != SHARK_WIRELESS);
    (target, wired)
}

fn find_headset() -> Option<hid::Interface> {
    hid::find(HYPERX_VID, &[HYPERX_PID]).into_iter().find(|i| i.usage_page == 0xFF13 && i.usage == 0x0001)
}

/// Is a known receiver plugged in? Then the HID thread starts (worker; the thread ends by itself when both are gone).
fn hid_check(weak: &Weak<Inner>) {
    let Some(inner) = weak.upgrade() else { return };
    inner.hid_check_pending.store(false, Ordering::SeqCst);
    if inner.stop.load(Ordering::SeqCst) || inner.hid_running.load(Ordering::SeqCst) {
        return;
    }
    if find_mouse().0.is_none() && find_headset().is_none() {
        return;
    }
    if inner.hid_running.swap(true, Ordering::SeqCst) {
        return;
    }
    let for_thread = inner.clone();
    if std::thread::Builder::new().name("pixo-hid".into()).spawn(move || hid_thread(for_thread)).is_err() {
        inner.hid_running.store(false, Ordering::SeqCst);
    }
}

impl Inner {
    fn set_mouse(&self, next: Option<DeviceBattery>, report: bool) {
        let changed = {
            let mut s = self.lock();
            if report {
                s.mouse_report_at = Some(Instant::now());
            }
            let changed = match (&s.mouse, &next) {
                (Some(a), Some(b)) => !a.same_reading(b),
                (None, None) => false,
                _ => true,
            };
            s.mouse = next;
            changed
        };
        if changed {
            (self.wake)();
        }
    }

    fn set_headset(&self, next: Option<DeviceBattery>) {
        let changed = {
            let mut s = self.lock();
            let changed = match (&s.headset, &next) {
                (Some(a), Some(b)) => !a.same_reading(b),
                (None, None) => false,
                _ => true,
            };
            s.headset = next;
            changed
        };
        if changed {
            (self.wake)();
        }
    }
}

/// Sends 66 CMD and waits (up to 2 s) for the answer to that command.
fn headset_command(reader: &mut Reader, out_len: usize, cmd: u8) -> Option<Vec<u8>> {
    let mut report = vec![0u8; out_len.max(2)];
    report[0] = 0x66;
    report[1] = cmd;
    if !hid::set_output_report(reader.file(), &report) {
        return None;
    }
    let end = Instant::now() + Duration::from_secs(2);
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return None;
        }
        match reader.read(None, left.as_millis() as u32) {
            Read::Data(n) if n >= 3 && reader.buf[0] == 0x66 && reader.buf[1] == cmd => return Some(reader.buf[..n].to_vec()),
            Read::Data(n) if n > 0 => {} // another report (or another app's answer): keep listening until the timeout
            _ => return None,
        }
    }
}

/// `(level, charging)`, or `None` when the headset is off (the receiver doesn't get an answer).
fn query_headset(target: &hid::Interface) -> Option<(u8, bool)> {
    let mut reader = Reader::new(hid::open(&target.path)?, target.input_len)?;
    let (level, mut charging, idle) = parse_headset(&headset_command(&mut reader, target.output_len, 0x89)?)?;
    if idle {
        // idle / low-power: the status command says whether it's on the cable
        charging = headset_command(&mut reader, target.output_len, 0x88).is_some_and(|s| s.len() >= 3 && s[0] == 0x66 && s[1] == 0x88 && matches!(s[2], 0x15 | 0x03));
    }
    Some((level, charging))
}

// A mouse retry or unrelated USB device change must not restart headset polling.
#[derive(Default)]
struct HeadsetPoll {
    path: Option<String>,
    next: Option<Instant>,
}

impl HeadsetPoll {
    fn reconcile(&mut self, receiver: Option<&str>) {
        if self.path.as_deref() != receiver {
            self.path = receiver.map(str::to_owned);
            self.next = None;
        }
    }

    // Freeze the deadline at read time. Otherwise the first mouse movement
    // over Home after 30 seconds can make an idle poll immediately overdue.
    fn completed(&mut self, now: Instant, active: bool) {
        self.next = Some(now + Duration::from_secs(if active { 30 } else { 120 }));
    }
}

fn hid_thread(inner: Arc<Inner>) {
    let mut poll = HeadsetPoll::default();
    let wake = inner.hid_wake.0;
    let stopping = || inner.stop.load(Ordering::SeqCst);
    while !stopping() {
        inner.hid_rescan.store(false, Ordering::SeqCst);
        let (mouse, wired) = find_mouse();
        let headset = find_headset();
        if mouse.is_none() {
            inner.set_mouse(None, false); // receiver unplugged: not listed
        }
        if headset.is_none() {
            inner.set_headset(None);
        }
        if mouse.is_none() && headset.is_none() {
            break;
        }
        let mut reader = mouse.as_ref().and_then(|m| Reader::new(hid::open(&m.path)?, m.input_len));
        if reader.is_some() {
            let waiting = inner.lock().mouse.is_none();
            if waiting {
                inner.set_mouse(Some(DeviceBattery { kind: DeviceKind::Mouse, name: MOUSE_NAME.into(), level: None, charging: false, state: BatteryState::Stale, at: None }), false);
            }
        }
        // (a mouse interface Windows wouldn't open: tried again in a few seconds)
        let retry_at = (mouse.is_some() && reader.is_none()).then(|| Instant::now() + Duration::from_secs(4));
        poll.reconcile(headset.as_ref().map(|h| h.path.as_str()));
        loop {
            if stopping() {
                return;
            }
            let now = Instant::now();
            let mut deadline = retry_at;
            if let Some(h) = &headset {
                let due = poll.next;
                if due.is_none_or(|t| t <= now) {
                    let next = match query_headset(h) {
                        Some((level, charging)) => DeviceBattery { kind: DeviceKind::Headset, name: HEADSET_NAME.into(), level: Some(level), charging, state: BatteryState::Live, at: Some(SystemTime::now()) },
                        None => DeviceBattery { kind: DeviceKind::Headset, name: HEADSET_NAME.into(), level: inner.lock().headset.as_ref().and_then(|h| h.level), charging: false, state: BatteryState::Off, at: Some(SystemTime::now()) },
                    };
                    inner.set_headset(Some(next));
                    poll.completed(Instant::now(), inner.active.load(Ordering::SeqCst));
                    continue;
                }
                deadline = Some(deadline.map_or(due.unwrap_or(now), |d| d.min(due.unwrap_or(now))));
            }
            // a mouse that went quiet turns stale on screen even though nothing new arrived
            let live_until = {
                let s = inner.lock();
                s.mouse.as_ref().filter(|m| m.state == BatteryState::Live).and(s.mouse_report_at).map(|t| t + MOUSE_FRESH)
            };
            if let Some(t) = live_until {
                if t <= now {
                    let stale = inner.lock().mouse.clone().map(|m| DeviceBattery { state: BatteryState::Stale, charging: false, ..m });
                    inner.set_mouse(stale, false);
                    continue;
                }
                deadline = Some(deadline.map_or(t, |d| d.min(t)));
            }
            if retry_at.is_some_and(|t| t <= now) {
                break;
            }
            let timeout = deadline.map_or(INFINITE, |d| (d.saturating_duration_since(now).as_millis() as u32).saturating_add(5));
            let got = match reader.as_mut() {
                Some(r) => r.read(Some(wake), timeout),
                None => match unsafe { WaitForSingleObject(wake, timeout) } {
                    0 => Read::Woken,
                    WAIT_TIMEOUT => Read::Timeout,
                    _ => Read::Gone,
                },
            };
            match got {
                Read::Data(n) => {
                    let frame = reader.as_ref().and_then(|r| parse_mouse(&r.buf[..n.min(r.buf.len())]));
                    if let Some((level, charging)) = frame {
                        inner.set_mouse(Some(DeviceBattery { kind: DeviceKind::Mouse, name: MOUSE_NAME.into(), level: Some(level), charging, state: BatteryState::Live, at: Some(SystemTime::now()) }), true);
                    }
                }
                Read::Timeout => {}
                Read::Woken => {
                    // the notch opened (the loop asks the headset), or something was plugged in or out: the receiver
                    // may have been swapped for the cable (or unplugged), so look again
                    if inner.hid_rescan.swap(false, Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(1500)); // (a moment for Windows to finish setting it up)
                        let (now_mouse, now_wired) = find_mouse();
                        if now_mouse.as_ref().map(|m| &m.path) != mouse.as_ref().map(|m| &m.path) || now_wired != wired || find_headset().map(|h| h.path) != headset.as_ref().map(|h| h.path.clone()) {
                            break;
                        }
                    }
                }
                Read::Gone => {
                    std::thread::sleep(Duration::from_secs(1));
                    break; // device gone
                }
            }
        }
    }
    inner.hid_running.store(false, Ordering::SeqCst);
    // (plugged back in just as the thread was leaving: look once more)
    if !stopping() && inner.hid_rescan.swap(false, Ordering::SeqCst) {
        let weak = Arc::downgrade(&inner);
        worker::after(1500, move || hid_check(&weak));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_frames() {
        assert_eq!(parse_mouse(&[0x03, 0x10, 0x40, 0x01, 7, 0, 0, 0]), Some((70, false)));
        assert_eq!(parse_mouse(&[0x03, 0x10, 0x40, 0x80, 10]), Some((100, true)));
        assert_eq!(parse_mouse(&[0x03, 0x10, 0x40, 0x02, 1]), Some((10, true)));
        assert_eq!(parse_mouse(&[0x03, 0x10, 0x40, 0x01, 0]), None);
        assert_eq!(parse_mouse(&[0x03, 0x10, 0x40, 0x01, 11]), None);
        assert_eq!(parse_mouse(&[0x03, 0x10, 0x40, 0x04, 5]), None);
        assert_eq!(parse_mouse(&[0x03, 0x10, 0x41, 0x01, 5]), None);
        assert_eq!(parse_mouse(&[0x03, 0x10, 0x40, 0x01]), None);
    }

    #[test]
    fn headset_deadline_survives_reopening_and_unrelated_usb_changes() {
        let now = Instant::now();
        let mut poll = HeadsetPoll::default();
        poll.reconcile(Some("receiver"));
        assert_eq!(poll.next, None);
        poll.completed(now, false);
        poll.reconcile(Some("receiver"));
        assert_eq!(poll.next, Some(now + Duration::from_secs(120)));
        poll.completed(now, true);
        assert_eq!(poll.next, Some(now + Duration::from_secs(30)));
        poll.reconcile(None);
        poll.reconcile(Some("receiver"));
        assert_eq!(poll.next, None);
        poll.completed(now, true);
        poll.reconcile(Some("new receiver"));
        assert_eq!(poll.next, None);
    }

    #[test]
    fn headset_answers() {
        assert_eq!(parse_headset(&[0x66, 0x89, 0x10, 0, 74]), Some((74, true, false)));
        assert_eq!(parse_headset(&[0x66, 0x89, 0x1F, 0, 30]), Some((30, false, true)));
        assert_eq!(parse_headset(&[0x66, 0x89, 0x00, 0, 101]), None);
        assert_eq!(parse_headset(&[0x66, 0x89, 0x00, 0, 0, 0, 0, 0]), None); // headset off
        assert_eq!(parse_headset(&[0x66, 0x89, 0x1F, 0, 0]), Some((0, false, true)));
        assert_eq!(parse_headset(&[0x66, 0x88, 0x00, 0, 50]), None);
        assert_eq!(parse_headset(&[0x66, 0x89, 0x00]), None);
    }

    #[test]
    fn identical_pads_keep_distinct_levels_and_replace_stale_receiver() {
        let receiver = DeviceBattery { name: "Gamepad".into(), level: Some(90), state: BatteryState::Stale, ..Default::default() };
        let pad = |id: &str, level| BtDevice { id: id.into(), name: "Gamepad".into(), connected: true, battery: Some(level), ..Default::default() };
        let list = all_batteries(&[receiver], &[pad("a", 67), pad("b", 0), pad("c", 255)]);
        assert_eq!(list.iter().map(|d| d.level).collect::<Vec<_>>(), [Some(67), Some(0)]);
        assert!(list.iter().all(|d| d.state == BatteryState::Live && d.kind == DeviceKind::Controller));
    }

    #[test]
    fn one_ring_per_device() {
        assert!(hub_duplicate("hyperx:0995", false, true));
        assert!(!hub_duplicate("hyperx:0995", true, false));
        assert!(hub_duplicate("attackshark:fa60", true, false));
        assert!(!hub_duplicate("logi:c547", true, true));

        let own = [
            DeviceBattery { kind: DeviceKind::Headset, name: "HyperX Cloud II Core".into(), level: Some(74), ..Default::default() },
            DeviceBattery { kind: DeviceKind::Mouse, name: "Off mouse".into(), level: Some(20), state: BatteryState::Off, ..Default::default() },
            DeviceBattery { kind: DeviceKind::Headset, name: "WH-1000XM5".into(), level: Some(60), ..Default::default() },
        ];
        let bt = [
            BtDevice { name: "wh-1000xm5".into(), connected: true, battery: Some(55), ..Default::default() }, // already on its receiver
            BtDevice { name: "Xbox Wireless Controller".into(), category: "Input.Gaming".into(), connected: true, battery: Some(50), charging: true, ..Default::default() },
            BtDevice { name: "No battery".into(), connected: true, ..Default::default() },
            BtDevice { name: "iPhone".into(), category: "Communication.Phone".into(), connected: false, battery: Some(52), ..Default::default() }, // not connected: an old level
        ];
        let all = all_batteries(&own, &bt);
        assert_eq!(all.iter().map(|d| (d.name.as_str(), d.kind, d.level, d.charging)).collect::<Vec<_>>(), [
            ("HyperX Cloud II Core", DeviceKind::Headset, Some(74), false),
            ("WH-1000XM5", DeviceKind::Headset, Some(60), false),
            ("Xbox Wireless Controller", DeviceKind::Controller, Some(50), true),
        ]);
    }
}
