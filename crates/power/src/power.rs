//! Battery (level, charging, saver, time left / to full) and the Windows 11 power mode.
//!
//! Event driven: the app's window forwards `WM_POWERBROADCAST` to [`PowerService::on_power_broadcast`] (after
//! registering [`crate::POWER_GUIDS`] with `RegisterPowerSettingNotification`), and Windows calls back when the power
//! mode changes. The only timer is the battery clock's reading (every 20 s while someone looks, every 60 s otherwise,
//! never on a PC without a battery): the battery's rate has no event.

use crate::ffi::*;
use crate::worker;
use pixo_core::Wake;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Instant;
use windows_core::GUID;

pub const GUID_ACDC_POWER_SOURCE: GUID = GUID::from_u128(0x5D3E9A59_E9D5_4B00_A6BD_FF34FF516548);
pub const GUID_BATTERY_PERCENTAGE_REMAINING: GUID = GUID::from_u128(0xA7AD8041_B45A_4CAE_87A3_EECBB468A9E1);
pub const GUID_POWER_SAVING_STATUS: GUID = GUID::from_u128(0xE00958C0_C213_4ACE_AC77_FECCED2EEEA5);
pub const GUID_ENERGY_SAVER_STATUS: GUID = GUID::from_u128(0x550E8400_E29B_41D4_A716_446655440000);

const EFFICIENCY: GUID = GUID::from_u128(0x961cc777_2547_4f9d_8174_7d86181b8a7a);
const PERFORMANCE: GUID = GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238);

pub const WM_POWERBROADCAST: u32 = 0x0218;
pub(crate) const PBT_APMRESUMESUSPEND: usize = 0x0007;
pub(crate) const PBT_APMPOWERSTATUSCHANGE: usize = 0x000A;
pub(crate) const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;
pub(crate) const PBT_POWERSETTINGCHANGE: usize = 0x8013;

/// The Windows 11 power mode (Settings > Power): Best power efficiency, Balanced, Best performance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PowerMode {
    Efficiency,
    #[default]
    Balanced,
    Performance,
}

impl PowerMode {
    /// The one after this in the tile's cycle: Efficiency, Balanced, Performance, Efficiency...
    pub fn next(self) -> PowerMode {
        match self {
            PowerMode::Efficiency => PowerMode::Balanced,
            PowerMode::Balanced => PowerMode::Performance,
            PowerMode::Performance => PowerMode::Efficiency,
        }
    }
}

/// Something that happened once (not a state): read with [`PowerService::take_events`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerEvent {
    /// The charger was plugged in (true) or pulled (false), on a PC with a battery.
    Plugged(bool),
}

/// Everything the notch shows about power. `percent`, `charging` and `saver` are Windows' own figures (the ones its
/// tray shows); the times are worked out by [`BatteryClock`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PowerSnapshot {
    /// A battery with a known level. False on a desktop, and while Windows doesn't know the level.
    pub has_battery: bool,
    /// Windows says there is no battery at all (a desktop).
    pub absent: bool,
    /// 0..=100 (0 without a battery).
    pub percent: u8,
    /// On the charger. Both this and `on_battery` are false while Windows doesn't know.
    pub plugged_in: bool,
    pub on_battery: bool,
    pub charging: bool,
    /// Energy saver (battery saver) is on.
    pub saver: bool,
    /// Plugged in, not charging, and the battery holds all it can.
    pub full: bool,
    /// "Charging", "On battery", "Fully charged", "Plugged in, not charging", "Plugged in", "No battery",
    /// "Battery level unavailable", "Power source unknown": the keys Pixo 2 translated.
    pub status: &'static str,
    pub mode: PowerMode,
    /// What the battery is giving or taking right now, in watts (rounded to 0.1).
    pub watts: Option<f32>,
    /// Seconds of battery left (whole minutes), while on battery and the estimate has something to go on.
    pub time_left_secs: Option<u32>,
    /// Seconds until full (whole minutes), while charging.
    pub time_to_full_secs: Option<u32>,
    /// Seconds of steady readings behind the estimate (a fresh one is rougher).
    pub settled_secs: u32,
    /// What the battery holds now and when full, in mWh, when it says.
    pub remaining_mwh: Option<u32>,
    pub full_mwh: Option<u32>,
}

// ───────────────────────────── the battery clock (pure) ─────────────────────────────

/// One reading of the battery, as Windows gives it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BatteryReading {
    pub present: bool,
    pub charging: bool,
    pub discharging: bool,
    pub remaining_mwh: Option<f64>,
    pub full_mwh: Option<f64>,
    /// The battery's own rate in mW (its sign is ignored: firmwares disagree about it).
    pub rate_mw: Option<f64>,
    /// Windows' own "seconds left" (used when the battery gives no figures).
    pub windows_left_secs: Option<f64>,
}

/// What the clock makes of the readings so far.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BatteryEstimate {
    pub present: bool,
    pub charging: bool,
    pub discharging: bool,
    pub full: bool,
    pub watts: Option<f64>,
    pub left_secs: Option<f64>,
    pub to_full_secs: Option<f64>,
    pub settled_secs: f64,
}

/// How long the battery will last (or take to fill). The battery's own rate jumps with every spike of use, so two
/// readings are blended: the energy it really lost (or gained) over the last minutes (a straight line through the
/// readings), and its live rate smoothed over a couple of minutes. The longer the line, the more it counts. Charging
/// slows down past 80 %, and the time to full allows for that. Plugging in or out, waking from sleep or a long gap
/// between readings starts over.
#[derive(Default)]
pub struct BatteryClock {
    points: Vec<(f64, f64)>,
    flow: Option<(bool, bool)>,
    live: Option<f64>,
    live_t: f64,
    since: f64,
    last_t: Option<f64>,
}

impl BatteryClock {
    /// Readings further apart than this don't belong to one stretch of use (the PC slept in between).
    const GAP: f64 = 150.0;

    /// Forgets the readings so far (the PC woke up: the minutes before sleep say nothing about now).
    pub fn reset(&mut self) {
        *self = BatteryClock::default();
    }

    /// Takes a reading at `now` (seconds on any steady clock) and gives the estimate. Pure arithmetic: instant.
    pub fn sample(&mut self, now: f64, r: &BatteryReading) -> BatteryEstimate {
        if !r.present {
            self.reset();
            return BatteryEstimate::default();
        }
        let flow = (r.charging, r.discharging);
        let gap = self.last_t.is_some_and(|t| now - t > Self::GAP || now < t);
        if self.flow != Some(flow) || gap {
            self.flow = Some(flow);
            self.points.clear();
            self.live = None;
            self.since = now;
        }
        self.last_t = Some(now);
        let (rem, full) = (r.remaining_mwh.filter(|v| *v >= 0.0), r.full_mwh.filter(|v| *v > 0.0));
        let is_full = !r.charging && !r.discharging && matches!((rem, full), (Some(a), Some(b)) if a >= b);

        if let Some(m) = rem {
            self.points.push((now, m));
            self.points.retain(|p| now - p.0 <= 900.0); // the last 15 minutes
        }
        match r.rate_mw.filter(|v| *v != 0.0) {
            Some(mw) => {
                let w = mw.abs() / 1000.0;
                self.live = Some(match self.live {
                    Some(e) => e + (w - e) * (1.0 - (-(now - self.live_t) / 150.0).exp()), // ~2.5 min of smoothing
                    None => w,
                });
                self.live_t = now;
            }
            None if now - self.live_t > 60.0 => self.live = None,
            None => {}
        }

        // the real loss (or gain) over the last minutes: the slope of a straight line through the readings
        let span = if self.points.len() >= 3 { self.points[self.points.len() - 1].0 - self.points[0].0 } else { 0.0 };
        let mut line_w = None;
        if span >= 120.0 {
            let n = self.points.len() as f64;
            let mt = self.points.iter().map(|p| p.0).sum::<f64>() / n;
            let mm = self.points.iter().map(|p| p.1).sum::<f64>() / n;
            let (mut num, mut den) = (0.0, 0.0);
            for p in &self.points {
                num += (p.0 - mt) * (p.1 - mm);
                den += (p.0 - mt) * (p.0 - mt);
            }
            let per_sec = if den > 0.0 { num / den } else { 0.0 }; // mWh a second
            let right_way = if r.discharging { per_sec < 0.0 } else { r.charging && per_sec > 0.0 };
            if right_way {
                line_w = Some(per_sec.abs() * 3.6); // mWh/s → W
            }
        }
        let trust = ((span - 120.0) / 480.0).clamp(0.0, 0.8); // after ~10 minutes the line carries 80 %
        let watts = match (line_w.filter(|w| *w > 0.2), self.live) {
            (Some(lw), Some(lv)) => Some(lw * trust + lv * (1.0 - trust)),
            (Some(lw), None) => Some(lw),
            (None, live) => live,
        };

        let (mut left, mut to_full) = (None, None);
        if let (Some(use_w), Some(rem)) = (watts.filter(|w| *w > 0.3), rem) {
            if r.discharging {
                left = Some(rem / 1000.0 / use_w * 3600.0);
            } else if let (true, Some(full)) = (r.charging, full) {
                to_full = Some(time_to_full(rem, full, use_w));
            }
        }
        if left.is_none() && r.discharging {
            left = r.windows_left_secs.filter(|s| *s > 0.0);
        }
        // a figure of days is a battery idling, not an answer
        let sane = |s: Option<f64>| s.filter(|v| v.is_finite() && *v < 100.0 * 3600.0);
        BatteryEstimate {
            present: true,
            charging: r.charging,
            discharging: r.discharging,
            full: is_full,
            watts,
            left_secs: sane(left),
            to_full_secs: sane(to_full),
            settled_secs: now - self.since,
        }
    }
}

/// Up to 80 % at today's speed; the last stretch slows down (the charger eases off to protect the battery). Seconds.
fn time_to_full(rem: f64, full: f64, watts: f64) -> f64 {
    let knee = full * 0.8;
    let hours = if rem < knee { (knee - rem) / 1000.0 / watts + (full - knee) / 1000.0 / (watts * 0.45) } else { (full - rem) / 1000.0 / (watts * 0.7) };
    hours.max(0.0) * 3600.0
}

// ───────────────────────────── Windows' own reading (pure part) ─────────────────────────────

/// `GetSystemPowerStatus`, made sense of. Unknown is distinct from both a desktop and a battery reporting zero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Line {
    level: Option<u8>,
    ac: Option<bool>,
    charging: bool,
    saver: bool,
    absent: bool,
    flags_known: bool,
}

impl Line {
    pub(crate) fn from(s: &SYSTEM_POWER_STATUS) -> Line {
        let flags_known = s.BatteryFlag != 255;
        let absent = flags_known && s.BatteryFlag & 128 != 0;
        let level = (!absent && s.BatteryLifePercent <= 100).then_some(s.BatteryLifePercent);
        let ac = match s.ACLineStatus {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        };
        let charging = flags_known && !absent && ac != Some(false) && s.BatteryFlag & 8 != 0;
        Line { level, ac, charging, saver: s.SystemStatusFlag == 1, absent, flags_known }
    }

    pub(crate) fn status(&self) -> &'static str {
        match (self.absent, self.level, self.charging, self.ac) {
            (true, ..) => "No battery",
            (_, None, ..) => "Battery level unavailable",
            (_, _, true, _) => "Charging",
            (_, Some(100), _, Some(true)) => "Fully charged",
            (_, _, _, Some(true)) if self.flags_known => "Plugged in, not charging",
            (_, _, _, Some(true)) => "Plugged in",
            (_, _, _, Some(false)) => "On battery",
            _ => "Power source unknown",
        }
    }
}

// ───────────────────────────── the service ─────────────────────────────

struct State {
    snap: PowerSnapshot,
    line: Line,
    clock: BatteryClock,
    events: Vec<PowerEvent>,
    sampling: bool,
}

struct Inner {
    wake: Wake,
    s: Mutex<State>,
    t0: Instant,
    active: AtomicBool,
    activation_pending: AtomicBool,
    mode_reg: AtomicPtr<c_void>,
    mode_ctx: AtomicPtr<Weak<Inner>>,
    /// Counts `set_mode` calls, so only the latest one's result is shown.
    mode_asks: AtomicU32,
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.s.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// Battery state, plug / unplug events and the power mode.
pub struct PowerService {
    inner: Arc<Inner>,
}

impl PowerService {
    /// Reads the battery once and starts listening for power-mode changes. Instant (a few system calls).
    pub fn new(wake: Wake) -> PowerService {
        let inner = Arc::new(Inner {
            wake,
            s: Mutex::new(State { snap: PowerSnapshot::default(), line: Line::default(), clock: BatteryClock::default(), events: Vec::new(), sampling: false }),
            t0: Instant::now(),
            active: AtomicBool::new(false),
            activation_pending: AtomicBool::new(false),
            mode_reg: AtomicPtr::new(std::ptr::null_mut()),
            mode_ctx: AtomicPtr::new(std::ptr::null_mut()),
            mode_asks: AtomicU32::new(0),
        });
        inner.lock().snap.mode = read_mode();
        refresh(&inner, false, false);
        // Windows says when the effective power mode changes (the slider in Settings, energy saver, a game)
        let ctx = Box::into_raw(Box::new(Arc::downgrade(&inner)));
        let mut reg = std::ptr::null_mut();
        let hr = unsafe { PowerRegisterForEffectivePowerModeNotifications(2, on_mode, ctx as *mut c_void, &mut reg) };
        if hr >= 0 && !reg.is_null() {
            inner.mode_reg.store(reg, Ordering::SeqCst);
            inner.mode_ctx.store(ctx, Ordering::SeqCst);
        } else {
            drop(unsafe { Box::from_raw(ctx) });
            pixo_core::log!("power: no power-mode notifications (0x{hr:08X}); the mode is read when asked");
        }
        PowerService { inner }
    }

    /// The latest state. Instant.
    pub fn snapshot(&self) -> PowerSnapshot {
        self.inner.lock().snap.clone()
    }

    /// What happened since the last call (plugged in / unplugged). Instant.
    pub fn take_events(&self) -> Vec<PowerEvent> {
        std::mem::take(&mut self.inner.lock().events)
    }

    /// Call from the window procedure for `WM_POWERBROADCAST` (the window having registered [`crate::POWER_GUIDS`]).
    /// Only `wparam` is looked at; any power news re-reads the battery. Instant.
    pub fn on_power_broadcast(&self, wparam: usize, _lparam: isize) {
        match wparam {
            PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => refresh(&self.inner, true, true),
            PBT_APMPOWERSTATUSCHANGE | PBT_POWERSETTINGCHANGE => refresh(&self.inner, true, false),
            _ => {}
        }
    }

    /// Re-reads the battery and the power mode now (the control center opened). Instant (a few system calls).
    pub fn refresh(&self) {
        set_mode_in(&self.inner, read_mode());
        refresh(&self.inner, true, false);
    }

    /// While true (the notch is open) the battery clock reads every 20 s and estimate changes wake the UI; otherwise
    /// every 60 s, quietly. Instant.
    pub fn set_active(&self, active: bool) {
        if self.inner.active.swap(active, Ordering::SeqCst) == active || !active
            || self.inner.activation_pending.swap(true, Ordering::SeqCst) { return; }
        // A slow ACPI driver must not hold the first frame of the opening animation.
        let weak = Arc::downgrade(&self.inner);
        let requested = self.inner.mode_asks.load(Ordering::SeqCst);
        worker::run(move || {
            let Some(inner) = weak.upgrade() else { return };
            inner.activation_pending.store(false, Ordering::SeqCst);
            if !inner.active.load(Ordering::SeqCst) { return; }
            let mode = read_mode();
            if inner.mode_asks.load(Ordering::SeqCst) == requested { set_mode_in(&inner, mode); }
            refresh(&inner, true, false);
        });
    }

    /// Sets the power mode. The snapshot shows it at once; Windows is told on the worker (the call takes ~50 ms) and,
    /// if it refuses (some power plans), the snapshot goes back to the mode it kept, with a wake. Returns the mode
    /// now shown. Instant.
    pub fn set_mode(&self, mode: PowerMode) -> PowerMode {
        set_mode_in(&self.inner, mode);
        let asked = self.inner.mode_asks.fetch_add(1, Ordering::SeqCst) + 1;
        let weak = Arc::downgrade(&self.inner);
        worker::run(move || {
            let g = match mode {
                PowerMode::Efficiency => EFFICIENCY,
                PowerMode::Performance => PERFORMANCE,
                PowerMode::Balanced => GUID::zeroed(),
            };
            let e = unsafe { PowerSetActiveOverlayScheme(&g) };
            if e != 0 {
                pixo_core::log!("power: mode {mode:?} refused ({e})");
            }
            // (clicked again meanwhile: that click's own job reads the result)
            if let Some(inner) = weak.upgrade().filter(|i| i.mode_asks.load(Ordering::SeqCst) == asked) {
                set_mode_in(&inner, read_mode());
            }
        });
        mode
    }

    /// Efficiency, Balanced, Performance, Efficiency... Returns the mode now shown. Instant.
    pub fn cycle_mode(&self) -> PowerMode {
        let next = self.inner.lock().snap.mode.next();
        self.set_mode(next)
    }
}

impl Drop for PowerService {
    fn drop(&mut self) {
        let reg = self.inner.mode_reg.swap(std::ptr::null_mut(), Ordering::SeqCst);
        if !reg.is_null() {
            let hr = unsafe { PowerUnregisterFromEffectivePowerModeNotifications(reg) };
            if let Some(ctx) = retired_context(&self.inner.mode_ctx, hr) {
                // Successful unregistration drains callbacks before returning.
                drop(unsafe { Box::from_raw(ctx) });
            } else if hr < 0 {
                pixo_core::log!("power: could not unregister mode callback (0x{hr:08X})");
            }
        }
    }
}

// On failure Windows can still call on_mode. Leave its boxed Weak alive
// until process exit. It does not keep the service or its resources alive.
fn retired_context<T>(slot: &AtomicPtr<T>, hr: i32) -> Option<*mut T> {
    if hr < 0 {
        return None;
    }
    let ptr = slot.swap(std::ptr::null_mut(), Ordering::SeqCst);
    (!ptr.is_null()).then_some(ptr)
}

unsafe extern "system" fn on_mode(_mode: i32, context: *mut c_void) {
    // (runs on a Windows pool thread)
    let Some(inner) = (context as *const Weak<Inner>).as_ref().and_then(Weak::upgrade) else { return };
    set_mode_in(&inner, read_mode());
}

fn set_mode_in(inner: &Arc<Inner>, mode: PowerMode) {
    let changed = {
        let mut s = inner.lock();
        std::mem::replace(&mut s.snap.mode, mode) != mode
    };
    if changed {
        (inner.wake)();
    }
}

/// The mode Windows is on (Balanced when it won't say).
fn read_mode() -> PowerMode {
    let mut g = GUID::zeroed();
    if unsafe { PowerGetEffectiveOverlayScheme(&mut g) } == 0 {
        if g == EFFICIENCY {
            return PowerMode::Efficiency;
        }
        if g == PERFORMANCE {
            return PowerMode::Performance;
        }
    }
    PowerMode::Balanced
}

/// The battery's own figures, all batteries together (`SystemBatteryState`): no device handles, no WinRT.
fn read_battery(line: &Line, st: &SYSTEM_POWER_STATUS) -> BatteryReading {
    let mut b = SYSTEM_BATTERY_STATE::default();
    let ok = unsafe { CallNtPowerInformation(5, std::ptr::null(), 0, &mut b as *mut _ as *mut c_void, std::mem::size_of::<SYSTEM_BATTERY_STATE>() as u32) } == 0;
    if !ok || b.BatteryPresent == 0 || line.absent {
        return BatteryReading::default();
    }
    let known = |v: u32| (v != u32::MAX).then_some(v as f64);
    BatteryReading {
        present: true,
        charging: b.Charging != 0,
        discharging: b.Discharging != 0,
        remaining_mwh: known(b.RemainingCapacity),
        full_mwh: known(b.MaxCapacity).filter(|v| *v > 0.0),
        rate_mw: (b.Rate != i32::MIN).then_some(b.Rate as f64),
        windows_left_secs: (st.BatteryLifeTime != u32::MAX && st.BatteryLifeTime > 0).then_some(st.BatteryLifeTime as f64),
    }
}

/// Reads everything, updates the snapshot, wakes the UI when what it shows changed.
fn refresh(inner: &Arc<Inner>, notify: bool, woke_up: bool) {
    let mut st = SYSTEM_POWER_STATUS::default();
    let line = if unsafe { GetSystemPowerStatus(&mut st) } != 0 { Line::from(&st) } else { Line::default() };
    let reading = read_battery(&line, &st);
    let active = inner.active.load(Ordering::SeqCst);
    let (changed, start_sampling) = {
        let mut s = inner.lock();
        if woke_up {
            s.clock.reset();
        }
        let est = s.clock.sample(inner.t0.elapsed().as_secs_f64(), &reading);
        let before = s.line;
        s.line = line;
        let mins = |v: Option<f64>| v.map(|x| ((x / 60.0).round() as u32).max(1) * 60);
        // the two sources must agree on the direction, or an estimate from before the plug moved would show
        let draining = line.ac == Some(false) && est.discharging;
        let filling = line.charging && est.charging;
        let next = PowerSnapshot {
            has_battery: line.level.is_some(),
            absent: line.absent,
            percent: line.level.unwrap_or(0),
            plugged_in: line.ac == Some(true),
            on_battery: line.ac == Some(false),
            charging: line.charging,
            saver: line.saver,
            full: est.full,
            status: line.status(),
            mode: s.snap.mode,
            watts: est.watts.filter(|w| (draining || filling) && *w > 0.1 && *w < 1000.0).map(|w| (w * 10.0).round() as f32 / 10.0),
            time_left_secs: if draining { mins(est.left_secs) } else { None },
            time_to_full_secs: if filling { mins(est.to_full_secs) } else { None },
            settled_secs: est.settled_secs as u32,
            remaining_mwh: reading.remaining_mwh.map(|v| v as u32),
            full_mwh: reading.full_mwh.map(|v| v as u32),
        };
        if notify && next.has_battery && before.level.is_some() && before.ac.is_some() && line.ac.is_some() && before.ac != line.ac {
            s.events.push(PowerEvent::Plugged(line.ac == Some(true)));
        }
        // the estimate drifts with every reading: that only repaints while someone looks
        let same = if active {
            PowerSnapshot { settled_secs: 0, remaining_mwh: None, ..next.clone() } == PowerSnapshot { settled_secs: 0, remaining_mwh: None, ..s.snap.clone() }
        } else {
            before == line && next.full == s.snap.full
        };
        s.snap = next;
        let start = reading.present && !s.sampling;
        if start {
            s.sampling = true;
        }
        (!same, start)
    };
    if start_sampling {
        schedule(inner);
    }
    if changed && notify {
        (inner.wake)();
    }
}

/// The battery clock's next reading. Stops by itself when the battery (or the service) is gone.
fn schedule(inner: &Arc<Inner>) {
    let weak = Arc::downgrade(inner);
    let secs = if inner.active.load(Ordering::SeqCst) { 20 } else { 60 };
    worker::after(secs * 1000, move || {
        let Some(inner) = weak.upgrade() else { return };
        inner.lock().sampling = false;
        refresh(&inner, true, false); // (schedules the next one while a battery is there)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crash_guard_callback_lives_until_successful_unregister() {
        let mut value = 1;
        let ptr = std::ptr::addr_of_mut!(value);
        let slot = AtomicPtr::new(ptr);
        assert_eq!(retired_context(&slot, -1), None);
        assert_eq!(slot.load(Ordering::SeqCst), ptr);
        assert_eq!(retired_context(&slot, 0), Some(ptr));
        assert_eq!(retired_context(&slot, 0), None);
    }

    fn discharging(rem: f64, rate: Option<f64>) -> BatteryReading {
        BatteryReading { present: true, charging: false, discharging: true, remaining_mwh: Some(rem), full_mwh: Some(60_000.0), rate_mw: rate, windows_left_secs: None }
    }

    #[test]
    fn live_rate_gives_a_first_estimate() {
        let mut c = BatteryClock::default();
        let e = c.sample(0.0, &discharging(30_000.0, Some(-15_000.0)));
        assert_eq!(e.watts, Some(15.0));
        assert_eq!(e.left_secs, Some(7200.0)); // 30 Wh at 15 W
        assert!(e.to_full_secs.is_none());
    }

    #[test]
    fn the_line_takes_over_from_a_spiky_rate() {
        let mut c = BatteryClock::default();
        let mut e = BatteryEstimate::default();
        // really losing 10 W (2.78 mWh/s) for 10 minutes while the live rate claims 40 W
        for i in 0..=30 {
            let t = i as f64 * 20.0;
            e = c.sample(t, &discharging(30_000.0 - t * 10_000.0 / 3600.0, Some(-40_000.0)));
        }
        let w = e.watts.unwrap();
        assert!((w - (10.0 * 0.8 + 40.0 * 0.2)).abs() < 0.2, "{w}");
        assert!((e.settled_secs - 600.0).abs() < 1e-6);
    }

    #[test]
    fn plugging_in_starts_over() {
        let mut c = BatteryClock::default();
        for i in 0..10 {
            c.sample(i as f64 * 20.0, &discharging(30_000.0 - i as f64 * 50.0, Some(-9_000.0)));
        }
        let r = BatteryReading { present: true, charging: true, discharging: false, remaining_mwh: Some(29_500.0), full_mwh: Some(60_000.0), rate_mw: Some(30_000.0), windows_left_secs: None };
        let e = c.sample(200.0, &r);
        assert_eq!(e.settled_secs, 0.0);
        assert_eq!(e.watts, Some(30.0));
        assert!(e.left_secs.is_none());
        // to 80 % (48 Wh) at 30 W, the rest at 45 % of that
        let want = ((48_000.0 - 29_500.0) / 1000.0 / 30.0 + 12_000.0 / 1000.0 / 13.5) * 3600.0;
        assert!((e.to_full_secs.unwrap() - want).abs() < 1.0);
    }

    #[test]
    fn sleep_does_not_stretch_the_line() {
        let mut c = BatteryClock::default();
        for i in 0..=10 {
            c.sample(i as f64 * 20.0, &discharging(30_000.0 - i as f64 * 100.0, Some(-18_000.0)));
        }
        // eight hours asleep cost 500 mWh: a line through that would promise days
        let e = c.sample(200.0 + 8.0 * 3600.0, &discharging(28_500.0, Some(-18_000.0)));
        assert_eq!(e.settled_secs, 0.0);
        assert_eq!(e.watts, Some(18.0));
        assert!((e.left_secs.unwrap() - 28.5 / 18.0 * 3600.0).abs() < 1.0);
    }

    #[test]
    fn no_figures_falls_back_to_windows() {
        let mut c = BatteryClock::default();
        let r = BatteryReading { present: true, discharging: true, windows_left_secs: Some(5400.0), ..Default::default() };
        let e = c.sample(0.0, &r);
        assert_eq!(e.watts, None);
        assert_eq!(e.left_secs, Some(5400.0));
        // and an idle trickle isn't an answer
        let e = c.sample(20.0, &BatteryReading { remaining_mwh: Some(60_000.0), rate_mw: Some(-400.0), windows_left_secs: None, ..r });
        assert!(e.left_secs.is_none());
    }

    #[test]
    fn full_and_absent() {
        let mut c = BatteryClock::default();
        let r = BatteryReading { present: true, remaining_mwh: Some(60_000.0), full_mwh: Some(60_000.0), rate_mw: Some(0.0), ..Default::default() };
        let e = c.sample(0.0, &r);
        assert!(e.full && e.watts.is_none() && e.left_secs.is_none() && e.to_full_secs.is_none());
        assert_eq!(c.sample(20.0, &BatteryReading::default()), BatteryEstimate::default());
    }

    #[test]
    fn status_words() {
        let st = |ac, flag, pct| Line::from(&SYSTEM_POWER_STATUS { ACLineStatus: ac, BatteryFlag: flag, BatteryLifePercent: pct, ..Default::default() });
        assert_eq!(st(1, 128, 255).status(), "No battery");
        assert_eq!(st(1, 8, 57).status(), "Charging");
        assert_eq!(st(1, 0, 100).status(), "Fully charged");
        assert_eq!(st(1, 0, 80).status(), "Plugged in, not charging");
        assert_eq!(st(1, 255, 80).status(), "Plugged in");
        assert_eq!(st(0, 0, 80).status(), "On battery");
        assert_eq!(st(0, 8, 80).status(), "On battery"); // a stale "charging" bit just after the plug is pulled
        assert_eq!(st(255, 0, 80).status(), "Power source unknown");
        assert_eq!(st(0, 0, 255).status(), "Battery level unavailable");
        assert_eq!(st(1, 128, 255).level, None);
    }
}
