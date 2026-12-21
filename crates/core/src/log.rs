//! `app.log` and `error.log` in the data folder: short lines, kept small, never in the way.

use std::fs::OpenOptions;
use std::io::Write;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

static LOCK: Mutex<()> = Mutex::new(());
const MAX: u64 = 512 * 1024;

fn stamp() -> String {
    let s = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (d, t) = (s / 86400, s % 86400);
    // civil date from days since 1970 (UTC)
    let z = d as i64 + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{day:02} {:02}:{:02}:{:02}Z", t / 3600, t % 3600 / 60, t % 60)
}

fn append(file: &str, msg: &str) {
    let _g = LOCK.lock();
    let path = crate::paths::data(file);
    if std::fs::metadata(&path).map(|m| m.len() > MAX).unwrap_or(false) {
        let _ = std::fs::rename(&path, crate::paths::data(&format!("{file}.old")));
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{} {}", stamp(), msg);
    }
}

pub fn write(msg: &str) {
    append("app.log", msg);
}

pub fn error(msg: &str) {
    append("error.log", msg);
}

/// `log!("x {}", y)`: a line in app.log.
#[macro_export]
macro_rules! log {
    ($($a:tt)*) => { $crate::log::write(&format!($($a)*)) };
}

/// `log_err!("x {}", y)`: a line in error.log.
#[macro_export]
macro_rules! log_err {
    ($($a:tt)*) => { $crate::log::error(&format!($($a)*)) };
}

/// Avoid the normal logger lock: a panic can happen while it is held.
/// Never include the panic payload, thread name, user paths or command line.
pub fn install_panic_log() {
    let file = crate::paths::data("error.log");
    let main = std::thread::current().id();
    std::panic::set_hook(Box::new(move |info| {
        let role = if std::thread::current().id() == main { "main" } else { "worker" };
        let (source, line) = info.location().map_or(("unknown", 0), |at| {
            (at.file().rsplit(['/', '\\']).next().unwrap_or("unknown"), at.line())
        });
        if std::fs::metadata(&file).is_ok_and(|m| m.len() >= MAX) {
            return;
        }
        if let Ok(mut out) = OpenOptions::new().create(true).append(true).open(&file) {
            let _ = writeln!(out, "{} Rust panic on {role} at {source}:{line}", stamp());
        }
    }));
}
