//! The AI usage page's numbers: the limits of the AI subscriptions signed in on this PC, and per-model local usage.
//!  • Claude: Claude Code's sign-in (%USERPROFILE%\.claude\.credentials.json, or CLAUDE_CONFIG_DIR), else the Claude
//!    desktop app's own (`claude_desktop`), asked at api.anthropic.com/api/oauth/usage: the 5-hour session and the
//!    week (and the Opus / Sonnet weeks when there are).
//!  • ChatGPT: Codex's sign-in (%USERPROFILE%\.codex\auth.json), asked at chatgpt.com/backend-api/wham/usage; when
//!    that fails, the last limits Codex itself wrote in its session logs.
//!  • Cost: local Claude Code, Codex and Gemini CLI logs and Pixo provider counters.
//!
//! The last good answer is kept in `ai-subscriptions.json` (Pixo 2's file) and shown, marked as older, when a new
//! one can't be had. Sign-in tokens are read for the one request and never kept, written or logged.
//!
//! `read` and `scan_cost` block (network, files): call them on a worker thread. Everything else is instant.

use crate::claude_desktop;
use crate::ledger::{self, Entry, Ledger, Source};
use crate::rates;
use crate::usage::iso;
use crate::util::{lock, today};
use pixo_core::{http, store, time};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// One limit: how much of it is used (percent), when it starts over (unix seconds) and how long it runs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Window {
    pub label: String,
    pub used: f64,
    #[serde(with = "iso_opt")]
    pub resets_at: Option<i64>,
    pub hours: f64,
}

mod iso_opt {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(unix: &Option<i64>, s: S) -> Result<S::Ok, S::Error> {
        match unix {
            Some(unix) => s.serialize_str(&pixo_core::time::iso_utc(*unix)),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
        Ok(Option::<String>::deserialize(d)?.and_then(|text| pixo_core::time::parse_iso(&text)))
    }
}

/// A provider's limits as last read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Reading {
    pub id: String,
    pub name: String,
    pub plan: Option<String>,
    pub windows: Vec<Window>,
    /// Unix seconds.
    #[serde(with = "iso")]
    pub read_at: i64,
}

/// The last good reading, and what went wrong with the newest try (if anything).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub last: Option<Reading>,
    pub error: Option<String>,
}

pub const PROVIDERS: [(&str, &str); 2] = [("claude", "Claude"), ("chatgpt", "ChatGPT")];
pub const COST_PROVIDERS: [(&str, &str); 6] = [("claude", "Claude"), ("chatgpt", "ChatGPT"), ("gemini", "Gemini"), ("groq", "Groq"), ("openrouter", "OpenRouter"), ("opencode", "OpenCode")];

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct Saved {
    shown: BTreeMap<String, bool>,
    last: BTreeMap<String, Reading>,
    /// Each limit's readings over time ("claude|Week" → unix seconds, % used), the last 8 days: the Pace chart's line.
    history: BTreeMap<String, Vec<Vec<f64>>>,
    /// The page's options: the view it opens on (limits, pace, cost), and whether the bars show where they're heading.
    view: String,
    projection: bool,
}

impl Default for Saved {
    fn default() -> Self {
        Saved { shown: BTreeMap::new(), last: BTreeMap::new(), history: BTreeMap::new(), view: "limits".into(), projection: true }
    }
}

#[derive(Default)]
struct Slot {
    /// Not asked again before this (the cache, or a back-off). Unix seconds.
    next_at: i64,
    backoff: usize,
    running: bool,
    error: Option<String>,
}

#[derive(Default)]
struct All {
    saved: Option<Saved>,
    slots: BTreeMap<String, Slot>,
    rows: Option<Vec<Entry>>,
    scanning: bool,
}

static ALL: Mutex<All> = Mutex::new(All { saved: None, slots: BTreeMap::new(), rows: None, scanning: false });
static LEDGER: Mutex<Option<Ledger>> = Mutex::new(None);
const FILE: &str = "ai-subscriptions.json";

impl All {
    fn store(&mut self) -> &mut Saved {
        // (older releases shared ai-usage.json with the API daily quota counter)
        self.saved.get_or_insert_with(|| store::load(FILE).or_else(|| store::load("ai-usage.json")).unwrap_or_default())
    }

    fn save(&mut self) {
        if !store::save(FILE, self.store()) {
            pixo_core::log!("ai usage: not saved");
        }
    }
}

/// The view the page opens on: "limits", "pace" or "cost".
pub fn view() -> String {
    let mut all = lock(&ALL);
    let view = all.store().view.as_str();
    if matches!(view, "pace" | "cost") { view } else { "limits" }.to_string()
}

pub fn projection() -> bool {
    lock(&ALL).store().projection
}

pub fn set_view(view: &str) {
    let mut all = lock(&ALL);
    all.store().view = view.to_string();
    all.save();
}

pub fn set_projection(on: bool) {
    let mut all = lock(&ALL);
    all.store().projection = on;
    all.save();
}

/// A limit's readings since its window began (oldest first): (unix seconds, % used).
pub fn history(id: &str, label: &str, since: i64) -> Vec<(i64, f64)> {
    let mut all = lock(&ALL);
    all.store().history.get(&format!("{id}|{label}")).into_iter().flatten().filter(|p| p.len() == 2 && p[0] as i64 >= since).map(|p| (p[0] as i64, p[1])).collect()
}

/// A fresh reading joins each limit's history (one point every 10 minutes at most, or when it moved).
fn remember(saved: &mut Saved, r: &Reading) {
    let now = time::now_unix() as f64;
    let oldest = now - 8.0 * 86400.0;
    for w in &r.windows {
        let list = saved.history.entry(format!("{}|{}", r.id, w.label)).or_default();
        list.retain(|p| p.len() == 2 && p[0] >= oldest);
        if list.last().is_some_and(|p| now - p[0] < 600.0 && (p[1] - w.used).abs() < 1.0) {
            continue;
        }
        list.push(vec![now, w.used]);
    }
}

// ───────────── which providers ─────────────

fn home() -> PathBuf {
    PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default())
}

fn dir_from(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| home().join(fallback))
}

fn claude_dir() -> PathBuf {
    dir_from("CLAUDE_CONFIG_DIR", ".claude")
}

fn codex_dir() -> PathBuf {
    dir_from("CODEX_HOME", ".codex")
}

pub fn gemini_dir() -> PathBuf {
    std::env::var_os("GEMINI_CLI_HOME").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(home).join(".gemini").join("tmp")
}

/// Signed in (or used) on this PC.
pub fn found(id: &str) -> bool {
    let used = || lock(&ALL).rows.as_ref().is_some_and(|rows| rows.iter().any(|r| r.provider == id));
    match id {
        "claude" => claude_dir().join(".credentials.json").is_file() || claude_dir().join("projects").is_dir() || claude_desktop::present(),
        "chatgpt" => codex_dir().join("auth.json").is_file() || codex_dir().join("sessions").is_dir() || codex_dir().join("archived_sessions").is_dir(),
        "gemini" => gemini_dir().is_dir() || crate::keys::has_gemini_key() || used(),
        "groq" => crate::keys::has_groq_key() || used(),
        "opencode" => ledger::open_code_path().is_file(),
        "openrouter" => used() || crate::keys::has_openrouter_key(),
        _ => false,
    }
}

/// Shown on the page: your choice, else every provider found on this PC. Claude and ChatGPT are read with those
/// apps' own sign-ins, so they wait until the user turns them on.
pub fn shown(id: &str) -> bool {
    let chosen = lock(&ALL).store().shown.get(id).copied();
    chosen.unwrap_or_else(|| !matches!(id, "claude" | "chatgpt") && found(id))
}

pub fn set_shown(id: &str, on: bool) {
    let mut all = lock(&ALL);
    all.store().shown.insert(id.to_string(), on);
    all.save();
}

/// What's known without asking.
pub fn cached(id: &str) -> State {
    let mut all = lock(&ALL);
    State { last: all.store().last.get(id).cloned(), error: all.slots.get(id).and_then(|s| s.error.clone()) }
}

// ───────────── asking ─────────────

struct Failed {
    message: String,
    too_many: bool,
    /// Seconds the provider asked to wait.
    retry_after: Option<i64>,
}

fn failed(message: &str) -> Failed {
    Failed { message: message.to_string(), too_many: false, retry_after: None }
}

/// The provider's limits ("claude" or "chatgpt"): a fresh answer when the cache allows (5 minutes; longer after
/// "asked too often"), else the last one (with what went wrong). Blocks for the request (up to 12 s per step).
pub fn read(id: &str) -> State {
    {
        let mut all = lock(&ALL);
        let slot = all.slots.entry(id.to_string()).or_default();
        if slot.running || time::now_unix() < slot.next_at {
            drop(all);
            return cached(id);
        }
        slot.running = true;
    }
    let result = if id == "claude" { read_claude() } else { read_codex() };
    let mut all = lock(&ALL);
    let now = time::now_unix();
    let fresh = result.is_ok();
    let error = result.as_ref().err().map(|f| f.message.clone());
    if let Ok(reading) = &result {
        remember(all.store(), reading);
        all.store().last.insert(id.to_string(), reading.clone());
    }
    let slot = all.slots.entry(id.to_string()).or_default();
    slot.running = false;
    slot.error = error;
    slot.next_at = match &result {
        Ok(_) => {
            slot.backoff = 0;
            now + 300
        }
        Err(f) if f.too_many => now + f.retry_after.filter(|s| *s < 7 * 86400).map_or_else(|| backoff(slot), |s| s.max(30)),
        Err(_) => now + 120,
    };
    if fresh {
        all.save();
    }
    drop(all);
    cached(id)
}

fn backoff(slot: &mut Slot) -> i64 {
    const STEPS: [f64; 5] = [2.0, 4.0, 8.0, 16.0, 30.0];
    let minutes = STEPS[slot.backoff.min(STEPS.len() - 1)];
    slot.backoff += 1;
    let jitter = (time::tick_ms() % 1000) as f64 / 10_000.0; // (up to a tenth more, so two PCs don't ask together)
    (minutes * 60.0 * (1.0 + jitter)) as i64
}

fn get(url: &str, headers: &[(&str, &str)], expired: &str) -> Result<Value, Failed> {
    let mut request = http::Request::get(url).timeout(12_000);
    for (name, value) in headers {
        request = request.header(name, value);
    }
    let res = http::send(&request).map_err(|_| failed("Couldn't reach it"))?;
    match res.status {
        401 | 403 => Err(failed(expired)),
        429 => Err(Failed { message: "Asked too often · waiting".into(), too_many: true, retry_after: res.header("Retry-After").and_then(|v| v.trim().parse().ok()) }),
        status if !res.ok() => Err(failed(&format!("Not available right now ({status})"))),
        _ => res.json().map_err(|_| failed("Couldn't reach it")),
    }
}

fn json_file(path: &Path) -> Option<Value> {
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes)).ok()
}

fn read_claude() -> Result<Reading, Failed> {
    // Claude Code's sign-in first (a terminal login), else the desktop app's (most people only have that one)
    let file = json_file(&claude_dir().join(".credentials.json"));
    let creds = file.as_ref().and_then(|f| f.get("claudeAiOauth"));
    let field = |name: &str| creds.and_then(|c| c.get(name)).and_then(Value::as_str).map(str::to_string);
    let now = time::now_unix();
    // a terminal sign-in that has run out is no sign-in (the desktop app's may well be fine)
    let expired = creds.and_then(|c| c.get("expiresAt")).and_then(Value::as_i64).is_some_and(|at| at < now * 1000);
    let token = field("accessToken").filter(|t| !t.is_empty() && !expired);
    let ask = |token: &str, expired: &str| get("https://api.anthropic.com/api/oauth/usage", &[("Authorization", &format!("Bearer {token}")), ("anthropic-beta", "oauth-2025-04-20")], expired);
    if let Some(token) = token {
        match ask(&token, "Sign-in expired · run claude to renew").and_then(|json| parse_claude(&json, field("subscriptionType").as_deref(), now).ok_or_else(|| failed("No limits in the answer"))) {
            Err(_) if claude_desktop::present() => {} // (refused: the desktop app's sign-in next)
            done => return done,
        }
    }
    let desk = claude_desktop::read().ok_or_else(|| failed("Limits need Claude's sign-in · open the Claude app or run claude"))?;
    let json = ask(&desk.token, "Sign-in expired · open Claude to renew")?;
    parse_claude(&json, desk.plan.as_deref(), now).ok_or_else(|| failed("No limits in the answer"))
}

fn capital(text: &str) -> String {
    let mut c = text.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// Claude's answer: five_hour → Session, seven_day → Week, seven_day_opus / seven_day_sonnet when present.
/// `None`: no limits in it.
pub fn parse_claude(json: &Value, plan: Option<&str>, read_at: i64) -> Option<Reading> {
    let mut windows = Vec::new();
    for (key, label, hours) in [("five_hour", "Session", 5.0), ("seven_day", "Week", 168.0), ("seven_day_opus", "Opus week", 168.0), ("seven_day_sonnet", "Sonnet week", 168.0)] {
        let Some(w) = json.get(key).filter(|w| w.is_object()) else { continue };
        let Some(used) = w.get("utilization").and_then(Value::as_f64) else { continue };
        windows.push(Window { label: label.into(), used, resets_at: w.get("resets_at").and_then(Value::as_str).and_then(time::parse_iso), hours });
    }
    if windows.is_empty() {
        return None;
    }
    let plan = plan.map(str::to_lowercase).filter(|p| !p.is_empty()).map(|p| capital(&p));
    Some(Reading { id: "claude".into(), name: "Claude".into(), plan, windows, read_at })
}

fn read_codex() -> Result<Reading, Failed> {
    let Some(auth) = json_file(&codex_dir().join("auth.json")) else { return codex_from_logs().ok_or_else(|| failed("Not signed in to Codex")) };
    let field = |name: &str| auth.get("tokens").and_then(|t| t.get(name)).and_then(Value::as_str).unwrap_or("").to_string();
    let (token, account) = (field("access_token"), field("account_id"));
    let asked = if token.is_empty() {
        Err(failed("Not signed in to Codex"))
    } else {
        let mut headers = vec![("Authorization", format!("Bearer {token}")), ("User-Agent", "codex_cli_rs".to_string())];
        if !account.is_empty() {
            headers.push(("chatgpt-account-id", account));
        }
        let headers: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
        get("https://chatgpt.com/backend-api/wham/usage", &headers, "Sign-in expired · open Codex to renew")
    };
    match asked {
        Ok(json) => parse_codex(&json, time::now_unix()).or_else(codex_from_logs).ok_or_else(|| failed("No limits in the answer")),
        Err(f) if f.too_many => Err(f),
        Err(f) => codex_from_logs().ok_or(f),
    }
}

fn window_name(secs: f64) -> String {
    match secs {
        s if (17000.0..=19000.0).contains(&s) => "Session".into(),
        s if (600_000.0..=610_000.0).contains(&s) => "Week".into(),
        s if (2_400_000.0..=2_700_000.0).contains(&s) => "Month".into(),
        s if s > 0.0 && s < 86400.0 => format!("{} h", (s / 3600.0).round()),
        s if s > 0.0 => format!("{} days", (s / 86400.0).round()),
        _ => "Limit".into(),
    }
}

/// The windows of a Codex answer or log line: their field names differ, the shape doesn't.
fn codex_windows(limits: Option<&Value>, keys: [&str; 2], seconds: (&str, f64), reset_at: &str, reset_after: &str, read_at: i64) -> Vec<Window> {
    let mut windows = Vec::new();
    for key in keys {
        let Some(w) = limits.and_then(|l| l.get(key)).filter(|w| w.is_object()) else { continue };
        let num = |name: &str| w.get(name).and_then(Value::as_f64);
        let Some(used) = num("used_percent") else { continue };
        let secs = num(seconds.0).map_or(0.0, |v| v * seconds.1);
        let resets_at = num(reset_at).filter(|at| *at > 0.0).map(|at| at as i64).or_else(|| num(reset_after).map(|after| read_at + after as i64));
        windows.push(Window { label: window_name(secs), used, resets_at, hours: secs / 3600.0 });
    }
    windows
}

/// ChatGPT's answer: rate_limit.primary_window / secondary_window (used_percent, limit_window_seconds, reset_at or
/// reset_after_seconds). `None`: no limits in it.
pub fn parse_codex(json: &Value, read_at: i64) -> Option<Reading> {
    let windows = codex_windows(json.get("rate_limit"), ["primary_window", "secondary_window"], ("limit_window_seconds", 1.0), "reset_at", "reset_after_seconds", read_at);
    if windows.is_empty() {
        return None;
    }
    let plan = json.get("plan_type").and_then(Value::as_str).filter(|p| !p.is_empty()).map(capital);
    Some(Reading { id: "chatgpt".into(), name: "ChatGPT".into(), plan, windows, read_at })
}

/// The last limits Codex wrote in its newest session log (its token_count events carry rate_limits).
fn codex_from_logs() -> Option<Reading> {
    use std::io::BufRead;
    let mut newest: Option<(std::time::SystemTime, PathBuf)> = None;
    let mut folders = vec![codex_dir().join("sessions")];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let (path, Ok(meta)) = (entry.path(), entry.metadata()) else { continue };
            if meta.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|e| e == "jsonl") {
                let written = meta.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                if newest.as_ref().is_none_or(|(at, _)| written > *at) {
                    newest = Some((written, path));
                }
            }
        }
    }
    let (written, path) = newest?;
    let mut last = None;
    for line in std::io::BufReader::new(std::fs::File::open(path).ok()?).lines().map_while(Result::ok) {
        if line.contains("\"rate_limits\"") {
            last = Some(line);
        }
    }
    codex_log_line(&last?, written.duration_since(std::time::SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64))
}

fn codex_log_line(line: &str, written: i64) -> Option<Reading> {
    let root: Value = serde_json::from_str(line).ok()?;
    let limits = root.get("payload").and_then(|p| p.get("rate_limits")).or_else(|| root.get("rate_limits"));
    let read_at = root.get("timestamp").and_then(Value::as_str).and_then(time::parse_iso).unwrap_or(written);
    let windows = codex_windows(limits, ["primary", "secondary"], ("window_minutes", 60.0), "resets_at", "resets_in_seconds", read_at);
    (!windows.is_empty()).then(|| Reading { id: "chatgpt".into(), name: "ChatGPT".into(), plan: None, windows, read_at })
}

// ───────────── the pace ─────────────

/// Where the window is heading at this rate: the share used by the reset, or (past 100 %) when the limit is
/// reached (unix seconds). Nothing when the reading is over 15 min old, under a tenth of the window has passed, or
/// it's at 0 or 100 %.
pub fn pace(w: &Window, read_at: i64, now: i64) -> (Option<f64>, Option<i64>) {
    let Some(reset) = w.resets_at else { return (None, None) };
    if !w.hours.is_finite() || !w.used.is_finite() || w.hours <= 0.0 || w.used <= 0.0 || w.used >= 100.0
        || now >= reset || read_at > now || now.saturating_sub(read_at) > 15 * 60 {
        return (None, None);
    }
    let len = w.hours * 3600.0;
    let start = reset as f64 - len;
    let elapsed = read_at as f64 - start;
    if elapsed < len * 0.1 {
        return (None, None);
    }
    let projected = w.used * len / elapsed;
    if projected <= 100.0 {
        (Some(projected), None)
    } else {
        (None, Some((start + elapsed * 100.0 / w.used) as i64))
    }
}

/// How close a limit is to running out: where it ends up at this pace (past the limit: first), else how much is
/// used. The page sorts by it.
pub fn risk(w: &Window, read_at: i64, now: i64) -> f64 {
    match pace(w, read_at, now) {
        (_, Some(_)) => 1000.0 + w.used,
        (at_reset, None) => at_reset.unwrap_or(w.used),
    }
}

/// Claude's API-equivalent price per million tokens (in, out), when the model is known.
pub fn price(model: &str) -> Option<(f64, f64)> {
    rates::lookup("claude", model, 0).map(|r| (r.input, r.output))
}

pub fn usd(model: &str, input: i64, output: i64, cache_read: i64, write_5m: i64, write_1h: i64) -> f64 {
    rates::lookup("claude", model, 0).map_or(0.0, |r| r.price(input, output, cache_read, write_5m, write_1h))
}

// ───────────── the cost ─────────────

/// Each provider's use per day and model, as of the last `scan_cost` (`None`: never scanned yet).
pub fn rows() -> Option<Vec<Entry>> {
    lock(&ALL).rows.clone()
}

/// Reads the local logs of the shown providers and Pixo's own meter, and publishes the result for `rows`. Blocks
/// while files are read (run it on a low-priority worker thread); a second call while one runs does nothing.
pub fn scan_cost() -> bool {
    {
        let mut all = lock(&ALL);
        if all.scanning {
            return false;
        }
        all.scanning = true;
    }
    let mut sources = Vec::new();
    let mut add = |provider: &str, root: PathBuf| sources.push(Source { provider: provider.into(), root });
    if shown("claude") {
        add("claude", claude_dir().join("projects"));
    }
    if shown("chatgpt") {
        add("chatgpt", codex_dir().join("sessions"));
        add("chatgpt", codex_dir().join("archived_sessions"));
    }
    if shown("gemini") {
        add("gemini", gemini_dir());
    }
    let today = today();
    let mut found = {
        let mut ledger = lock(&LEDGER);
        let rows = ledger.get_or_insert_with(|| Ledger::new("ai-meter-v2.json")).scan_rows(&sources, today);
        group(rows)
    };
    found.extend(ledger::api_rows());
    if shown("opencode") && ledger::open_code_path().is_file() {
        found.extend(ledger::open_code_rows(&ledger::open_code_path(), today));
    }
    let next = group(&found);
    let mut all = lock(&ALL);
    all.rows = Some(next);
    all.scanning = false;
    true
}

/// One row per provider, day, model and kind of price.
fn group<'a>(rows: impl IntoIterator<Item = &'a Entry>) -> Vec<Entry> {
    let mut next: Vec<Entry> = Vec::new();
    // Borrow keys from the input and preserve first-seen order. Looking up
    // the output linearly for each session scales poorly with long histories.
    let mut indices = std::collections::HashMap::new();
    for row in rows {
        let key = (row.provider.as_str(), row.day, row.model.as_str(), row.reported, row.usd.is_some());
        let index = *indices.entry(key).or_insert(next.len());
        if index == next.len() {
            next.push(row.clone());
            continue;
        }
        let g = &mut next[index];
        g.tokens = g.tokens.saturating_add(row.tokens);
        g.usd = g.usd.zip(row.usd).map(|(a, b)| a + b);
        g.input = g.input.saturating_add(row.input);
        g.output = g.output.saturating_add(row.output);
        g.cached = g.cached.saturating_add(row.cached);
        g.writes = g.writes.saturating_add(row.writes);
    }
    next
}

#[cfg(test)]
pub(crate) fn reset() {
    *lock(&ALL) = All::default();
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn claude_answer() {
        let json = json!({"five_hour": {"utilization": 42.5, "resets_at": "2026-12-19T15:00:00.123456+00:00"}, "seven_day": {"utilization": 10, "resets_at": null}, "seven_day_opus": null, "seven_day_sonnet": {"utilization": "x"}});
        let r = parse_claude(&json, Some("MAX"), 100).expect("limits");
        assert_eq!((r.id.as_str(), r.plan.as_deref(), r.windows.len(), r.read_at), ("claude", Some("Max"), 2, 100));
        assert_eq!(r.windows[0], Window { label: "Session".into(), used: 42.5, resets_at: time::parse_iso("2026-12-19T15:00:00Z"), hours: 5.0 });
        assert_eq!((r.windows[1].label.as_str(), r.windows[1].used, r.windows[1].resets_at), ("Week", 10.0, None));
        assert_eq!(parse_claude(&json!({"error": "x"}), None, 0), None);
        assert_eq!(parse_claude(&json, Some("claude_team_x"), 0).and_then(|r| r.plan).as_deref(), Some("Claude_team_x"));
        assert_eq!(parse_claude(&json, None, 0).and_then(|r| r.plan), None);
    }

    #[test]
    fn codex_answer_and_log() {
        let json = json!({"plan_type": "plus", "rate_limit": {"primary_window": {"used_percent": 12, "limit_window_seconds": 18000, "reset_at": 1_800_000_000}, "secondary_window": {"used_percent": 60.5, "limit_window_seconds": 604800, "reset_after_seconds": 3600}}});
        let r = parse_codex(&json, 1000).expect("limits");
        assert_eq!(r.plan.as_deref(), Some("Plus"));
        assert_eq!(r.windows, [Window { label: "Session".into(), used: 12.0, resets_at: Some(1_800_000_000), hours: 5.0 }, Window { label: "Week".into(), used: 60.5, resets_at: Some(4600), hours: 168.0 }]);
        assert_eq!(parse_codex(&json!({"rate_limit": {}}), 0), None);
        assert_eq!([window_name(7200.0), window_name(259_200.0), window_name(2_592_000.0), window_name(0.0)], ["2 h", "3 days", "Month", "Limit"]);

        let line = r#"{"timestamp":"2026-12-19T10:00:00Z","type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":33,"window_minutes":300,"resets_in_seconds":60},"secondary":{"used_percent":5,"window_minutes":10080,"resets_at":1800000000}}}}"#;
        let r = codex_log_line(line, 5).expect("limits");
        let at = time::parse_iso("2026-12-19T10:00:00Z").unwrap_or(0);
        assert_eq!((r.read_at, r.plan.clone()), (at, None));
        assert_eq!(r.windows, [Window { label: "Session".into(), used: 33.0, resets_at: Some(at + 60), hours: 5.0 }, Window { label: "Week".into(), used: 5.0, resets_at: Some(1_800_000_000), hours: 168.0 }]);
        assert_eq!(codex_log_line("{\"rate_limits\":{}}", 5), None);
        assert_eq!(codex_log_line("broken", 5), None);
    }

    #[test]
    fn pace_and_risk() {
        // a 5-hour window that started an hour ago, 30 % used: 150 % by the reset → the limit comes at 3h20
        let start = 1_000_000;
        let w = Window { label: "Session".into(), used: 30.0, resets_at: Some(start + 5 * 3600), hours: 5.0 };
        let read_at = start + 3600;
        assert_eq!(pace(&w, read_at, read_at), (None, Some(start + 12_000)));
        assert_eq!(risk(&w, read_at, read_at), 1030.0);
        let calm = Window { used: 10.0, ..w.clone() };
        assert_eq!(pace(&calm, read_at, read_at), (Some(50.0), None));
        assert_eq!(risk(&calm, read_at, read_at), 50.0);
        assert_eq!(pace(&calm, read_at, read_at + 16 * 60), (None, None), "an old reading says nothing");
        assert_eq!(risk(&calm, read_at, read_at + 16 * 60), 10.0);
        assert_eq!(pace(&calm, start + 60, start + 60), (None, None), "too early in the window");
        assert_eq!(pace(&Window { used: 100.0, ..w.clone() }, read_at, read_at), (None, None));
        assert_eq!(pace(&Window { resets_at: None, ..w }, read_at, read_at), (None, None));
        assert_eq!(price("claude-opus-4-5"), Some((5.0, 25.0)));
        assert_eq!(usd("unknown", 1, 1, 1, 1, 1), 0.0);
    }

    #[test]
    fn saved_file_round_trips_and_history_fills() {
        let (_guard, dir) = crate::util::testing::data();
        // a file as Pixo 2 wrote it
        std::fs::write(
            dir.join(FILE),
            r#"{"Shown":{"chatgpt":false},"Last":{"claude":{"Id":"claude","Name":"Claude","Plan":"Max","Windows":[{"Label":"Session","Used":42.5,"ResetsAt":"2026-12-19T15:00:00Z","Hours":5},{"Label":"Week","Used":10,"ResetsAt":null,"Hours":168}],"ReadAt":"2026-12-19T12:00:00.1234567Z"}},"History":{"claude|Week":[[1700000000,5],[4102444800,50]]},"View":"pace","Projection":false}"#,
        )
        .expect("write");
        reset();
        assert_eq!((view().as_str(), projection(), shown("chatgpt")), ("pace", false, false));
        let state = cached("claude");
        let last = state.last.expect("kept");
        assert_eq!((last.plan.as_deref(), last.windows.len(), last.read_at, state.error), (Some("Max"), 2, time::parse_iso("2026-12-19T12:00:00Z").unwrap_or(0), None));
        assert_eq!(history("claude", "Week", 1_800_000_000), [(4_102_444_800, 50.0)]);
        assert!(history("claude", "Nope", 0).is_empty());

        set_view("weird");
        assert_eq!(view(), "limits");
        set_view("cost");
        set_projection(true);
        set_shown("chatgpt", true);
        {
            let mut all = lock(&ALL);
            remember(all.store(), &last);
            remember(all.store(), &last);
            all.save();
        }
        assert_eq!(history("claude", "Session", 0).len(), 1, "one point per ten minutes unless it moved");
        reset();
        assert_eq!((view().as_str(), projection(), shown("chatgpt")), ("cost", true, true));
        assert_eq!(cached("claude").last, Some(last));
        assert_eq!(history("claude", "Week", 0).len(), 2, "the far-future test point and the new one; the 2023 one is past 8 days");
    }

    #[test]
    fn groups_rows() {
        let row = |provider: &str, model: &str, usd: Option<f64>, tokens: i64| Entry { provider: provider.into(), model: model.into(), day: 5, tokens, usd, input: tokens, ..Default::default() };
        let got = group(&[row("claude", "a", Some(1.0), 10), row("gemini", "a", None, 1), row("claude", "a", Some(0.5), 5), row("claude", "a", None, 2), row("claude", "b", Some(1.0), 1)]);
        assert_eq!(got.iter().map(|r| (r.provider.as_str(), r.model.as_str(), r.usd, r.tokens, r.input)).collect::<Vec<_>>(), [("claude", "a", Some(1.5), 15, 15), ("gemini", "a", None, 1, 1), ("claude", "a", None, 2, 2), ("claude", "b", Some(1.0), 1, 1)]);
    }
}
