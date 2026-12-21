//! Shared scheduler for Search, Notes and the notch. No second clock or worker.
use pixo_core::{loc::t, time};
use pixo_kit::Cmd;
use pixo_tools::reminders::{Fired, Reminders};
use std::sync::{Arc, OnceLock};

static STORE: OnceLock<Arc<Reminders>> = OnceLock::new();

pub fn store() -> &'static Arc<Reminders> {
    STORE.get_or_init(|| Reminders::load(crate::notch::waker(), time::now_unix()))
}

/// Avoid disk retries on the first timer tick. Scheduling and snoozing still
/// use the same OnceLock, even if they race this background read.
pub fn poll_due(now: i64) -> Option<Fired> {
    use std::sync::atomic::{AtomicBool, Ordering};
    static LOADING: AtomicBool = AtomicBool::new(false);
    if let Some(store) = STORE.get() {
        return store.next_due(now);
    }
    if !LOADING.swap(true, Ordering::AcqRel) {
        let result = std::thread::Builder::new().name("Reminder load".into()).spawn(|| {
            store();
            LOADING.store(false, Ordering::Release);
        });
        if result.is_err() {
            LOADING.store(false, Ordering::Release);
        }
    }
    None
}

#[test]
#[ignore = "requires a fresh isolated PIXO_DATA directory"]
fn search_to_persisted_due_and_snooze() {
    assert!(pixo_core::paths::is_test_copy());
    assert!(!pixo_core::paths::data("reminders.json").exists());
    let now = time::now_unix();
    let tasks = pixo_search::intent::parse(
        "remind me to stretch in 20 minutes",
        &time::local_from_unix(now),
    );
    let first = &tasks[0];
    let at = time::unix_from_local(first.at.as_ref().unwrap());
    let text = first.text.as_deref().unwrap();
    let _ = schedule(text, at);
    let _ = schedule(text, at);
    let _ = schedule("water", at);
    assert_eq!(store().snapshot().items.len(), 2);
    assert!(store().next_due(at - 1).is_none());
    let due = store().next_due(at).unwrap();
    assert_eq!(due.text, text);
    assert!(matches!(notice(&due),Cmd::Notice {ref sub,..} if sub.contains("10")));
    let snoozed = store().snooze(&due, at);
    assert_eq!(snoozed, at + 600);
    flush();
    let loaded = Reminders::load(pixo_core::no_wake(), at);
    assert!(loaded.contains("water", at));
    assert!(loaded.contains(text, snoozed));
    assert!(loaded.next_due(at).is_none());
    let late = loaded.next_due(at + 180).unwrap();
    assert!(late.late);
    assert_eq!(late.text, "water");
    assert_eq!(loaded.next_due(snoozed).unwrap().text, text);
    assert!(loaded.next_due(snoozed + 1).is_none());
    loaded.save_now();
}

pub fn flush() {
    if let Some(r) = STORE.get() {
        r.save_now();
    }
}

pub fn display(at: i64) -> String {
    let d = time::local_from_unix(at);
    format!("{:02}/{:02} {:02}:{:02}", d.day, d.month, d.hour, d.minute)
}

pub fn confirmation(title: &str, at: i64) -> Cmd {
    Cmd::Notice {
        glyph: "\u{E7ED}".into(),
        title: t(title),
        sub: display(at),
    }
}

pub fn notice(due: &Fired) -> Cmd {
    let prefix = if due.late {
        format!("{} {}", t("Was due"), display(due.at))
    } else {
        t("Reminder")
    };
    Cmd::Notice {
        glyph: "\u{E7ED}".into(),
        title: due.text.clone(),
        sub: format!("{prefix} · {}", t("Click to snooze 10 min")),
    }
}

pub fn schedule(text: &str, at: i64) -> Cmd {
    let text = text.trim();
    let reminders = store();
    let state = if reminders.snapshot().unreadable {
        "Can't read reminders"
    } else if text.is_empty() || at <= time::now_unix() {
        "Choose a future time"
    } else if reminders.contains(text, at) {
        "Already scheduled"
    } else {
        reminders.add(text, at);
        "Reminder set"
    };
    confirmation(state, at)
}
