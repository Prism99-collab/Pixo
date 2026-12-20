//! Wi-Fi / Bluetooth radios, airplane mode and the Wi-Fi network in use.
//!
//! Event driven: each radio says when it goes on or off (`Radio.StateChanged`), the WLAN service says when the
//! network changes (`WlanRegisterNotification`), Windows' network list says when connectivity changes. Nothing is
//! polled. Everything slow (WinRT, the WLAN service, the airplane-mode switch) runs on the worker; the calls here only
//! queue it.
#![allow(non_snake_case)] // (the COM interface below keeps Windows' method names)

use crate::wifi::{self, WifiLink};
use crate::worker;
use pixo_core::Wake;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use windows::Devices::Radios::{Radio, RadioAccessStatus, RadioKind, RadioState};
use windows::Foundation::TypedEventHandler;
use windows::Networking::Connectivity::{NetworkInformation, NetworkStatusChangedEventHandler};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows_core::{IUnknown, IUnknown_Vtbl, GUID, HRESULT};

/// The radios as the tiles show them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RadioSnapshot {
    /// This PC has a Wi-Fi / Bluetooth radio (false: hide the tile).
    pub has_wifi: bool,
    pub has_bluetooth: bool,
    pub wifi_on: bool,
    pub bluetooth_on: bool,
    pub airplane_on: bool,
    /// The Wi-Fi network in use.
    pub network_name: Option<String>,
    /// None while initialising or when Windows withheld the connection state.
    pub wifi_connected: Option<bool>,
    /// Its signal, generation and rate, when Windows says (it wants location access for that on Windows 11 24H2).
    pub link: Option<WifiLink>,
}

// The shell interface behind the airplane-mode switch in Quick Settings (undocumented, unchanged since Windows 8).
#[windows_core::interface("DB3AFBFB-08E6-46C6-AA70-BF9A34C30AB7")]
unsafe trait IRadioManager: IUnknown {
    fn IsRadioUIEnabled(&self, enabled: *mut i32) -> HRESULT;
    fn GetSystemRadioState(&self, radios_enabled: *mut i32, unknown: *mut i32, reason: *mut i32) -> HRESULT;
    fn SetSystemRadioState(&self, radios_enabled: i32) -> HRESULT;
    fn Refresh(&self) -> HRESULT;
    fn OnHardwareSliderChange(&self, a: i32, b: i32) -> HRESULT;
}
const CLSID_RADIO_MANAGER: GUID = GUID::from_u128(0x581333F6_28DB_41BE_BC7A_FF201F12F3F6);

thread_local! {
    /// The airplane-mode switch, made once on the worker (outer `None`: not tried yet).
    static RADIO_MANAGER: RefCell<Option<Option<IRadioManager>>> = const { RefCell::new(None) };
}

fn with_radio_manager<T>(f: impl FnOnce(&IRadioManager) -> Option<T>) -> Option<T> {
    RADIO_MANAGER.with(|rm| {
        let mut rm = rm.borrow_mut();
        let m = rm.get_or_insert_with(|| {
            let m: windows_core::Result<IRadioManager> = unsafe { CoCreateInstance(&CLSID_RADIO_MANAGER, None, CLSCTX_ALL) };
            if let Err(e) = &m {
                pixo_core::log!("radio: no airplane-mode switch here ({e}); airplane = every radio off");
            }
            m.ok()
        });
        m.as_ref().and_then(f)
    })
}

#[derive(Default)]
struct Radios {
    wifi: Option<(Radio, i64)>,
    bt: Option<(Radio, i64)>,
    asked: bool,
}

struct Inner {
    wake: Wake,
    snap: Mutex<RadioSnapshot>,
    radios: Mutex<Radios>,
    net_pending: AtomicBool,
    air_pending: AtomicBool,
    active: AtomicBool,
    net_token: AtomicI64,
}

impl Inner {
    fn snap(&self) -> MutexGuard<'_, RadioSnapshot> {
        self.snap.lock().unwrap_or_else(|p| p.into_inner())
    }
    fn radios(&self) -> MutexGuard<'_, Radios> {
        self.radios.lock().unwrap_or_else(|p| p.into_inner())
    }
    /// Changes the snapshot and wakes the UI if it now reads differently.
    fn update(&self, f: impl FnOnce(&mut RadioSnapshot)) {
        let changed = {
            let mut s = self.snap();
            let before = s.clone();
            f(&mut s);
            *s != before
        };
        if changed {
            (self.wake)();
        }
    }
}

/// Wi-Fi / Bluetooth radios and airplane mode.
pub struct RadioService {
    inner: Arc<Inner>,
}

impl RadioService {
    /// Finds the radios and starts listening, on the worker; the first state arrives with a wake. Instant.
    pub fn new(wake: Wake) -> RadioService {
        let inner = Arc::new(Inner {
            wake,
            snap: Mutex::new(RadioSnapshot::default()),
            radios: Mutex::new(Radios::default()),
            net_pending: AtomicBool::new(false),
            air_pending: AtomicBool::new(false),
            active: AtomicBool::new(false),
            net_token: AtomicI64::new(0),
        });
        let weak = Arc::downgrade(&inner);
        worker::run(move || {
            let Some(inner) = weak.upgrade() else { return };
            sync_radios(&inner);
            // the WLAN service: connected / disconnected / scanned (and the signal, while someone looks)
            let w = weak.clone();
            wifi::listen(Some(Arc::new(move |source, code| {
                let Some(inner) = w.upgrade() else { return };
                let signal_only = source == 0x10 && code == 8;
                if source == 0x8 || (signal_only && inner.active.load(Ordering::SeqCst)) {
                    network_maybe_changed(&inner);
                }
            })));
            // Windows' network list: covers what the WLAN service keeps to itself when location is off
            let w = weak.clone();
            let handler = NetworkStatusChangedEventHandler::new(move |_| {
                if let Some(inner) = w.upgrade() {
                    network_maybe_changed(&inner);
                }
                Ok(())
            });
            if let Ok(t) = NetworkInformation::NetworkStatusChanged(&handler) {
                inner.net_token.store(t, Ordering::SeqCst);
            }
            read_airplane(&inner);
            read_network(&inner);
        });
        RadioService { inner }
    }

    /// The latest state. Instant.
    pub fn snapshot(&self) -> RadioSnapshot {
        self.inner.snap().clone()
    }

    /// Turns Wi-Fi on or off (queued on the worker, one change at a time). Instant; the wake follows when the radio
    /// has switched.
    pub fn set_wifi(&self, on: bool) {
        self.set_radio(RadioKind::WiFi, on);
    }

    /// Turns Bluetooth on or off. Instant; the wake follows when the radio has switched.
    pub fn set_bluetooth(&self, on: bool) {
        self.set_radio(RadioKind::Bluetooth, on);
    }

    fn set_radio(&self, kind: RadioKind, on: bool) {
        let inner = self.inner.clone();
        worker::run(move || switch(&inner, kind, on));
    }

    /// Turns airplane mode on or off, through Windows' own switch (so Quick Settings agrees); on a PC without it,
    /// airplane = every radio off. Instant; the wake follows.
    pub fn set_airplane(&self, on: bool) {
        let inner = self.inner.clone();
        worker::run(move || {
            let done = with_radio_manager(|rm| unsafe { rm.SetSystemRadioState(if on { 0 } else { 1 }) }.is_ok().then_some(())).is_some();
            if !done {
                switch(&inner, RadioKind::WiFi, !on);
                switch(&inner, RadioKind::Bluetooth, !on);
            }
            airplane_maybe_changed(&inner);
        });
    }

    /// Reads everything again on the worker (the control center opened): the radios (one plugged in since is found,
    /// one pulled is dropped), airplane mode, the network. Instant; the wake follows if something changed.
    pub fn refresh(&self) {
        let inner = self.inner.clone();
        worker::run(move || {
            sync_radios(&inner);
            read_airplane(&inner);
            read_network(&inner);
        });
    }

    /// While true (the Wi-Fi sheet or the control center is open) signal-strength changes update the snapshot too.
    /// Instant.
    pub fn set_active(&self, active: bool) {
        self.inner.active.store(active, Ordering::SeqCst);
    }
}

impl Drop for RadioService {
    fn drop(&mut self) {
        let inner = self.inner.clone();
        worker::run(move || {
            wifi::listen(None);
            let t = inner.net_token.swap(0, Ordering::SeqCst);
            if t != 0 {
                let _ = NetworkInformation::RemoveNetworkStatusChanged(t);
            }
            let mut r = inner.radios();
            for (radio, token) in r.wifi.take().into_iter().chain(r.bt.take()) {
                let _ = radio.RemoveStateChanged(token);
            }
        });
    }
}

/// Finds the radios Windows has now and listens to each (worker).
fn sync_radios(inner: &Arc<Inner>) {
    if !std::mem::replace(&mut inner.radios().asked, true) {
        // (a desktop app is always allowed; asking is what makes SetStateAsync work)
        match Radio::RequestAccessAsync().and_then(|a| a.get()) {
            Ok(RadioAccessStatus::Allowed) => {}
            Ok(s) => pixo_core::log!("radio: Windows won't let Pixo switch radios ({})", s.0),
            Err(e) => pixo_core::log!("radio: {e}"),
        }
    }
    let found: Vec<Radio> = match Radio::GetRadiosAsync().and_then(|a| a.get()) {
        Ok(v) => v.into_iter().collect(),
        Err(e) => {
            pixo_core::log!("radio: Windows gave no radios ({e})");
            Vec::new()
        }
    };
    let first = |kind: RadioKind| found.iter().find(|r| r.Kind() == Ok(kind)).cloned();
    let listen = |radio: Radio| -> (Radio, i64) {
        let w = Arc::downgrade(inner);
        let token = radio
            .StateChanged(&TypedEventHandler::new(move |sender: windows_core::Ref<'_, Radio>, _| {
                // (a Windows pool thread) the radio that changed says its own state
                if let (Some(inner), Some(r)) = (w.upgrade(), sender.as_ref()) {
                    let on = r.State() == Ok(RadioState::On);
                    match r.Kind() {
                        Ok(RadioKind::WiFi) => inner.update(|s| s.wifi_on = on),
                        Ok(RadioKind::Bluetooth) => inner.update(|s| s.bluetooth_on = on),
                        _ => {}
                    }
                    airplane_maybe_changed(&inner);
                    network_maybe_changed(&inner);
                }
                Ok(())
            }))
            .unwrap_or(0);
        (radio, token)
    };
    let (wifi, bt) = {
        let mut guard = inner.radios();
        let r = &mut *guard;
        for (slot, kind) in [(&mut r.wifi, RadioKind::WiFi), (&mut r.bt, RadioKind::Bluetooth)] {
            match (slot.is_some(), first(kind)) {
                (false, Some(radio)) => *slot = Some(listen(radio)),
                (true, None) => {
                    if let Some((radio, token)) = slot.take() {
                        let _ = radio.RemoveStateChanged(token);
                    }
                }
                _ => {}
            }
        }
        (r.wifi.as_ref().map(|r| r.0.clone()), r.bt.as_ref().map(|r| r.0.clone()))
    };
    let on = |r: &Option<Radio>| r.as_ref().is_some_and(|r| r.State() == Ok(RadioState::On));
    let (wifi_on, bt_on) = (on(&wifi), on(&bt));
    inner.update(|s| {
        s.has_wifi = wifi.is_some();
        s.has_bluetooth = bt.is_some();
        s.wifi_on = wifi_on;
        s.bluetooth_on = bt_on;
    });
}

/// Switches one radio and waits for Windows to say it did (worker).
fn switch(inner: &Arc<Inner>, kind: RadioKind, on: bool) {
    let radio = {
        let r = inner.radios();
        if kind == RadioKind::WiFi { r.wifi.as_ref() } else { r.bt.as_ref() }.map(|r| r.0.clone())
    };
    let Some(radio) = radio else { return };
    match radio.SetStateAsync(if on { RadioState::On } else { RadioState::Off }).and_then(|a| a.get()) {
        Ok(RadioAccessStatus::Allowed) => {}
        Ok(s) => pixo_core::log!("radio: Windows refused the switch ({})", s.0),
        Err(e) => pixo_core::log!("radio: {e}"),
    }
}

/// Airplane mode as Windows' own switch has it; without that switch, "every radio is off" (worker).
fn read_airplane(inner: &Arc<Inner>) {
    inner.air_pending.store(false, Ordering::SeqCst);
    let known = with_radio_manager(|rm| {
        let (mut enabled, mut unknown, mut reason) = (0i32, 0i32, 0i32);
        unsafe { rm.GetSystemRadioState(&mut enabled, &mut unknown, &mut reason) }.is_ok().then_some(enabled == 0)
    });
    inner.update(|s| s.airplane_on = known.unwrap_or(!s.wifi_on && !s.bluetooth_on && (s.has_wifi || s.has_bluetooth)));
}

/// A radio switched (airplane mode moves them all): the switch is read once things settle.
fn airplane_maybe_changed(inner: &Arc<Inner>) {
    if !inner.air_pending.swap(true, Ordering::SeqCst) {
        let w: Weak<Inner> = Arc::downgrade(inner);
        worker::after(300, move || {
            if let Some(inner) = w.upgrade() {
                read_airplane(&inner);
            }
        });
    }
}

/// The network may have changed (these come in bursts of 5–10 while Wi-Fi reconnects or a VPN starts): once things
/// settle, its name is asked on the worker (Windows' network service can take a second to answer then).
fn network_maybe_changed(inner: &Arc<Inner>) {
    if !inner.net_pending.swap(true, Ordering::SeqCst) {
        let w: Weak<Inner> = Arc::downgrade(inner);
        worker::after(300, move || {
            if let Some(inner) = w.upgrade() {
                read_network(&inner);
            }
        });
    }
}

fn read_network(inner: &Arc<Inner>) {
    inner.net_pending.store(false, Ordering::SeqCst);
    let (name, link, connected) = match wifi::connection() {
        Some((name, link)) => (Some(name), Some(link), Some(true)),
        None => match wifi::winrt_connection() {
            Some(status) => (status.name, None, Some(status.connected)),
            None => (None,None,None),
        },
    };
    inner.update(|s| {
        s.wifi_connected = connected;
        s.network_name = name;
        s.link = link;
    });
}
