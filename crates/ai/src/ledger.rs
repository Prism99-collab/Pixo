//! What the AI tools on this PC used, per day and model: read from the logs Claude Code, Codex and Gemini CLI keep
//! (and OpenCode's database), plus Pixo's own requests. Only token counts and model identifiers leave the reader:
//! no prompts, file paths, credentials or conversation text are copied to the usage cache.
//!
//! `Ledger::scan` reads files (only what was added since the last scan): run it on a worker thread. The cache
//! (`ai-meter-v2.json`) and Pixo's own meter (`ai-model-usage.json`) have Pixo 2's shape.

use crate::rates;
use crate::spending;
use crate::util::{day_from_iso, day_start, hex_upper, local_day, lock, sha256, today, ymd};
use pixo_core::{paths, store, time};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::SystemTime;

/// One provider's use of one model on one day.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Entry {
    pub provider: String,
    pub model: String,
    /// The local calendar day, as days since 1970-01-01.
    #[serde(with = "day_iso")]
    pub day: i32,
    pub tokens: i64,
    /// What it cost in USD (`None`: no price known for this model).
    pub usd: Option<f64>,
    pub input: i64,
    pub output: i64,
    pub cached: i64,
    pub writes: i64,
    /// The provider stated the cost itself (else it's worked out from the price list).
    pub reported: bool,
}

/// A calendar day, written the way C# wrote a date.
mod day_iso {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(day: &i32, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&format!("{}T00:00:00", crate::util::ymd(*day)))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<i32, D::Error> {
        // (not a date, or C#'s "no date yet": before everything)
        Ok(Option::<String>::deserialize(d)?.and_then(|text| crate::util::day_from_iso(&text)).filter(|day| *day > -100_000).unwrap_or(i32::MIN))
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub tokens: i64,
    pub usd: f64,
    /// Some of it has no known price (the amount is a floor).
    pub missing: bool,
    pub has_price: bool,
}

impl Summary {
    /// "$1,234.50", "≥$0.40" (some unpriced), "<$0.01", or "—" when nothing is priced.
    pub fn amount(&self) -> String {
        if !self.has_price {
            return "—".into();
        }
        let floor = if self.missing { "≥" } else { "" };
        if self.usd > 0.0 && self.usd < 0.01 {
            // A partial sum is a lower bound. The total could exceed a cent.
            if self.missing {
                let mills = (self.usd * 1000.).floor() as u32;
                return if mills == 0 { ">$0".into() } else { format!("≥$0.{mills:03}") };
            }
            return "<$0.01".into();
        }
        let value = self.usd * 100.0;
        let cents = if self.missing { value.floor() } else { value.round() } as i64;
        let whole = (cents / 100).to_string();
        let mut grouped = String::new();
        for (i, c) in whole.chars().enumerate() {
            if i > 0 && (whole.len() - i) % 3 == 0 {
                grouped.push(',');
            }
            grouped.push(c);
        }
        format!("{floor}${grouped}.{:02}", cents % 100)
    }
}

impl Summary {
    pub fn add_entry(&mut self, row: &Entry) {
        self.tokens = self.tokens.saturating_add(row.tokens);
        match row.usd {
            Some(value) => {
                self.usd += value;
                self.has_price = true;
            }
            None => self.missing = true,
        }
    }
}

pub fn sum<'a>(rows: impl IntoIterator<Item = &'a Entry>) -> Summary {
    let mut s = Summary::default();
    for row in rows {
        s.add_entry(row);
    }
    s
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct Cursor {
    offset: u64,
    created: i64,
    modified: i64,
    model: String,
    last: Vec<i64>,
}

static MONTHLY: AtomicBool = AtomicBool::new(false);

/// A month limit is set: usage is kept from the first of the month (else for seven days).
pub fn set_monthly(on: bool) {
    MONTHLY.store(on, Ordering::Relaxed);
}

pub fn monthly() -> bool {
    MONTHLY.load(Ordering::Relaxed)
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct Cache {
    #[serde(with = "day_iso")]
    from: i32,
    files: BTreeMap<String, Cursor>,
    events: BTreeMap<String, Entry>,
}

impl Default for Cache {
    fn default() -> Self {
        Cache { from: i32::MIN, files: BTreeMap::new(), events: BTreeMap::new() }
    }
}

fn hash(value: &str) -> String {
    hex_upper(&sha256(value.as_bytes()))[..32].to_string()
}

fn name(value: &str) -> String {
    if !value.is_empty() && value.len() <= 120 && value.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_' | b':' | b'/')) {
        value.to_string()
    } else {
        "Unknown model".into()
    }
}

static NULL: Value = Value::Null;

fn prop<'a>(e: &'a Value, key: &str) -> &'a Value {
    e.get(key).unwrap_or(&NULL)
}

fn text<'a>(e: &'a Value, key: &str) -> &'a str {
    prop(e, key).as_str().unwrap_or("")
}

fn number(e: &Value, key: &str) -> i64 {
    prop(e, key).as_i64().filter(|v| (0..100_000_000_000_000).contains(v)).unwrap_or(0)
}

#[allow(clippy::too_many_arguments)]
fn measure(provider: &str, model: &str, day: i32, input: i64, output: i64, cached: i64, write: i64, hour: i64, total: i64, amount: Option<f64>) -> Option<Entry> {
    let parts = input + output + cached + write + hour;
    let total = if total == 0 { parts } else { total };
    if total <= 0 || input.min(output).min(cached.min(write)) < 0 {
        return None;
    }
    let rate = rates::lookup(provider, model, input + cached + write + hour);
    let estimate = if total == parts { rate.map(|r| r.price(input, output, cached, write, hour)) } else { None };
    Some(Entry { provider: provider.into(), model: name(model), day, tokens: total, usd: amount.or(estimate), input, output, cached, writes: write + hour, reported: amount.is_some() })
}

/// One line of a tool's log → what it used (and an id that tells the same event apart when it's logged twice).
fn read_event(provider: &str, root: &Value, cursor: &mut Cursor) -> Option<(Entry, String)> {
    let kind = text(root, "type");
    let data = prop(root, "payload");
    if provider == "chatgpt" && kind == "turn_context" {
        cursor.model = name(text(data, "model"));
        return None;
    }
    let stamp = text(root, "timestamp");
    let day = local_day(time::parse_iso(stamp)?);
    if provider == "chatgpt" && kind == "event_msg" && text(data, "type") == "token_count" {
        let info = prop(data, "info");
        // Codex repeats cumulative samples on quota updates. Cached tokens are
        // inside input, and reasoning tokens are already included in output.
        let counts = |t: &Value| vec![number(t, "input_tokens"), number(t, "cached_input_tokens"), number(t, "cache_write_input_tokens"), number(t, "output_tokens"), number(t, "total_tokens")];
        let all = counts(prop(info, "total_token_usage"));
        let last = counts(prop(info, "last_token_usage"));
        let mut delta = last.clone();
        if all[4] > 0 {
            let prev = std::mem::replace(&mut cursor.last, all.clone());
            if prev.len() == 5 && all == prev {
                return None;
            }
            if prev.len() == 5 && all[4] >= prev[4] && all.iter().zip(&prev).all(|(v, p)| v >= p) {
                delta = all.iter().zip(&prev).map(|(v, p)| v - p).collect();
            } else if delta[4] == 0 {
                delta = all.clone();
            }
        }
        // Forked and archived transcripts can repeat a sample under another path.
        let join = |v: &[i64]| v.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
        let id = format!("{stamp}|{}|{}", join(&all), join(&last));
        let model = [text(info, "model"), text(data, "model"), cursor.model.as_str()].into_iter().find(|m| !m.is_empty()).unwrap_or("").to_string();
        return measure(provider, &model, day, delta[0] - delta[1] - delta[2], delta[3], delta[1], delta[2], 0, delta[4], None).map(|e| (e, id));
    }
    if provider == "claude" && kind == "assistant" {
        let msg = prop(root, "message");
        let model = text(msg, "model");
        if model.starts_with('<') {
            return None;
        }
        let u = prop(msg, "usage");
        let creation = prop(u, "cache_creation");
        let hour = number(creation, "ephemeral_1h_input_tokens");
        let write = number(creation, "ephemeral_5m_input_tokens").max(number(u, "cache_creation_input_tokens") - hour);
        let mut id = format!("{}|{}", text(msg, "id"), text(root, "requestId"));
        if id == "|" {
            id = text(root, "uuid").to_string();
        }
        return measure(provider, model, day, number(u, "input_tokens"), number(u, "output_tokens"), number(u, "cache_read_input_tokens"), write, hour, 0, None).map(|e| (e, id));
    }
    if provider == "gemini" && kind == "gemini" {
        let u = prop(root, "tokens");
        let cache = number(u, "cached");
        return measure(provider, text(root, "model"), day, number(u, "input") + number(u, "tool") - cache, number(u, "output") + number(u, "thoughts"), cache, 0, 0, number(u, "total"), None)
            .map(|e| (e, text(root, "id").to_string()));
    }
    None
}

/// Pixo's own requests: only the provider's final meter (the `usage` object of an answer), never a tokenizer guess.
fn from_api(provider: &str, model: &str, u: &Value, day: i32) -> Option<Entry> {
    let (input, output) = (number(u, "prompt_tokens"), number(u, "completion_tokens"));
    let cached = number(prop(u, "prompt_tokens_details"), "cached_tokens");
    let amount = prop(u, "cost").as_f64().filter(|usd| *usd >= 0.0);
    measure(provider, model, day, input - cached, output, cached, 0, 0, number(u, "total_tokens"), amount)
}

/// .NET's file-time ticks, as Pixo 2 stored them (so its cache keeps working).
fn ticks(t: std::io::Result<SystemTime>) -> i64 {
    t.ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| (d.as_nanos() / 100) as i64 + 621_355_968_000_000_000)
}

/// Where a tool keeps its logs.
#[derive(Clone, Debug, Default)]
pub struct Source {
    pub provider: String,
    pub root: PathBuf,
}

/// The reader of the tools' logs, with its cache of what was already counted.
pub struct Ledger {
    cache_file: PathBuf,
    state: Cache,
    dirty: bool,
}

impl Ledger {
    /// `name`: the cache's file in Pixo's data folder.
    pub fn new(name: &str) -> Ledger {
        let cache_file = paths::data(name);
        Ledger { state: store::load_path(&cache_file).unwrap_or_default(), cache_file, dirty: false }
    }

    /// Reads what the logs gained since the last scan and gives every day's use in the period (seven days, or
    /// the month). Blocks while files are read: the first scan of a busy month can take seconds.
    pub fn scan(&mut self, sources: &[Source], today: i32) -> Vec<Entry> {
        self.scan_rows(sources, today).cloned().collect()
    }

    /// Aggregate directly from the ledger without duplicating every event and string.
    pub(crate) fn scan_rows(&mut self, sources: &[Source], today: i32) -> impl Iterator<Item = &Entry> {
        let from = spending::start(today, monthly());
        // A month alert can extend the scan beyond the usual seven days. Replay
        // older log entries once, with the same deduplication keys.
        if from < self.state.from || (self.state.from == i32::MIN && monthly()) {
            self.state.files.clear();
        }
        if self.state.from != from {
            self.dirty = true;
            self.state.from = from;
        }
        let before = self.state.events.len();
        self.state.events.retain(|_, e| e.day >= from && e.day <= today);
        self.dirty |= self.state.events.len() != before;
        let mut live = BTreeSet::new();
        let oldest = day_start(from - 1);
        for source in sources {
            let gemini = source.provider == "gemini";
            for file in walk(&source.root) {
                let Ok(meta) = fs::metadata(&file) else { continue };
                let written = meta.modified().ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
                if written < oldest {
                    continue;
                }
                if gemini && file.parent().and_then(Path::file_name).is_none_or(|n| n != "chats") {
                    continue;
                }
                let ext = file.extension().and_then(|e| e.to_str()).unwrap_or("");
                let legacy = gemini && ext == "json";
                if !legacy && ext != "jsonl" {
                    continue;
                }
                let key = hash(&format!("{}|{}", source.provider, file.display()));
                live.insert(key.clone());
                self.read_file(&file, &meta, &key, &source.provider, legacy, from, today);
            }
        }
        let before = self.state.files.len();
        self.state.files.retain(|k, _| live.contains(k));
        self.dirty |= self.state.files.len() != before;
        if self.dirty {
            if store::save_path(&self.cache_file, &self.state) {
                self.dirty = false;
            } else {
                pixo_core::log!("usage cache: not saved");
            }
        }
        self.state.events.values()
    }

    #[allow(clippy::too_many_arguments)]
    fn read_file(&mut self, file: &Path, meta: &fs::Metadata, key: &str, provider: &str, legacy: bool, from: i32, today: i32) {
        let (created, modified, length) = (ticks(meta.created()), ticks(meta.modified()), meta.len());
        let known = self.state.files.get(key).filter(|c| c.created == created && length >= c.offset && !(c.offset == length && c.modified != modified));
        let mut cursor = known.cloned().unwrap_or(Cursor { created, ..Default::default() });
        if cursor.offset == length && cursor.modified == modified {
            return;
        }
        let Ok(mut fs) = fs::File::open(file) else { return };
        let events = &mut self.state.events;
        let mut count = |root: &Value, index: u64, cursor: &mut Cursor| {
            let Some((row, id)) = read_event(provider, root, cursor) else { return };
            if row.day < from || row.day > today {
                return;
            }
            let hash = hash(&format!("{provider}|{}", if id.is_empty() { format!("{key}:{index}") } else { id }));
            // A final assistant message can replace an earlier partial token count.
            if events.get(&hash).is_none_or(|old| row.tokens >= old.tokens) {
                events.insert(hash, row);
            }
        };
        if legacy {
            let mut bytes = Vec::new();
            if fs.read_to_end(&mut bytes).is_err() {
                return;
            }
            let Ok(doc) = serde_json::from_slice::<Value>(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes)) else { return };
            for (i, msg) in prop(&doc, "messages").as_array().into_iter().flatten().enumerate() {
                count(msg, i as u64, &mut cursor);
            }
            cursor.offset = bytes.len() as u64;
        } else {
            if fs.seek(SeekFrom::Start(cursor.offset)).is_err() {
                return;
            }
            // Keep byte offsets (UTF-8, including CRLF). A partial last record stays
            // unread until the app finishes it. Skip giant media records as one line.
            let mut buffer = vec![0u8; 65536];
            let mut line: Vec<u8> = Vec::new();
            let mut skip = false;
            let mut position = cursor.offset;
            loop {
                let length = match fs.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                position += length as u64;
                let mut start = 0;
                while start < length {
                    let end = buffer[start..length].iter().position(|b| *b == b'\n').map(|i| start + i);
                    let piece = &buffer[start..end.unwrap_or(length)];
                    if line.len() + piece.len() > 32 * 1024 * 1024 {
                        skip = true;
                        line = Vec::new();
                    }
                    if !skip {
                        line.extend_from_slice(piece);
                    }
                    let Some(end) = end else { break };
                    if !skip {
                        let bytes = line.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&line);
                        let has = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
                        let candidate = match provider {
                            "claude" => has(b"\"usage\""),
                            "chatgpt" => has(b"\"token_count\"") || has(b"\"turn_context\""),
                            _ => has(b"\"tokens\""),
                        };
                        if candidate {
                            if let Ok(doc) = serde_json::from_slice::<Value>(bytes) {
                                let at = cursor.offset;
                                count(&doc, at, &mut cursor);
                            }
                        }
                    }
                    start = end + 1;
                    cursor.offset = position - length as u64 + start as u64;
                    line.clear();
                    skip = false;
                }
            }
        }
        cursor.modified = modified;
        self.state.files.insert(key.to_string(), cursor);
        self.dirty = true;
    }
}

/// Every file under a folder (links to elsewhere aren't followed; what can't be opened is skipped).
fn walk(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                folders.push(entry.path());
            } else if entry.file_name().to_string_lossy().contains(".json") {
                found.push(entry.path());
            }
        }
    }
    found
}

// ───────────────────────────── OpenCode's database ─────────────────────────────

pub fn open_code_path() -> PathBuf {
    let home = std::env::var_os("XDG_DATA_HOME").filter(|h| !h.is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join(".local").join("share"));
    home.join("opencode").join("opencode.db")
}

mod sqlite {
    //! Windows' own SQLite, read-only, one query with one number bound: all that's needed here.
    use std::ffi::{c_char, c_int, c_void, CStr, CString};
    use std::path::Path;

    #[link(name = "winsqlite3", kind = "raw-dylib")]
    extern "system" {
        fn sqlite3_open_v2(filename: *const c_char, db: *mut *mut c_void, flags: c_int, vfs: *const c_char) -> c_int;
        fn sqlite3_close(db: *mut c_void) -> c_int;
        fn sqlite3_prepare_v2(db: *mut c_void, sql: *const c_char, bytes: c_int, stmt: *mut *mut c_void, tail: *mut *const c_char) -> c_int;
        fn sqlite3_bind_int64(stmt: *mut c_void, index: c_int, value: i64) -> c_int;
        fn sqlite3_step(stmt: *mut c_void) -> c_int;
        fn sqlite3_column_count(stmt: *mut c_void) -> c_int;
        fn sqlite3_column_text(stmt: *mut c_void, col: c_int) -> *const c_char;
        fn sqlite3_finalize(stmt: *mut c_void) -> c_int;
    }

    /// Every row as texts ("" for an empty cell). `None`: the database or the query couldn't be read to the end.
    pub fn read(file: &Path, sql: &str, arg: i64) -> Option<Vec<Vec<String>>> {
        let file = CString::new(file.to_string_lossy().as_bytes()).ok()?;
        let sql = CString::new(sql).ok()?;
        let mut rows = Vec::new();
        unsafe {
            let mut db = std::ptr::null_mut();
            if sqlite3_open_v2(file.as_ptr(), &mut db, 1 /* read only */, std::ptr::null()) != 0 {
                sqlite3_close(db);
                return None;
            }
            let mut st = std::ptr::null_mut();
            if sqlite3_prepare_v2(db, sql.as_ptr(), -1, &mut st, std::ptr::null_mut()) != 0 {
                sqlite3_close(db);
                return None;
            }
            sqlite3_bind_int64(st, 1, arg);
            let cols = sqlite3_column_count(st);
            let mut status;
            loop {
                status = sqlite3_step(st);
                if status != 100 {
                    break; // (100: a row)
                }
                let row = (0..cols)
                    .map(|i| {
                        let cell = sqlite3_column_text(st, i);
                        if cell.is_null() {
                            String::new()
                        } else {
                            CStr::from_ptr(cell).to_string_lossy().into_owned()
                        }
                    })
                    .collect();
                rows.push(row);
            }
            sqlite3_finalize(st);
            sqlite3_close(db);
            (status == 101).then_some(rows)
        }
    }
}

/// OpenCode's use, from its database (only the metering fields are read). Blocks while it's read. Both the
/// current and the previous OpenCode schemas store the assistant counters as JSON, but differ in table name.
pub fn open_code_rows(path: &Path, today: i32) -> Vec<Entry> {
    let since = day_start(spending::start(today, monthly())) * 1000;
    for (table, filter) in [("session_message", "type='assistant'"), ("message", "json_extract(data,'$.role')='assistant'")] {
        let sql = format!(
            "SELECT time_created,
  coalesce(json_extract(data,'$.model.id'),json_extract(data,'$.modelID')),
  coalesce(json_extract(data,'$.model.providerID'),json_extract(data,'$.providerID')),
  json_extract(data,'$.tokens.input'), json_extract(data,'$.tokens.output'),
  json_extract(data,'$.tokens.reasoning'), json_extract(data,'$.tokens.cache.read'),
  json_extract(data,'$.tokens.cache.write'),json_extract(data,'$.cost')
FROM {table} WHERE time_created>=? AND json_valid(data) AND {filter}"
        );
        let Some(found) = sqlite::read(path, &sql, since) else { continue };
        let mut rows = Vec::new();
        for row in found.iter().filter(|r| r.len() == 9) {
            let Some(epoch) = row[0].parse::<i64>().ok().filter(|e| (0..253_402_300_800_000).contains(e)) else { continue };
            let day = local_day(epoch / 1000);
            if day > today {
                continue;
            }
            let n = |i: usize| row[i].parse::<i64>().ok().filter(|n| (0..100_000_000_000_000).contains(n)).unwrap_or(0);
            let cost = row[8].parse::<f64>().ok().filter(|usd| *usd >= 0.0);
            let model = if row[2].is_empty() { row[1].clone() } else { format!("{}/{}", row[2], row[1]) };
            rows.extend(measure("opencode", &model, day, n(3), n(4) + n(5), n(6), n(7), 0, 0, cost));
        }
        return rows;
    }
    Vec::new()
}

// ───────────────────────────── Pixo's own requests ─────────────────────────────

const API_FILE: &str = "ai-model-usage.json";
static API: Mutex<Option<Vec<Entry>>> = Mutex::new(None);

fn api_rows_in(api: &mut Option<Vec<Entry>>) -> &mut Vec<Entry> {
    let rows = api.get_or_insert_with(|| store::load(API_FILE).unwrap_or_default());
    let today = today();
    // Chat always shows the current month, even without a monthly budget.
    // Unlike tool logs this file is the only source and cannot be rescanned.
    let from = spending::start(today, true);
    let before = rows.len();
    rows.retain(|r| r.day >= from && r.day <= today);
    if rows.len() != before {
        store::save(API_FILE, rows);
    }
    rows
}

/// What Pixo's own chat used, per day, provider and model, in the period. Quick (read once, then from memory).
pub fn api_rows() -> Vec<Entry> {
    api_rows_in(&mut lock(&API)).clone()
}

/// Adds an answer's `usage` object (as the provider sent it) to Pixo's own meter. Writes one small file.
pub fn record(provider: &str, model: &str, usage: Option<&Value>) {
    let Some(row) = usage.and_then(|u| from_api(provider, model, u, today())) else { return };
    let mut api = lock(&API);
    let rows = api_rows_in(&mut api);
    match rows.iter_mut().find(|r| r.model == row.model && r.provider == provider && r.day == row.day && r.reported == row.reported && r.usd.is_some() == row.usd.is_some()) {
        Some(r) => {
            r.input += row.input;
            r.output += row.output;
            r.cached += row.cached;
            r.writes += row.writes;
            r.tokens += row.tokens;
            r.usd = r.usd.zip(row.usd).map(|(a, b)| a + b);
        }
        None => rows.push(row),
    }
    store::save(API_FILE, rows);
}

/// A day number as `yyyy-MM-dd` (an alert's stamp, a label).
pub fn day_text(day: i32) -> String {
    ymd(day)
}

/// The day a date C# wrote falls on (see `Entry::day`).
pub fn day_of_text(text: &str) -> Option<i32> {
    day_from_iso(text)
}

#[cfg(test)]
pub(crate) fn reset() {
    *lock(&API) = None;
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn amounts() {
        let s = |usd: f64, missing: bool, has_price: bool| Summary { tokens: 0, usd, missing, has_price }.amount();
        assert_eq!(s(0.0, true, false), "—");
        assert_eq!(s(1234.5, false, true), "$1,234.50");
        assert_eq!(s(1234567.891, false, true), "$1,234,567.89");
        assert_eq!(s(0.004, false, true), "<$0.01");
        assert_eq!(s(0.0047, true, true), "≥$0.004");
        assert_eq!(s(0.0001, true, true), ">$0");
        assert_eq!(s(0.019, true, true), "≥$0.01");
        assert_eq!(s(0.4, true, true), "≥$0.40");
        assert_eq!(s(0.0, false, true), "$0.00");
    }

    #[test]
    fn claude_codex_and_gemini_events() {
        let mut c = Cursor::default();
        let claude = json!({"type": "assistant", "timestamp": "2026-12-19T10:00:00.000Z", "requestId": "req_1", "message": {"id": "msg_1", "model": "claude-sonnet-4-5-20250929",
            "usage": {"input_tokens": 100, "output_tokens": 50, "cache_read_input_tokens": 1000, "cache_creation_input_tokens": 300, "cache_creation": {"ephemeral_1h_input_tokens": 100, "ephemeral_5m_input_tokens": 200}}}});
        let (e, id) = read_event("claude", &claude, &mut c).expect("an entry");
        assert_eq!((id.as_str(), e.model.as_str(), e.tokens, e.input, e.output, e.cached, e.writes, e.reported), ("msg_1|req_1", "claude-sonnet-4-5-20250929", 1450, 100, 50, 1000, 300, false));
        let want = (3.0 * (100.0 + 1.25 * 200.0 + 2.0 * 100.0) + 15.0 * 50.0 + 0.30 * 1000.0) / 1e6;
        assert!((e.usd.unwrap_or(0.0) - want).abs() < 1e-12);
        assert!(read_event("claude", &json!({"type": "assistant", "timestamp": "2026-12-19T10:00:00Z", "message": {"model": "<synthetic>", "usage": {"input_tokens": 5}}}), &mut c).is_none());
        assert!(read_event("claude", &json!({"type": "assistant", "timestamp": "nope", "message": {"model": "m", "usage": {"input_tokens": 5}}}), &mut c).is_none());

        // Codex: the model comes from the turn's context, samples are cumulative and repeat
        assert!(read_event("chatgpt", &json!({"type": "turn_context", "payload": {"model": "gpt-5.1-codex"}}), &mut c).is_none());
        let sample = |total: [i64; 5], last: [i64; 5]| {
            let usage = |v: [i64; 5]| json!({"input_tokens": v[0], "cached_input_tokens": v[1], "cache_write_input_tokens": v[2], "output_tokens": v[3], "total_tokens": v[4]});
            json!({"type": "event_msg", "timestamp": "2026-12-19T10:00:00Z", "payload": {"type": "token_count", "info": {"total_token_usage": usage(total), "last_token_usage": usage(last)}}})
        };
        let (first, _) = read_event("chatgpt", &sample([1000, 400, 0, 100, 1100], [1000, 400, 0, 100, 1100]), &mut c).expect("first");
        assert_eq!((first.model.as_str(), first.input, first.cached, first.output, first.tokens), ("gpt-5.1-codex", 600, 400, 100, 1100));
        assert!(read_event("chatgpt", &sample([1000, 400, 0, 100, 1100], [1000, 400, 0, 100, 1100]), &mut c).is_none(), "the same sample again counts nothing");
        let (second, _) = read_event("chatgpt", &sample([1500, 600, 0, 150, 1650], [9, 9, 9, 9, 9]), &mut c).expect("second");
        assert_eq!((second.input, second.cached, second.output, second.tokens), (300, 200, 50, 550), "the difference from the last sample, whatever 'last' says");

        let gemini = json!({"type": "gemini", "id": "g1", "timestamp": "2026-12-19T10:00:00Z", "model": "gemini-2.5-flash", "tokens": {"input": 100, "output": 20, "cached": 40, "thoughts": 5, "tool": 10, "total": 135}});
        let (g, id) = read_event("gemini", &gemini, &mut c).expect("gemini");
        assert_eq!((id.as_str(), g.input, g.output, g.cached, g.tokens, g.usd.is_some()), ("g1", 70, 25, 40, 135, true));
        assert!(read_event("gemini", &json!({"type": "user", "timestamp": "2026-12-19T10:00:00Z"}), &mut c).is_none());

        let api = from_api("openrouter", "weird model!", &json!({"prompt_tokens": 100, "completion_tokens": 20, "total_tokens": 120, "cost": 0.0012, "prompt_tokens_details": {"cached_tokens": 30}}), 5).expect("api");
        assert_eq!((api.model.as_str(), api.input, api.cached, api.usd, api.reported), ("Unknown model", 70, 30, Some(0.0012), true));
        assert!(from_api("gemini", "m", &json!({}), 5).is_none());
    }

    #[test]
    fn scans_only_what_was_added_and_counts_each_event_once() {
        let (_guard, dir) = crate::util::testing::data();
        let root = dir.join("claude-logs");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("project")).expect("folder");
        let _ = fs::remove_file(dir.join("meter-test.json"));
        let today = today();
        let stamp = time::iso_utc(time::now_unix());
        let line = |id: &str, input: i64| format!("{}\n", json!({"type": "assistant", "timestamp": stamp, "message": {"id": id, "model": "claude-haiku-4-5", "usage": {"input_tokens": input, "output_tokens": 1}}}));
        let log = root.join("project").join("session.jsonl");
        // a partial count then the final one for the same message, a line that isn't usage, and one cut short
        let half = line("msg_3", 7);
        fs::write(&log, format!("{}{}{}{}", line("msg_1", 10), line("msg_1", 30), "{\"type\":\"user\",\"text\":\"my prompt\"}\r\n", &half[..half.len() / 2])).expect("write");
        fs::write(root.join("project").join("notes.json"), "{}").expect("write");

        let sources = [Source { provider: "claude".into(), root: root.clone() }, Source { provider: "chatgpt".into(), root: dir.join("no-such-folder") }];
        set_monthly(false);
        let mut ledger = Ledger::new("meter-test.json");
        let rows = ledger.scan(&sources, today);
        assert_eq!(rows.iter().map(|r| (r.tokens, r.day)).collect::<Vec<_>>(), [(31, today)]);

        // the cut line is finished and another message follows: a new reader picks up where the last one stopped
        fs::write(&log, format!("{}{}{}{}{}", line("msg_1", 10), line("msg_1", 30), "{\"type\":\"user\",\"text\":\"my prompt\"}\r\n", half, line("msg_4", 100))).expect("write");
        let mut again = Ledger::new("meter-test.json");
        let mut tokens: Vec<i64> = again.scan(&sources, today).iter().map(|r| r.tokens).collect();
        tokens.sort();
        assert_eq!(tokens, [8, 31, 101]);
        let cache = fs::read_to_string(dir.join("meter-test.json")).unwrap_or_default();
        assert!(cache.contains("\"Events\"") && cache.contains("\"Files\"") && !cache.contains("my prompt") && !cache.contains("session.jsonl"));
        // the log is gone: its events stay for the period, its cursor goes
        fs::remove_file(&log).expect("remove");
        assert_eq!(again.scan(&sources, today).len(), 3);
        assert!(again.state.files.is_empty());
    }

    #[test]
    fn pixos_own_meter_adds_up() {
        let (_guard, dir) = crate::util::testing::data();
        // a file as Pixo 2 wrote it: one row of today, one too old to count
        let today_text = format!("{}T00:00:00", day_text(today()));
        fs::write(
            dir.join(API_FILE),
            format!(r#"[{{"Provider":"gemini","Model":"gemini-2.5-flash","Day":"{today_text}","Tokens":120,"Usd":0.00008,"Input":100,"Output":20,"Cached":0,"Writes":0,"Reported":false}},{{"Provider":"groq","Model":"x","Day":"2020-01-01T00:00:00+01:00","Tokens":5,"Usd":null,"Input":5,"Output":0,"Cached":0,"Writes":0,"Reported":false}}]"#),
        )
        .expect("write");
        reset();
        set_monthly(false);
        assert_eq!(api_rows().len(), 1);
        record("gemini", "gemini-2.5-flash", Some(&json!({"prompt_tokens": 50, "completion_tokens": 10, "total_tokens": 60})));
        record("gemini", "gemini-2.5-flash", Some(&json!({"prompt_tokens": 50, "completion_tokens": 10, "total_tokens": 60})));
        record("gemini", "gemini-2.5-flash", None);
        record("openrouter", "some/model:free", Some(&json!({"prompt_tokens": 5, "completion_tokens": 5, "total_tokens": 10, "cost": 0})));
        let rows = api_rows();
        assert_eq!(rows.iter().filter(|r| r.provider == "gemini").map(|r| (r.tokens, r.input, r.output)).collect::<Vec<_>>(), [(240, 200, 40)]);
        assert_eq!(rows.iter().filter(|r| r.provider == "openrouter").map(|r| (r.tokens, r.usd, r.reported)).collect::<Vec<_>>(), [(10, Some(0.0), true)]);
        reset();
        assert_eq!(api_rows(), rows, "it's all on disk");
        assert_eq!(day_of_text(&format!("{}T00:00:00", day_text(7))), Some(7));
    }

    #[test]
    fn opencode_database_missing_or_broken_is_just_empty() {
        let (_guard, dir) = crate::util::testing::data();
        assert!(open_code_rows(&dir.join("no-such.db"), today()).is_empty());
        fs::write(dir.join("broken.db"), b"not a database").expect("write");
        assert!(open_code_rows(&dir.join("broken.db"), today()).is_empty());
        assert!(open_code_path().ends_with("opencode/opencode.db"));
    }
}
