//! A short local history of crashes and errors (`recovery.json`, the last 10): shown in Settings → Diagnostics.
//! Only a kind, a short error name, the build and how long Pixo had run are ever written: never an error's
//! message, a path, a window title or a stack trace.

use crate::lock;
use crate::notes::iso;
use pixo_core::{store, time};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Mutex;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// Pixo couldn't start.
    #[default]
    Startup,
    /// It stopped unexpectedly.
    Fatal,
    /// An error it recovered from.
    Handled,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    /// Unix seconds.
    pub at: i64,
    pub build: String,
    pub failure: Kind,
    /// A short name (letters, digits, `_`), e.g. "panic" or "AccessDenied".
    pub error: String,
    pub uptime_seconds: i64,
    /// Pixo stopped restarting itself after repeated crashes.
    pub restart_paused: bool,
    /// When it next started fine (unix seconds).
    pub reopened: Option<i64>,
}

/// The file's shape, as Pixo 2 wrote it.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Wire {
    #[serde(with = "iso")]
    at: i64,
    build: String,
    failure: u8,
    error: String,
    #[serde(default)]
    uptime_seconds: i64,
    #[serde(default)]
    restart_paused: bool,
    #[serde(default)]
    reopened: Option<String>,
}

fn valid_error(name: &str) -> bool {
    (1..=96).contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// "3.0.0": two to four numbers with dots.
fn valid_build(build: &str) -> bool {
    let parts: Vec<&str> = build.split('.').collect();
    (2..=4).contains(&parts.len()) && parts.iter().all(|p| !p.is_empty() && p.len() <= 9 && p.bytes().all(|b| b.is_ascii_digit()))
}

pub struct RecoveryHistory {
    file: PathBuf,
    gate: Mutex<()>,
}

/// How long this process has been running, in seconds.
fn uptime_seconds() -> i64 {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let (mut created, mut exit, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    if unsafe { GetProcessTimes(GetCurrentProcess(), &mut created, &mut exit, &mut kernel, &mut user) }.is_err() {
        return 0;
    }
    // (a FILETIME counts 100 ns steps from 1601)
    let started = ((u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime)) / 10_000_000) as i64 - 11_644_473_600;
    (time::now_unix() - started).max(0)
}

impl RecoveryHistory {
    /// The history in Pixo's data folder. Instant.
    pub fn local() -> RecoveryHistory {
        RecoveryHistory::new(pixo_core::paths::data_dir().to_path_buf())
    }

    /// Instant.
    pub fn new(folder: PathBuf) -> RecoveryHistory {
        RecoveryHistory { file: folder.join("recovery.json"), gate: Mutex::new(()) }
    }

    /// The last 10 events, newest first; anything in the file that isn't a well-formed entry is left out.
    /// Blocks for a short read (the file is at most 32 KB).
    pub fn read(&self) -> Vec<Entry> {
        let _g = lock(&self.gate);
        self.read_unlocked()
    }

    fn read_unlocked(&self) -> Vec<Entry> {
        if !std::fs::metadata(&self.file).is_ok_and(|m| m.len() > 0 && m.len() <= 32768) {
            return Vec::new();
        }
        // (entry by entry: one odd entry doesn't hide the others)
        let Some(raw) = std::fs::read(&self.file).ok().and_then(|b| serde_json::from_slice::<Vec<serde_json::Value>>(&b).ok()) else { return Vec::new() };
        let mut entries: Vec<Entry> = raw
            .into_iter()
            .filter_map(|v| serde_json::from_value::<Wire>(v).ok())
            .filter(|w| valid_error(&w.error) && valid_build(&w.build) && w.failure <= 2)
            .map(|w| Entry {
                at: w.at,
                build: w.build,
                failure: [Kind::Startup, Kind::Fatal, Kind::Handled][usize::from(w.failure)],
                error: w.error,
                uptime_seconds: w.uptime_seconds.max(0),
                restart_paused: w.restart_paused,
                reopened: w.reopened.as_deref().and_then(time::parse_iso),
            })
            .collect();
        entries.sort_by(|a, b| b.at.cmp(&a.at));
        entries.truncate(10);
        entries
    }

    fn save(&self, entries: &[Entry]) -> bool {
        let wire: Vec<Wire> = entries
            .iter()
            .map(|e| Wire { at: e.at, build: e.build.clone(), failure: e.failure as u8, error: e.error.clone(), uptime_seconds: e.uptime_seconds, restart_paused: e.restart_paused, reopened: e.reopened.map(time::iso_utc) })
            .collect();
        // (no backup beside it: clearing the history really clears it)
        serde_json::to_vec(&wire).is_ok_and(|json| store::write_bytes(&self.file, &json, false))
    }

    /// Notes one event. `error`: a short name for what went wrong (letters, digits and `_` only; anything else is
    /// written as "Error", nothing as "Unknown"), never a message. Blocks for a short write; never fails loudly
    /// (diagnostics must not stand in the way of a restart).
    pub fn record(&self, failure: Kind, error: &str, restart_paused: bool) {
        let error = if error.is_empty() {
            "Unknown"
        } else if valid_error(error) {
            error
        } else {
            "Error"
        };
        let entry = Entry { at: time::now_unix(), build: env!("CARGO_PKG_VERSION").to_string(), failure, error: error.to_string(), uptime_seconds: uptime_seconds(), restart_paused, reopened: None };
        let _g = lock(&self.gate);
        let mut entries = self.read_unlocked();
        entries.insert(0, entry);
        entries.truncate(10);
        let _ = self.save(&entries);
    }

    /// Pixo is up: the last crash (not a handled error) is marked as recovered from. Blocks for a short write.
    pub fn startup_succeeded(&self) {
        let _g = lock(&self.gate);
        let mut entries = self.read_unlocked();
        if let Some(last) = entries.iter_mut().find(|e| e.failure != Kind::Handled).filter(|e| e.reopened.is_none()) {
            last.reopened = Some(time::now_unix());
            let _ = self.save(&entries);
        }
    }

    /// Forgets the history. False when the file couldn't be removed. Blocks briefly.
    pub fn clear(&self) -> bool {
        let _g = lock(&self.gate);
        let mut tmp = self.file.clone().into_os_string();
        tmp.push(".tmp");
        let _ = std::fs::remove_file(tmp);
        match std::fs::remove_file(&self.file) {
            Ok(()) => true,
            Err(e) => e.kind() == std::io::ErrorKind::NotFound,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_marks_and_clears() {
        let dir = crate::test_dir("recovery");
        let h = RecoveryHistory::new(dir.clone());
        assert!(h.read().is_empty());
        h.startup_succeeded(); // (nothing to mark: no file made)
        assert!(!dir.join("recovery.json").exists());
        h.record(Kind::Fatal, "panic", true);
        h.record(Kind::Handled, "C:\\Users\\me\\secret.txt not found", false);
        h.record(Kind::Handled, "", false);
        let all = h.read();
        assert_eq!(all.iter().map(|e| (e.failure, e.error.as_str(), e.restart_paused)).collect::<Vec<_>>(), [(Kind::Handled, "Unknown", false), (Kind::Handled, "Error", false), (Kind::Fatal, "panic", true)]);
        assert!(all.iter().all(|e| e.build == env!("CARGO_PKG_VERSION") && e.uptime_seconds >= 0 && e.uptime_seconds < 86400 && e.reopened.is_none()));
        assert!(!std::fs::read_to_string(dir.join("recovery.json")).unwrap().contains("secret"));
        // the last real crash is marked once
        h.startup_succeeded();
        let marked = h.read();
        assert!(marked[2].reopened.is_some() && marked[0].reopened.is_none());
        let first = marked[2].reopened;
        h.startup_succeeded();
        assert_eq!(h.read()[2].reopened, first);
        // only ten are kept
        for _ in 0..12 {
            h.record(Kind::Startup, "E_1", false);
        }
        assert_eq!(h.read().len(), 10);
        assert!(h.clear() && h.clear() && h.read().is_empty() && !dir.join("recovery.json").exists());
    }

    #[test]
    fn reads_what_pixo_2_wrote_and_drops_what_is_odd() {
        let dir = crate::test_dir("recovery-read");
        let h = RecoveryHistory::new(dir.clone());
        let file = dir.join("recovery.json");
        std::fs::write(
            &file,
            r#"[{"At":"2026-11-20T10:00:00.1234567+00:00","Build":"2.9.0","Failure":1,"Error":"NullReferenceException","UptimeSeconds":42,"RestartPaused":false,"Reopened":"2026-11-20T10:00:05+00:00"},
                {"At":"2026-11-22T17:47:00+00:00","Build":"2.9.1","Failure":0,"Error":"IOException","UptimeSeconds":-5,"RestartPaused":true,"Reopened":null},
                {"At":"2026-11-21T00:00:00Z","Build":"2.9.1","Failure":2,"Error":"has spaces in it","UptimeSeconds":1,"RestartPaused":false},
                {"At":"2026-11-21T00:00:00Z","Build":"not a version","Failure":2,"Error":"X","UptimeSeconds":1,"RestartPaused":false},
                {"At":"2026-11-21T00:00:00Z","Build":"2.9.1","Failure":7,"Error":"X","UptimeSeconds":1,"RestartPaused":false},
                null, 5, {"At":"never"}]"#,
        )
        .unwrap();
        let all = h.read();
        assert_eq!(all.len(), 2);
        assert_eq!((all[0].at, all[0].failure, all[0].error.as_str(), all[0].uptime_seconds, all[0].restart_paused, all[0].reopened), (1_795_369_620, Kind::Startup, "IOException", 0, true, None));
        assert_eq!((all[1].build.as_str(), all[1].failure, all[1].uptime_seconds, all[1].reopened.is_some()), ("2.9.0", Kind::Fatal, 42, true));
        // too big or broken: nothing, and no panic
        std::fs::write(&file, vec![b' '; 40000]).unwrap();
        assert!(h.read().is_empty());
        std::fs::write(&file, "{{{").unwrap();
        assert!(h.read().is_empty());
        assert!(valid_build("3.0") && valid_build("3.0.0.1") && !valid_build("3") && !valid_build("3..0") && !valid_build("3.0.0.0.0") && !valid_build("v3.0"));
    }
}
