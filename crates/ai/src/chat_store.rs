//! The chats kept on this PC (when Preferences allow it): one small file each in the data folder's `chats`, the
//! newest 60 kept. The files have Pixo 2's exact shape, so its chats open here. Nothing leaves the PC from here.
//!
//! Every call reads or writes files (small ones): quick, but not for a drawing loop. `latest` and `count` are kept
//! in memory and only look at the folder's date.

use crate::util::{iso_local, lock, text_of};
use pixo_core::{paths, store, time};
use serde_json::{json, Value};
use std::borrow::Cow;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::SystemTime;

/// One conversation with the AI: its messages as sent to the model (the system prompt is added at send time),
/// plus the fields only Pixo reads (`shown`, `at`, `stepState`…).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatSession {
    /// `yyyyMMdd-HHmmss-xxxxxx`: also the file's name.
    pub id: String,
    pub title: String,
    /// Unix seconds.
    pub created: i64,
    pub updated: i64,
    pub model: String,
    pub messages: Vec<Value>,
}

impl ChatSession {
    /// An empty chat, started now.
    pub fn new() -> ChatSession {
        static N: AtomicU32 = AtomicU32::new(0);
        let now = time::now_unix();
        let t = time::local_from_unix(now);
        let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
        let seed = format!("{now} {nanos} {} {} {}", time::tick_ms(), std::process::id(), N.fetch_add(1, Ordering::Relaxed));
        let tail = crate::util::hex_upper(&crate::util::sha256(seed.as_bytes())[..3]).to_lowercase();
        ChatSession { id: format!("{:04}{:02}{:02}-{:02}{:02}{:02}-{tail}", t.year, t.month, t.day, t.hour, t.minute, t.second), created: now, updated: now, ..Default::default() }
    }

    /// The user's own messages (not the ones Pixo added for the model).
    pub fn user_turns(&self) -> usize {
        user_turns(&self.messages)
    }
}

fn user_turns(messages: &[Value]) -> usize {
    messages.iter().filter(|m| m.get("role").and_then(Value::as_str) == Some("user") && m.get("auto").is_none_or(Value::is_null)).count()
}

/// A chat in a list: enough to show it without its messages.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    pub id: String,
    pub title: String,
    /// Unix seconds.
    pub updated: i64,
    pub turns: usize,
    pub model: String,
}

const KEEP: usize = 60;
static KEEP_DAYS: AtomicI32 = AtomicI32::new(0);

/// Chats older than this many days are deleted (0: only the newest 60 are kept).
pub fn set_keep_days(days: i32) {
    KEEP_DAYS.store(days, Ordering::Relaxed);
}

pub fn folder() -> PathBuf {
    paths::data("chats")
}

fn file_of(id: &str) -> PathBuf {
    // (an id is a file name, never a path)
    folder().join(format!("{}.json", id.replace(['\\', '/', ':'], "_")))
}

/// The chat files, newest first by the file's own date.
fn files() -> Vec<(PathBuf, SystemTime, u64)> {
    let mut list: Vec<_> = fs::read_dir(folder())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("json")))
        .filter_map(|e| e.metadata().ok().filter(|m| m.is_file()).map(|m| (e.path(), m.modified().unwrap_or(SystemTime::UNIX_EPOCH), m.len())))
        .collect();
    list.sort_by(|a, b| b.1.cmp(&a.1));
    list
}

/// How many chats are kept and how much room they take.
pub fn usage() -> (usize, u64) {
    let files = files();
    (files.len(), files.iter().map(|f| f.2).sum())
}

/// What a chat keeps on disk: the words, not the bulk. Long results of older steps (a web page it read, a folder
/// listing) are cut to their start: the answer that used them is kept whole.
fn slim(messages: &[Value]) -> Vec<Cow<'_, Value>> {
    let mut copy: Vec<_> = messages.iter().map(Cow::Borrowed).collect();
    let old = copy.len().saturating_sub(6);
    for m in &mut copy[..old] {
        if m.get("role").and_then(Value::as_str) != Some("tool") {
            continue;
        }
        let content = match m.get("content") {
            Some(Value::String(s)) => Cow::Borrowed(s.as_str()),
            other => Cow::Owned(text_of(other)),
        };
        if crate::util::len(&content) > 1200 {
            let short = format!("{}\n…(shortened when saved)", crate::util::cut(&content, 1200));
            m.to_mut()["content"] = Value::String(short);
        }
    }
    copy
}

// saved from background threads: an answer and a rename close together must not write the same file at once
static SAVE: Mutex<()> = Mutex::new(());

pub fn save(s: &ChatSession) {
    let _one = lock(&SAVE);
    let _ = fs::create_dir_all(folder());
    #[derive(serde::Serialize)]
    struct Saved<'a> {
        id: &'a str, title: &'a str, created: String, updated: String,
        model: &'a str, messages: Vec<Cow<'a, Value>>,
    }
    let o = Saved {
        id: &s.id, title: &s.title, created: iso_local(s.created), updated: iso_local(s.updated),
        model: &s.model, messages: slim(&s.messages),
    };
    // (a write cut short keeps the last good one: id.json.bak)
    if !store::save_path(&file_of(&s.id), &o) {
        pixo_core::log!("chats: not saved");
    }
    trim_files();
    forget();
}

// ───────────────────────────── the newest chat and how many there are, in memory ─────────────────────────────
// The search asks for both each time it opens: they're worked out once and kept with the folder's own date (it
// changes when a chat is added or deleted, even by hand in the folder, so a change is never missed).

type Summary = (Option<Info>, usize, Option<SystemTime>);
static SUMMARY: Mutex<Option<Summary>> = Mutex::new(None);

fn folder_stamp() -> Option<SystemTime> {
    fs::metadata(folder()).and_then(|m| m.modified()).ok()
}

fn forget() {
    *lock(&SUMMARY) = None;
}

fn current() -> Summary {
    let stamp = folder_stamp(); // (taken before reading: a change while reading has it worked out again next time)
    if let Some(known) = lock(&SUMMARY).as_ref().filter(|k| k.2 == stamp) {
        return known.clone();
    }
    let files = files();
    let latest = files.first().and_then(|(path, modified, _)| {
        read_info(path, *modified).or_else(|| {
            // Keep the full reader's recovery path for a damaged primary file.
            let s = load(&path.file_stem()?.to_string_lossy())?;
            Some(Info { turns: s.user_turns(), id: s.id, title: s.title, updated: s.updated, model: s.model })
        })
    });
    let fresh = (latest, files.len(), stamp);
    *lock(&SUMMARY) = Some(fresh.clone());
    fresh
}

pub fn load(id: &str) -> Option<ChatSession> {
    let mut o: Value = store::load_path(&file_of(id))?;
    let messages = match o.get_mut("messages").map(Value::take) {
        Some(Value::Array(values)) => values,
        _ => Vec::new(),
    };
    let now = time::now_unix();
    let date = |name: &str| o.get(name).and_then(Value::as_str).and_then(time::parse_iso).unwrap_or(now);
    Some(ChatSession {
        id: id.to_string(),
        title: text_of(o.get("title")),
        model: text_of(o.get("model")),
        created: date("created"),
        updated: date("updated"),
        messages,
    })
}

/// Every kept chat, newest first.
pub fn list() -> Vec<Info> {
    recent(usize::MAX)
}

/// Skip message bodies, attachments and tool output while listing history.
fn read_info(path: &std::path::Path, modified: SystemTime) -> Option<Info> {
    #[derive(serde::Deserialize)]
    struct Turn {
        role: Option<String>,
        auto: Option<serde::de::IgnoredAny>,
    }
    #[derive(serde::Deserialize)]
    struct Header {
        title: Value,
        updated: Option<String>,
        model: Option<Value>,
        messages: Option<Vec<Turn>>,
    }
    let mut reader = BufReader::new(fs::File::open(path).ok()?);
    if reader.fill_buf().ok()?.starts_with(b"\xEF\xBB\xBF") { reader.consume(3); }
    let h: Header = serde_json::from_reader(reader).ok()?;
    let written = modified.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    Some(Info {
        id: path.file_stem()?.to_string_lossy().into_owned(),
        title: text_of(Some(&h.title)),
        updated: h.updated.as_deref().and_then(time::parse_iso).unwrap_or(written),
        turns: h.messages.into_iter().flatten().filter(|m| m.role.as_deref() == Some("user") && m.auto.is_none()).count(),
        model: text_of(h.model.as_ref()),
    })
}

/// The newest few kept chats: only their files are read (newest first by the file's own date), so showing the last
/// two doesn't parse sixty chats, pictures and all.
pub fn recent(count: usize) -> Vec<Info> {
    let mut list = Vec::new();
    for (path, modified, _) in files().into_iter().take(count) {
        if let Some(info) = read_info(&path, modified) { list.push(info); }
    }
    list.sort_by(|a, b| b.updated.cmp(&a.updated));
    list
}

/// The newest kept chat (kept in memory: the folder is read again only after it changed).
pub fn latest() -> Option<Info> {
    current().0
}

/// How many chats are kept (kept in memory, like the newest one).
pub fn count() -> usize {
    current().1
}

/// Chats whose name or messages contain the words, newest first, with the bit that matched.
pub fn search(text: &str) -> Vec<(Info, String)> {
    let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
    let mut found = Vec::new();
    for info in list() {
        let title = info.title.to_lowercase();
        if words.iter().all(|w| title.contains(w)) {
            found.push((info, String::new()));
            continue;
        }
        let Some(s) = load(&info.id) else { continue };
        let texts: Vec<String> = s
            .messages
            .iter()
            .filter_map(|m| match m.get("shown") {
                Some(shown) if !shown.is_null() => Some(text_of(Some(shown))),
                _ => matches!(m.get("role").and_then(Value::as_str), Some("user" | "assistant")).then(|| m.get("content").filter(|c| !c.is_null()).map(|c| text_of(Some(c)))).flatten(),
            })
            .collect();
        let all = texts.join("\n");
        let lower = all.to_lowercase();
        if !words.iter().all(|w| lower.contains(w)) {
            continue;
        }
        let at = lower.find(&words[0]).map_or(0, |byte| lower[..byte].chars().count());
        let snippet: String = all.chars().skip(at.saturating_sub(24)).take(80).map(|c| if c == '\n' { ' ' } else { c }).collect();
        found.push((info, snippet.trim().to_string()));
    }
    found
}

/// Change just the display title. Preserve any fields from imported sessions.
pub fn rename(id: &str, title: &str) -> bool {
    let title = title.trim();
    if title.is_empty() || title.chars().count() > 100 || title.chars().any(char::is_control) {
        return false;
    }
    let _one = lock(&SAVE);
    let path = file_of(id);
    if !path.is_file() { return false; }
    let Some(mut data) = store::load_path::<Value>(&path) else { return false };
    if !data.is_object() || !data["messages"].is_array() { return false; }
    data["title"] = json!(title);
    if !store::save_path(&path, &data) { return false; }
    forget();
    true
}

/// Deletes a chat (its backup goes too).
pub fn delete(id: &str) {
    let path = file_of(id);
    let _ = fs::remove_file(&path);
    store::delete_backup(&path);
    forget();
}

pub fn delete_all() {
    for entry in fs::read_dir(folder()).into_iter().flatten().flatten() {
        let _ = fs::remove_file(entry.path());
    }
    forget();
}

/// The newest 60 stay (and none older than the kept days): judged by the files' dates, nothing is read.
pub fn trim() {
    trim_files();
    forget();
}

fn trim_files() {
    let days = KEEP_DAYS.load(Ordering::Relaxed);
    let cutoff = (days > 0).then(|| SystemTime::now() - std::time::Duration::from_secs(days as u64 * 86400));
    for (i, (path, modified, _)) in files().into_iter().enumerate() {
        if i >= KEEP || cutoff.is_some_and(|c| modified < c) {
            let _ = fs::remove_file(&path);
            store::delete_backup(&path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A chat file exactly as Pixo 2 wrote it (lower-case keys, dates with seven decimals and the PC's offset).
    const PIXO2: &str = r#"{"id":"20261122-174700-a1b2c3","title":"Battery health","created":"2026-11-22T17:47:00.1234567+01:00","updated":"2026-11-22T17:49:10.7654321+01:00","model":"gemini-flash-latest","messages":[{"role":"user","content":"how is my battery","shown":"how is my battery","at":"2026-11-22T17:47:00.1234567+01:00"},{"role":"assistant","content":"","tool_calls":[{"id":"call_1","type":"function","function":{"name":"pc_status","arguments":"{}"}}]},{"role":"tool","tool_call_id":"call_1","content":"Battery 81%","stepState":"Succeeded"},{"role":"user","content":"[Check before finishing] is it done?","auto":true},{"role":"assistant","content":"Your battery is at 81% and healthy."}]}"#;

    #[test]
    fn pixo2_chats_load_and_round_trip() {
        let (_guard, dir) = crate::util::testing::data();
        delete_all();
        fs::create_dir_all(dir.join("chats")).expect("folder");
        fs::write(dir.join("chats").join("20261122-174700-a1b2c3.json"), PIXO2).expect("write");

        let s = load("20261122-174700-a1b2c3").expect("loads");
        assert_eq!((s.title.as_str(), s.model.as_str(), s.messages.len(), s.user_turns()), ("Battery health", "gemini-flash-latest", 5, 1));
        assert_eq!(s.created, time::parse_iso("2026-11-22T16:47:00Z").unwrap_or(0));
        assert_eq!(s.messages[2]["stepState"], "Succeeded");
        assert_eq!(latest().map(|i| (i.title, i.turns)), Some(("Battery health".to_string(), 1)));
        assert_eq!(count(), 1);
        assert_eq!(recent(5)[0].turns, 1, "a message Pixo added for the model isn't the user's turn");

        save(&s);
        let again = load(&s.id).expect("loads again");
        assert_eq!(again, s, "nothing is lost by saving");
        let raw: Value = serde_json::from_slice(&fs::read(file_of(&s.id)).expect("file")).expect("json");
        let keys: Vec<&str> = raw.as_object().map(|o| o.keys().map(String::as_str).collect()).unwrap_or_default();
        assert_eq!(keys, ["created", "id", "messages", "model", "title", "updated"]);
        assert_eq!(time::parse_iso(raw["updated"].as_str().unwrap_or("")), Some(s.updated));

        assert_eq!(search("BATTERY").len(), 1);
        assert_eq!(search("81% healthy"), [(recent(1)[0].clone(), "one? Your battery is at 81% and healthy.".to_string())], "24 characters before the first word");
        assert!(search("nothing like this").is_empty());
        assert!(!rename(&s.id, "   "));
        assert!(!rename(&s.id, &"a".repeat(101)));
        assert!(rename(&s.id, "  Résumé · 東京  "));
        let renamed = load(&s.id).unwrap();
        assert_eq!(renamed.title, "Résumé · 東京");
        assert_eq!(renamed.messages, s.messages);
        assert_eq!(renamed.updated, s.updated);
        assert_eq!(usage().0, 1);
        delete(&s.id);
        assert_eq!((count(), latest(), load(&s.id)), (0, None, None));
    }

    #[test]
    fn history_skips_attachments_and_counts_the_same_user_turns() {
        let (_guard, _dir) = crate::util::testing::data();
        let mut s = ChatSession::new();
        s.title = "History".into();
        s.messages = vec![
            json!({"role":"user","content":[{"data":"a".repeat(128 * 1024)}]}),
            json!({"role":"assistant","content":"ok"}),
            json!({"role":"user","auto":null}),
            json!({"role":"user","auto":false}),
        ];
        assert!(slim(&s.messages).iter().all(|v| matches!(v, Cow::Borrowed(_))));
        save(&s);
        let info = read_info(&file_of(&s.id), SystemTime::UNIX_EPOCH).unwrap();
        assert_eq!(info.turns, s.user_turns());
        assert_eq!(load(&s.id).unwrap(), s);
        delete(&s.id);
    }

    #[test]
    fn saving_slims_old_step_results_and_trims() {
        let (_guard, _dir) = crate::util::testing::data();
        delete_all();
        let mut s = ChatSession::new();
        assert_eq!(s.id.len(), 22);
        s.title = "Long".into();
        s.messages.push(json!({"role": "tool", "tool_call_id": "a", "content": "x".repeat(3000)}));
        for i in 0..6 {
            s.messages.push(json!({"role": "tool", "tool_call_id": format!("b{i}"), "content": "y".repeat(3000)}));
        }
        save(&s);
        let back = load(&s.id).expect("loads");
        assert_eq!(back.messages[0]["content"].as_str().map(|c| c.chars().count()), Some(1200 + "\n…(shortened when saved)".chars().count()));
        assert_eq!(back.messages[6]["content"].as_str().map(str::len), Some(3000), "the last six stay whole");
        assert_ne!(ChatSession::new().id, ChatSession::new().id);

        for i in 0..KEEP + 3 {
            let mut c = ChatSession::new();
            c.title = format!("chat {i}");
            save(&c);
        }
        assert_eq!(count(), KEEP);
        delete_all();
        assert_eq!(count(), 0);
    }
}
