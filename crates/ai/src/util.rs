//! Small shared pieces: hashing, base64, accent folding, calendar days, text cutting.

use pixo_core::time::{self, LocalTime};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use windows::Win32::Globalization::{GetStringTypeW, NormalizeString, NormalizationD, C3_NONSPACING, CT_CTYPE3};
use windows::Win32::Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE};

/// A compiled pattern, built once where it's used. `rx!(pattern)` ignores case; `rx!(pattern, "ims")` names its
/// options (`""`: case matters).
macro_rules! rx {
    ($p:expr) => {
        rx!($p, "i")
    };
    ($p:expr, $flags:expr) => {{
        static R: std::sync::LazyLock<$crate::rx::Rx> = std::sync::LazyLock::new(|| {
            let pattern: &str = &$p;
            let rx = $crate::rx::Rx::with(pattern, $flags);
            debug_assert!(rx.ok, "pattern doesn't read: {pattern}");
            rx
        });
        &*R
    }};
}
pub(crate) use rx;

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// SHA-256 (Windows' own). Instant for small data. All zeros if Windows refuses (it never does).
pub(crate) fn sha256(data: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    let _ = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) };
    out
}

pub(crate) fn hex_upper(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect()
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub(crate) fn base64(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = (chunk[0] as u32) << 16 | (*chunk.get(1).unwrap_or(&0) as u32) << 8 | *chunk.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            out.push(if k <= chunk.len() { B64[(n >> (18 - 6 * k)) as usize & 63] as char } else { '=' });
        }
    }
    out
}

/// `None`: not base64 (spaces and line breaks inside are fine, the URL-safe alphabet too).
pub(crate) fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\r' | b'\n' | b' ' | b'\t' => continue,
            _ => return None,
        };
        acc = acc << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

// ───────────────────────────── text ─────────────────────────────

/// The first `n` characters (all of it when shorter).
pub(crate) fn cut(s: &str, n: usize) -> &str {
    s.char_indices().nth(n).map_or(s, |(i, _)| &s[..i])
}

pub(crate) fn len(s: &str) -> usize {
    s.chars().count()
}

/// `s`, or its first `n` characters and then `tail`, when it's longer than `n`.
pub(crate) fn cut_with(s: &str, n: usize, tail: &str) -> String {
    if len(s) > n {
        format!("{}{tail}", cut(s, n))
    } else {
        s.to_string()
    }
}

static FOLDS: [AtomicU16; 65536] = [const { AtomicU16::new(0) }; 65536];

/// Lower case, accents gone, one character for one character ("Résumé" → "resume").
pub(crate) fn fold_char(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    let code = c as u32;
    if code > 0xFFFF {
        return c;
    }
    let known = FOLDS[code as usize].load(Ordering::Relaxed);
    if known != 0 {
        return char::from_u32(known as u32).unwrap_or(c);
    }
    let lower = c.to_lowercase().next().filter(|l| (*l as u32) <= 0xFFFF).unwrap_or(c);
    let folded = base_of(lower).unwrap_or(lower);
    FOLDS[code as usize].store(folded as u16, Ordering::Relaxed);
    folded
}

fn base_of(c: char) -> Option<char> {
    let src = [c as u16];
    let mut out = [0u16; 8];
    let n = unsafe { NormalizeString(NormalizationD, &src, Some(&mut out)) };
    if n <= 0 {
        return None;
    }
    let first = char::from_u32(out[0] as u32)?;
    let mut kind = 0u16;
    unsafe { GetStringTypeW(CT_CTYPE3, &out[..1], &mut kind) }.ok()?;
    (kind & C3_NONSPACING as u16 == 0).then_some(first)
}

pub(crate) fn fold(s: &str) -> String {
    s.chars().map(fold_char).collect()
}

// ───────────────────────────── days and clocks ─────────────────────────────

/// A calendar day: days since 1970-01-01.
pub(crate) fn days_from_civil(y: i32, m: u32, d: u32) -> i32 {
    let y = if m <= 2 { y - 1 } else { y } as i64;
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    (era * 146097 + doe - 719468) as i32
}

pub(crate) fn civil_from_days(days: i32) -> (i32, u32, u32) {
    let z = days as i64 + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    ((yoe + era * 400 + if m <= 2 { 1 } else { 0 }) as i32, m, d)
}

/// 0 Sunday … 6 Saturday.
pub(crate) fn weekday(days: i32) -> u32 {
    (days as i64 + 4).rem_euclid(7) as u32
}

pub(crate) fn day_of(t: &LocalTime) -> i32 {
    days_from_civil(t.year, t.month, t.day)
}

/// Today on this PC's calendar.
pub(crate) fn today() -> i32 {
    day_of(&time::local_now())
}

/// The local calendar day a moment falls on.
pub(crate) fn local_day(unix: i64) -> i32 {
    day_of(&time::local_from_unix(unix))
}

/// Local midnight at the start of `day`, as unix seconds.
pub(crate) fn day_start(day: i32) -> i64 {
    let (year, month, day) = civil_from_days(day);
    time::unix_from_local(&LocalTime { year, month, day, ..Default::default() })
}

pub(crate) fn ymd(day: i32) -> String {
    let (y, m, d) = civil_from_days(day);
    format!("{y:04}-{m:02}-{d:02}")
}

pub(crate) fn parse_ymd(text: &str) -> Option<i32> {
    let mut p = text.get(..10)?.split('-');
    let (y, m, d) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse().ok()?);
    ((1..=12).contains(&m) && (1..=31).contains(&d)).then(|| days_from_civil(y, m, d))
}

/// How C# wrote a local `DateTime`: `2026-11-22T17:47:00.0000000+01:00`.
pub(crate) fn iso_local(unix: i64) -> String {
    let t = time::local_from_unix(unix);
    let as_utc = days_from_civil(t.year, t.month, t.day) as i64 * 86400 + (t.hour * 3600 + t.minute * 60 + t.second) as i64;
    let offset = (as_utc - unix) / 60;
    let sign = if offset < 0 { '-' } else { '+' };
    format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.0000000{sign}{:02}:{:02}", t.year, t.month, t.day, t.hour, t.minute, t.second, offset.abs() / 60, offset.abs() % 60)
}

/// The local day in a date C# wrote (any of its forms). `None`: not a date.
pub(crate) fn day_from_iso(text: &str) -> Option<i32> {
    // a bare date-time is already local: its own day; one with Z or an offset is a moment
    let bare = text.len() >= 10 && !text.ends_with('Z') && !text[10..].contains(['+', '-']);
    if bare {
        return parse_ymd(text);
    }
    time::parse_iso(text).map(local_day)
}

pub(crate) fn hhmm(t: &LocalTime) -> String {
    format!("{:02}:{:02}", t.hour, t.minute)
}

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

pub(crate) fn month_name(month: u32) -> &'static str {
    MONTHS[(month.clamp(1, 12) - 1) as usize]
}

/// The clock in California (where Google's free allowance turns over): unix seconds shifted so that reading them
/// as UTC gives the Pacific wall clock. US rule: summer time from the second Sunday of March 02:00 to the first
/// Sunday of November 02:00.
pub(crate) fn pacific_shift(unix: i64) -> i64 {
    let (year, _, _) = civil_from_days(unix.div_euclid(86400) as i32);
    let nth_sunday = |month: u32, n: i32| {
        let first = days_from_civil(year, month, 1);
        first + (7 - weekday(first) as i32) % 7 + 7 * (n - 1)
    };
    let starts = nth_sunday(3, 2) as i64 * 86400 + 10 * 3600; // 02:00 PST = 10:00 UTC
    let ends = nth_sunday(11, 1) as i64 * 86400 + 9 * 3600; // 02:00 PDT = 09:00 UTC
    if unix >= starts && unix < ends {
        -7 * 3600
    } else {
        -8 * 3600
    }
}

/// The Pacific calendar date now, `yyyy-MM-dd`.
pub(crate) fn pacific_date(unix: i64) -> String {
    ymd((unix + pacific_shift(unix)).div_euclid(86400) as i32)
}

/// The next Pacific midnight after `unix`, as unix seconds.
pub(crate) fn pacific_midnight_after(unix: i64) -> i64 {
    let shift = pacific_shift(unix);
    let next = ((unix + shift).div_euclid(86400) + 1) * 86400;
    // (the shift at that midnight, in case the clocks change before it)
    next - pacific_shift(next - shift)
}

#[cfg(test)]
pub(crate) mod testing {
    use std::path::PathBuf;
    use std::sync::{Mutex, MutexGuard, Once};

    static ONE: Mutex<()> = Mutex::new(());
    static SET: Once = Once::new();

    /// Points Pixo's data folder at an empty test folder (never the real one) and gives the tests that write files
    /// one turn at a time.
    pub(crate) fn data() -> (MutexGuard<'static, ()>, PathBuf) {
        let guard = super::lock(&ONE);
        SET.call_once(|| {
            // (always a folder of its own, inside the one named by PIXO_DATA when there is one: it is emptied first)
            let base = std::env::var_os("PIXO_DATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
            let dir = base.join(format!("pixo-ai-test-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let _ = std::fs::create_dir_all(&dir);
            std::env::set_var("PIXO_DATA", &dir);
        });
        (guard, pixo_core::paths::data_dir().to_path_buf())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_and_base64() {
        assert_eq!(hex_upper(&sha256(b"abc")), "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD");
        for sample in [&b""[..], b"f", b"fo", b"foo", b"foob", b"\x00\xff\x10binary"] {
            assert_eq!(base64_decode(&base64(sample)).as_deref(), Some(sample));
        }
        assert_eq!(base64(b"foob"), "Zm9vYg==");
        assert_eq!(base64_decode("Zm9v\r\nYg"), Some(b"foob".to_vec()));
        assert_eq!(base64_decode("a b!"), None);
    }

    #[test]
    fn folds_and_cuts() {
        assert_eq!(fold("Résumé ÇA"), "resume ca");
        assert_eq!(cut("héllo", 2), "hé");
        assert_eq!(cut_with("abcdef", 3, "…"), "abc…");
        assert_eq!(cut_with("abc", 3, "…"), "abc");
    }

    #[test]
    fn days() {
        let d = days_from_civil(2026, 12, 19);
        assert_eq!(civil_from_days(d), (2026, 12, 19));
        assert_eq!(weekday(d), 6);
        assert_eq!(weekday(0), 4);
        assert_eq!(ymd(d), "2026-12-19");
        assert_eq!(parse_ymd("2026-12-19T00:00:00"), Some(d));
        assert_eq!(day_from_iso("2026-12-19T00:00:00"), Some(d));
        assert_eq!(pixo_core::time::parse_iso(&iso_local(1_800_000_000)), Some(1_800_000_000));
    }

    #[test]
    fn pacific() {
        // 2026-07-01 12:00 UTC is 05:00 in California (summer), 2026-12-19 12:00 UTC is 04:00 (winter)
        let summer = days_from_civil(2026, 7, 1) as i64 * 86400 + 12 * 3600;
        let winter = days_from_civil(2026, 12, 19) as i64 * 86400 + 12 * 3600;
        assert_eq!(pacific_shift(summer), -7 * 3600);
        assert_eq!(pacific_shift(winter), -8 * 3600);
        assert_eq!(pacific_date(winter - 5 * 3600), "2026-12-18");
        assert_eq!(pacific_midnight_after(winter), days_from_civil(2026, 12, 20) as i64 * 86400 + 8 * 3600);
        assert_eq!(pacific_midnight_after(summer), days_from_civil(2026, 7, 2) as i64 * 86400 + 7 * 3600);
    }
}

/// A JSON value as text, the way C#'s `node?.ToString() ?? ""` gave it: a string as it is, nothing for null or a
/// missing value, anything else as its JSON.
pub(crate) fn text_of(v: Option<&serde_json::Value>) -> String {
    match v {
        None | Some(serde_json::Value::Null) => String::new(),
        Some(serde_json::Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

/// `text_of` for a field of an object.
pub(crate) fn field(v: &serde_json::Value, key: &str) -> String {
    text_of(v.get(key))
}
