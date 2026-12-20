//! Reminders ("remind me to stretch in 20 min"): kept in `reminders.json` (Pixo 2's format), so they ring even
//! after a restart; late ones say they're late; one that rang can be snoozed ten minutes.
//!
//! No thread and no timer in here. The app arms ONE timer for `next_check(now)` and calls `tick(now, busy)` when
//! it fires (and again after any change: `Wake` is called). The next check is never more than a minute away, so a
//! changed clock or a sleeping PC can't make a reminder miss its time. Every time is unix seconds, handed in by the
//! caller, which makes the due logic testable. Reminder texts are never logged.

use crate::lock;
use crate::notes::{iso, load_list, null_default};
use pixo_core::{log_err, store, Wake};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Reminder {
    #[serde(deserialize_with = "null_default")]
    pub text: String,
    /// Unix seconds.
    #[serde(with = "iso")]
    pub at: i64,
}

/// A reminder that just rang.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fired {
    pub text: String,
    pub at: i64,
    /// More than two minutes past its time (the PC was off or asleep): say "was due at…".
    pub late: bool,
}

#[derive(Clone, Debug, Default)]
pub struct RemindersSnapshot {
    /// Soonest first.
    pub items: Vec<Reminder>,
    /// reminders.json was there but couldn't be read: nothing is saved over it this session.
    pub unreadable: bool,
}

/// A snooze: ten more minutes.
pub const SNOOZE_SECONDS: i64 = 600;
/// When several ring at once, show them this far apart (milliseconds), in the order `tick` gave them.
pub const STAGGER_MS: u64 = 10_500;

#[derive(Default)]
struct State {
    items: Vec<Reminder>,
    unreadable: bool,
    /// Nothing rings before this (a few seconds after start; half a minute while the user is busy).
    hold_until: i64,
}

pub struct Reminders {
    state: Mutex<State>,
    io: Mutex<()>,
    wake: Wake,
}

impl Reminders {
    /// Reads reminders.json. One that came due while the PC was off rings six seconds after `now` (the notch is up
    /// by then). BLOCKS for the read (milliseconds).
    pub fn load(wake: Wake, now: i64) -> Arc<Reminders> {
        let (mut items, unreadable) = load_list::<Reminder>("reminders.json");
        items.retain(|r| !r.text.is_empty());
        items.sort_by_key(|r| r.at);
        let hold_until = if items.iter().any(|r| r.at <= now) { now + 6 } else { 0 };
        Arc::new(Reminders { state: Mutex::new(State { items, unreadable, hold_until }), io: Mutex::new(()), wake })
    }

    /// Instant.
    pub fn snapshot(&self) -> RemindersSnapshot {
        let s = lock(&self.state);
        RemindersSnapshot { items: s.items.clone(), unreadable: s.unreadable }
    }

    /// Instant (the save happens on a short-lived thread).
    pub fn add(self: &Arc<Self>, text: &str, at: i64) {
        {
            let mut s = lock(&self.state);
            s.items.push(Reminder { text: text.to_string(), at });
            s.items.sort_by_key(|r| r.at); // (stable: equal times keep the order they were added in)
        }
        self.changed();
    }

    /// The one that rang, again in ten minutes; returns when. Instant.
    pub fn snooze(self: &Arc<Self>, fired: &Fired, now: i64) -> i64 {
        self.add(&fired.text, now + SNOOZE_SECONDS);
        now + SNOOZE_SECONDS
    }

    /// True when exactly this reminder is set (a note's chip shows it lit). Instant.
    pub fn contains(&self, text: &str, at: i64) -> bool {
        lock(&self.state).items.iter().any(|r| r.at == at && r.text == text)
    }

    /// Takes back every reminder with this text and time; how many went. Instant.
    pub fn remove(self: &Arc<Self>, text: &str, at: i64) -> usize {
        self.remove_where(|r| r.at == at && r.text == text)
    }

    /// Cancels them all; how many there were. Instant.
    pub fn clear(self: &Arc<Self>) -> usize {
        self.remove_where(|_| true)
    }

    /// Only remove the exact set the user reviewed, even if a reminder fired meanwhile.
    pub fn clear_reviewed(self: &Arc<Self>, expected: &[Reminder]) -> Option<usize> {
        let count = {
            let mut state = lock(&self.state);
            if state.unreadable || state.items != expected {
                return None;
            }
            let count = state.items.len();
            state.items.clear();
            count
        };
        if count > 0 { self.changed(); }
        Some(count)
    }

    /// Undo only an unchanged reminder list. Never bring back an expired alarm.
    pub fn restore_reviewed(self: &Arc<Self>, expected: &[Reminder], previous: &[Reminder], now: i64) -> bool {
        {
            let mut state = lock(&self.state);
            if state.unreadable || state.items != expected || previous.iter().any(|r| r.at <= now)
                || expected.iter().any(|r| r.at <= now) {
                return false;
            }
            state.items = previous.to_vec();
        }
        self.changed();
        true
    }

    fn remove_where(self: &Arc<Self>, gone: impl Fn(&Reminder) -> bool) -> usize {
        let n = {
            let mut s = lock(&self.state);
            let before = s.items.len();
            s.items.retain(|r| !gone(r));
            before - s.items.len()
        };
        if n > 0 {
            self.changed();
        }
        n
    }

    /// When the app should call `tick` next (unix seconds): the next reminder's time, but no sooner than a second
    /// from `now` and no later than a minute from it. `None`: there are no reminders, no timer is needed. Instant.
    pub fn next_check(&self, now: i64) -> Option<i64> {
        let s = lock(&self.state);
        let soonest = s.items.iter().map(|r| r.at).min()?;
        Some(if s.hold_until > now && soonest <= now { s.hold_until } else { soonest.clamp(now + 1, now + 60) })
    }

    /// The reminders due at `now`, soonest first; they're taken off the list (and the file). `busy` (a game is in
    /// front): nothing rings now, they're tried again in half a minute. Instant.
    pub fn tick(self: &Arc<Self>, now: i64, busy: bool) -> Vec<Fired> {
        self.take_due(now, busy, usize::MAX)
    }

    /// Only dequeue the reminder the notch can display. Later due items
    /// remain durable even if the process exits while the first is visible.
    pub fn next_due(self: &Arc<Self>, now: i64) -> Option<Fired> {
        self.take_due(now, false, 1).pop()
    }

    fn take_due(self: &Arc<Self>, now: i64, busy: bool, limit: usize) -> Vec<Fired> {
        let due: Vec<Fired> = {
            let mut s = lock(&self.state);
            if now < s.hold_until {
                return Vec::new();
            }
            s.hold_until = 0;
            if !s.items.iter().any(|r| r.at <= now) {
                return Vec::new();
            }
            if busy {
                s.hold_until = now + 30;
                return Vec::new();
            }
            let count = s.items.iter().take_while(|r| r.at <= now).take(limit).count();
            let due: Vec<_> = s.items.drain(..count).collect();
            due.into_iter().map(|r| Fired { late: now - r.at > 120, text: r.text, at: r.at }).collect()
        };
        self.changed();
        due
    }

    fn changed(self: &Arc<Self>) {
        let this = self.clone();
        if std::thread::Builder::new().name("pixo reminders save".into()).spawn(move || this.save_now()).is_err() {
            self.save_now();
        }
        (self.wake)();
    }

    /// Writes the list as it is now. BLOCKS for the write (milliseconds); called by itself after every change.
    pub fn save_now(&self) {
        let _one_at_a_time = lock(&self.io);
        // (copied inside the gate: whichever save runs last writes the newest list)
        let (items, unreadable) = {
            let s = lock(&self.state);
            (s.items.clone(), s.unreadable)
        };
        if !unreadable && !store::save("reminders.json", &items) {
            log_err!("reminders: couldn't be saved");
        }
    }
}

/// "45 s", "5 min", "1 min 30 s", "3 h 20 min", "3 days": a length of time in a few letters. Instant.
pub fn duration_text(seconds: i64) -> String {
    let s = seconds.max(0);
    if s < 60 {
        format!("{s} s")
    } else if s < 3600 {
        format!("{} min{}", s / 60, if s % 60 > 0 { format!(" {} s", s % 60) } else { String::new() })
    } else if s < 48 * 3600 {
        format!("{} h{}", s / 3600, if s % 3600 / 60 > 0 { format!(" {} min", s % 3600 / 60) } else { String::new() })
    } else {
        format!("{} days", s / 86400)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const T: i64 = 1_795_369_620;

    fn fresh(name: &str) -> Arc<Reminders> {
        let _ = crate::test_dir(name);
        let _ = std::fs::remove_file(pixo_core::paths::data("reminders.json"));
        let _ = std::fs::remove_file(pixo_core::paths::data("reminders.json.bak"));
        Reminders::load(pixo_core::no_wake(), T)
    }

    // (one test: the file is one per data folder)
    #[test]
    fn due_logic_and_persistence() {
        let r = fresh("reminders");
        assert_eq!(r.next_check(T), None);
        assert!(r.tick(T, false).is_empty());
        r.add("stretch", T + 1200);
        r.add("tea ☕", T + 90);
        r.add("call", T + 30);
        r.add("also call", T + 30);
        assert_eq!(r.snapshot().items.iter().map(|i| i.text.as_str()).collect::<Vec<_>>(), ["call", "also call", "tea ☕", "stretch"]);
        // the next check: the next one's time, at most a minute away, at least a second
        assert_eq!(r.next_check(T), Some(T + 30));
        assert_eq!(r.next_check(T + 30), Some(T + 31));
        assert!(r.tick(T + 29, false).is_empty());
        let rang = r.tick(T + 30, false);
        assert_eq!(rang, [Fired { text: "call".into(), at: T + 30, late: false }, Fired { text: "also call".into(), at: T + 30, late: false }]);
        assert_eq!(r.next_check(T + 30), Some(T + 90));
        assert_eq!(r.next_check(T + 100), Some(T + 101), "overdue: at once");
        // busy (a game in front): held half a minute, then it rings
        assert!(r.tick(T + 95, true).is_empty());
        assert_eq!(r.next_check(T + 96), Some(T + 125));
        assert!(r.tick(T + 100, false).is_empty());
        assert_eq!(r.tick(T + 125, false), [Fired { text: "tea ☕".into(), at: T + 90, late: false }]);
        // the clock set back an hour: nothing rings early, and it still rings when its time comes round
        r.add("soon", T + 130);
        assert!(r.tick(T + 129 - 3600, false).is_empty());
        assert_eq!(r.next_check(T + 129 - 3600), Some(T + 129 - 3600 + 60));
        assert_eq!(r.tick(T + 130, false).len(), 1);
        // far ahead: looked at every minute all the same
        assert_eq!(r.next_check(T + 200), Some(T + 260));
        // snooze, find, take back
        let again = r.snooze(&rang[0], T + 40);
        assert_eq!(again, T + 640);
        assert!(r.contains("call", T + 640) && !r.contains("call", T + 641) && !r.contains("Call", T + 640));
        assert_eq!((r.remove("call", T + 640), r.remove("call", T + 640)), (1, 0));

        // across a restart: what's left is there, and what came due meanwhile rings late, six seconds in
        r.save_now();
        std::thread::sleep(std::time::Duration::from_millis(150)); // (the background saves finish)
        let later = T + 1200 + 3600;
        let woke = Arc::new(AtomicUsize::new(0));
        let w = woke.clone();
        let r2 = Reminders::load(Arc::new(move || {
            w.fetch_add(1, Ordering::Relaxed);
        }), later);
        assert_eq!(r2.snapshot().items, [Reminder { text: "stretch".into(), at: T + 1200 }]);
        assert_eq!(r2.next_check(later), Some(later + 6));
        assert!(r2.tick(later + 2, false).is_empty());
        assert_eq!(r2.tick(later + 6, false), [Fired { text: "stretch".into(), at: T + 1200, late: true }]);
        assert_eq!(woke.load(Ordering::Relaxed), 1);
        assert_eq!((r2.clear(), r2.next_check(later)), (0, None));

        // Pixo 2's file: local times with fractions, an empty one dropped
        r2.save_now();
        std::thread::sleep(std::time::Duration::from_millis(150));
        std::fs::write(pixo_core::paths::data("reminders.json"), r#"[{"Text":"Alarm","At":"2026-11-22T18:47:00.1234567+01:00"},{"Text":"","At":"2026-11-22T18:47:00+01:00"},{"Text":null,"At":"2026-11-22T18:47:00+01:00"}]"#).unwrap();
        let r3 = Reminders::load(pixo_core::no_wake(), T - 10);
        assert_eq!(r3.snapshot().items, [Reminder { text: "Alarm".into(), at: T }]);
        assert_eq!(serde_json::to_string(&r3.snapshot().items).unwrap(), r#"[{"Text":"Alarm","At":"2026-11-22T17:47:00Z"}]"#);

        // a file that can't be read is kept as it is
        std::fs::write(pixo_core::paths::data("reminders.json"), "[{\"Text\":").unwrap();
        let _ = std::fs::remove_file(pixo_core::paths::data("reminders.json.bak"));
        let r4 = Reminders::load(pixo_core::no_wake(), T);
        assert!(r4.snapshot().unreadable);
        r4.add("x", T + 5);
        r4.save_now();
        std::thread::sleep(std::time::Duration::from_millis(150));
        assert_eq!(std::fs::read_to_string(pixo_core::paths::data("reminders.json")).unwrap(), "[{\"Text\":");
        let _ = pixo_core::store::take_troubles();
    }

    #[test]
    fn durations_in_a_few_letters() {
        for (s, want) in [(0, "0 s"), (45, "45 s"), (60, "1 min"), (90, "1 min 30 s"), (300, "5 min"), (3600, "1 h"), (3 * 3600 + 20 * 60 + 5, "3 h 20 min"), (47 * 3600, "47 h"), (48 * 3600, "2 days"), (-5, "0 s")] {
            assert_eq!(duration_text(s), want, "{s}");
        }
    }
}
