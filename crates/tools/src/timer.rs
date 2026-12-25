//! The Tools page's timer: a countdown with Pomodoro rounds (focus, break, a long break after a set), and a
//! stopwatch with laps. A plain state machine: every method that needs the time takes `now` in milliseconds from a
//! clock that never goes back (`pixo_core::time::tick_ms()`), so nothing in here runs by itself, changing the PC's
//! clock can't move a running timer, and the logic is testable. Every method is instant.
//!
//! The owner (the screen's thread; behind a mutex when the assistant reads it too) arms ONE timer for
//! `next_due()` and calls `tick(now)` when it fires; while the timer is on screen it repaints from `snapshot(now)`.

use pixo_core::settings::Settings;

const MINUTE: u64 = 60_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AutoNext {
    /// The next round waits for a click.
    #[default]
    Off,
    /// Breaks start by themselves.
    Breaks,
    /// Breaks and focus rounds both do.
    Both,
}

/// Settings → Pages → Timer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimerOptions {
    pub focus_min: i32,
    pub break_min: i32,
    pub long_break_min: i32,
    pub rounds: i32,
    pub auto_next: AutoNext,
}

impl Default for TimerOptions {
    fn default() -> Self {
        TimerOptions { focus_min: 25, break_min: 5, long_break_min: 15, rounds: 4, auto_next: AutoNext::Off }
    }
}

impl TimerOptions {
    pub fn from_settings(s: &Settings) -> TimerOptions {
        TimerOptions {
            focus_min: s.timer_focus_min,
            break_min: s.timer_break_min,
            long_break_min: s.timer_long_break_min,
            rounds: s.timer_rounds,
            auto_next: match s.timer_auto_next.as_str() {
                "breaks" => AutoNext::Breaks,
                "both" => AutoNext::Both,
                _ => AutoNext::Off,
            },
        }
    }

    /// Focus rounds in a set (2 to 6, whatever the file says).
    pub fn rounds_per_set(&self) -> u32 {
        self.rounds.clamp(2, 6) as u32
    }

    fn same_lengths(&self, other: &TimerOptions) -> bool {
        (self.focus_min, self.break_min, self.long_break_min, self.rounds) == (other.focus_min, other.break_min, other.long_break_min, other.rounds)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TimerMode {
    #[default]
    Focus,
    Break,
    Stopwatch,
}

/// A countdown reached zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimerDone {
    /// A focus round ended. `round`: how many of the set are done; `long_break`: the set is complete.
    /// `auto_started`: the break is already running; otherwise a click starts it (`start_next`).
    Focus { round: u32, rounds_per_set: u32, long_break: bool, focus_min: u32, break_min: u32, auto_started: bool },
    /// A break ended. `focus_min`: the length of the focus round on offer (already running when `auto_started`).
    Break { focus_min: u32, auto_started: bool },
}

/// What the timer shows right now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TimerSnapshot {
    pub mode: TimerMode,
    pub running: bool,
    /// Under way or paused part-way (the button says "Resume", not "Start").
    pub started: bool,
    /// The figures to show: the time left rounded up to the second (the stopwatch: the time so far).
    pub shown_ms: u64,
    /// The exact time left (0 for the stopwatch).
    pub left_ms: u64,
    pub total_ms: u64,
    /// The ring: 1 full → 0 empty (the stopwatch: 1 once it's going).
    pub fraction: f64,
    /// Running countdown: how long until it ends (add to the wall clock for "ends 14:40").
    pub ends_in_ms: Option<u64>,
    pub laps_ms: Vec<u64>,
    pub focus_rounds: u32,
    pub rounds_per_set: u32,
    /// The break on offer (or under way) is the long one.
    pub long_break: bool,
    /// The dial was touched since the last reset (it keeps its colour).
    pub lit: bool,
}

#[derive(Clone, Debug)]
pub struct Timer {
    opts: TimerOptions,
    total: u64,
    left: u64,
    end: u64,
    running: bool,
    stopwatch: bool,
    sw_start: u64,
    sw_elapsed: u64,
    laps: Vec<u64>,
    on_break: bool,
    focus_rounds: u32,
    lit: bool,
}

impl Default for Timer {
    fn default() -> Self {
        Timer::new(TimerOptions::default())
    }
}

impl Timer {
    /// A focus round of the chosen length, ready to start.
    pub fn new(opts: TimerOptions) -> Timer {
        let mut t = Timer { opts, total: 0, left: 0, end: 0, running: false, stopwatch: false, sw_start: 0, sw_elapsed: 0, laps: Vec::new(), on_break: false, focus_rounds: 0, lit: false };
        t.set(u64::from(t.minutes_for(false)) * MINUTE);
        t
    }

    /// The length of a focus round or of the break that's next (1 to 180 minutes, whatever the file says).
    pub fn minutes_for(&self, break_time: bool) -> u32 {
        let o = &self.opts;
        let m = if !break_time {
            o.focus_min
        } else if self.focus_rounds >= o.rounds_per_set() {
            o.long_break_min
        } else {
            o.break_min
        };
        m.clamp(1, 180) as u32
    }

    /// The four lengths offered as chips for focus or for a break, the chosen one among them (in the nearest
    /// one's place).
    pub fn chips(&self, break_time: bool) -> [u32; 4] {
        let mut presets: [u32; 4] = if break_time { [5, 10, 15, 20] } else { [15, 25, 45, 60] };
        let want = self.minutes_for(break_time);
        if !presets.contains(&want) {
            if let Some(nearest) = (0..4).min_by_key(|&i| presets[i].abs_diff(want)) {
                presets[nearest] = want;
            }
            presets.sort_unstable();
        }
        presets
    }

    pub fn mode(&self) -> TimerMode {
        if self.stopwatch {
            TimerMode::Stopwatch
        } else if self.on_break {
            TimerMode::Break
        } else {
            TimerMode::Focus
        }
    }

    pub fn is_running(&self) -> bool {
        self.running
    }

    /// A countdown of this length, not started (a length picked, or asked for from the search): the stopwatch
    /// makes way for it.
    pub fn set(&mut self, total_ms: u64) {
        if self.stopwatch {
            self.stopwatch = false;
            self.sw_elapsed = 0;
            self.laps.clear();
        }
        self.total = total_ms;
        self.left = total_ms;
        self.running = false;
    }

    pub fn start(&mut self, now: u64) {
        self.lit = true;
        if self.stopwatch {
            self.sw_start = now.saturating_sub(self.sw_elapsed);
        } else {
            if self.left == 0 {
                self.left = self.total;
            }
            self.end = now + self.left;
        }
        self.running = true;
    }

    pub fn pause(&mut self, now: u64) {
        if !self.running {
            return;
        }
        if self.stopwatch {
            self.sw_elapsed = now.saturating_sub(self.sw_start);
        } else {
            self.left = self.end.saturating_sub(now);
        }
        self.running = false;
    }

    /// Start or pause.
    pub fn toggle(&mut self, now: u64) {
        if self.running {
            self.pause(now);
        } else {
            self.start(now);
        }
    }

    /// Back to the full length (the stopwatch: `lap_or_reset`).
    pub fn reset(&mut self, now: u64) {
        if self.stopwatch {
            self.lap_or_reset(now);
            return;
        }
        self.lit = false;
        self.set(self.total);
    }

    fn stopwatch_elapsed(&self, now: u64) -> u64 {
        if self.stopwatch && self.running {
            now.saturating_sub(self.sw_start)
        } else {
            self.sw_elapsed
        }
    }

    /// The stopwatch's second button: a lap while it runs (true), back to zero once it's paused (false).
    pub fn lap_or_reset(&mut self, now: u64) -> bool {
        if !self.stopwatch {
            return false;
        }
        if self.running {
            let so_far: u64 = self.laps.iter().sum();
            self.laps.push(self.stopwatch_elapsed(now).saturating_sub(so_far));
            true
        } else {
            self.lit = false;
            self.sw_elapsed = 0;
            self.laps.clear();
            false
        }
    }

    /// The stopwatch tab: a stopwatch at zero (a running timer stops, like switching to a break).
    pub fn set_stopwatch_mode(&mut self) {
        if self.stopwatch {
            return;
        }
        self.stopwatch = true;
        self.lit = false;
        self.running = false;
        self.sw_elapsed = 0;
        self.laps.clear();
    }

    /// The focus or break tab: a countdown of that kind's length, not started.
    pub fn set_mode(&mut self, break_time: bool) {
        if !self.stopwatch && break_time == self.on_break {
            return;
        }
        self.stopwatch = false;
        self.on_break = break_time;
        self.lit = false;
        self.set(u64::from(self.minutes_for(break_time)) * MINUTE);
    }

    /// The click on a "round done" pop-up: the break after a focus round (or the focus round after a break) starts.
    pub fn start_next(&mut self, done: &TimerDone, now: u64) {
        self.set_mode(matches!(done, TimerDone::Focus { .. }));
        self.start(now);
    }

    /// The lengths changed in Settings: a timer at rest takes them at once, one under way keeps its own.
    pub fn settings_changed(&mut self, opts: TimerOptions) {
        let same = self.opts.same_lengths(&opts);
        self.opts = opts;
        if same || self.stopwatch || self.running || self.left < self.total {
            return; // (another setting changed: a length picked on a chip stays)
        }
        self.set(u64::from(self.minutes_for(self.on_break)) * MINUTE);
    }

    /// Scroll on the ring: `minutes` more or less (while running it moves the end). False: refused (under a
    /// minute, over three hours, or the stopwatch, which has no length).
    pub fn nudge(&mut self, minutes: i32, now: u64) -> bool {
        if self.stopwatch {
            return false;
        }
        self.lit = true;
        let step = i64::from(minutes) * MINUTE as i64;
        if self.running {
            let left = self.end.saturating_sub(now) as i64 + step;
            if left < MINUTE as i64 {
                return false;
            }
            self.end = (self.end as i64 + step) as u64;
            self.total = self.total.max((left as u64).div_ceil(MINUTE) * MINUTE);
            return true;
        }
        let total = self.total as i64 + step;
        if total < MINUTE as i64 || total > 180 * MINUTE as i64 {
            return false;
        }
        self.set(total as u64);
        true
    }

    /// When a running countdown ends (call `tick` then). `None`: nothing to wait for.
    pub fn next_due(&self) -> Option<u64> {
        (self.running && !self.stopwatch).then_some(self.end)
    }

    /// Call when `next_due` has come (calling it more often is harmless). `Some`: the countdown just ended: ring
    /// the bell and say so. With "start by itself" chosen in Settings the next round is already running.
    pub fn tick(&mut self, now: u64) -> Option<TimerDone> {
        if !self.running || self.stopwatch || now < self.end {
            return None;
        }
        let ended_min = (self.total as f64 / MINUTE as f64).round() as u32;
        self.running = false;
        self.left = self.total;
        self.lit = false; // (done: plain again, ready for the next one)
        let per_set = self.opts.rounds_per_set();
        if !self.on_break {
            // a focus round done: the matching break is next
            self.focus_rounds += 1;
            let auto_started = matches!(self.opts.auto_next, AutoNext::Breaks | AutoNext::Both);
            let done = TimerDone::Focus { round: self.focus_rounds, rounds_per_set: per_set, long_break: self.focus_rounds >= per_set, focus_min: ended_min, break_min: self.minutes_for(true), auto_started };
            if auto_started {
                self.start_next(&done, now);
            }
            Some(done)
        } else {
            if self.focus_rounds >= per_set {
                self.focus_rounds = 0; // the long break closes the set
            }
            let auto_started = self.opts.auto_next == AutoNext::Both;
            let done = TimerDone::Break { focus_min: self.minutes_for(false), auto_started };
            if auto_started {
                self.start_next(&done, now);
            }
            Some(done)
        }
    }

    /// Match the dial without copying the stopwatch lap history.
    pub fn running_seconds(&self, now: u64) -> Option<u64> {
        self.running.then(|| if self.stopwatch {
            self.stopwatch_elapsed(now) / 1000
        } else {
            self.end.saturating_sub(now).div_ceil(1000)
        })
    }

    pub fn snapshot(&self, now: u64) -> TimerSnapshot {
        let left = if self.stopwatch {
            0
        } else if self.running {
            self.end.saturating_sub(now)
        } else {
            self.left
        };
        let elapsed = self.stopwatch_elapsed(now);
        TimerSnapshot {
            mode: self.mode(),
            running: self.running,
            started: if self.stopwatch { elapsed > 0 } else { left < self.total },
            // (only a countdown rounds up: the dial and the closed notch then show the same second)
            shown_ms: if self.stopwatch { elapsed } else { left.div_ceil(1000) * 1000 },
            left_ms: left,
            total_ms: self.total,
            fraction: if self.stopwatch { f64::from(u8::from(elapsed > 0)) } else { left as f64 / self.total.max(1000) as f64 },
            ends_in_ms: (self.running && !self.stopwatch).then_some(left),
            laps_ms: self.laps.clone(),
            focus_rounds: self.focus_rounds,
            rounds_per_set: self.opts.rounds_per_set(),
            long_break: self.focus_rounds >= self.opts.rounds_per_set(),
            lit: self.lit,
        }
    }
}

/// "24:59", or "1:05:00" from an hour up.
pub fn format_clock(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

/// A lap: "1:23.4".
pub fn format_lap(ms: u64) -> String {
    format!("{}:{:02}.{}", ms / MINUTE, ms % MINUTE / 1000, ms % 1000 / 100)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(auto_next: AutoNext) -> TimerOptions {
        TimerOptions { focus_min: 25, break_min: 5, long_break_min: 15, rounds: 2, auto_next }
    }

    #[test]
    fn counts_down_pauses_and_resets() {
        let mut t = Timer::new(TimerOptions::default());
        let s = t.snapshot(0);
        assert_eq!((s.mode, s.running, s.started, s.shown_ms, s.total_ms, s.fraction, s.ends_in_ms, t.next_due()), (TimerMode::Focus, false, false, 25 * MINUTE, 25 * MINUTE, 1.0, None, None));
        t.start(1000);
        assert_eq!(t.next_due(), Some(1000 + 25 * MINUTE));
        assert_eq!(t.running_seconds(1500), Some(1500));
        let s = t.snapshot(1000 + 500);
        assert_eq!((s.running, s.started, s.shown_ms, s.left_ms, s.ends_in_ms, s.lit), (true, true, 25 * MINUTE, 25 * MINUTE - 500, Some(25 * MINUTE - 500), true));
        assert_eq!(t.tick(1000 + 10 * MINUTE), None);
        t.pause(1000 + 10 * MINUTE);
        assert_eq!((t.next_due(), t.snapshot(999_999_999).left_ms), (None, 15 * MINUTE));
        t.toggle(5_000_000);
        assert_eq!(t.next_due(), Some(5_000_000 + 15 * MINUTE));
        t.reset(5_000_100);
        let s = t.snapshot(5_000_100);
        assert_eq!((s.running, s.started, s.left_ms, s.lit), (false, false, 25 * MINUTE, false));
        // a length asked for from the search
        t.set(90_000);
        t.start(0);
        assert_eq!((t.snapshot(89_001).shown_ms, t.snapshot(89_000).shown_ms, format_clock(t.snapshot(1).shown_ms)), (1000, 1000, "01:30".to_string()));
        assert!(matches!(t.tick(90_000), Some(TimerDone::Focus { round: 1, focus_min: 2, .. })));
        assert_eq!(t.snapshot(90_000).left_ms, 90_000, "ready to go again");
    }

    #[test]
    fn pomodoro_rounds_by_hand() {
        let mut t = Timer::new(opts(AutoNext::Off));
        t.start(0);
        let done = t.tick(25 * MINUTE).unwrap();
        assert_eq!(done, TimerDone::Focus { round: 1, rounds_per_set: 2, long_break: false, focus_min: 25, break_min: 5, auto_started: false });
        assert_eq!((t.is_running(), t.tick(26 * MINUTE)), (false, None));
        t.start_next(&done, 30 * MINUTE);
        assert_eq!((t.mode(), t.next_due(), t.snapshot(30 * MINUTE).focus_rounds), (TimerMode::Break, Some(35 * MINUTE), 1));
        let done = t.tick(35 * MINUTE).unwrap();
        assert_eq!(done, TimerDone::Break { focus_min: 25, auto_started: false });
        t.start_next(&done, 35 * MINUTE);
        // the second round completes the set: a long break, which then closes it
        let done = t.tick(60 * MINUTE).unwrap();
        assert_eq!(done, TimerDone::Focus { round: 2, rounds_per_set: 2, long_break: true, focus_min: 25, break_min: 15, auto_started: false });
        assert!(t.snapshot(0).long_break);
        t.start_next(&done, 60 * MINUTE);
        assert_eq!(t.next_due(), Some(75 * MINUTE));
        assert_eq!(t.tick(75 * MINUTE), Some(TimerDone::Break { focus_min: 25, auto_started: false }));
        assert_eq!((t.snapshot(0).focus_rounds, t.snapshot(0).long_break), (0, false));
    }

    #[test]
    fn rounds_that_start_by_themselves() {
        let mut t = Timer::new(opts(AutoNext::Breaks));
        t.start(0);
        assert!(matches!(t.tick(25 * MINUTE + 300), Some(TimerDone::Focus { auto_started: true, .. })));
        assert_eq!((t.mode(), t.next_due()), (TimerMode::Break, Some(30 * MINUTE + 300)));
        assert_eq!(t.tick(30 * MINUTE + 300), Some(TimerDone::Break { focus_min: 25, auto_started: false }));
        assert!(!t.is_running());

        let mut t = Timer::new(opts(AutoNext::Both));
        t.start(0);
        t.tick(25 * MINUTE);
        assert_eq!(t.tick(30 * MINUTE), Some(TimerDone::Break { focus_min: 25, auto_started: true }));
        assert_eq!((t.mode(), t.next_due()), (TimerMode::Focus, Some(55 * MINUTE)));
    }

    #[test]
    fn stopwatch_and_laps() {
        let mut t = Timer::default();
        t.start(0);
        t.set_stopwatch_mode();
        let s = t.snapshot(5);
        assert_eq!((s.mode, s.running, s.started, s.fraction, t.next_due()), (TimerMode::Stopwatch, false, false, 0.0, None));
        t.start(10_000);
        assert!(t.lap_or_reset(15_000));
        assert_eq!(t.running_seconds(18_500), Some(8));
        t.pause(18_500);
        assert_eq!(t.running_seconds(18_500), None);
        t.start(60_000); // (the pause doesn't count)
        assert!(t.lap_or_reset(61_500));
        let s = t.snapshot(62_000);
        assert_eq!((s.shown_ms, s.laps_ms.clone(), s.fraction), (10_500, vec![5000, 5000], 1.0));
        assert_eq!((t.tick(999_999_999), t.nudge(1, 0)), (None, false), "it never ends, and has no length");
        t.reset(70_000); // running: a lap
        assert_eq!(t.snapshot(70_000).laps_ms.len(), 3);
        t.pause(70_000);
        t.reset(70_000);
        let s = t.snapshot(70_000);
        assert_eq!((s.shown_ms, s.laps_ms.len(), s.started), (0, 0, false));
        // a countdown asked for: the stopwatch makes way
        t.set_mode(true);
        assert_eq!((t.mode(), t.snapshot(0).total_ms), (TimerMode::Break, 5 * MINUTE));
        assert_eq!((format_lap(83_456), format_clock(3_905_000), format_clock(59_999)), ("1:23.4".to_string(), "1:05:05".to_string(), "00:59".to_string()));
    }

    #[test]
    fn nudges_chips_and_settings() {
        let mut t = Timer::default();
        assert!(t.nudge(5, 0) && t.snapshot(0).total_ms == 30 * MINUTE && t.snapshot(0).lit);
        assert!(!t.nudge(-30, 0) && !t.nudge(151, 0));
        t.start(0);
        assert!(t.nudge(-28, 0) && t.next_due() == Some(2 * MINUTE));
        assert!(!t.nudge(-2, 30_000), "under a minute left: refused");
        assert!(t.nudge(40, 0) && t.snapshot(0).total_ms == 42 * MINUTE, "the ring grows with it");

        let custom = TimerOptions { focus_min: 50, break_min: 3, long_break_min: 0, rounds: 99, auto_next: AutoNext::Off };
        let mut t = Timer::new(custom);
        assert_eq!((t.chips(false), t.chips(true), custom.rounds_per_set()), ([15, 25, 50, 60], [3, 10, 15, 20], 6));
        assert_eq!(Timer::default().chips(false), [15, 25, 45, 60]);
        assert_eq!(Timer::new(TimerOptions { focus_min: 0, ..custom }).snapshot(0).total_ms, MINUTE, "a hand-edited 0 can't make a 0-minute timer");
        // at rest: takes the new length; under way or paused part-way: keeps its own
        t.settings_changed(TimerOptions { focus_min: 30, ..custom });
        assert_eq!(t.snapshot(0).total_ms, 30 * MINUTE);
        t.start(0);
        t.settings_changed(TimerOptions { focus_min: 20, ..custom });
        t.pause(MINUTE);
        t.settings_changed(TimerOptions { focus_min: 45, ..custom });
        assert_eq!(t.snapshot(0).total_ms, 30 * MINUTE);
        t.reset(0);
        t.nudge(1, 0);
        t.settings_changed(TimerOptions { auto_next: AutoNext::Both, focus_min: 45, ..custom });
        assert_eq!(t.snapshot(0).total_ms, 31 * MINUTE, "another setting changed: the length picked by hand stays");

        let mut s = Settings::default();
        (s.timer_focus_min, s.timer_break_min, s.timer_long_break_min, s.timer_rounds, s.timer_auto_next) = (50, 10, 30, 3, "breaks".into());
        assert_eq!(TimerOptions::from_settings(&s), TimerOptions { focus_min: 50, break_min: 10, long_break_min: 30, rounds: 3, auto_next: AutoNext::Breaks });
    }
}
