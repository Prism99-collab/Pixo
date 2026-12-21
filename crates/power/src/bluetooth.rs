//! Paired Bluetooth devices, classic (headphones, speakers, phones) and Low Energy (game controllers, earbuds,
//! mice...): who is connected, their battery, connect / disconnect / pair / forget.
//!
//! Event driven: a `DeviceWatcher` reports devices and their "connected" flag, and each connected device's own link
//! (`ConnectionStatusChanged`) is listened to as well, because Windows' device list can keep a Low Energy device
//! "connected" long after it left. While something is connected, every 20 s (60 s when nobody
//! looks) each link is asked directly, and every 2 minutes the batteries are read. A separate quiet check catches missed connections.
//!
//! Everything that talks to a device runs on a lane of its own ("pixo-bt"), so a device that takes its time never
//! holds back brightness or the radios. The functions in [`link`] (connect, pair, scan) block for seconds: call them
//! off the UI thread.

use crate::devices::DeviceKind;
use crate::worker;
use pixo_core::Wake;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::{Duration, Instant};
use windows::Devices::Bluetooth::GenericAttributeProfile::GattCommunicationStatus;
use windows::Devices::Bluetooth::{BluetoothCacheMode, BluetoothConnectionStatus, BluetoothDevice, BluetoothLEDevice};
use windows::Devices::Enumeration::{DeviceInformation, DeviceInformationKind, DeviceInformationUpdate, DeviceWatcher};
use windows::Foundation::{IPropertyValue, PropertyType, TypedEventHandler};
use windows::Storage::Streams::DataReader;
use windows_collections::{IIterable, IMapView};
use windows_core::{IInspectable, Interface, GUID, HSTRING};

const IS_CONNECTED: &str = "System.Devices.Aep.IsConnected";
const CATEGORY: &str = "System.Devices.Aep.Category";
const CONTAINER: &str = "System.Devices.Aep.ContainerId";
/// The battery level Windows shows in Settings > Bluetooth, stored on the device's own node.
const BATTERY: &str = "{104EA319-6EE2-4701-BD47-8DDBF425BBE5} 2";
pub(crate) const CLASSIC_PROTOCOL: &str = "{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}";
pub(crate) const LE_PROTOCOL: &str = "{bb7bb05e-5972-42b5-94fc-76eaa7084d49}";
/// The standard GATT Battery Service and its Battery Level characteristic.
const GATT_BATTERY_SERVICE: GUID = GUID::from_u128(0x0000180F_0000_1000_8000_00805F9B34FB);
const GATT_BATTERY_LEVEL: GUID = GUID::from_u128(0x00002A19_0000_1000_8000_00805F9B34FB);

fn paired_aqs() -> HSTRING {
    HSTRING::from(format!("(System.Devices.Aep.ProtocolId:=\"{CLASSIC_PROTOCOL}\" OR System.Devices.Aep.ProtocolId:=\"{LE_PROTOCOL}\") AND System.Devices.Aep.IsPaired:=System.StructuredQueryType.Boolean#True"))
}

pub(crate) fn names(list: &[&str]) -> IIterable<HSTRING> {
    IIterable::<HSTRING>::from(list.iter().map(|s| HSTRING::from(*s)).collect::<Vec<_>>())
}

/// A paired Bluetooth device as the notch sees it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BtDevice {
    /// Windows' id for it (one per transport: a headset seen as classic and Low Energy has two).
    pub id: String,
    pub name: String,
    pub connected: bool,
    /// Windows' category: "Audio.Headphone", "Input.Mouse", "Communication.Phone"...
    pub category: String,
    pub container: Option<GUID>,
    pub low_energy: bool,
    /// Its Bluetooth address (0 when the id doesn't carry one).
    pub address: u64,
    /// 0..=100 while connected and the device reports one.
    pub battery: Option<u8>,
    /// True for a successful uncached Battery Service read.
    pub direct_level: bool,
    /// Bluetooth doesn't say "charging", so it's read from the level: going up means it's on a charger (until it
    /// stops rising for 20 minutes, or drops).
    pub charging: bool,
}

impl BtDevice {
    /// Mice and keyboards reconnect every time they wake up: worth a tile label, never an alert.
    pub fn is_quiet_input(&self) -> bool {
        let (c, n) = (self.category.to_lowercase(), self.name.to_lowercase());
        c.starts_with("input.mouse") || c.starts_with("input.keyboard") || n.contains("mouse") || n.contains("keyboard")
    }

    /// What it is, for its icon: from Windows' category, else from telltale words in its name.
    pub fn kind(&self) -> DeviceKind {
        let (c, n) = (self.category.to_lowercase(), self.name.to_lowercase());
        let has = |words: &[&str]| words.iter().any(|w| n.contains(w));
        if c.starts_with("input.gaming") || has(&["controller", "xbox", "dualsense", "dualshock", "gamepad", "joy-con"]) {
            DeviceKind::Controller
        } else if has(&["pods", "buds", "wf-", "tws", "earphones"]) {
            DeviceKind::Earbuds
        } else if c.starts_with("audio.headphone") || c.starts_with("audio.headset") || has(&["pods", "buds", "head", "wh-", "wf-", "beats", "ear"]) {
            DeviceKind::Headset
        } else if c.starts_with("audio") || has(&["speaker", "soundbar", "jbl", "boom"]) {
            DeviceKind::Speaker
        } else if c.starts_with("communication.phone") || has(&["phone", "galaxy", "pixel"]) {
            DeviceKind::Phone
        } else if c.starts_with("input.mouse") || n.contains("mouse") {
            DeviceKind::Mouse
        } else if c.starts_with("input.keyboard") || n.contains("keyboard") {
            DeviceKind::Keyboard
        } else {
            DeviceKind::Other
        }
    }

    /// The same physical device as `other` (its other transport): same container or same address.
    pub fn same_device(&self, other: &BtDevice) -> bool {
        (!self.id.is_empty() && self.id == other.id) || (self.container.is_some() && self.container == other.container) || (self.address != 0 && self.address == other.address)
    }
}

/// Something that happened once: read with [`BluetoothService::take_events`].
#[derive(Clone, Debug, PartialEq)]
pub enum BtEvent {
    /// A device connected (true) or disconnected (false); battery already read when known. Never for mice and
    /// keyboards, never for corrections (a resync, the radio going off).
    Connection(BtDevice, bool),
    /// A connected device's battery dropped to 15 % or below (once per charge).
    BatteryLow(BtDevice),
}

/// The paired devices.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BtSnapshot {
    /// Windows has listed every paired device (before that the lists are still filling).
    pub ready: bool,
    /// Every paired device with a name, one per device (a headset seen as classic and Low Energy counts once;
    /// connected wins), connected ones first, then by name.
    pub paired: Vec<BtDevice>,
    /// The connected ones among them.
    pub connected: Vec<BtDevice>,
    /// The device to name on the Bluetooth tile: audio first, then controllers / phones, mice and keyboards last.
    pub primary: Option<BtDevice>,
}

/// One entry per physical device from the raw per-transport list. Pure.
pub fn merge_transports(devices: &[BtDevice]) -> Vec<BtDevice> {
    let mut groups: Vec<Vec<&BtDevice>> = Vec::new();
    for d in devices.iter().filter(|d| !d.name.is_empty()) {
        match groups.iter_mut().find(|g| g.iter().any(|m| m.same_device(d))) {
            Some(g) => g.push(d),
            None => groups.push(vec![d]),
        }
    }
    let mut out: Vec<BtDevice> = groups
        .into_iter()
        .map(|g| {
            // the connected transport speaks for the device; between equals, classic (the one sound runs over)
            let lead = g.iter().min_by_key(|d| (!d.connected, d.low_energy)).copied().unwrap_or(g[0]);
            let mut d = lead.clone();
            d.connected = g.iter().any(|m| m.connected);
            // Keep classic for audio controls but prefer an uncached reading
            // from the physical device over a cached Windows node.
            let source = g.iter().filter(|m| m.connected && matches!(m.battery, Some(0..=100)))
                .min_by_key(|m| (!m.direct_level, m.low_energy));
            d.battery = source.and_then(|m| m.battery);
            d.charging = source.is_some_and(|m| m.charging);
            d.direct_level = source.is_some_and(|m| m.direct_level);
            d
        })
        .collect();
    out.sort_by(|a, b| b.connected.cmp(&a.connected).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())).then_with(|| a.id.cmp(&b.id)));
    out
}

enum Link {
    Le(BluetoothLEDevice, i64),
    Classic(BluetoothDevice, i64),
}

impl Link {
    fn connected(&self) -> bool {
        match self {
            Link::Le(d, _) => d.ConnectionStatus() == Ok(BluetoothConnectionStatus::Connected),
            Link::Classic(d, _) => d.ConnectionStatus() == Ok(BluetoothConnectionStatus::Connected),
        }
    }
    fn close(self) {
        match self {
            Link::Le(d, t) => {
                let _ = d.RemoveConnectionStatusChanged(t);
                let _ = d.Close();
            }
            Link::Classic(d, t) => {
                let _ = d.RemoveConnectionStatusChanged(t);
                let _ = d.Close();
            }
        }
    }
}

#[derive(Default)]
struct State {
    devices: HashMap<String, BtDevice>,
    links: HashMap<String, Link>,
    /// Per device id: the last level and when it last rose.
    trend: HashMap<String, (u8, Option<Instant>)>,
    low_warned: Vec<BtDevice>,
    events: Vec<BtEvent>,
    ready: bool,
    last: Option<(BtDevice, bool, Instant)>,
    watcher: Option<DeviceWatcher>,
    ticking: bool,
    batteries_at: Option<Instant>,
    last_read: HashMap<String, Instant>,
    reading: Option<String>,
}

// A disconnect is not a recharge. Share the latch between classic and LE.
fn low_crossing(warned: &mut Vec<BtDevice>, device: &BtDevice) -> bool {
    if !device.connected { return false; }
    match device.battery {
        Some(31..=100) => warned.retain(|old| !old.same_device(device)),
        Some(0..=15) if !device.charging && !warned.iter().any(|old| old.same_device(device)) => {
            warned.push(device.clone());
            return true;
        }
        _ => {}
    }
    false
}

struct Inner {
    wake: Wake,
    s: Mutex<State>,
    stopping: AtomicBool,
    active: AtomicBool,
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.s.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// Paired Bluetooth devices: connections, batteries, events.
pub struct BluetoothService {
    inner: Arc<Inner>,
}

impl BluetoothService {
    /// Starts watching on the worker; devices arrive with wakes. Instant.
    pub fn new(wake: Wake) -> BluetoothService {
        let inner = Arc::new(Inner { wake, s: Mutex::new(State::default()), stopping: AtomicBool::new(false), active: AtomicBool::new(false) });
        let weak = Arc::downgrade(&inner);
        schedule_recovery(weak.clone());
        worker::slow(0, move || start(weak));
        BluetoothService { inner }
    }

    /// The paired devices now. Instant (sorts a handful of entries).
    pub fn snapshot(&self) -> BtSnapshot {
        let s = self.inner.lock();
        let raw: Vec<BtDevice> = s.devices.values().cloned().collect();
        let paired = merge_transports(&raw);
        let connected: Vec<BtDevice> = paired.iter().filter(|d| d.connected).cloned().collect();
        let rank = |d: &BtDevice| if d.is_quiet_input() { 2 } else if d.category.to_lowercase().starts_with("audio") { 0 } else { 1 };
        let primary = connected.iter().min_by_key(|d| rank(d)).cloned();
        BtSnapshot { ready: s.ready, paired, connected, primary }
    }

    /// Connections and low batteries since the last call. Instant.
    pub fn take_events(&self) -> Vec<BtEvent> {
        std::mem::take(&mut self.inner.lock().events)
    }

    /// Reads every paired device's connection from Windows again and corrects what's shown, quietly (no events for a
    /// correction). Call when Bluetooth comes back on, when the device list is opened, and while it's open. Instant
    /// (queued on the worker).
    pub fn resync(&self) {
        let weak = Arc::downgrade(&self.inner);
        worker::slow(0, move || resync(&weak));
    }

    /// The radio went off: nothing is connected any more (said at once, quietly). Instant.
    pub fn radio_off(&self) {
        let (changed, links) = {
            let mut s = self.inner.lock();
            let mut changed = false;
            for d in s.devices.values_mut().filter(|d| d.connected) {
                d.connected = false;
                d.battery = None;
                d.charging = false;
                changed = true;
            }
            s.reading = None;
            s.trend.clear();
            s.last_read.clear();
            (changed, s.links.drain().map(|l| l.1).collect::<Vec<_>>())
        };
        if !links.is_empty() {
            worker::slow(0, move || links.into_iter().for_each(Link::close));
        }
        if changed {
            (self.inner.wake)();
        }
    }

    /// While true (the notch is open) each connected link is checked every 20 s; otherwise every 60 s. Instant.
    pub fn set_active(&self, active: bool) {
        self.inner.active.store(active, Ordering::SeqCst);
    }

    /// Connects (`want` = true) or disconnects a paired device, the way the quick settings do: a headset or speaker
    /// through its sound driver; anything else by opening a link to it, after which the device follows by itself.
    /// **Blocks** until it worked or it is clear it won't (up to ~25 s): call off the UI thread. `Err` carries the
    /// sentence to show.
    pub fn set_connected(&self, device: &BtDevice, want: bool, cancel: &AtomicBool) -> Result<(), &'static str> {
        let is_connected = || self.snapshot().paired.iter().any(|p| p.connected && p.same_device(device));
        let wait = |connected: bool, secs: u64| {
            let end = Instant::now() + Duration::from_secs(secs);
            while Instant::now() < end && is_connected() != connected && !cancel.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(250));
            }
        };
        let audio = device.container.is_some_and(|c| link::is_audio(&c));
        let driver = |connect: bool| device.container.is_some_and(|c| link::set_audio_connected(&c, connect) == link::LinkResult::Done);
        if !want {
            if audio && driver(false) {
                wait(false, 6);
            }
            self.resync();
            return match (is_connected(), audio) {
                (false, _) => Ok(()),
                (true, true) => Err("It didn't let go"),
                (true, false) => Err("Turn it off to disconnect it (Windows keeps it while it's on)"),
            };
        }
        // a headset Windows knows the sound of: its driver connects it; else the link is woken and it follows
        if audio && driver(true) {
            wait(true, 8);
        }
        if is_connected() {
            return Ok(());
        }
        let reached = link::wake(&device.id, device.low_energy, cancel);
        if reached {
            wait(true, 6);
        }
        if !is_connected() && device.container.is_some_and(|c| link::is_audio(&c)) && driver(true) {
            wait(true, 6);
        }
        self.resync();
        match (is_connected(), reached) {
            (true, _) => Ok(()),
            (false, true) => Err("It answered but didn't connect: try it from the device"),
            (false, false) => Err("Couldn't reach it: is it on and nearby?"),
        }
    }
}

impl Drop for BluetoothService {
    fn drop(&mut self) {
        self.inner.stopping.store(true, Ordering::SeqCst);
        let inner = self.inner.clone();
        worker::slow(0, move || {
            let (watcher, links) = {
                let mut s = inner.lock();
                (s.watcher.take(), s.links.drain().map(|l| l.1).collect::<Vec<_>>())
            };
            if let Some(w) = watcher {
                let _ = w.Stop();
            }
            links.into_iter().for_each(Link::close);
        });
    }
}

// ───────────────────────────── reading Windows' properties ─────────────────────────────

fn prop(map: &IMapView<HSTRING, IInspectable>, key: &str) -> Option<IPropertyValue> {
    map.Lookup(&HSTRING::from(key)).ok()?.cast::<IPropertyValue>().ok()
}

fn prop_bool(map: &IMapView<HSTRING, IInspectable>, key: &str) -> Option<bool> {
    prop(map, key)?.GetBoolean().ok()
}

fn prop_int(map: &IMapView<HSTRING, IInspectable>, key: &str) -> Option<i64> {
    let v = prop(map, key)?;
    match v.Type().ok()? {
        PropertyType::UInt8 => v.GetUInt8().ok().map(i64::from),
        PropertyType::Int16 => v.GetInt16().ok().map(i64::from),
        PropertyType::UInt16 => v.GetUInt16().ok().map(i64::from),
        PropertyType::Int32 => v.GetInt32().ok().map(i64::from),
        PropertyType::UInt32 => v.GetUInt32().ok().map(i64::from),
        PropertyType::Int64 => v.GetInt64().ok(),
        _ => None,
    }
}

/// The Bluetooth address at the end of a device id ("Bluetooth#Bluetooth00:11:22:33:44:55-aa:bb:cc:dd:ee:ff").
fn address_of(id: &str) -> u64 {
    let tail = id.rsplit('-').next().unwrap_or("");
    let hex: String = tail.chars().filter(|c| *c != ':').collect();
    if hex.len() == 12 { u64::from_str_radix(&hex, 16).unwrap_or(0) } else { 0 }
}

fn read_device(d: &DeviceInformation) -> Option<BtDevice> {
    let id = d.Id().ok()?.to_string();
    let props = d.Properties().ok();
    let p = props.as_ref();
    let category = p
        .and_then(|m| prop(m, CATEGORY))
        .and_then(|v| {
            let mut a = windows_core::Array::<HSTRING>::new();
            v.GetStringArray(&mut a).ok()?;
            a.first().map(|s| s.to_string())
        })
        .unwrap_or_default();
    Some(BtDevice {
        name: d.Name().map(|n| n.to_string()).unwrap_or_default().trim().to_string(),
        connected: p.and_then(|m| prop_bool(m, IS_CONNECTED)).unwrap_or(false),
        category,
        container: p.and_then(|m| prop(m, CONTAINER)).and_then(|v| v.GetGuid().ok()).filter(|id| *id != GUID::zeroed()),
        low_energy: id.to_lowercase().starts_with("bluetoothle"),
        address: address_of(&id),
        battery: None,
        direct_level: false,
        charging: false,
        id,
    })
}

// ───────────────────────────── the watcher ─────────────────────────────

fn start(weak: Weak<Inner>) {
    let Some(inner) = weak.upgrade() else { return };
    if inner.stopping.load(Ordering::SeqCst) {
        return;
    }
    let made = (|| -> windows_core::Result<DeviceWatcher> {
        let w = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(&paired_aqs(), &names(&[IS_CONNECTED, CATEGORY, CONTAINER]), DeviceInformationKind::AssociationEndpoint)?;
        // (these run on Windows pool threads)
        let k = weak.clone();
        w.Added(&TypedEventHandler::new(move |_, d: windows_core::Ref<'_, DeviceInformation>| {
            if let (Some(inner), Some(dev)) = (k.upgrade(), d.as_ref().and_then(read_device)) {
                let (id, connected) = (dev.id.clone(), dev.connected);
                let ready = {
                    let mut s = inner.lock();
                    if s.reading.as_ref() == Some(&id) { s.reading = None; }
                    s.last_read.remove(&id);
                    s.devices.insert(id.clone(), dev);
                    s.ready
                };
                if ready {
                    (inner.wake)();
                }
                if connected {
                    let k = k.clone();
                    worker::slow(0, move || {
                        if let Some(inner) = k.upgrade() {
                            watch_link(&inner, &id);
                            refresh_battery(&inner, &id);
                            keep_ticking(&inner);
                        }
                    });
                }
            }
            Ok(())
        }))?;
        let k = weak.clone();
        w.Updated(&TypedEventHandler::new(move |_, u: windows_core::Ref<'_, DeviceInformationUpdate>| {
            if let (Some(inner), Some(u)) = (k.upgrade(), u.as_ref()) {
                if let (Ok(id), Some(c)) = (u.Id(), u.Properties().ok().and_then(|m| prop_bool(&m, IS_CONNECTED))) {
                    connection_changed(&inner, id.to_string(), c);
                }
            }
            Ok(())
        }))?;
        let k = weak.clone();
        w.Removed(&TypedEventHandler::new(move |_, u: windows_core::Ref<'_, DeviceInformationUpdate>| {
            if let (Some(inner), Some(Ok(id))) = (k.upgrade(), u.as_ref().map(|u| u.Id())) {
                let id = id.to_string();
                let link = {
                    let mut s = inner.lock();
                    if s.reading.as_ref() == Some(&id) { s.reading = None; }
                    s.trend.remove(&id);
                    s.last_read.remove(&id);
                    s.devices.remove(&id);
                    s.links.remove(&id)
                };
                if let Some(l) = link {
                    worker::slow(0, move || l.close());
                }
                (inner.wake)();
            }
            Ok(())
        }))?;
        let k = weak.clone();
        w.EnumerationCompleted(&TypedEventHandler::new(move |_, _| {
            if let Some(inner) = k.upgrade() {
                inner.lock().ready = true;
                (inner.wake)();
            }
            Ok(())
        }))?;
        // Windows stops the watcher when the radio goes off (or the stack restarts): it would miss every change
        // after that and keep showing devices as connected. Start a fresh one, then read the truth again.
        let k = weak.clone();
        w.Stopped(&TypedEventHandler::new(move |sender: windows_core::Ref<'_, DeviceWatcher>, _| {
            let Some(inner) = k.upgrade() else { return Ok(()) };
            let ours = inner.lock().watcher.as_ref().map(Interface::as_raw) == sender.as_ref().map(Interface::as_raw);
            if ours && !inner.stopping.load(Ordering::SeqCst) {
                let k = k.clone();
                worker::slow(3000, move || {
                    let Some(inner) = k.upgrade() else { return };
                    inner.lock().watcher = None;
                    drop(inner);
                    start(k.clone());
                    resync(&k);
                });
            }
            Ok(())
        }))?;
        w.Start()?;
        Ok(w)
    })();
    match made {
        Ok(w) => inner.lock().watcher = Some(w),
        Err(e) => pixo_core::log!("bluetooth: Windows gave no device list ({e})"),
    }
}

/// Windows (or the device's own link) says a device connected or left.
fn connection_changed(inner: &Arc<Inner>, id: String, connected: bool) {
    let (link, announce) = {
        let mut s = inner.lock();
        let ready = s.ready;
        let Some(d) = s.devices.get_mut(&id) else { return };
        if d.connected == connected {
            return;
        }
        d.connected = connected;
        if !connected {
            d.battery = None;
            d.charging = false;
        }
        let d = d.clone();
        let link = if connected { None } else { s.links.remove(&id) };
        if !connected {
            if s.reading.as_ref() == Some(&id) { s.reading = None; }
            s.trend.remove(&id);
            s.last_read.remove(&id);
        }
        (link, ready && !d.name.is_empty())
    };
    (inner.wake)();
    let weak = Arc::downgrade(inner);
    worker::slow(0, move || {
        if let Some(l) = link {
            l.close();
        }
        let Some(inner) = weak.upgrade() else { return };
        if connected {
            watch_link(&inner, &id);
            // read the battery first so the "connected" alert can show it
            refresh_battery(&inner, &id);
            keep_ticking(&inner);
        }
        if !announce {
            return;
        }
        let mut s = inner.lock();
        let Some(d) = s.devices.get(&id).cloned() else { return };
        // (it may have flipped back while the battery was read; a device on two transports says it twice)
        if d.connected != connected || d.is_quiet_input() {
            return;
        }
        let now = Instant::now();
        if s.last.as_ref().is_some_and(|l| l.0.same_device(&d) && l.1 == connected && now - l.2 < Duration::from_secs(4)) {
            return;
        }
        s.last = Some((d.clone(), connected, now));
        s.events.push(BtEvent::Connection(d, connected));
        drop(s);
        (inner.wake)();
    });
}

/// Listens to a connected device's own link (worker): its "disconnected" comes straight from the radio.
fn watch_link(inner: &Arc<Inner>, id: &str) {
    if inner.stopping.load(Ordering::SeqCst) || inner.lock().links.contains_key(id) {
        return;
    }
    let weak = Arc::downgrade(inner);
    let hid = HSTRING::from(id);
    let key = id.to_string();
    let made = (|| -> windows_core::Result<Link> {
        if id.to_lowercase().starts_with("bluetoothle") {
            let le = BluetoothLEDevice::FromIdAsync(&hid)?.get()?;
            let t = le.ConnectionStatusChanged(&TypedEventHandler::new(move |s: windows_core::Ref<'_, BluetoothLEDevice>, _| {
                if let (Some(inner), Some(s)) = (weak.upgrade(), s.as_ref()) {
                    connection_changed(&inner, key.clone(), s.ConnectionStatus() == Ok(BluetoothConnectionStatus::Connected));
                }
                Ok(())
            }))?;
            Ok(Link::Le(le, t))
        } else {
            let bt = BluetoothDevice::FromIdAsync(&hid)?.get()?;
            let t = bt.ConnectionStatusChanged(&TypedEventHandler::new(move |s: windows_core::Ref<'_, BluetoothDevice>, _| {
                if let (Some(inner), Some(s)) = (weak.upgrade(), s.as_ref()) {
                    connection_changed(&inner, key.clone(), s.ConnectionStatus() == Ok(BluetoothConnectionStatus::Connected));
                }
                Ok(())
            }))?;
            Ok(Link::Classic(bt, t))
        }
    })();
    let Ok(link) = made else { return };
    let on = link.connected();
    let spare = {
        let mut s = inner.lock();
        if s.links.contains_key(id) || !s.devices.contains_key(id) {
            Some(link)
        } else {
            s.links.insert(id.to_string(), link);
            None
        }
    };
    if let Some(l) = spare {
        l.close();
    } else if !on {
        connection_changed(inner, id.to_string(), false); // Windows' list was behind: it already left
    }
}

/// While something is connected: each link asked directly (a missed event can't leave a ghost), and the batteries
/// every 2 minutes. Stops by itself when nothing is connected.
fn keep_ticking(inner: &Arc<Inner>) {
    {
        let mut s = inner.lock();
        if s.ticking || !s.devices.values().any(|d| d.connected) {
            return;
        }
        s.ticking = true;
    }
    let weak = Arc::downgrade(inner);
    let secs = if inner.active.load(Ordering::SeqCst) { 20 } else { 60 };
    worker::slow(secs * 1000, move || {
        let Some(inner) = weak.upgrade() else { return };
        inner.lock().ticking = false;
        if inner.stopping.load(Ordering::SeqCst) {
            return;
        }
        let connected: Vec<String> = inner.lock().devices.values().filter(|d| d.connected).map(|d| d.id.clone()).collect();
        for id in connected {
            let on = inner.lock().links.get(&id).map(Link::connected);
            match on {
                None => watch_link(&inner, &id),
                Some(false) => connection_changed(&inner, id, false),
                Some(true) => {}
            }
        }
        let due = inner.lock().batteries_at.is_none_or(|t| t.elapsed() >= Duration::from_secs(115));
        if due {
            refresh_batteries(&inner);
        }
        keep_ticking(&inner);
    });
}

// No scan on Home entry. A missed connection can occur even with zero live
// links, when keep_ticking is asleep. Only newly connected devices need a read.
fn schedule_recovery(weak: Weak<Inner>) {
    worker::slow(90_000, move || {
        let Some(inner) = weak.upgrade() else { return };
        if inner.stopping.load(Ordering::SeqCst) { return; }
        resync(&weak);
        schedule_recovery(weak);
    });
}

fn resync(weak: &Weak<Inner>) {
    let Some(inner) = weak.upgrade() else { return };
    let found = match DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(&paired_aqs(), &names(&[IS_CONNECTED, CATEGORY, CONTAINER]), DeviceInformationKind::AssociationEndpoint).and_then(|a| a.get()) {
        Ok(f) => f,
        Err(_) => return,
    };
    let now: Vec<BtDevice> = found.into_iter().filter_map(|d| read_device(&d)).collect();
    let mut newly: Vec<String> = Vec::new();
    let (changed, gone) = {
        let mut s = inner.lock();
        let mut changed = false;
        let mut gone: Vec<Link> = Vec::new();
        for d in &now {
            match s.devices.get_mut(&d.id) {
                Some(had) if had.connected == d.connected => {
                    // Windows can supply the container and display name after pairing.
                    if had.container.is_none() && d.container.is_some() {
                        had.container = d.container;
                        changed = true;
                    }
                    if had.name.is_empty() && !d.name.is_empty() {
                        had.name.clone_from(&d.name);
                        changed = true;
                    }
                    continue;
                }
                Some(had) => {
                    had.connected = d.connected;
                    if !d.connected {
                        had.battery = None;
                        had.charging = false;
                        s.trend.remove(&d.id);
                        s.last_read.remove(&d.id);
                        gone.extend(s.links.remove(&d.id));
                    } else {
                        newly.push(d.id.clone());
                    }
                }
                None => {
                    if d.connected {
                        newly.push(d.id.clone());
                    }
                    s.devices.insert(d.id.clone(), d.clone());
                }
            }
            changed = true;
        }
        // an unpaired device's live link goes too (it would hold the device open and keep firing)
        let stale: Vec<String> = s.devices.keys().filter(|k| !now.iter().any(|d| d.id == **k)).cloned().collect();
        for id in stale {
            s.devices.remove(&id);
            s.trend.remove(&id);
            s.last_read.remove(&id);
            gone.extend(s.links.remove(&id));
            changed = true;
        }
        (changed, gone)
    };
    gone.into_iter().for_each(Link::close);
    for id in &newly {
        watch_link(&inner, id);
        refresh_battery(&inner, id);
    }
    keep_ticking(&inner);
    if changed {
        (inner.wake)();
    }
}

// ───────────────────────────── batteries ─────────────────────────────

fn refresh_batteries(inner: &Arc<Inner>) {
    let ids: Vec<String> = {
        let mut s = inner.lock();
        s.batteries_at = Some(Instant::now());
        s.devices.values().filter(|d| d.connected).map(|d| d.id.clone()).collect()
    };
    for id in ids {
        refresh_battery(inner, &id);
    }
}

/// A Low Energy device's battery, asked from the device itself (its GATT Battery Service): the level it has now, not
/// the one Windows remembered from an earlier session.
fn gatt_battery(le: &BluetoothLEDevice) -> Option<u8> {
    let services = le.GetGattServicesForUuidWithCacheModeAsync(GATT_BATTERY_SERVICE, BluetoothCacheMode::Uncached).ok()?.get().ok()?;
    if services.Status().ok()? != GattCommunicationStatus::Success {
        return None;
    }
    let mut level = None;
    for service in services.Services().ok()? {
        if level.is_none() {
            level = (|| {
                let chars = service.GetCharacteristicsForUuidWithCacheModeAsync(GATT_BATTERY_LEVEL, BluetoothCacheMode::Uncached).ok()?.get().ok()?;
                let c = chars.Characteristics().ok()?.into_iter().next()?;
                let r = c.ReadValueWithCacheModeAsync(BluetoothCacheMode::Uncached).ok()?.get().ok()?;
                if r.Status().ok()? != GattCommunicationStatus::Success {
                    return None;
                }
                DataReader::FromBuffer(&r.Value().ok()?).ok()?.ReadByte().ok()
            })();
        }
        let _ = service.Close(); // (an open service would keep the device's battery to ourselves)
    }
    level.filter(|l| *l <= 100)
}

/// The level Windows keeps on the device's node (what Settings > Bluetooth shows): how classic headsets report it.
fn node_battery(container: &GUID, low_energy: bool) -> Option<u8> {
    let aqs = HSTRING::from(format!("System.Devices.ContainerId:=\"{{{container:?}}}\""));
    let nodes = DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(&aqs, &names(&[BATTERY]), DeviceInformationKind::Device).ok()?.get().ok()?;
    let mut levels = Vec::new();
    for n in nodes {
        if let Some(v @ 0..=100) = n.Properties().ok().and_then(|m| prop_int(&m, BATTERY)) {
            levels.push((n.Id().map(|i| i.to_string().to_uppercase()).unwrap_or_default(), v));
        }
    }
    select_level(&levels, low_energy)
}

fn select_level(levels: &[(String, i64)], low_energy: bool) -> Option<u8> {
    // several nodes of one device can carry a level, some of them left over: the node of the transport in use speaks
    // (Low Energy: the device node itself; classic: its hands-free service, which is what reports the battery)
    let want = if low_energy { "BTHLE\\DEV_" } else { "{0000111E-" };
    let valid = || levels.iter().filter(|(_, level)| (0..=100).contains(level));
    let preferred = valid().any(|(node, _)| node.contains(want));
    let mut values = valid().filter(|(node, _)| !preferred || node.contains(want)).map(|(_, level)| *level as u8);
    let first = values.next()?;
    // Never guess between conflicting nodes of the same priority.
    values.all(|v| v == first).then_some(first)
}

// A new connection may fall just before the scheduled sweep. Avoid a second
// uncached read in that case. Disconnects invalidate the previous timestamp.
fn battery_due(last: Option<&Instant>, now: Instant) -> bool {
    last.is_none_or(|at| now.saturating_duration_since(*at) >= Duration::from_secs(30))
}

fn refresh_battery(inner: &Arc<Inner>, id: &str) {
    let (container, low_energy, le) = {
        let mut s = inner.lock();
        if !battery_due(s.last_read.get(id), Instant::now()) { return; }
        let Some(d) = s.devices.get(id).filter(|d| d.connected) else { return };
        let le = match s.links.get(id) {
            Some(Link::Le(le, _)) => Some(le.clone()),
            _ => None,
        };
        let source = (d.container, d.low_energy, le);
        // The Bluetooth lane is serial, but watcher callbacks can invalidate
        // this reading during a disconnect/reconnect on the same device id.
        s.reading = Some(id.to_owned());
        source
    };
    let direct = le.as_ref().and_then(gatt_battery);
    let level = direct.or_else(|| container.and_then(|c| node_battery(&c, low_energy)));
    let (changed, low) = {
        let mut s = inner.lock();
        let now = Instant::now();
        if s.reading.take().as_deref() != Some(id) { return; }
        s.last_read.insert(id.to_owned(), now);
        // going up means it's on a charger (until it stops rising for 20 minutes, or drops)
        let charging = match level {
            Some(l) => {
                let t = s.trend.entry(id.to_string()).or_insert((l, None));
                if l > t.0 {
                    *t = (l, Some(now));
                } else if l < t.0 {
                    *t = (l, None);
                }
                t.1.is_some_and(|at| now - at < Duration::from_secs(20 * 60))
            }
            None => false,
        };
        let Some(d) = s.devices.get_mut(id).filter(|d| d.connected) else { return };
        if d.battery == level && d.charging == charging && d.direct_level == direct.is_some() {
            return;
        }
        let level_changed = d.battery != level;
        d.battery = level;
        d.direct_level = direct.is_some();
        d.charging = charging;
        let d = d.clone();
        if level_changed {
            pixo_core::log!("bluetooth: {} ({}{}) battery {}", d.name, d.category, if d.low_energy { ", LE" } else { "" }, level.map(|l| format!("{l}%")).unwrap_or_else(|| "unknown".into()));
        }
        // one heads-up per charge; it resets once the device is charged again
        let low = low_crossing(&mut s.low_warned, &d);
        if low {
            s.events.push(BtEvent::BatteryLow(d));
        }
        (true, low)
    };
    if changed || low {
        (inner.wake)();
    }
}

// ───────────────────────────── connecting and pairing ─────────────────────────────

/// Connecting and pairing, like the quick settings do. Every function here **blocks** (a little or a lot): call them
/// off the UI thread.
pub mod link {
    use super::{names, CLASSIC_PROTOCOL, LE_PROTOCOL};
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use windows::Devices::Bluetooth::GenericAttributeProfile::GattCommunicationStatus;
    use windows::Devices::Bluetooth::{BluetoothCacheMode, BluetoothDevice, BluetoothError, BluetoothLEDevice};
    use windows::Devices::Enumeration::{
        DeviceInformation, DeviceInformationCustomPairing, DeviceInformationKind, DeviceInformationUpdate, DevicePairingKinds, DevicePairingProtectionLevel, DevicePairingRequestedEventArgs,
        DevicePairingResultStatus, DeviceUnpairingResultStatus, DeviceWatcher, DeviceWatcherStatus,
    };
    use windows::Foundation::{IPropertyValue, TypedEventHandler};
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::Media::Audio::{eAll, IDeviceTopology, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE};
    use windows::Win32::Media::KernelStreaming::{IKsControl, KSIDENTIFIER, KSIDENTIFIER_0, KSIDENTIFIER_0_0};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED, STGM};
    use windows_core::{Interface, GUID, HSTRING, PCWSTR};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum LinkResult {
        Done,
        /// The device has no sound endpoint: nothing to ask a driver.
        NotAudio,
        Failed,
    }

    /// A Bluetooth device nearby that isn't paired yet (in pairing mode).
    #[derive(Clone, Debug, Default, PartialEq, Eq)]
    pub struct BtNearby {
        pub id: String,
        pub name: String,
        /// dBm, when Windows says.
        pub signal: Option<i32>,
        pub low_energy: bool,
        pub category: String,
    }

    const BT_AUDIO_SET: GUID = GUID::from_u128(0x7FA06C40_B8F6_4C7E_8556_E8C33A12E54D); // KSPROPSETID_BtAudio
    const PKEY_CONTAINER_ID: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x8C7ED206_3F8A_4827_B3AB_AE9E1FAE6B9A), pid: 2 };

    /// COM for the calling thread (whatever it already is: an existing apartment is left alone).
    fn com() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
    }

    fn container_of(ep: &IMMDevice) -> Option<GUID> {
        #[repr(C)]
        struct Raw {
            vt: u16,
            reserved: [u16; 3],
            p: *const GUID,
            p2: usize,
        }
        unsafe {
            let store = ep.OpenPropertyStore(STGM(0)).ok()?;
            let v = store.GetValue(&PKEY_CONTAINER_ID).ok()?;
            let raw = &*(&v as *const _ as *const Raw);
            (raw.vt == 72 /* VT_CLSID */ && !raw.p.is_null()).then(|| *raw.p)
        }
    }

    /// The audio driver (KS filter) behind a sound endpoint.
    fn filter_of(ep: &IMMDevice) -> Option<Vec<u16>> {
        unsafe {
            let topo: IDeviceTopology = ep.Activate(CLSCTX_ALL, None).ok()?;
            let id = topo.GetConnector(0).ok()?.GetDeviceIdConnectedTo().ok()?;
            if id.is_null() {
                return None;
            }
            let mut v = id.as_wide().to_vec();
            v.push(0);
            CoTaskMemFree(Some(id.0 as *const _));
            Some(v)
        }
    }

    fn endpoints(en: &IMMDeviceEnumerator) -> Vec<IMMDevice> {
        unsafe {
            let Ok(col) = en.EnumAudioEndpoints(eAll, DEVICE_STATE(0xF)) else { return Vec::new() };
            (0..col.GetCount().unwrap_or(0)).filter_map(|i| col.Item(i).ok()).collect()
        }
    }

    /// True when the device has a sound endpoint (so it can be connected through its driver). Blocks briefly.
    pub fn is_audio(container: &GUID) -> bool {
        com();
        let Ok(en) = (unsafe { CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) }) else { return false };
        endpoints(&en).iter().any(|ep| container_of(ep).as_ref() == Some(container))
    }

    /// Connects (true) or disconnects (false) a paired audio device through its audio driver's "one-shot reconnect"
    /// request (the same request Windows' own Bluetooth button sends), found from its sound endpoints by container id.
    /// Blocks briefly.
    pub fn set_audio_connected(container: &GUID, connect: bool) -> LinkResult {
        com();
        let Ok(en) = (unsafe { CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) }) else { return LinkResult::Failed };
        let mut any = false;
        let mut tried: Vec<Vec<u16>> = Vec::new();
        for ep in endpoints(&en) {
            if container_of(&ep).as_ref() != Some(container) {
                continue;
            }
            any = true;
            let Some(filter) = filter_of(&ep) else { continue };
            if tried.contains(&filter) {
                continue;
            }
            let r = unsafe {
                en.GetDevice(PCWSTR(filter.as_ptr())).and_then(|dev| dev.Activate::<IKsControl>(CLSCTX_ALL, None)).and_then(|ks| {
                    // ONESHOT_RECONNECT / ONESHOT_DISCONNECT, as a "get"
                    let prop = KSIDENTIFIER { Anonymous: KSIDENTIFIER_0 { Anonymous: KSIDENTIFIER_0_0 { Set: BT_AUDIO_SET, Id: if connect { 0 } else { 1 }, Flags: 1 } } };
                    let mut returned = 0u32;
                    ks.KsProperty(&prop, std::mem::size_of::<KSIDENTIFIER>() as u32, std::ptr::null_mut(), 0, &mut returned)
                })
            };
            tried.push(filter);
            match r {
                Ok(()) => return LinkResult::Done,
                Err(e) => pixo_core::log!("bluetooth: the driver said {e}"),
            }
        }
        if any { LinkResult::Failed } else { LinkResult::NotAudio }
    }

    /// Opens a link to a paired device (it must be on and in range): a headset that hears from its PC brings its
    /// sound back up by itself, a phone shows up as connected. Holds the link a few seconds so the device can follow
    /// through. **Blocks** 3–10 s.
    pub fn wake(id: &str, low_energy: bool, cancel: &AtomicBool) -> bool {
        com();
        let hold = |ms: u64| {
            let end = Instant::now() + Duration::from_millis(ms);
            while Instant::now() < end && !cancel.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(100));
            }
        };
        let r = (|| -> windows_core::Result<bool> {
            let id = HSTRING::from(id);
            if low_energy {
                let le = BluetoothLEDevice::FromIdAsync(&id)?.get()?;
                let g = le.GetGattServicesWithCacheModeAsync(BluetoothCacheMode::Uncached)?.get()?;
                hold(3000);
                let ok = g.Status()? == GattCommunicationStatus::Success;
                let _ = le.Close();
                Ok(ok)
            } else {
                let d = BluetoothDevice::FromIdAsync(&id)?.get()?;
                let r = d.GetRfcommServicesWithCacheModeAsync(BluetoothCacheMode::Uncached)?.get()?;
                hold(3500);
                let ok = r.Error()? == BluetoothError::Success;
                let _ = d.Close();
                Ok(ok)
            }
        })();
        r.unwrap_or_else(|e| {
            pixo_core::log!("bluetooth wake: {e}");
            false
        })
    }

    /// A scan for devices in pairing mode; it runs until dropped (or [`Discovery::stop`]).
    pub struct Discovery {
        watcher: DeviceWatcher,
    }

    impl Discovery {
        pub fn stop(&self) {
            if matches!(self.watcher.Status(), Ok(DeviceWatcherStatus::Started | DeviceWatcherStatus::EnumerationCompleted)) {
                let _ = self.watcher.Stop();
            }
        }
    }

    impl Drop for Discovery {
        fn drop(&mut self) {
            self.stop();
        }
    }

    /// Watches for devices in pairing mode; `found` gets the whole list (strongest signal first, 14 at most) each
    /// time it changes, on a Windows pool thread. Unnamed Low Energy beacons are left out. Returns at once (the scan
    /// itself runs in Windows); `None` when Bluetooth can't scan.
    pub fn discover(found: impl Fn(Vec<BtNearby>) + Send + Sync + 'static) -> Option<Discovery> {
        com();
        let aqs = HSTRING::from(format!("(System.Devices.Aep.ProtocolId:=\"{CLASSIC_PROTOCOL}\" OR System.Devices.Aep.ProtocolId:=\"{LE_PROTOCOL}\") AND System.Devices.Aep.IsPaired:=System.StructuredQueryType.Boolean#False"));
        const SIGNAL: &str = "System.Devices.Aep.SignalStrength";
        const PRESENT: &str = "System.Devices.Aep.IsPresent";
        let props = names(&[SIGNAL, PRESENT, "System.Devices.Aep.Category", "System.Devices.Aep.CanPair"]);
        let all: Arc<Mutex<HashMap<String, BtNearby>>> = Arc::default();
        let found = Arc::new(found);
        let publish = {
            let (all, found) = (all.clone(), found.clone());
            move || {
                let mut list: Vec<BtNearby> = all.lock().unwrap_or_else(|p| p.into_inner()).values().cloned().collect();
                list.sort_by_key(|d| (-(d.signal.unwrap_or(-200)), d.name.clone()));
                list.truncate(14);
                found(list);
            }
        };
        let r = (|| -> windows_core::Result<DeviceWatcher> {
            let w = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(&aqs, &props, DeviceInformationKind::AssociationEndpoint)?;
            let (a, p) = (all.clone(), publish.clone());
            w.Added(&TypedEventHandler::new(move |_, d: windows_core::Ref<'_, DeviceInformation>| {
                let Some(d) = d.as_ref() else { return Ok(()) };
                let (id, name) = (d.Id()?.to_string(), d.Name()?.to_string().trim().to_string());
                if name.is_empty() {
                    return Ok(());
                }
                let props = d.Properties().ok();
                let get = |k: &str| props.as_ref().and_then(|m| m.Lookup(&HSTRING::from(k)).ok()).and_then(|v| v.cast::<IPropertyValue>().ok());
                let category = get("System.Devices.Aep.Category")
                    .and_then(|v| {
                        let mut arr = windows_core::Array::<HSTRING>::new();
                        v.GetStringArray(&mut arr).ok()?;
                        arr.first().map(|s| s.to_string())
                    })
                    .unwrap_or_default();
                let near = BtNearby { low_energy: id.to_lowercase().starts_with("bluetoothle"), signal: get(SIGNAL).and_then(|v| v.GetInt32().ok()), id: id.clone(), name, category };
                a.lock().unwrap_or_else(|p| p.into_inner()).insert(id, near);
                p();
                Ok(())
            }))?;
            let (a, p) = (all.clone(), publish.clone());
            w.Updated(&TypedEventHandler::new(move |_, u: windows_core::Ref<'_, DeviceInformationUpdate>| {
                let Some(u) = u.as_ref() else { return Ok(()) };
                let id = u.Id()?.to_string();
                let props = u.Properties()?;
                let get = |k: &str| props.Lookup(&HSTRING::from(k)).ok().and_then(|v| v.cast::<IPropertyValue>().ok());
                let changed = {
                    let mut all = a.lock().unwrap_or_else(|p| p.into_inner());
                    if !all.contains_key(&id) {
                        false
                    } else if get(PRESENT).and_then(|v| v.GetBoolean().ok()) == Some(false) {
                        all.remove(&id).is_some()
                    } else {
                        match (get(SIGNAL).and_then(|v| v.GetInt32().ok()), all.get_mut(&id)) {
                            (Some(s), Some(had)) if had.signal != Some(s) => {
                                had.signal = Some(s);
                                true
                            }
                            _ => false,
                        }
                    }
                };
                if changed {
                    p();
                }
                Ok(())
            }))?;
            let (a, p) = (all.clone(), publish.clone());
            w.Removed(&TypedEventHandler::new(move |_, u: windows_core::Ref<'_, DeviceInformationUpdate>| {
                if let Some(Ok(id)) = u.as_ref().map(|u| u.Id()) {
                    if a.lock().unwrap_or_else(|p| p.into_inner()).remove(&id.to_string()).is_some() {
                        p();
                    }
                }
                Ok(())
            }))?;
            w.Start()?;
            Ok(w)
        })();
        match r {
            Ok(watcher) => Some(Discovery { watcher }),
            Err(e) => {
                pixo_core::log!("bluetooth scan: {e}");
                None
            }
        }
    }

    /// Pairs a device (just works, or the code shown on both sides: `show_code` gets the code to compare, on a
    /// Windows pool thread). `Err` carries the sentence to show. **Blocks** until the device answered (up to ~30 s).
    pub fn pair(id: &str, show_code: impl Fn(String) + Send + 'static) -> Result<(), &'static str> {
        com();
        let r = (|| -> windows_core::Result<Result<(), &'static str>> {
            let dev = DeviceInformation::CreateFromIdAsync(&HSTRING::from(id))?.get()?;
            let pairing = dev.Pairing()?;
            if pairing.IsPaired()? {
                return Ok(Ok(()));
            }
            if !pairing.CanPair()? {
                return Ok(Err("It isn't ready to pair"));
            }
            let custom = pairing.Custom()?;
            let token = custom.PairingRequested(&TypedEventHandler::new(move |_: windows_core::Ref<'_, DeviceInformationCustomPairing>, a: windows_core::Ref<'_, DevicePairingRequestedEventArgs>| {
                let Some(a) = a.as_ref() else { return Ok(()) };
                let kind = a.PairingKind()?;
                if kind == DevicePairingKinds::ConfirmOnly {
                    a.Accept()?;
                } else if kind == DevicePairingKinds::DisplayPin || kind == DevicePairingKinds::ConfirmPinMatch {
                    show_code(a.Pin().map(|p| p.to_string()).unwrap_or_default());
                    a.Accept()?;
                }
                Ok(())
            }))?;
            let result = custom.PairWithProtectionLevelAsync(DevicePairingKinds::ConfirmOnly | DevicePairingKinds::DisplayPin | DevicePairingKinds::ConfirmPinMatch, DevicePairingProtectionLevel::Default).and_then(|a| a.get());
            let _ = custom.RemovePairingRequested(token);
            let s = result?.Status()?;
            Ok(match s {
                DevicePairingResultStatus::Paired | DevicePairingResultStatus::AlreadyPaired => Ok(()),
                DevicePairingResultStatus::PairingCanceled | DevicePairingResultStatus::RejectedByHandler => Err("Pairing was cancelled"),
                DevicePairingResultStatus::AuthenticationTimeout | DevicePairingResultStatus::ConnectionRejected => Err("It didn't answer: is it still in pairing mode?"),
                DevicePairingResultStatus::AuthenticationFailure | DevicePairingResultStatus::Failed => Err("Pairing failed"),
                DevicePairingResultStatus::OperationAlreadyInProgress => Err("Already pairing"),
                _ => Err("It needs a code typed: use Windows' Bluetooth page"),
            })
        })();
        r.unwrap_or_else(|e| {
            pixo_core::log!("bluetooth pair: {e}");
            Err("Pairing failed")
        })
    }

    /// Removes a pairing. **Blocks** a second or two.
    pub fn unpair(id: &str) -> bool {
        com();
        (|| -> windows_core::Result<bool> {
            let dev = DeviceInformation::CreateFromIdAsync(&HSTRING::from(id))?.get()?;
            let s = dev.Pairing()?.UnpairAsync()?.get()?.Status()?;
            Ok(s == DeviceUnpairingResultStatus::Unpaired || s == DeviceUnpairingResultStatus::AlreadyUnpaired)
        })()
        .unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(id: &str, name: &str, connected: bool, container: u128, battery: Option<u8>) -> BtDevice {
        BtDevice { id: id.into(), name: name.into(), connected, container: (container != 0).then(|| GUID::from_u128(container)), low_energy: id.starts_with("BluetoothLE"), address: address_of(id), battery, ..Default::default() }
    }

    #[test]
    fn address_from_id() {
        assert_eq!(address_of("Bluetooth#Bluetooth00:11:22:33:44:55-aa:bb:cc:dd:ee:ff"), 0xAABB_CCDD_EEFF);
        assert_eq!(address_of("BluetoothLE#BluetoothLE00:11:22:33:44:55-aa:bb:cc:dd:ee:ff"), 0xAABB_CCDD_EEFF);
        assert_eq!(address_of("something else"), 0);
    }

    #[test]
    fn low_warning_tracks_the_physical_device_across_reconnects() {
        let mut warned = Vec::new();
        let mut headset = dev("classic", "Pods", true, 1, Some(13));
        assert!(low_crossing(&mut warned, &headset));
        headset.connected = false;
        assert!(!low_crossing(&mut warned, &headset));
        let mut le = dev("LE", "Pods", true, 1, Some(12));
        assert!(!low_crossing(&mut warned, &le));
        assert!(low_crossing(&mut warned, &dev("other", "Pods", true, 2, Some(14))));
        le.battery = Some(70);
        assert!(!low_crossing(&mut warned, &le));
        headset.connected = true;
        assert!(low_crossing(&mut warned, &headset));
    }

    #[test]
    fn one_entry_per_device() {
        let list = [
            // a headset on both transports with two containers (what Pixo 2 listed twice): the address ties them
            dev("BluetoothLE#BluetoothLE00:11:22:33:44:55-aa:bb:cc:dd:ee:01", "WH-1000XM5", false, 1, None),
            dev("Bluetooth#Bluetooth00:11:22:33:44:55-aa:bb:cc:dd:ee:01", "WH-1000XM5", true, 2, Some(70)),
            // earbuds whose Low Energy side uses another address: the container ties them
            dev("Bluetooth#Bluetooth00:11:22:33:44:55-aa:bb:cc:dd:ee:02", "Buds", false, 7, None),
            dev("BluetoothLE#BluetoothLE00:11:22:33:44:55-c0:00:00:00:00:09", "Buds", true, 7, Some(40)),
            // two mice of the same model are two devices
            dev("BluetoothLE#BluetoothLE00:11:22:33:44:55-aa:bb:cc:dd:ee:03", "MX Master", false, 3, None),
            dev("BluetoothLE#BluetoothLE00:11:22:33:44:55-aa:bb:cc:dd:ee:04", "MX Master", false, 4, None),
            dev("Bluetooth#Bluetooth00:11:22:33:44:55-aa:bb:cc:dd:ee:05", "", true, 5, None), // no name: not listed
        ];
        let m = merge_transports(&list);
        assert_eq!(m.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["Buds", "WH-1000XM5", "MX Master", "MX Master"]);
        assert!(m[0].connected && m[0].low_energy && m[0].battery == Some(40));
        assert!(m[1].connected && !m[1].low_energy && m[1].battery == Some(70));
    }

    #[test]
    fn scheduled_sweep_does_not_repeat_a_recent_connection_read() {
        let now = Instant::now();
        assert!(battery_due(None, now));
        assert!(!battery_due(Some(&now), now + Duration::from_secs(29)));
        assert!(battery_due(Some(&now), now + Duration::from_secs(30)));
    }

    #[test]
    fn battery_prefers_live_source_and_rejects_invalid_nodes() {
        let classic = dev("classic", "Pods", true, 1, Some(95));
        let mut le = dev("BluetoothLE", "Pods", true, 1, Some(42));
        le.direct_level = true;
        let merged = merge_transports(&[classic.clone(), le.clone()]);
        assert_eq!(merged[0].battery, Some(42));
        assert_eq!(merged[0].id, classic.id);
        le.connected = false;
        assert_eq!(merge_transports(&[classic, le])[0].battery, Some(95));
        let nodes = [(r"BTHLE\DEV_old".into(), 255), ("HID".into(), 0)];
        assert_eq!(select_level(&nodes, true), Some(0));
        assert_eq!(select_level(&[("a".into(), 12), ("b".into(), 62)], true), None);
    }

    #[test]
    fn kinds() {
        let k = |name: &str, cat: &str| BtDevice { name: name.into(), category: cat.into(), ..Default::default() }.kind();
        assert_eq!(k("Xbox Wireless Controller", "Input.Gaming"), DeviceKind::Controller);
        assert_eq!(k("WH-1000XM5", ""), DeviceKind::Headset);
        assert_eq!(k("AirPods Pro", "Audio.Headphones"), DeviceKind::Earbuds);
        assert_eq!(k("DualShock 4", ""), DeviceKind::Controller);
        assert_eq!(k("Living room", "Audio.Speaker"), DeviceKind::Speaker);
        assert_eq!(k("iPhone", "Communication.Phone"), DeviceKind::Phone);
        assert_eq!(k("MX Master 3", "Input.Mouse"), DeviceKind::Mouse);
        assert_eq!(k("K380", "Input.Keyboard"), DeviceKind::Keyboard);
        assert_eq!(k("Thing", ""), DeviceKind::Other);
        assert!(BtDevice { name: "Magic Keyboard".into(), ..Default::default() }.is_quiet_input());
    }
}
