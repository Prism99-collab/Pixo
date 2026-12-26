//! How readings are written: sizes, speeds, times, temperatures. A value that isn't known is "–", never 0.

use pixo_core::loc;

pub const DASH: &str = "–";

/// A number with as many decimals as its size needs: 3.42, 34.2, 342.
fn short(v: f64) -> String {
    if v < 9.95 {
        format!("{v:.1}")
    } else {
        format!("{v:.0}")
    }
}

/// Bytes as a number and its unit: 847_000 → ("827", "KB"). Units go by 1024, as Task Manager's do.
pub fn bytes(n: f64) -> (String, &'static str) {
    let n = n.max(0.0);
    const K: f64 = 1024.0;
    if n < K {
        (format!("{n:.0}"), "B")
    } else if n < K * K {
        (format!("{:.0}", n / K), "KB")
    } else if n < K * K * K {
        (short(n / K / K), "MB")
    } else if n < K * K * K * K {
        (short(n / K / K / K), "GB")
    } else {
        (format!("{:.2}", n / K / K / K / K), "TB")
    }
}

pub fn bytes_text(n: f64) -> String {
    let (v, u) = bytes(n);
    format!("{v} {u}")
}

/// A speed: bytes per second → ("1.2", "MB/s").
pub fn speed(bps: f64) -> (String, String) {
    let (v, u) = bytes(bps);
    (v, format!("{u}/s"))
}

pub fn speed_text(bps: f64) -> String {
    let (v, u) = speed(bps);
    format!("{v} {u}")
}

/// Gigabytes with one decimal: "10.9".
pub fn gb(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1073741824.0)
}

/// "10.9 of 15.8 GB" (drives over 100 GB lose the decimal).
pub fn of_gb(used: u64, total: u64) -> String {
    let g = |b: u64| b as f64 / 1073741824.0;
    if g(total) >= 100.0 {
        loc::fmt("{0:0} of {1:0} GB", &[&g(used), &g(total)])
    } else {
        loc::fmt("{0:0.0} of {1:0.0} GB", &[&g(used), &g(total)])
    }
}

/// A share 0–100 from two sizes; `None` when the whole isn't known.
pub fn percent(part: u64, whole: u64) -> Option<f32> {
    (whole > 0).then(|| (part as f64 * 100.0 / whole as f64).clamp(0.0, 100.0) as f32)
}

/// "48 min", "2 h 10 min", "3 d 4 h".
pub fn duration(seconds: u64) -> String {
    let (d, h, m) = (seconds / 86400, seconds % 86400 / 3600, seconds % 3600 / 60);
    if d > 0 {
        loc::fmt("{0} d {1} h", &[&d, &h])
    } else if h > 0 {
        loc::fmt("{0} h {1} min", &[&h, &m])
    } else {
        loc::fmt("{0} min", &[&m.max(1)])
    }
}

/// A temperature as shown: "52°", in °F when the user chose it (colours still go by °C).
pub fn deg(celsius: f32, fahrenheit: bool) -> String {
    format!("{:.0}°", if fahrenheit { celsius * 9.0 / 5.0 + 32.0 } else { celsius })
}

/// With its unit: "52 °C".
pub fn deg_unit(celsius: f32, fahrenheit: bool) -> String {
    format!("{:.0} {}", if fahrenheit { celsius * 9.0 / 5.0 + 32.0 } else { celsius }, if fahrenheit { "°F" } else { "°C" })
}

/// The clock: 3420 MHz → "3.42".
pub fn ghz(mhz: f32) -> String {
    format!("{:.2}", mhz / 1000.0)
}

/// An app's memory: "812 MB", "1.4 GB".
pub fn app_memory(bytes: u64) -> String {
    if bytes == 0 { return DASH.into(); }
    if bytes < 1 << 20 { return "<1 MB".into(); }
    let mb = bytes >> 20;
    if mb >= 1024 {
        format!("{:.1} GB", mb as f64 / 1024.0)
    } else {
        format!("{mb} MB")
    }
}

/// How hard a part works, for its colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Calm,
    Warm,
    Hot,
}

/// A load 0–100: warm from 75, hot from 90.
pub fn load_level(v: f32) -> Level {
    heat_level(v, 75.0, 90.0)
}

pub fn heat_level(v: f32, warm: f32, hot: f32) -> Level {
    if v >= hot {
        Level::Hot
    } else if v >= warm {
        Level::Warm
    } else {
        Level::Calm
    }
}

/// When a logged warning happened: "Today 14:32", "Yesterday 09:05", "12 Dec 18:40". `now`: unix seconds.
pub fn when(iso: &str, now: i64) -> String {
    let Some(at) = pixo_core::time::parse_iso(iso) else { return String::new() };
    let (t, n) = (pixo_core::time::local_from_unix(at), pixo_core::time::local_from_unix(now));
    let clock = format!("{:02}:{:02}", t.hour, t.minute);
    let y = pixo_core::time::local_from_unix(now - 86400);
    if (t.year, t.month, t.day) == (n.year, n.month, n.day) {
        format!("{} {clock}", loc::t("Today"))
    } else if (t.year, t.month, t.day) == (y.year, y.month, y.day) {
        format!("{} {clock}", loc::t("Yesterday"))
    } else {
        const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        format!("{} {} {clock}", t.day, loc::t(MONTHS[(t.month.clamp(1, 12) - 1) as usize]))
    }
}

/// A warning's line moved by `steps`, kept in its range (loads 50–100 %, temperatures 60–105 °C).
pub fn move_line(value: f64, steps: f64, temperature: bool) -> f64 {
    let (min, max) = if temperature { (60.0, 105.0) } else { (50.0, 100.0) };
    (value + steps).round().clamp(min, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_speeds() {
        assert_eq!(bytes(0.0), ("0".into(), "B"));
        assert_eq!(bytes(-5.0), ("0".into(), "B"));
        assert_eq!(bytes(847_000.0), ("827".into(), "KB"));
        assert_eq!(bytes(1.5 * 1048576.0), ("1.5".into(), "MB"));
        assert_eq!(bytes(34.6 * 1048576.0), ("35".into(), "MB"));
        assert_eq!(bytes(2.0 * 1073741824.0), ("2.0".into(), "GB"));
        assert_eq!(speed(1024.0), ("1".into(), "KB/s".into()));
        assert_eq!(gb(16 * 1073741824), "16.0");
        assert_eq!(app_memory(812 << 20), "812 MB");
        assert_eq!(app_memory(1434 << 20), "1.4 GB");
    }

    #[test]
    fn shares_need_a_whole() {
        assert_eq!(percent(1, 0), None);
        assert_eq!(percent(1, 4), Some(25.0));
        assert_eq!(percent(9, 4), Some(100.0));
    }

    #[test]
    fn times_and_heat() {
        assert_eq!(duration(20), "1 min");
        assert_eq!(duration(48 * 60), "48 min");
        assert_eq!(duration(2 * 3600 + 10 * 60), "2 h 10 min");
        assert_eq!(duration(3 * 86400 + 4 * 3600 + 59), "3 d 4 h");
        assert_eq!(deg(52.4, false), "52°");
        assert_eq!(deg(100.0, true), "212°");
        assert_eq!(deg_unit(52.4, false), "52 °C");
        assert_eq!(ghz(3420.0), "3.42");
        assert_eq!(load_level(74.9), Level::Calm);
        assert_eq!(load_level(75.0), Level::Warm);
        assert_eq!(load_level(96.0), Level::Hot);
    }

    #[test]
    fn lines_stay_in_range() {
        assert_eq!(move_line(90.0, 1.0, false), 91.0);
        assert_eq!(move_line(100.0, 1.0, false), 100.0);
        assert_eq!(move_line(50.0, -5.0, false), 50.0);
        assert_eq!(move_line(104.0, 5.0, true), 105.0);
        assert_eq!(move_line(61.0, -5.0, true), 60.0);
    }

    #[test]
    fn a_bad_date_is_no_date() {
        assert_eq!(when("nonsense", 0), "");
        let now = 1_797_000_000;
        assert!(when(&pixo_core::time::iso_utc(now - 60), now).ends_with(|c: char| c.is_ascii_digit()));
    }
}
