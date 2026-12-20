//! Clock helpers without a date crate: unix seconds, the local wall clock, and the ISO-8601 text C# wrote
//! for a `DateTime` (`2026-11-22T17:47:00.1234567Z`, or with an offset, or bare = local time).

use std::time::{SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::System::SystemInformation::{GetLocalTime, GetTickCount64};
use windows::Win32::System::Time::{SystemTimeToTzSpecificLocalTime, TzSpecificLocalTimeToSystemTime};

/// A moment on the wall clock. `weekday`: 0 Sunday … 6 Saturday.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LocalTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub weekday: u32,
    pub millis: u32,
}

/// Seconds since 1970-01-01 UTC.
pub fn now_unix() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Milliseconds since Windows started (never goes back; for measuring, not for dates).
pub fn tick_ms() -> u64 {
    unsafe { GetTickCount64() }
}

/// The wall clock now, in the PC's time zone.
pub fn local_now() -> LocalTime {
    from_systemtime(&unsafe { GetLocalTime() })
}

/// The wall clock at `unix`, in the PC's time zone (daylight saving as it was on that day).
pub fn local_from_unix(unix: i64) -> LocalTime {
    let utc = to_systemtime(unix);
    let mut local = SYSTEMTIME::default();
    match unsafe { SystemTimeToTzSpecificLocalTime(None, &utc, &mut local) } {
        Ok(()) => from_systemtime(&local),
        Err(_) => from_systemtime(&utc),
    }
}

/// The unix time of a wall-clock moment in the PC's time zone.
pub fn unix_from_local(t: &LocalTime) -> i64 {
    let local = SYSTEMTIME {
        wYear: t.year as u16,
        wMonth: t.month as u16,
        wDay: t.day as u16,
        wHour: t.hour as u16,
        wMinute: t.minute as u16,
        wSecond: t.second as u16,
        ..Default::default()
    };
    let mut utc = SYSTEMTIME::default();
    let s = match unsafe { TzSpecificLocalTimeToSystemTime(None, &local, &mut utc) } {
        Ok(()) => &utc,
        Err(_) => &local,
    };
    unix_from_civil(s.wYear as i64, s.wMonth as i64, s.wDay as i64, s.wHour as i64, s.wMinute as i64, s.wSecond as i64)
}

/// `2026-11-22T17:47:00Z`
pub fn iso_utc(unix: i64) -> String {
    let (y, mo, d, h, mi, s, _) = civil_from_unix(unix);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

/// Reads `2026-11-22T17:47:00`, with any fraction, then `Z`, `+01:00`, `-0500` or nothing (local time). A date
/// alone is midnight. Fractions of a second are dropped. `None`: not a date.
pub fn parse_iso(text: &str) -> Option<i64> {
    let b = text.trim().as_bytes();
    let num = |from: usize, len: usize| -> Option<i64> {
        let part = b.get(from..from + len)?;
        if !part.iter().all(u8::is_ascii_digit) {
            return None;
        }
        std::str::from_utf8(part).ok()?.parse().ok()
    };
    let (y, mo, d) = (num(0, 4)?, num(5, 2)?, num(8, 2)?);
    if b.get(4) != Some(&b'-') || b.get(7) != Some(&b'-') || !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
        return None;
    }
    let (mut h, mut mi, mut s, mut at) = (0, 0, 0, 10);
    if b.len() > 10 {
        if !matches!(b[10], b'T' | b't' | b' ') || b.get(13) != Some(&b':') {
            return None;
        }
        (h, mi, at) = (num(11, 2)?, num(14, 2)?, 16);
        if b.get(16) == Some(&b':') {
            (s, at) = (num(17, 2)?, 19);
        }
        if b.get(at) == Some(&b'.') {
            at += 1;
            while b.get(at).is_some_and(u8::is_ascii_digit) {
                at += 1;
            }
        }
        if h > 23 || mi > 59 || s > 60 {
            return None;
        }
    }
    let zone = &b[at..];
    let offset = match zone.first() {
        None => {
            let local = LocalTime { year: y as i32, month: mo as u32, day: d as u32, hour: h as u32, minute: mi as u32, second: s as u32, ..Default::default() };
            return Some(unix_from_local(&local));
        }
        Some(b'Z' | b'z') if zone.len() == 1 => 0,
        Some(sign @ (b'+' | b'-')) => {
            let (zh, zm) = match zone.len() {
                3 => (num(at + 1, 2)?, 0),
                5 => (num(at + 1, 2)?, num(at + 3, 2)?),
                6 if zone[3] == b':' => (num(at + 1, 2)?, num(at + 4, 2)?),
                _ => return None,
            };
            (zh * 3600 + zm * 60) * if *sign == b'-' { -1 } else { 1 }
        }
        _ => return None,
    };
    Some(unix_from_civil(y, mo, d, h, mi, s) - offset)
}

fn from_systemtime(s: &SYSTEMTIME) -> LocalTime {
    LocalTime {
        year: s.wYear as i32,
        month: s.wMonth as u32,
        day: s.wDay as u32,
        hour: s.wHour as u32,
        minute: s.wMinute as u32,
        second: s.wSecond as u32,
        weekday: s.wDayOfWeek as u32,
        millis: s.wMilliseconds as u32,
    }
}

fn to_systemtime(unix: i64) -> SYSTEMTIME {
    let (y, mo, d, h, mi, s, wd) = civil_from_unix(unix);
    SYSTEMTIME { wYear: y as u16, wMonth: mo as u16, wDayOfWeek: wd as u16, wDay: d as u16, wHour: h as u16, wMinute: mi as u16, wSecond: s as u16, wMilliseconds: 0 }
}

/// (year, month, day, hour, minute, second, weekday 0 = Sunday) in UTC.
fn civil_from_unix(unix: i64) -> (i64, i64, i64, i64, i64, i64, i64) {
    let (days, t) = (unix.div_euclid(86400), unix.rem_euclid(86400));
    let z = days + 719468;
    let (era, doe) = (z.div_euclid(146097), z.rem_euclid(146097));
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d, t / 3600, t % 3600 / 60, t % 60, (days + 4).rem_euclid(7))
}

fn unix_from_civil(y: i64, m: i64, d: i64, h: i64, mi: i64, s: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let (era, yoe) = (y.div_euclid(400), y.rem_euclid(400));
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    (era * 146097 + doe - 719468) * 86400 + h * 3600 + mi * 60 + s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_round_trip() {
        assert_eq!(iso_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso_utc(1_795_369_620), "2026-11-22T17:47:00Z");
        assert_eq!(parse_iso("2026-11-22T17:47:00Z"), Some(1_795_369_620));
        for unix in [0, 1, 951_782_400, 1_709_251_199, 1_795_369_620, 4_102_444_800, -86_401] {
            assert_eq!(parse_iso(&iso_utc(unix)), Some(unix), "{unix}");
        }
    }

    #[test]
    fn parses_what_csharp_wrote() {
        let t = 1_795_369_620;
        assert_eq!(parse_iso("2026-11-22T17:47:00.1234567Z"), Some(t));
        assert_eq!(parse_iso("2026-11-22T18:47:00.1234567+01:00"), Some(t));
        assert_eq!(parse_iso("2026-11-22T12:47:00-05:00"), Some(t));
        assert_eq!(parse_iso("2026-11-22T12:47:00-0500"), Some(t));
        assert_eq!(parse_iso(" 2026-11-22T17:47Z "), Some(t));
        assert_eq!(parse_iso("2026-11-22"), parse_iso("2026-11-22T00:00:00"));
    }

    #[test]
    fn rejects_what_is_not_a_date() {
        for bad in ["", "yesterday", "2026-13-01T00:00:00Z", "2026-11-22T25:00:00Z", "2026-11-22T17:47:00X", "2026/11/22", "2026-11-22T17:47:00+1", "٢٠٢٦-11-22"] {
            assert_eq!(parse_iso(bad), None, "{bad}");
        }
    }

    #[test]
    fn local_clock_agrees_with_itself() {
        let now = now_unix();
        let local = local_from_unix(now);
        // (the hour that happens twice when the clocks go back can come out an hour off)
        assert!((unix_from_local(&local) - now).abs() % 3600 == 0 && (unix_from_local(&local) - now).abs() <= 3600);
        // bare text is local time
        let text = format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", local.year, local.month, local.day, local.hour, local.minute, local.second);
        assert_eq!(parse_iso(&text), Some(unix_from_local(&local)));
        assert_eq!(civil_from_unix(1_795_369_620).6, 0); // a Sunday
        assert!(tick_ms() > 0 && local_now().year >= 2025);
    }
}
