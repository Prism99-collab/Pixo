//! The AI spending limits (per day, per month): reading what the user typed, the days that count, the totals,
//! and when an alert is due. All instant.

use crate::ledger::{self, Entry, Summary};
use crate::util::{civil_from_days, days_from_civil};

/// Reads a limit typed in Preferences: empty is 0 (no limit); a comma works as the decimal point; at most two
/// decimals, between 0 and 1 000 000. `None`: not a valid amount.
pub fn try_limit(input: &str) -> Option<f64> {
    let input = input.trim().replace(',', ".");
    if input.is_empty() {
        return Some(0.0);
    }
    if !input.bytes().all(|b| b.is_ascii_digit() || b == b'.') || input.bytes().filter(|b| *b == b'.').count() > 1 {
        return None;
    }
    if input.split_once('.').is_some_and(|(_, decimals)| decimals.trim_end_matches('0').len() > 2) {
        return None;
    }
    input.parse::<f64>().ok().filter(|amount| (0.0..=1_000_000.0).contains(amount))
}

/// The first day that counts (a day number, see `ledger::Entry::day`): the last seven days, or from the first of
/// the month when a month limit needs it.
pub fn start(today: i32, month: bool) -> i32 {
    let week = today - 6;
    let (y, m, _) = civil_from_days(today);
    let first = days_from_civil(y, m, 1);
    if month && first < week {
        first
    } else {
        week
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Totals {
    pub day: Summary,
    pub month: Summary,
}

/// What was spent today and this month.
pub fn calculate(rows: &[Entry], today: i32) -> Totals {
    let (y, m, _) = civil_from_days(today);
    let first = days_from_civil(y, m, 1);
    let month: Vec<&Entry> = rows.iter().filter(|r| r.day >= first && r.day <= today).collect();
    Totals { day: ledger::sum(month.iter().copied().filter(|r| r.day == today)), month: ledger::sum(month.iter().copied()) }
}

/// Is an alert due: the limit is reached and this period (`stamp`: its date) wasn't alerted yet (`previous`).
pub fn due(limit: f64, total: &Summary, stamp: &str, previous: &str) -> bool {
    limit > 0.0 && total.has_price && total.usd >= limit && stamp != previous
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(day: i32, usd: Option<f64>, tokens: i64) -> Entry {
        Entry { provider: "claude".into(), model: "m".into(), day, tokens, usd, ..Default::default() }
    }

    #[test]
    fn limits_typed() {
        assert_eq!(try_limit(""), Some(0.0));
        assert_eq!(try_limit(" 12,50 "), Some(12.5));
        assert_eq!(try_limit("5"), Some(5.0));
        assert_eq!(try_limit("1000000"), Some(1_000_000.0));
        assert_eq!(try_limit("0.10"), Some(0.1));
        assert_eq!(try_limit("1.500"), Some(1.5));
        for bad in ["1000000.01", "1.234", "-1", "abc", "1e3", "1.2.3", "+5", "1 000"] {
            assert_eq!(try_limit(bad), None, "{bad}");
        }
    }

    #[test]
    fn periods_totals_and_alerts() {
        let today = days_from_civil(2026, 12, 19);
        assert_eq!(start(today, false), today - 6);
        assert_eq!(start(today, true), days_from_civil(2026, 12, 1));
        let early = days_from_civil(2026, 12, 3);
        assert_eq!(start(early, true), early - 6, "the week reaches further back than the month's start");

        let rows = [row(today, Some(1.25), 100), row(today, None, 50), row(today - 1, Some(2.0), 10), row(days_from_civil(2026, 11, 30), Some(9.0), 1), row(today + 1, Some(9.0), 1)];
        let t = calculate(&rows, today);
        assert_eq!((t.day.tokens, t.day.usd, t.day.missing, t.day.has_price), (150, 1.25, true, true));
        assert_eq!((t.month.tokens, t.month.usd), (160, 3.25));
        assert_eq!(t.day.amount(), "≥$1.25");
        assert!(due(1.0, &t.day, "2026-12-19", "2026-12-18"));
        assert!(!due(1.0, &t.day, "2026-12-19", "2026-12-19") && !due(0.0, &t.day, "a", "b") && !due(5.0, &t.day, "a", "b"));
        assert!(!due(0.5, &ledger::sum([row(today, None, 5)].iter()), "a", "b"), "nothing priced: nothing to compare");
    }
}
