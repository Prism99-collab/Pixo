//! Screen brightness: the laptop's own panel ([`Brightness`], through the display driver's `\\.\LCD` device: the same
//! backend WMI's `WmiMonitorBrightness` talks to, without loading WMI) and an external monitor ([`MonitorBrightness`],
//! DDC/CI over the cable: slow, so always on the worker, only the latest slider value written).

use crate::ffi::*;
use crate::power::PBT_POWERSETTINGCHANGE;
use crate::worker;
use pixo_core::Wake;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use windows_core::GUID;

/// The brightness the user set, for the power source in use (the app registers these two; either one arriving means
/// "brightness keys / Windows' slider moved").
pub const GUID_DEVICE_POWER_POLICY_VIDEO_BRIGHTNESS: GUID = GUID::from_u128(0xADED6E82_B909_4619_9949_F5D71DAC0BCB);
pub const GUID_VIDEO_CURRENT_MONITOR_BRIGHTNESS: GUID = GUID::from_u128(0x8FFEE2C6_2D01_46BE_ADB9_398ADDC5B4FF);

/// Start-up attempts: right after a cold boot the display driver can be slow to answer, so it keeps trying for about
/// two minutes instead of hiding the slider for the whole session.
const RETRY_SECS: [u64; 7] = [3, 6, 10, 15, 25, 30, 40];

/// Only the newest value of a dragged slider is ever written: `push` keeps the latest and says whether a writer job
/// must be queued; the job calls `take` until it gives nothing.
struct Latest {
    pending: AtomicI32,
    busy: AtomicBool,
}

impl Latest {
    const fn new() -> Latest {
        Latest { pending: AtomicI32::new(-1), busy: AtomicBool::new(false) }
    }
    /// True when the caller must start the writer.
    fn push(&self, v: i32) -> bool {
        self.pending.store(v, Ordering::SeqCst);
        !self.busy.swap(true, Ordering::SeqCst)
    }
    /// The value to write next; `None` ends the writer (a value arriving just then starts a new one).
    fn take(&self) -> Option<i32> {
        let v = self.pending.swap(-1, Ordering::SeqCst);
        if v >= 0 {
            return Some(v);
        }
        self.busy.store(false, Ordering::SeqCst);
        if self.pending.load(Ordering::SeqCst) >= 0 && !self.busy.swap(true, Ordering::SeqCst) {
            return self.take();
        }
        None
    }
}

fn now_ms() -> u64 {
    unsafe { GetTickCount64() }
}

// ───────────────────────────── the laptop panel ─────────────────────────────

const IOCTL_QUERY_SUPPORTED: u32 = 0x0023_0494;
const IOCTL_QUERY: u32 = 0x0023_0498;
const IOCTL_SET: u32 = 0x0023_049C;

fn open_lcd() -> Option<Owned> {
    let name = wide("\\\\.\\LCD");
    for access in [0xC000_0000u32, 0] {
        let h = Owned(unsafe { CreateFileW(name.as_ptr(), access, 3, std::ptr::null(), 3, 0, std::ptr::null_mut()) });
        if h.ok() {
            return Some(h);
        }
    }
    None
}

/// The panel's level now (0..=100), or `None` when this PC has no panel that dims (a desktop, a closed lid).
fn panel_read() -> Option<u8> {
    let h = open_lcd()?;
    let mut b = [0u8; 3]; // DISPLAY_BRIGHTNESS: policy, AC level, DC level
    let mut n = 0u32;
    if unsafe { DeviceIoControl(h.0, IOCTL_QUERY, std::ptr::null(), 0, b.as_mut_ptr() as *mut c_void, 3, &mut n, std::ptr::null_mut()) } == 0 || n < 3 {
        return None;
    }
    let on_battery = match b[0] {
        1 => false,
        2 => true,
        _ => {
            let mut st = SYSTEM_POWER_STATUS::default();
            unsafe { GetSystemPowerStatus(&mut st) != 0 && st.ACLineStatus == 0 }
        }
    };
    Some((if on_battery { b[2] } else { b[1] }).min(100))
}

/// The levels the panel can show (most take every step of 0..=100; some only a handful).
fn panel_levels() -> Vec<u8> {
    let Some(h) = open_lcd() else { return Vec::new() };
    let mut b = [0u8; 256];
    let mut n = 0u32;
    if unsafe { DeviceIoControl(h.0, IOCTL_QUERY_SUPPORTED, std::ptr::null(), 0, b.as_mut_ptr() as *mut c_void, 256, &mut n, std::ptr::null_mut()) } == 0 {
        return Vec::new();
    }
    b[..(n as usize).min(256)].to_vec()
}

/// The level the panel can show that is nearest to `want`.
fn nearest_level(levels: &[u8], want: u8) -> u8 {
    levels.iter().copied().min_by_key(|l| (*l as i32 - want as i32).abs()).unwrap_or(want)
}

fn panel_write(level: u8) -> bool {
    let Some(h) = open_lcd() else { return false };
    let b = [3u8, level, level]; // both power sources: the level holds when the plug moves, as Windows' slider does it
    let mut n = 0u32;
    unsafe { DeviceIoControl(h.0, IOCTL_SET, b.as_ptr() as *const c_void, 3, std::ptr::null_mut(), 0, &mut n, std::ptr::null_mut()) != 0 }
}

/// One reviewed command, including before the user has visited Home.
pub fn adjust_panel(relative: bool, percent: i32) {
    worker::run(move || {
        let Some(current) = panel_read() else {
            pixo_core::log!("brightness: no supported internal panel");
            return;
        };
        let target = if relative { i32::from(current).saturating_add(percent) } else { percent };
        let level = nearest_level(&panel_levels(), target.clamp(0, 100) as u8);
        if !panel_write(level) { pixo_core::log!("brightness: Windows refused {level}%"); }
    });
}

/// The laptop panel's brightness.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BrightnessSnapshot {
    /// This PC has a panel that dims (false on a desktop: hide the slider).
    pub supported: bool,
    /// 0..=100.
    pub level: u8,
}

struct PanelState {
    snap: BrightnessSnapshot,
    levels: Vec<u8>,
    external: bool,
}

struct PanelInner {
    wake: Wake,
    s: Mutex<PanelState>,
    latest: Latest,
    last_set_ms: AtomicU64,
    attached: AtomicBool,
}

impl PanelInner {
    fn lock(&self) -> MutexGuard<'_, PanelState> {
        self.s.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Reads the level (worker). True once the panel answers.
    fn attach(&self, external: bool) -> bool {
        let Some(level) = panel_read() else { return false };
        let levels = if self.attached.swap(true, Ordering::SeqCst) { None } else { Some(panel_levels()) };
        let changed = {
            let mut s = self.lock();
            if let Some(l) = levels {
                s.levels = l;
            }
            let next = BrightnessSnapshot { supported: true, level };
            let changed = s.snap != next;
            // (while a drag is being written, the panel is behind the slider: the slider's value stands)
            if changed && !self.recently_set() {
                s.external |= external && s.snap.supported;
                s.snap = next;
                true
            } else {
                false
            }
        };
        if changed {
            (self.wake)();
        }
        true
    }

    /// Our own writes come back as "brightness changed" news a moment later, one by one: while you drag (or just
    /// after), an echo of an older step would pull the level and the slider back.
    fn recently_set(&self) -> bool {
        now_ms().wrapping_sub(self.last_set_ms.load(Ordering::SeqCst)) < 900
    }
}

/// The laptop panel's brightness: level, changes made elsewhere (brightness keys, Windows' slider) and setting it.
pub struct Brightness {
    inner: Arc<PanelInner>,
}

impl Brightness {
    /// Starts looking for the panel on the worker (now, then for about two minutes after a cold boot). Instant.
    pub fn new(wake: Wake) -> Brightness {
        let inner = Arc::new(PanelInner {
            wake,
            s: Mutex::new(PanelState { snap: BrightnessSnapshot::default(), levels: Vec::new(), external: false }),
            latest: Latest::new(),
            last_set_ms: AtomicU64::new(0),
            attached: AtomicBool::new(false),
        });
        fn attempt(weak: std::sync::Weak<PanelInner>, i: usize) {
            let Some(inner) = weak.upgrade() else { return };
            if inner.attached.load(Ordering::SeqCst) || inner.attach(false) {
                return;
            }
            match RETRY_SECS.get(i) {
                Some(secs) => worker::after(secs * 1000, move || attempt(weak, i + 1)),
                None => pixo_core::log!("laptop brightness: not available on this screen"),
            }
        }
        let weak = Arc::downgrade(&inner);
        worker::run(move || attempt(weak, 0));
        Brightness { inner }
    }

    /// The latest state. Instant.
    pub fn snapshot(&self) -> BrightnessSnapshot {
        self.inner.lock().snap.clone()
    }

    /// True once after the level was changed from outside Pixo (brightness keys, Windows' slider): the cue for the
    /// brightness pop-up. Instant.
    pub fn take_external_change(&self) -> bool {
        std::mem::take(&mut self.inner.lock().external)
    }

    /// Re-reads the level on the worker (the control center opened); also recovers a slider that was missing.
    /// Instant; the wake follows if something changed.
    pub fn refresh(&self) {
        let weak = Arc::downgrade(&self.inner);
        worker::run(move || {
            if let Some(inner) = weak.upgrade() {
                inner.attach(false);
            }
        });
    }

    /// Sets the level (0..=100). Called continuously while dragging: instant, the snapshot shows it at once and only
    /// the latest value is written, on the worker.
    pub fn set(&self, level: i32) {
        let level = level.clamp(0, 100) as u8;
        {
            let mut s = self.inner.lock();
            if !s.snap.supported {
                return;
            }
            s.snap.level = level;
        }
        self.inner.last_set_ms.store(now_ms(), Ordering::SeqCst);
        if self.inner.latest.push(level as i32) {
            let inner = self.inner.clone();
            worker::run(move || {
                while let Some(v) = inner.latest.take() {
                    let v = nearest_level(&inner.lock().levels, v as u8);
                    if !panel_write(v) {
                        pixo_core::log!("laptop brightness: the panel refused {v}% ({})", unsafe { GetLastError() });
                    }
                    inner.last_set_ms.store(now_ms(), Ordering::SeqCst);
                }
            });
        }
    }

    /// Call from the window procedure for `WM_POWERBROADCAST`: a brightness setting arriving means the keys or
    /// Windows' slider moved it, and the level is read again on the worker. Instant.
    ///
    /// # Safety
    /// `wparam` and `lparam` are the ones Windows gave the window procedure for `WM_POWERBROADCAST` (for
    /// `PBT_POWERSETTINGCHANGE`, `lparam` points at a `POWERBROADCAST_SETTING`).
    pub unsafe fn on_power_broadcast(&self, wparam: usize, lparam: isize) {
        if wparam != PBT_POWERSETTINGCHANGE || lparam == 0 {
            return;
        }
        let setting = std::ptr::read_unaligned(lparam as *const GUID);
        if setting != GUID_DEVICE_POWER_POLICY_VIDEO_BRIGHTNESS && setting != GUID_VIDEO_CURRENT_MONITOR_BRIGHTNESS {
            return;
        }
        if self.inner.recently_set() {
            return;
        }
        let weak = Arc::downgrade(&self.inner);
        worker::run(move || {
            if let Some(inner) = weak.upgrade() {
                inner.attach(true);
            }
        });
    }
}

// ───────────────────────────── an external monitor (DDC/CI) ─────────────────────────────

const VCP_BRIGHTNESS: u8 = 0x10;

/// The external monitor being controlled.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MonitorSnapshot {
    /// An external monitor answers over DDC/CI (false: hide the slider).
    pub supported: bool,
    /// 0..=100.
    pub level: u8,
    /// What the monitor calls itself ("Generic PnP Monitor" for most).
    pub name: String,
    /// How many screens answer DDC/CI (the one in use is controlled).
    pub count: usize,
}

#[derive(Default)]
struct Ddc {
    handles: Vec<PHYSICAL_MONITOR>,
    /// Physical handle being controlled and the screen it belongs to. Windows numbers physical monitor handles from
    /// 0 (right after a boot the first monitor IS handle 0), so "found" is tracked on its own.
    target: usize,
    target_monitor: usize,
    has_target: bool,
    /// Screens with no external monitor to talk to (the laptop panel), as of the last scan.
    no_ddc: Vec<usize>,
    max: u32,
    last_scan_ms: u64,
    name: String,
    count: usize,
}
unsafe impl Send for Ddc {}

struct MonInner {
    wake: Wake,
    /// What the UI reads: never held across a DDC/CI call.
    snap: Mutex<MonitorSnapshot>,
    /// The link itself: only the worker takes it.
    d: Mutex<Ddc>,
    latest: Latest,
    preferred: AtomicU64,
    retry_version: AtomicU32,
}

impl MonInner {
    fn snap(&self) -> MutexGuard<'_, MonitorSnapshot> {
        self.snap.lock().unwrap_or_else(|p| p.into_inner())
    }
    fn ddc(&self) -> MutexGuard<'_, Ddc> {
        self.d.lock().unwrap_or_else(|p| p.into_inner())
    }
}

fn screens() -> Vec<usize> {
    unsafe extern "system" fn each(m: Handle, _: Handle, _: *mut RECT, data: isize) -> i32 {
        (*(data as *mut Vec<usize>)).push(m as usize);
        1
    }
    let mut v: Vec<usize> = Vec::new();
    unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), each, &mut v as *mut _ as isize) };
    v
}

fn vcp_read(h: usize) -> Option<(u32, u32)> {
    let (mut cur, mut max) = (0u32, 0u32);
    let ok = unsafe { GetVCPFeatureAndVCPFeatureReply(h as Handle, VCP_BRIGHTNESS, std::ptr::null_mut(), &mut cur, &mut max) } != 0;
    (ok && max > 0).then_some((cur, max))
}

impl Ddc {
    fn release(&mut self) {
        if !self.handles.is_empty() {
            unsafe { DestroyPhysicalMonitors(self.handles.len() as u32, self.handles.as_ptr()) };
        }
        self.handles.clear();
        self.target = 0;
        self.target_monitor = 0;
        self.has_target = false;
    }

    /// Lists the screens and picks the external monitor to control. False when none answers.
    fn scan(&mut self, preferred: usize) -> bool {
        self.release();
        self.no_ddc.clear();
        self.last_scan_ms = now_ms();
        let mut found: Vec<(usize, bool, usize, String)> = Vec::new();
        for m in screens() {
            let mut any = false;
            let mut n = 0u32;
            if unsafe { GetNumberOfPhysicalMonitorsFromHMONITOR(m as Handle, &mut n) } != 0 && n > 0 && n < 16 {
                let mut arr = vec![PHYSICAL_MONITOR { hPhysicalMonitor: std::ptr::null_mut(), szPhysicalMonitorDescription: [0; 128] }; n as usize];
                if unsafe { GetPhysicalMonitorsFromHMONITOR(m as Handle, n, arr.as_mut_ptr()) } != 0 {
                    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
                    let primary = unsafe { GetMonitorInfoW(m as Handle, &mut info) } != 0 && info.dwFlags & 1 != 0;
                    for p in &arr {
                        if vcp_read(p.hPhysicalMonitor as usize).is_some() {
                            found.push((m, primary, p.hPhysicalMonitor as usize, from_wide(&p.szPhysicalMonitorDescription)));
                            any = true;
                        }
                    }
                    self.handles.extend(arr);
                }
            }
            if !any {
                self.no_ddc.push(m);
            }
        }
        self.count = found.len();
        // the monitor in use, else the primary one, else any external screen that answers
        let pick = found.iter().find(|f| f.0 == preferred).or_else(|| found.iter().find(|f| f.1)).or(found.first());
        let Some(f) = pick else { return false };
        self.target = f.2;
        self.target_monitor = f.0;
        self.has_target = true;
        self.name = f.3.clone();
        true
    }

    fn read(&mut self) -> Option<u8> {
        let (cur, max) = vcp_read(self.target)?;
        self.max = max;
        // some monitors answer a current value above their own maximum
        Some(((cur as f64 * 100.0 / max as f64).round() as i64).clamp(0, 100) as u8)
    }
}

/// Brightness of an external monitor through DDC/CI. Every call here is instant: the slow link is only ever touched on
/// the worker.
pub struct MonitorBrightness {
    inner: Arc<MonInner>,
}

impl MonitorBrightness {
    /// Nothing is looked for until [`MonitorBrightness::rescan`] (or `refresh`) is called. Instant.
    pub fn new(wake: Wake) -> MonitorBrightness {
        MonitorBrightness {
            inner: Arc::new(MonInner { wake, snap: Mutex::new(MonitorSnapshot::default()), d: Mutex::new(Ddc::default()), latest: Latest::new(), preferred: AtomicU64::new(0), retry_version: AtomicU32::new(0) }),
        }
    }

    /// The latest state. Instant.
    pub fn snapshot(&self) -> MonitorSnapshot {
        self.inner.snap().clone()
    }

    /// Reads the monitor's level on the worker, finding the monitor first when needed. `preferred` is the `HMONITOR`
    /// in use right now (the foreground window's; 0 for none): it is the one controlled when it speaks DDC/CI.
    /// `rescan`: after startup, a display change or waking up. Instant; the wake follows if something changed.
    pub fn refresh(&self, preferred: isize, rescan: bool) {
        self.inner.preferred.store(preferred as u64, Ordering::SeqCst);
        let weak = Arc::downgrade(&self.inner);
        worker::run(move || refresh_job(weak, rescan, 0));
    }

    /// After startup, waking up or a display change (`WM_DISPLAYCHANGE`): looks now, then keeps looking for about two
    /// minutes (the monitor may still be powering on) and stops. A newer call replaces the previous one. Instant.
    pub fn rescan(&self, preferred: isize) {
        self.refresh(preferred, true);
        let version = self.inner.retry_version.fetch_add(1, Ordering::SeqCst) + 1;
        fn step(weak: std::sync::Weak<MonInner>, version: u32, i: usize) {
            let Some(secs) = RETRY_SECS.get(i) else { return };
            worker::after(secs * 1000, move || {
                let Some(inner) = weak.upgrade() else { return };
                if inner.retry_version.load(Ordering::SeqCst) != version || inner.snap().supported {
                    return;
                }
                drop(inner);
                refresh_job(weak.clone(), true, 0);
                step(weak, version, i + 1);
            });
        }
        step(Arc::downgrade(&self.inner), version, 0);
    }

    /// 0..=100. Called continuously while dragging: instant, only the latest value is written (on the worker).
    pub fn set(&self, level: i32) {
        let level = level.clamp(0, 100);
        {
            let mut s = self.inner.snap();
            if !s.supported {
                return;
            }
            s.level = level as u8;
        }
        if self.inner.latest.push(level) {
            let inner = self.inner.clone();
            worker::run(move || {
                while let Some(v) = inner.latest.take() {
                    let d = inner.ddc();
                    if d.has_target && d.max > 0 {
                        unsafe { SetVCPFeature(d.target as Handle, VCP_BRIGHTNESS, (v as f64 * d.max as f64 / 100.0).round() as u32) };
                    }
                }
            });
        }
    }
}

impl Drop for MonitorBrightness {
    fn drop(&mut self) {
        self.inner.retry_version.fetch_add(1, Ordering::SeqCst);
        let inner = self.inner.clone();
        worker::run(move || inner.ddc().release());
    }
}

/// One look at the monitor (worker). DDC/CI is a slow, sometimes flaky link: a scan that finds nothing is tried again
/// a little later (a monitor that just powered on takes a moment), and a missed answer never hides the slider. It
/// disappears only when no external monitor answers at all.
fn refresh_job(weak: std::sync::Weak<MonInner>, mut rescan: bool, attempt: u32) {
    let Some(inner) = weak.upgrade() else { return };
    let preferred = inner.preferred.load(Ordering::SeqCst) as usize;
    let mut d = inner.ddc();
    // working on another external screen than the one held: look again
    if preferred != 0 && preferred != d.target_monitor && !d.no_ddc.contains(&preferred) {
        rescan = true;
    }
    if !rescan && !d.has_target {
        // nothing answered last time. The same screens as then (a laptop on its own): a look every half minute is
        // plenty, not three slow ones each time the control center opens
        let mut now = screens();
        let mut then = d.no_ddc.clone();
        now.sort_unstable();
        then.sort_unstable();
        rescan = now != then || now_ms().wrapping_sub(d.last_scan_ms) > 30_000;
    }
    if rescan && !d.scan(preferred) && attempt < 2 {
        drop(d);
        drop(inner);
        worker::after(400, move || refresh_job(weak, true, attempt + 1));
        return;
    }
    let found = d.has_target;
    let mut level = None;
    for i in 0..3 {
        if !found || level.is_some() {
            break;
        }
        if i > 0 {
            std::thread::sleep(std::time::Duration::from_millis(120));
        }
        level = d.read();
    }
    let (name, count) = (d.name.clone(), d.count);
    drop(d);
    let (changed, log) = {
        let mut s = inner.snap();
        // a found monitor that missed one answer keeps its slider; it goes only when no monitor answers at all
        let supported = found && (level.is_some() || s.supported);
        let was = s.supported;
        // (a level read back while a drag is still being written is an older step: the slider's value stands)
        let level = level.filter(|_| !inner.latest.busy.load(Ordering::SeqCst));
        let next = MonitorSnapshot { supported, level: level.unwrap_or(s.level), name: if supported { name } else { String::new() }, count };
        let changed = *s != next;
        *s = next;
        (changed, (supported != was).then(|| if supported { format!("monitor brightness: found ({}%)", s.level) } else { "monitor brightness: no external monitor answers".to_string() }))
    };
    if let Some(l) = log {
        pixo_core::log!("{l}");
    }
    if changed {
        (inner.wake)();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latest_keeps_only_the_newest() {
        let l = Latest::new();
        assert!(l.push(10));
        assert!(!l.push(20));
        assert!(!l.push(30));
        assert_eq!(l.take(), Some(30));
        assert_eq!(l.take(), None);
        assert!(l.push(5));
        assert_eq!(l.take(), Some(5));
        assert_eq!(l.take(), None);
    }

    #[test]
    fn snaps_to_a_level_the_panel_has() {
        assert_eq!(nearest_level(&[0, 25, 50, 75, 100], 60), 50);
        assert_eq!(nearest_level(&[0, 25, 50, 75, 100], 90), 100);
        assert_eq!(nearest_level(&[], 42), 42);
    }
}
