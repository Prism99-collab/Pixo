//! How much of the free keys is used today, counted where the requests are made: every request that reached a
//! model counts for that model, on Google's own day (it starts at midnight in California). When Google says a
//! model is used up for the day, that's written down too, so the count can't drift from Google's. Kept in
//! `ai-quota-today.json`; a new key starts from zero (it has its own allowance). Requests made with the same key
//! outside this PC can't be seen.
//!
//! And what's known about each key and model, kept across days (`ai-limits.json`): the allowances the providers
//! stated, the key's plan, how fast each model starts answering, the models retired and the keys refused.
//!
//! Both files have Pixo 2's shape. A key is only ever stored as a short tag of its hash. Reads are instant (the
//! files are read once); a change writes one small file.

use crate::util::{hex_upper, lock, pacific_date, rx, sha256};
use pixo_core::{store, time};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Mutex;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct Day {
    date: String,
    key: String,
    counts: BTreeMap<String, i32>,
    tokens: BTreeMap<String, i64>,
    full: Vec<String>,
    /// Completed requests in the last hour: Unix second, model, reported tokens.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    recent: Vec<(i64, String, i64)>,
}

/// What Groq says with every answer: requests left today, tokens left this minute, and when each refills (unix
/// seconds). -1: it didn't say.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct GroqState {
    pub day_limit: i32,
    pub day_left: i32,
    #[serde(with = "iso")]
    pub day_back: i64,
    pub minute_limit: i32,
    pub minute_left: i32,
    #[serde(with = "iso")]
    pub minute_back: i64,
    #[serde(with = "iso")]
    pub at: i64,
}

/// A moment, written the way C# wrote a UTC `DateTime`.
pub(crate) mod iso {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(unix: &i64, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&pixo_core::time::iso_utc(*unix))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
        Ok(Option::<String>::deserialize(d)?.and_then(|text| pixo_core::time::parse_iso(&text)).unwrap_or(0))
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct Known {
    /// "key|model" â†’ [per day, per minute]
    limits: BTreeMap<String, Vec<i32>>,
    /// key â†’ "free" / "paid"
    plans: BTreeMap<String, String>,
    /// model â†’ ms to the first word (averaged)
    speed: BTreeMap<String, f64>,
    /// "key|model": Google retired it, or doesn't offer it to this key
    retired: Vec<String>,
    /// key tags a provider said aren't valid
    refused: Vec<String>,
    /// "key|model": what Groq said last
    groq: BTreeMap<String, GroqState>,
}

#[derive(Default)]
struct State {
    days: Option<BTreeMap<String, Day>>,
    known: Option<Known>,
}

static STATE: Mutex<State> = Mutex::new(State { days: None, known: None });
const TODAY_FILE: &str = "ai-quota-today.json";
const KNOWN_FILE: &str = "ai-limits.json";

/// A key's short tag: the start of its hash (nothing of the key itself). "" for no key.
pub(crate) fn key_tag(key: Option<&str>) -> String {
    match key {
        Some(k) if k.chars().count() > 8 => hex_upper(&sha256(k.as_bytes()))[..12].to_string(),
        _ => String::new(),
    }
}

impl State {
    /// Today's record for this key. Each key has its own; a new day starts them over.
    fn today(&mut self, key: Option<&str>) -> &mut Day {
        let date = pacific_date(time::now_unix());
        let tag = key_tag(key);
        let days = self.days.get_or_insert_with(|| {
            let text = store::read_text(TODAY_FILE).or_else(|| store::read_text("ai-usage.json")).unwrap_or_default();
            // (the old file held one record)
            let list: Vec<Day> = if text.trim_start().starts_with('[') { serde_json::from_str(&text).unwrap_or_default() } else { serde_json::from_str::<Day>(&text).map(|d| vec![d]).unwrap_or_default() };
            list.into_iter().map(|d| (d.key.clone(), d)).collect()
        });
        days.retain(|_, d| {
            if d.date != date {
                let mut recent = std::mem::take(&mut d.recent);
                trim_recent(&mut recent, time::now_unix());
                if recent.is_empty() {
                    return false;
                }
                *d = Day { date: date.clone(), key: d.key.clone(), recent, ..Default::default() };
            }
            true
        });
        days.entry(tag.clone()).or_insert_with(|| Day { date, key: tag, ..Default::default() })
    }

    fn known(&mut self) -> &mut Known {
        self.known.get_or_insert_with(|| store::load(KNOWN_FILE).unwrap_or_default())
    }

    fn save_days(&self) {
        let list: Vec<&Day> = self.days.iter().flat_map(|d| d.values()).collect();
        store::save(TODAY_FILE, &list);
    }

    fn save_known(&self) {
        if let Some(known) = &self.known {
            store::save(KNOWN_FILE, known);
        }
    }
}

fn trim_recent(samples: &mut Vec<(i64, String, i64)>, now: i64) {
    samples.retain(|(at, _, _)| (0..3600).contains(&now.saturating_sub(*at)));
}

/// A request reached this model.
pub fn count(model: &str, key: Option<&str>, tokens: i64) {
    let mut s = lock(&STATE);
    let d = s.today(key);
    *d.counts.entry(model.to_string()).or_default() += 1;
    if tokens > 0 {
        *d.tokens.entry(model.to_string()).or_default() += tokens;
    }
    let now = time::now_unix();
    trim_recent(&mut d.recent, now);
    d.recent.push((now, model.to_string(), tokens.max(0)));
    s.save_days();
}

/// Google said this model is used up for today.
pub fn mark_full(model: &str, key: Option<&str>) {
    let mut s = lock(&STATE);
    let d = s.today(key);
    if !d.full.iter().any(|m| m == model) {
        d.full.push(model.to_string());
        s.save_days();
    }
}

/// Requests sent to this model today with this key, and whether it's used up.
pub fn of(model: &str, key: Option<&str>) -> (i32, bool) {
    let mut s = lock(&STATE);
    let d = s.today(key);
    (d.counts.get(model).copied().unwrap_or(0), d.full.iter().any(|m| m == model))
}

/// Every request actually sent today, all keys and models together (Google's and Groq's). Not "how far below
/// full" a model is: Groq refills as it goes, so that number stays near zero however many were sent.
pub fn sent_today() -> i32 {
    with_days(|days| days.values().flat_map(|d| d.counts.values()).sum())
}

pub fn tokens_of(model: &str, key: Option<&str>) -> i64 {
    lock(&STATE).today(key).tokens.get(model).copied().unwrap_or(0)
}

/// Actual provider-reported tokens for the same Pacific day as sent_today.
pub fn tokens_today() -> i64 {
    with_days(|days| days.values().flat_map(|d| d.tokens.values()).sum())
}

fn with_days<T>(read: impl FnOnce(&BTreeMap<String, Day>) -> T) -> T {
    let mut s = lock(&STATE);
    s.today(None);
    let days = s.days.get_or_insert_with(BTreeMap::new);
    if days.get("").is_some_and(|d| d.counts.is_empty() && d.recent.is_empty()) {
        days.remove("");
    }
    read(days)
}

/// Actual request count in each trailing minute, oldest first. No backfill for
/// legacy daily totals, since the original file did not record timestamps.
pub fn requests_by_minute() -> [usize; 60] {
    with_days(|days| histogram(days.values(), time::now_unix()))
}

fn histogram<'a>(days: impl Iterator<Item = &'a Day>, now: i64) -> [usize; 60] {
    let mut bins = [0; 60];
    for (at, _, _) in days.flat_map(|d| &d.recent) {
        let age = now.saturating_sub(*at);
        if (0..3600).contains(&age) {
            bins[59 - age as usize / 60] += 1;
        }
    }
    bins
}

pub fn requests_last_minute() -> usize {
    requests_by_minute()[59]
}

pub fn tokens_last_minute() -> i64 {
    let now = time::now_unix();
    with_days(|days| {
        days.values().flat_map(|d| &d.recent)
            .filter(|(at, _, _)| (0..60).contains(&now.saturating_sub(*at)))
            .map(|(_, _, tokens)| tokens).sum()
    })
}

fn minute_of(day: &Day, model: &str, now: i64) -> usize {
    day.recent.iter().filter(|(at, id, _)| id == model && (0..60).contains(&now.saturating_sub(*at))).count()
}

pub fn last_minute(model: &str) -> usize {
    let now = time::now_unix();
    with_days(|days| days.values().map(|d| minute_of(d, model, now)).sum())
}

pub(crate) fn last_minute_for(model: &str, key: Option<&str>) -> usize {
    minute_of(lock(&STATE).today(key), model, time::now_unix())
}

/// Google said this model allows this many requests a day (or a minute) for this key.
pub fn learn_limit(model: &str, per_day: bool, value: i32, key: Option<&str>) {
    let mut s = lock(&STATE);
    let v = s.known().limits.entry(format!("{}|{model}", key_tag(key))).or_default();
    v.resize(2, 0);
    let slot = &mut v[if per_day { 0 } else { 1 }];
    if *slot != value {
        *slot = value;
        s.save_known();
    }
}

/// The stated allowance of this model for this key: per day, per minute (`None`: not known).
pub fn limit_of(model: &str, key: Option<&str>) -> (Option<i32>, Option<i32>) {
    let mut s = lock(&STATE);
    let v = s.known().limits.get(&format!("{}|{model}", key_tag(key)));
    let at = |i: usize| v.and_then(|v| v.get(i)).copied().filter(|n| *n > 0);
    (at(0), at(1))
}

/// "1m26.4s", "2.325s", "7.66ms", "1h2m3s" â†’ seconds.
pub(crate) fn span(s: &str) -> f64 {
    rx!(r"(\d+(?:\.\d+)?)(ms|h|m|s)", "")
        .find_all(s)
        .iter()
        .map(|m| {
            let v: f64 = m.get(1).parse().unwrap_or(0.0);
            match m.get(2) {
                "h" => v * 3600.0,
                "m" => v * 60.0,
                "ms" => v / 1000.0,
                _ => v,
            }
        })
        .sum()
}

/// Notes what Groq's answer headers say about this key's allowance for this model.
pub fn groq_says(key: Option<&str>, model: &str, headers: &[(String, String)]) {
    let text = |name: &str| headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map_or("", |(_, v)| v.as_str());
    let int = |name: &str| text(name).trim().parse::<i32>().unwrap_or(-1);
    let (day_limit, day_left) = (int("x-ratelimit-limit-requests"), int("x-ratelimit-remaining-requests"));
    let (minute_limit, minute_left) = (int("x-ratelimit-limit-tokens"), int("x-ratelimit-remaining-tokens"));
    if day_limit < 0 && minute_limit < 0 {
        return;
    }
    let now = time::now_unix();
    let back = |name: &str| now + span(text(name)).ceil() as i64;
    let state = GroqState { day_limit, day_left, day_back: back("x-ratelimit-reset-requests"), minute_limit, minute_left, minute_back: back("x-ratelimit-reset-tokens"), at: now };
    let mut s = lock(&STATE);
    s.known().groq.insert(format!("{}|{model}", key_tag(key)), state);
    s.save_known();
}

/// What Groq said last about this model for this key (`None`: never asked yet).
pub fn groq_now(key: Option<&str>, model: &str) -> Option<GroqState> {
    lock(&STATE).known().groq.get(&format!("{}|{model}", key_tag(key))).copied()
}

/// A provider said this key isn't valid: it isn't asked with it again (a new key starts fresh).
pub fn refuse_key(key: Option<&str>) {
    let tag = key_tag(key);
    let mut s = lock(&STATE);
    if tag.is_empty() || s.known().refused.contains(&tag) {
        return;
    }
    s.known().refused.push(tag);
    crate::keys::changed();
    s.save_known();
}

pub(crate) fn accept_key(key: &str) {
    let tag = key_tag(Some(key));
    let mut s = lock(&STATE);
    if s.known().refused.contains(&tag) {
        s.known().refused.retain(|old| old != &tag);
        s.save_known();
    }
}

pub fn key_refused(key: Option<&str>) -> bool {
    lock(&STATE).known().refused.contains(&key_tag(key))
}

/// Google retired this model (or doesn't offer it to this key): it's never asked again.
pub fn retire(model: &str, key: Option<&str>) {
    let id = format!("{}|{model}", key_tag(key));
    let mut s = lock(&STATE);
    if s.known().retired.contains(&id) {
        return;
    }
    s.known().retired.push(id);
    s.known().speed.remove(model);
    s.save_known();
}

pub fn retired(model: &str, key: Option<&str>) -> bool {
    lock(&STATE).known().retired.contains(&format!("{}|{model}", key_tag(key)))
}

/// "free", "paid", or `None` while it isn't known yet.
pub fn plan_of(key: Option<&str>) -> Option<String> {
    lock(&STATE).known().plans.get(&key_tag(key)).cloned()
}

pub fn set_plan(key: Option<&str>, plan: &str) {
    let tag = key_tag(key);
    let mut s = lock(&STATE);
    if tag.is_empty() || s.known().plans.get(&tag).is_some_and(|p| p == plan) {
        return;
    }
    s.known().plans.insert(tag, plan.to_string());
    s.save_known();
}

/// How long this model took to start answering (it's averaged, recent answers counting more).
pub fn took(model: &str, ms: f64) {
    if ms <= 0.0 {
        return;
    }
    let mut s = lock(&STATE);
    let speed = &mut s.known().speed;
    let value = speed.get(model).map_or(ms, |was| was * 0.65 + ms * 0.35);
    speed.insert(model.to_string(), value);
    s.save_known();
}

pub fn speed_of(model: &str) -> Option<f64> {
    lock(&STATE).known().speed.get(model).copied()
}

#[cfg(test)]
pub(crate) fn reset() {
    *lock(&STATE) = State::default();
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: Option<&str> = Some("AIzaTestKeyTestKeyTestKeyTestKey0000");

    #[test]
    fn trailing_minutes_keep_key_boundaries_and_survive_restart() {
        let (_guard, dir) = crate::util::testing::data();
        std::fs::write(dir.join(TODAY_FILE), "[]").expect("isolated daily counts");
        reset();
        count("test", KEY, 23);
        count("test", Some("different-test-key"), 17);
        reset();
        assert_eq!(requests_last_minute(), 2);
        assert_eq!(tokens_last_minute(), 40);
        assert_eq!(tokens_today(), 40);
        assert_eq!(last_minute_for("test", KEY), 1);
        let day = Day {
            recent: [0, 59, 60, 3599, 3600, -1].map(|age| (5000 - age, String::new(), 0)).into(),
            ..Day::default()
        };
        let bins = histogram(std::iter::once(&day), 5000);
        assert_eq!((bins[0], bins[58], bins[59], bins.iter().sum::<usize>()), (1, 1, 2, 4));
    }

    #[test]
    fn tags_and_spans() {
        assert_eq!(key_tag(Some("short")), "");
        assert_eq!(key_tag(None), "");
        let tag = key_tag(KEY);
        assert!(tag.len() == 12 && tag.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_lowercase()));
        assert!((span("1m26.4s") - 86.4).abs() < 1e-9 && (span("7.66ms") - 0.00766).abs() < 1e-9 && span("1h2m3s") == 3723.0 && span("") == 0.0);
    }

    #[test]
    fn counts_per_key_and_keeps_what_is_known() {
        let (_guard, dir) = crate::util::testing::data();
        let tag = key_tag(KEY);
        let today = pacific_date(time::now_unix());
        // files as Pixo 2 wrote them
        std::fs::write(
            dir.join(TODAY_FILE),
            format!(r#"[{{"Date":"{today}","Key":"{tag}","Counts":{{"gemini-flash-latest":4}},"Tokens":{{"gemini-flash-latest":1200}},"Full":["gemma-4-31b-it"]}},{{"Date":"2020-01-01","Key":"OLD","Counts":{{"x":9}},"Tokens":{{}},"Full":[]}}]"#),
        )
        .expect("write");
        std::fs::write(
            dir.join(KNOWN_FILE),
            format!(
                r#"{{"Limits":{{"{tag}|gemini-flash-latest":[20,5]}},"Plans":{{"{tag}":"free"}},"Speed":{{"gemini-flash-latest":800.5}},"Retired":["{tag}|gemini-old"],"Refused":[],"Groq":{{"{tag}|openai/gpt-oss-120b":{{"DayLimit":1000,"DayLeft":990,"DayBack":"2026-11-22T17:47:00.1234567Z","MinuteLimit":8000,"MinuteLeft":7000,"MinuteBack":"2026-11-22T17:47:05Z","At":"2026-11-22T17:46:00Z"}}}}}}"#
            ),
        )
        .expect("write");
        reset();

        assert_eq!(of("gemini-flash-latest", KEY), (4, false));
        assert_eq!(of("gemma-4-31b-it", KEY), (0, true));
        assert_eq!(of("gemini-flash-latest", Some("another-key-entirely")), (0, false), "a new key starts from zero");
        assert_eq!(sent_today(), 4, "yesterday's record is gone");
        count("gemini-flash-latest", KEY, 300);
        count("openai/gpt-oss-120b", Some("gsk_another_key_0000000000"), 0);
        assert_eq!((of("gemini-flash-latest", KEY).0, tokens_of("gemini-flash-latest", KEY), sent_today(), last_minute("gemini-flash-latest")), (5, 1500, 6, 1));
        mark_full("gemini-flash-latest", KEY);
        assert!(of("gemini-flash-latest", KEY).1);

        assert_eq!(limit_of("gemini-flash-latest", KEY), (Some(20), Some(5)));
        assert_eq!(limit_of("unknown", KEY), (None, None));
        learn_limit("gemini-flash-lite-latest", false, 10, KEY);
        assert_eq!(limit_of("gemini-flash-lite-latest", KEY), (None, Some(10)));
        assert_eq!(plan_of(KEY).as_deref(), Some("free"));
        set_plan(KEY, "paid");
        assert!(retired("gemini-old", KEY) && !retired("gemini-old", None));
        took("gemini-flash-latest", 400.0);
        assert!((speed_of("gemini-flash-latest").unwrap_or(0.0) - (800.5 * 0.65 + 400.0 * 0.35)).abs() < 1e-9);
        retire("gemini-flash-latest", KEY);
        assert_eq!(speed_of("gemini-flash-latest"), None);
        assert_eq!(groq_now(KEY, "openai/gpt-oss-120b").map(|g| (g.day_left, g.minute_limit, g.at)), Some((990, 8000, time::parse_iso("2026-11-22T17:46:00Z").unwrap_or(0))));
        groq_says(KEY, "m", &[("X-RateLimit-Limit-Requests".into(), "1000".into()), ("x-ratelimit-remaining-requests".into(), "999".into()), ("x-ratelimit-reset-requests".into(), "1m26.4s".into())]);
        let g = groq_now(KEY, "m").expect("noted");
        assert_eq!((g.day_limit, g.day_left, g.minute_limit, g.day_back - g.at), (1000, 999, -1, 87));
        groq_says(KEY, "n", &[("content-type".into(), "x".into())]);
        assert_eq!(groq_now(KEY, "n"), None);
        assert!(!key_refused(KEY));
        refuse_key(KEY);
        refuse_key(None);
        assert!(key_refused(KEY));

        // everything survives a restart, and no key is in either file
        reset();
        assert_eq!((of("gemini-flash-latest", KEY), plan_of(KEY).as_deref(), key_refused(KEY)), ((5, true), Some("paid"), true));
        assert_eq!(groq_now(KEY, "m"), Some(g));
        for file in [TODAY_FILE, KNOWN_FILE] {
            let text = std::fs::read_to_string(dir.join(file)).unwrap_or_default();
            assert!(!text.contains("TestKey") && !text.contains("gsk_") && text.contains(&tag), "{file}");
        }
    }
}
