//! Dates the way the search reasons about them: a moment on the wall clock ("tomorrow at 9"), with no time zone
//! until it's handed out; and Windows' own wording of a date or a time in the user's language.

use pixo_core::time::LocalTime;
use windows::core::PCWSTR;
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Globalization::{
    GetDateFormatEx, GetLocaleInfoEx, GetTimeFormatEx, DATE_LONGDATE, ENUM_DATE_FORMATS_FLAGS, LOCALE_SDECIMAL, LOCALE_SGROUPING, LOCALE_SSHORTTIME, LOCALE_STHOUSAND, TIME_FORMAT_FLAGS,
};

/// Days since 1970-01-01 of a calendar date (any month count is brought into range first).
pub(crate) fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = y + (m - 1).div_euclid(12);
    let m = (m - 1).rem_euclid(12) + 1;
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

pub(crate) fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + if m <= 2 { 1 } else { 0 }, m, d)
}

pub(crate) fn is_leap(y: i64) -> bool {
    y % 4 == 0 && (y % 100 != 0 || y % 400 == 0)
}

pub(crate) fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        2 if is_leap(y) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// A moment on the wall clock, as seconds since 1970-01-01 00:00 on that same clock (no zone, no daylight saving:
/// adding a day is always the same time tomorrow, which is what "tomorrow at 9" means).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Wall(pub i64);

impl Wall {
    pub(crate) fn ymd(y: i64, m: i64, d: i64) -> Wall {
        Wall(days_from_civil(y, m, d) * 86400)
    }

    pub(crate) fn from_local(t: &LocalTime) -> Wall {
        Wall(days_from_civil(t.year as i64, t.month as i64, t.day as i64) * 86400 + t.hour as i64 * 3600 + t.minute as i64 * 60 + t.second as i64)
    }

    pub(crate) fn to_local(self) -> LocalTime {
        let (y, m, d) = self.civil();
        let s = self.0.rem_euclid(86400);
        LocalTime { year: y as i32, month: m as u32, day: d as u32, hour: (s / 3600) as u32, minute: (s % 3600 / 60) as u32, second: (s % 60) as u32, weekday: self.weekday() as u32, millis: 0 }
    }

    /// The moment this is on this PC's clock, as unix seconds.
    pub(crate) fn to_unix(self) -> i64 {
        pixo_core::time::unix_from_local(&self.to_local())
    }

    pub(crate) fn from_unix(unix: i64) -> Wall {
        Wall::from_local(&pixo_core::time::local_from_unix(unix))
    }

    pub(crate) fn days(self) -> i64 {
        self.0.div_euclid(86400)
    }

    pub(crate) fn civil(self) -> (i64, i64, i64) {
        civil_from_days(self.days())
    }

    pub(crate) fn year(self) -> i64 {
        self.civil().0
    }

    #[cfg(test)]
    pub(crate) fn month(self) -> i64 {
        self.civil().1
    }

    /// Midnight of the same day.
    pub(crate) fn date(self) -> Wall {
        Wall(self.days() * 86400)
    }

    /// 0 Sunday … 6 Saturday.
    pub(crate) fn weekday(self) -> i64 {
        (self.days() + 4).rem_euclid(7)
    }

    pub(crate) fn add_secs(self, s: i64) -> Wall {
        Wall(self.0.saturating_add(s))
    }

    pub(crate) fn add_days(self, d: i64) -> Wall {
        self.add_secs(d.saturating_mul(86400))
    }

    /// The same day so many months on (the 31st becomes the month's last day, as .NET's `AddMonths` does).
    pub(crate) fn add_months(self, n: i64) -> Wall {
        let (y, m, d) = self.civil();
        let months = y * 12 + (m - 1) + n;
        let (y2, m2) = (months.div_euclid(12), months.rem_euclid(12) + 1);
        Wall(days_from_civil(y2, m2, d.min(days_in_month(y2, m2))) * 86400 + self.0.rem_euclid(86400))
    }

    pub(crate) fn day_of_year(self) -> i64 {
        self.days() - days_from_civil(self.year(), 1, 1) + 1
    }

    /// The ISO week's number, and the year that week belongs to.
    pub(crate) fn iso_week(self) -> (i64, i64) {
        // the week of a day is the week of its Thursday
        let iso_weekday = (self.weekday() + 6) % 7; // Monday 0
        let thursday = Wall((self.days() - iso_weekday + 3) * 86400);
        ((thursday.day_of_year() - 1) / 7 + 1, thursday.year())
    }

    fn systemtime(self) -> SYSTEMTIME {
        let t = self.to_local();
        SYSTEMTIME { wYear: t.year.clamp(1601, 30827) as u16, wMonth: t.month as u16, wDay: t.day as u16, wDayOfWeek: t.weekday as u16, wHour: t.hour as u16, wMinute: t.minute as u16, wSecond: t.second as u16, wMilliseconds: 0 }
    }

    /// The date in the user's language, in a Windows picture ("dddd d MMMM yyyy", "ddd d MMM"…). Instant.
    pub(crate) fn text(self, picture: &str) -> String {
        let st = self.systemtime();
        let pic = wide(picture);
        let mut buf = [0u16; 128];
        let n = unsafe { GetDateFormatEx(PCWSTR::null(), ENUM_DATE_FORMATS_FLAGS(0), Some(&st), PCWSTR(pic.as_ptr()), Some(&mut buf), PCWSTR::null()) };
        from_wide(&buf, n)
    }

    /// The date written out in full, the way Windows is set to ("Friday, 25 December 2026").
    pub(crate) fn long_date(self) -> String {
        let st = self.systemtime();
        let mut buf = [0u16; 128];
        let n = unsafe { GetDateFormatEx(PCWSTR::null(), DATE_LONGDATE, Some(&st), PCWSTR::null(), Some(&mut buf), PCWSTR::null()) };
        from_wide(&buf, n)
    }

    /// The time the way Windows is set to show it without seconds ("17:30", "5:30 PM").
    pub(crate) fn short_time(self) -> String {
        let st = self.systemtime();
        let pic = wide(&locale_info(LOCALE_SSHORTTIME).unwrap_or_else(|| "HH:mm".into()));
        let mut buf = [0u16; 64];
        let n = unsafe { GetTimeFormatEx(PCWSTR::null(), TIME_FORMAT_FLAGS(0), Some(&st), PCWSTR(pic.as_ptr()), Some(&mut buf)) };
        from_wide(&buf, n)
    }
}

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// The text Windows wrote into `buf` (`n` counts its closing zero).
fn from_wide(buf: &[u16], n: i32) -> String {
    String::from_utf16_lossy(&buf[..(n.max(1) as usize - 1).min(buf.len())])
}

/// One of the user's regional settings, as text.
pub(crate) fn locale_info(what: u32) -> Option<String> {
    let mut buf = [0u16; 96];
    let n = unsafe { GetLocaleInfoEx(PCWSTR::null(), what, Some(&mut buf)) };
    (n > 0).then(|| from_wide(&buf, n))
}

/// A whole number with the user's own thousands separator and grouping (.NET's `N0`).
pub(crate) fn local_grouped(n: i64) -> String {
    let sep = locale_info(LOCALE_STHOUSAND).unwrap_or_else(|| ",".into());
    // "3;0": threes all the way; "3;2;0": three, then twos (India); "3": one group only
    let grouping = locale_info(LOCALE_SGROUPING).unwrap_or_else(|| "3;0".into());
    let mut sizes: Vec<usize> = grouping.split(';').filter_map(|g| g.parse().ok()).collect();
    let repeat = sizes.last() == Some(&0);
    sizes.retain(|&g| g > 0);
    let digits = n.unsigned_abs().to_string();
    let mut parts: Vec<&str> = Vec::new();
    let (mut end, mut k) = (digits.len(), 0);
    while end > 0 {
        let size = match sizes.get(k) {
            Some(&g) => g,
            None if repeat && !sizes.is_empty() => sizes[sizes.len() - 1],
            None => end,
        };
        let start = end.saturating_sub(size);
        parts.push(&digits[start..end]);
        end = start;
        k += 1;
    }
    parts.reverse();
    format!("{}{}", if n < 0 { "-" } else { "" }, parts.join(&sep))
}

/// A number written with a dot, with the user's own decimal sign instead ("12.5" → "12,5" in French).
pub(crate) fn local_decimal(text: String) -> String {
    match locale_info(LOCALE_SDECIMAL) {
        Some(sep) if sep != "." && !sep.is_empty() => text.replace('.', &sep),
        _ => text,
    }
}

/// The names of the twelve months in the user's language, full then short, lower case.
pub(crate) fn local_months() -> Vec<(String, String)> {
    use windows::Win32::Globalization::{LOCALE_SABBREVMONTHNAME1, LOCALE_SMONTHNAME1};
    (0..12)
        .map(|i| {
            let get = |base: u32| locale_info(base + i).unwrap_or_default().to_lowercase().trim_end_matches('.').to_string();
            (get(LOCALE_SMONTHNAME1), get(LOCALE_SABBREVMONTHNAME1))
        })
        .collect()
}

/// A place's clock right now: its wall time, and how many minutes it is ahead of UTC. `zone` is Windows' name for
/// it ("Tokyo Standard Time").
pub(crate) fn zone_now(zone: &str) -> Option<(Wall, i64)> {
    use windows::Win32::System::SystemInformation::GetSystemTime;
    use windows::Win32::System::Time::{EnumDynamicTimeZoneInformation, SystemTimeToTzSpecificLocalTimeEx, DYNAMIC_TIME_ZONE_INFORMATION};
    let mut info = DYNAMIC_TIME_ZONE_INFORMATION::default();
    let mut i = 0;
    loop {
        if unsafe { EnumDynamicTimeZoneInformation(i, &mut info) } != 0 {
            return None;
        }
        let len = info.TimeZoneKeyName.iter().position(|&c| c == 0).unwrap_or(info.TimeZoneKeyName.len());
        if String::from_utf16_lossy(&info.TimeZoneKeyName[..len]).eq_ignore_ascii_case(zone) {
            break;
        }
        i += 1;
    }
    let utc = unsafe { GetSystemTime() };
    let mut there = SYSTEMTIME::default();
    unsafe { SystemTimeToTzSpecificLocalTimeEx(Some(&info), &utc, &mut there) }.ok()?;
    let wall = |s: &SYSTEMTIME| Wall(days_from_civil(s.wYear as i64, s.wMonth as i64, s.wDay as i64) * 86400 + s.wHour as i64 * 3600 + s.wMinute as i64 * 60 + s.wSecond as i64);
    Some((wall(&there), (wall(&there).0 - wall(&utc).0) / 60))
}

/// The date of a day in the Islamic (Umm al-Qura) calendar, as Windows knows it. `None` when Windows can't say.
pub(crate) fn hijri_to_wall(year: i32, month: i32, day: i32) -> Option<Wall> {
    use windows::core::HSTRING;
    use windows::Globalization::Calendar;
    let cal = Calendar::new().ok()?;
    cal.ChangeCalendarSystem(&HSTRING::from("UmAlQuraCalendar")).ok()?;
    cal.ChangeTimeZone(&HSTRING::from("UTC")).ok()?;
    cal.SetYear(year).ok()?;
    cal.SetMonth(month).ok()?;
    cal.SetDay(day.clamp(1, cal.NumberOfDaysInThisMonth().ok()?)).ok()?;
    cal.SetHour(cal.FirstHourInThisPeriod().ok()?).ok()?;
    // (100 ns since 1601 → days since 1970; noon-proof: only the day is kept)
    let ticks = cal.GetDateTime().ok()?.UniversalTime;
    Some(Wall((ticks / 10_000_000 - 11_644_473_600).div_euclid(86400) * 86400))
}

/// The Islamic year a day falls in.
pub(crate) fn hijri_year(day: Wall) -> Option<i32> {
    use windows::core::HSTRING;
    use windows::Foundation::DateTime;
    use windows::Globalization::Calendar;
    let cal = Calendar::new().ok()?;
    cal.ChangeCalendarSystem(&HSTRING::from("UmAlQuraCalendar")).ok()?;
    cal.ChangeTimeZone(&HSTRING::from("UTC")).ok()?;
    // (noon, so no zone rounding can land on the day before)
    cal.SetDateTime(DateTime { UniversalTime: (day.date().0 + 43200 + 11_644_473_600) * 10_000_000 }).ok()?;
    cal.Year().ok()
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_arithmetic() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(civil_from_days(days_from_civil(2026, 12, 19)), (2026, 12, 19));
        assert_eq!(civil_from_days(days_from_civil(2024, 2, 29)), (2024, 2, 29));
        assert_eq!(days_from_civil(2026, 13, 1), days_from_civil(2027, 1, 1));
        let d = Wall::ymd(2026, 12, 19); // a Saturday
        assert_eq!((d.weekday(), d.year(), d.month(), d.day_of_year()), (6, 2026, 12, 353));
        assert_eq!(Wall::ymd(2026, 1, 31).add_months(1), Wall::ymd(2026, 2, 28));
        assert_eq!(Wall::ymd(2026, 3, 15).add_months(-1), Wall::ymd(2026, 2, 15));
        assert_eq!(Wall::ymd(2024, 2, 29).add_months(12), Wall::ymd(2025, 2, 28));
        assert_eq!(Wall::ymd(2026, 12, 31).add_days(1), Wall::ymd(2027, 1, 1));
        let noon = Wall::ymd(2026, 5, 4).add_secs(12 * 3600 + 30 * 60);
        assert_eq!(noon.date(), Wall::ymd(2026, 5, 4));
        let t = noon.to_local();
        assert_eq!((t.year, t.month, t.day, t.hour, t.minute, t.weekday), (2026, 5, 4, 12, 30, 1));
        assert_eq!(Wall::from_local(&t), noon);
    }

    #[test]
    fn iso_weeks() {
        assert_eq!(Wall::ymd(2026, 12, 19).iso_week(), (51, 2026));
        assert_eq!(Wall::ymd(2021, 1, 1).iso_week(), (53, 2020));
        assert_eq!(Wall::ymd(2024, 12, 30).iso_week(), (1, 2025));
        assert_eq!(Wall::ymd(2026, 1, 1).iso_week(), (1, 2026));
    }

    #[test]
    fn windows_words_dates() {
        let d = Wall::ymd(2026, 12, 25).add_secs(17 * 3600 + 30 * 60);
        assert!(d.text("yyyy").contains("2026") && d.text("d").contains("25"));
        assert!(!d.text("dddd d MMMM").is_empty() && !d.long_date().is_empty());
        assert!(d.short_time().contains("30"));
        assert!(local_grouped(1234567).len() >= 9 && local_grouped(12) == "12" && local_grouped(-5) == "-5");
        assert_eq!(local_months().len(), 12);
        assert!(local_months().iter().all(|(full, short)| !full.is_empty() && !short.is_empty()));
    }

    #[test]
    fn clocks_elsewhere() {
        assert_eq!(zone_now("UTC").map(|z| z.1), Some(0));
        assert_eq!(zone_now("Tokyo Standard Time").map(|z| z.1), Some(540));
        assert_eq!(zone_now("India Standard Time").map(|z| z.1), Some(330));
        assert_eq!(zone_now("Nowhere Standard Time"), None);
    }

    #[test]
    fn islamic_calendar() {
        // 1 Ramadan 1447 is 18 February 2026 in Umm al-Qura
        assert_eq!(hijri_to_wall(1447, 9, 1), Some(Wall::ymd(2026, 2, 18)));
        assert_eq!(hijri_year(Wall::ymd(2026, 2, 18)), Some(1447));
        assert_eq!(hijri_year(Wall::ymd(2026, 12, 19)), Some(1448));
    }
}
