//! Summarize known events. Never include arbitrary log text, process names,
//! document paths, credentials or notification contents in a shared report.
use super::*;
use pixo_core::{paths, time};
use std::{
    io::Read,
    sync::mpsc::{self, Receiver, TryRecvError},
};

const ISSUES: &[(&str, &str, &str)] = &[
    (
        "sounds: no output",
        "No sound output",
        "Check the default playback device in Windows.",
    ),
    (
        "sounds: the device took",
        "Audio device opened slowly",
        "A sleeping device may delay the first sound.",
    ),
    (
        "sounds: too many",
        "Sound rate limit",
        "Some cues were held back during rapid input.",
    ),
    (
        "sounds: the audio thread",
        "Audio startup failed",
        "Check audio output and restart Pixo.",
    ),
    (
        "notifications: Denied",
        "Notification access denied",
        "Allow notification access in Windows privacy settings.",
    ),
    (
        "notifications: unavailable",
        "Notification listener unavailable",
        "Check Windows notification access and restart Pixo.",
    ),
    (
        "notifications: the list couldn't",
        "Notification read failed",
        "Check Windows notification access.",
    ),
    (
        "notifications: no live",
        "Live events unavailable",
        "Pixo switched to periodic checks. Delivery can be delayed.",
    ),
    (
        "notifications: a notification came",
        "Missed Windows event",
        "Pixo switched to periodic checks.",
    ),
    (
        "graphics lost",
        "Graphics device lost",
        "Pixo attempted to recreate the display surface.",
    ),
    (
        "GPU surface unavailable",
        "GPU acceleration unavailable",
        "Check the graphics driver and restart Pixo.",
    ),
    (
        "surface resize",
        "Display resize failed",
        "Check scaling after changing displays.",
    ),
    (
        "Win+Alt+N is taken",
        "Notch shortcut conflict",
        "Another app registered Win+Alt+N.",
    ),
    (
        "Search shortcut",
        "Search shortcut conflict",
        "Choose an unused shortcut in Search.",
    ),
    (
        "Windows session notifications unavailable",
        "Session listener failed",
        "Lock and resume events may be missed.",
    ),
    (
        "drop registration",
        "Drag and drop unavailable",
        "Restart Pixo before trying another drop.",
    ),
    (
        "hw: the sampler",
        "Hardware sampler failed",
        "No fresh readings were available.",
    ),
    (
        "hw: the thermal zone",
        "Unreliable temperature",
        "Pixo hid an unchanging system sensor.",
    ),
    (
        "fps: trace refused",
        "FPS access refused",
        "Check FPS permissions in Hardware.",
    ),
    (
        "fps: no frame",
        "No frame events",
        "Windows did not expose frame timing.",
    ),
    (
        "strain log:",
        "Hardware log problem",
        "Check access to the application data folder.",
    ),
    (
        "Preferences draw",
        "Preferences rendering failed",
        "Reopen Preferences.",
    ),
    (
        "the notch could not start",
        "Notch startup failed",
        "Check display availability and reopen Pixo.",
    ),
    (
        "panic",
        "Unexpected application error",
        "Restart Pixo and check for an update.",
    ),
];
#[derive(Default)]
struct Snapshot {
    issues: std::collections::BTreeMap<usize, (usize, i64)>,
    unreadable: usize,
    hub: bool,
    provider_key: bool,
    error_log: bool,
    app_log: bool,
    events: usize,
    notification: Option<(i64, &'static str)>,
}
impl Snapshot {
    fn parse(&mut self, raw: &str, error: bool) {
        for line in raw.lines() {
            let Some(stamp) = line
                .get(..20)
                .filter(|s| s.ends_with('Z'))
                .and_then(time::parse_iso)
            else {
                continue;
            };
            let Some(msg) = line.get(20..).and_then(|s| s.strip_prefix(' ')) else {
                continue;
            };
            self.events += 1;
            if let Some(rest) = msg.strip_prefix("notifications: ") {
                let state = [
                    "Allowed · live events",
                    "Allowed · polling",
                    "Denied",
                    "Unspecified",
                    "unavailable",
                    "Allowed",
                    "no answer from Windows",
                ]
                .into_iter()
                .find(|s| rest.starts_with(s));
                if let Some(state) = state {
                    if self.notification.is_none_or(|(at, _)| stamp >= at) {
                        self.notification = Some((stamp, state));
                    }
                }
            }
            let idx = ISSUES
                .iter()
                .position(|(prefix, ..)| msg.starts_with(prefix))
                .or(error.then_some(ISSUES.len()));
            if let Some(i) = idx {
                let entry = self.issues.entry(i).or_insert((0, stamp));
                entry.0 += 1;
                entry.1 = entry.1.max(stamp);
            }
        }
    }
    fn read() -> Self {
        let mut report = Self {
            provider_key: pixo_ai::keys::has_key(),
            hub: pixo_power::hub_available(),
            error_log: paths::data("error.log").is_file(),
            app_log: paths::data("app.log").is_file(),
            ..Default::default()
        };
        for name in ["app.log.old", "app.log", "error.log.old", "error.log"] {
            let mut bytes = vec![];
            match std::fs::File::open(paths::data(name))
                .and_then(|f| f.take(1024 * 1024).read_to_end(&mut bytes))
            {
                Ok(_) => report.parse(&String::from_utf8_lossy(&bytes), name.starts_with("error")),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => report.unreadable += 1,
            }
        }
        report
    }
    fn rows(&self, s: &Settings, taken: bool, scale: f32) -> Vec<(String, String)> {
        use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CMONITORS};
        let mut rows = vec![];
        let mut add = |a: &str, b: &str| rows.push((a.to_owned(), b.to_owned()));
        add(
            "Retained logs",
            &format!(
                "{} entries · {} unreadable logs",
                self.events, self.unreadable
            ),
        );
        if self.issues.is_empty() {
            add(
                "No recognized issues",
                "Only known events in retained logs are summarized.",
            );
        }
        let mut sorted = self.issues.iter().collect::<Vec<_>>();
        sorted.sort_by_key(|(_, (_, ts))| std::cmp::Reverse(*ts));
        for (&id, &(count, last)) in sorted {
            let (_, title, next) = ISSUES.get(id).copied().unwrap_or((
                "",
                "Other application error",
                "Review the local error log. Raw details stay private.",
            ));
            add(
                &format!("{title} ×{count}  ·  {}", time::iso_utc(last)),
                next,
            );
        }
        let enabled = |b| if b { "Enabled" } else { "Disabled" };
        add(
            "BatteryHub",
            if self.hub { "Installed" } else { "Unavailable" },
        );
        add("Notifications", enabled(s.notification_alerts));
        let [reads, toasts, badges] = pixo_notify::notify::delivery::summary();
        add("Windows notification checks", &reads);
        add("Discord notifications", &toasts);
        add("Discord DM checks", &badges);
        if let Some((when, status)) = self.notification {
            add(
                "Last recorded notification status",
                &format!("{status} · {}", time::iso_utc(when)),
            );
        }
        add(
            "Assistant",
            if !s.ai_chat {
                "Disabled"
            } else if self.provider_key {
                "Provider key saved"
            } else {
                "No key saved for this provider"
            },
        );
        add("PC actions", enabled(s.ai_tools));
        add("Web search", enabled(s.ai_web));
        add("Whole-PC indexing preference", enabled(s.search_whole_pc));
        add(
            "Search shortcut",
            if taken {
                "Conflict"
            } else if s.search_hotkey == "off" {
                "Off"
            } else {
                "Enabled"
            },
        );
        add(
            "Displays",
            &format!(
                "{} connected · {:.0}% scale",
                unsafe { GetSystemMetrics(SM_CMONITORS) },
                scale * 100.
            ),
        );
        add("Face sounds", enabled(s.face_sounds));
        add("Interface sounds", enabled(s.ui_sounds));
        add("Typing sounds", enabled(s.typing_sounds));
        rows
    }
}
#[derive(Default)]
pub(super) struct Diagnostics {
    pending: Option<Receiver<Snapshot>>,
    data: Option<Snapshot>,
    status: &'static str,
}
impl Diagnostics {
    fn refresh(&mut self) {
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.status = "";
        let _ = std::thread::Builder::new()
            .name("diagnostic-summary".into())
            .spawn(move || {
                let _ = tx.send(Snapshot::read());
            });
    }
    pub(super) fn draw(&mut self, form: &mut Form, s: &Settings, taken: bool) {
        if self.pending.is_none() && self.data.is_none() && self.status.is_empty() {
            self.refresh();
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(snapshot) => {
                    self.data = Some(snapshot);
                    self.pending = None;
                }
                Err(TryRecvError::Empty) => {
                    form.info("Checking local logs", "Reading recent events…");
                    form.ui.wake_in(0.08);
                    return;
                }
                Err(_) => {
                    self.status = "Unable to read logs";
                    self.pending = None;
                }
            }
        }
        if form.action(
            "Diagnostic report",
            "Local summary with private details omitted",
            "Refresh",
        ) {
            self.refresh();
            form.ui.animate();
            return;
        }
        let Some(data) = &self.data else {
            form.info("Diagnostics", self.status);
            return;
        };
        let rows = data.rows(s, taken, form.ui.cv.scale());
        let report = || {
            let mut text = format!(
                "Pixo {} · {} · UTC\r\n",
                env!("CARGO_PKG_VERSION"),
                time::iso_utc(time::now_unix())
            );
            for (name, body) in &rows {
                text += &format!("\r\n{name}\r\n{body}\r\n");
            }
            text
        };
        if form.action(
            "Copy summary",
            "Excludes raw log text and personal information",
            "Copy",
        ) {
            self.status = if pixo_ui::win::set_clipboard_text(&report()) {
                "Copied"
            } else {
                "Clipboard unavailable"
            };
        }
        if form.action(
            "Export summary",
            "Save and open diagnostics.txt locally",
            "Save and open",
        ) {
            self.status = if !pixo_core::store::write_text("diagnostics.txt", &report()) {
                "Save failed"
            } else if std::process::Command::new("notepad.exe")
                .arg(paths::data("diagnostics.txt"))
                .spawn()
                .is_ok()
            {
                "Saved"
            } else {
                "Saved in application data"
            };
        }
        if !self.status.is_empty() {
            form.info("Report status", self.status);
        }
        for (exists, name, file) in [
            (data.app_log, "Application log", "app.log"),
            (data.error_log, "Error log", "error.log"),
        ] {
            if exists
                && form.action(
                    name,
                    "Raw local details may contain private data",
                    "Open log",
                )
            {
                if std::process::Command::new("notepad.exe")
                    .arg(paths::data(file))
                    .spawn()
                    .is_err()
                {
                    self.status = "Unable to open log";
                }
            }
        }
        for (name, body) in rows {
            form.info(&name, &body);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn summaries_count_repeats_without_private_text() {
        let mut s = Snapshot::default();
        s.parse("2026-12-01 10:11:12Z sounds: no output C:\\private\n2026-12-01 11:00:00Z sounds: no output private\n2026-12-01 12:00:00Z notifications: Allowed · polling private",false);
        s.parse("2026-12-01 10:11:12Z private", true);
        assert_eq!(s.events, 4);
        assert_eq!(s.issues[&0].0, 2);
        assert_eq!(
            s.issues[&0].1,
            time::parse_iso("2026-12-01 11:00:00Z").unwrap()
        );
        assert_eq!(s.notification.unwrap().1, "Allowed · polling");
        let rows = s.rows(&Settings::default(), false, 1.);
        assert!(rows.iter().all(|(n, b)| !n.contains("C:\\private")
            && !b.contains("C:\\private")
            && !b.contains("polling private")));
    }
}
