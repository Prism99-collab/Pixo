//! The notch's own Focus mode. Windows locks its Do Not Disturb switch to Microsoft apps ("Access is denied" for the
//! Focus API), so Pixo does the job itself: while on, the app holds notifications and minor alerts back (telling this
//! service what it held), then hands over a summary of what was missed. No Windows call in here: everything is instant.

use pixo_core::Wake;
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

/// Focus as the UI shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FocusSnapshot {
    pub on: bool,
    /// When it was switched on (`None` while off).
    pub started_at: Option<SystemTime>,
    /// Who was held back since then, one entry per notification, oldest first.
    pub held: Vec<String>,
}

impl FocusSnapshot {
    /// How long Focus has been on (zero while off).
    pub fn elapsed(&self) -> Duration {
        self.started_at.filter(|_| self.on).and_then(|t| t.elapsed().ok()).unwrap_or_default()
    }

    /// "Teams ×3, WhatsApp, Outlook, +2 more": the apps held back, the busiest first.
    pub fn held_summary(&self, max_apps: usize) -> String {
        summary(&self.held, max_apps)
    }
}

/// The notch's Focus switch and what it held back.
pub struct FocusService {
    wake: Wake,
    s: Mutex<FocusSnapshot>,
}

impl FocusService {
    /// Off to begin with. Instant.
    pub fn new(wake: Wake) -> FocusService {
        FocusService { wake, s: Mutex::new(FocusSnapshot::default()) }
    }

    /// The latest state. Instant.
    pub fn snapshot(&self) -> FocusSnapshot {
        self.lock().clone()
    }

    /// Instant.
    pub fn is_on(&self) -> bool {
        self.lock().on
    }

    /// Switches Focus; turning it on starts a new list of what was held. Returns the new state. Instant.
    pub fn toggle(&self) -> bool {
        let on = !self.is_on();
        self.set(on);
        on
    }

    /// Instant. Wakes the UI when it changed.
    pub fn set(&self, on: bool) {
        {
            let mut s = self.lock();
            if s.on == on {
                return;
            }
            s.on = on;
            if on {
                s.started_at = Some(SystemTime::now());
                s.held.clear();
            }
        }
        (self.wake)();
    }

    /// Remembers that something from `source` was held back (ignored while Focus is off). Instant.
    pub fn hold(&self, source: &str) {
        let mut s = self.lock();
        if s.on {
            s.held.push(source.to_string());
        }
    }

    /// See [`FocusSnapshot::held_summary`]. Instant.
    pub fn held_summary(&self, max_apps: usize) -> String {
        summary(&self.lock().held, max_apps)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, FocusSnapshot> {
        self.s.lock().unwrap_or_else(|p| p.into_inner())
    }
}

fn summary(held: &[String], max_apps: usize) -> String {
    let mut groups: Vec<(&str, usize)> = Vec::new();
    for h in held {
        match groups.iter_mut().find(|g| g.0 == h) {
            Some(g) => g.1 += 1,
            None => groups.push((h, 1)),
        }
    }
    groups.sort_by(|a, b| b.1.cmp(&a.1)); // (stable: ties stay in the order they first arrived)
    let mut parts: Vec<String> = groups.iter().take(max_apps).map(|g| if g.1 > 1 { format!("{} ×{}", g.0, g.1) } else { g.0.to_string() }).collect();
    if groups.len() > max_apps {
        parts.push(format!("+{} more", groups.len() - max_apps));
    }
    parts.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holds_only_while_on_and_sums_up() {
        let f = FocusService::new(pixo_core::no_wake());
        f.hold("Teams");
        assert!(f.snapshot().held.is_empty());
        assert!(f.toggle());
        for s in ["WhatsApp", "Teams", "Outlook", "Teams", "Slack", "Teams", "Mail"] {
            f.hold(s);
        }
        assert_eq!(f.held_summary(3), "Teams ×3, WhatsApp, Outlook, +2 more");
        assert_eq!(f.held_summary(9), "Teams ×3, WhatsApp, Outlook, Slack, Mail");
        f.set(false);
        assert_eq!(f.snapshot().elapsed(), Duration::ZERO);
        assert_eq!(f.snapshot().held.len(), 7); // still there for the "what you missed" summary
        f.set(true);
        assert!(f.snapshot().held.is_empty());
    }
}
