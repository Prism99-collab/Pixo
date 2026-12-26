//! Every notification the notch saw, kept for two weeks (`notifications-history.jsonl`, on this PC only): to look
//! back, search, and to know who's still waiting on an answer. A message from a person that asks something (a
//! question, a "can you…") is "waiting on you" until it's marked done (or it's two days old). Today's are also kept
//! as `notifications-today.json`, and the marks (done, snoozed, muted apps) as `notifications-state.json`: the same
//! three files, in the same shape, as Pixo 2.
//!
//! Nothing here ever raises a pop-up: marking done, snoozing ("Later") and reading the files back only change what
//! [`History::waiting`] and [`History::recent`] answer.
//!
//! The history in memory changes at once; the file work (an added line, the daily rewrite, the marks, a clear) waits
//! its turn on one writer thread that lives only while it has something to write. Call [`History::flush`] as Pixo
//! closes.

use crate::rx::rx;
use pixo_core::{store, time};
use serde::{Deserialize, Deserializer, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// The name the notch's own alerts are kept under (a download, a reminder, low battery…).
pub const PIXO_APP: &str = "Pixo";

const DAY_MS: i64 = 86_400_000;

/// One notification as it was kept.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    /// When (Unix milliseconds, UTC).
    pub at_ms: i64,
    pub app: String,
    pub title: String,
    pub body: String,
    /// Its name in the marks (done, snoozed): given once and kept in the file, so it never changes with the PC's
    /// time zone or from one run to the next.
    pub id: String,
}

impl Entry {
    /// One of the notch's own alerts, not a notification from an app.
    pub fn is_alert(&self) -> bool {
        self.app == PIXO_APP
    }
}

fn null_ok<'d, D: Deserializer<'d>>(d: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_default())
}

// a line of the history file, and an item of today's file (which has no "Id")
#[derive(Serialize, Deserialize)]
struct Line {
    #[serde(rename = "At")]
    at: String,
    #[serde(rename = "App", default, deserialize_with = "null_ok")]
    app: String,
    #[serde(rename = "Title", default, deserialize_with = "null_ok")]
    title: String,
    #[serde(rename = "Body", default, deserialize_with = "null_ok")]
    body: String,
    #[serde(rename = "Id", default, skip_serializing_if = "Option::is_none")]
    id: Option<String>,
}

#[derive(Serialize, Deserialize, Default)]
struct State {
    #[serde(rename = "Done", default)]
    done: Vec<String>,
    /// id → until when (ISO-8601).
    #[serde(rename = "Snoozed", default)]
    snoozed: BTreeMap<String, String>,
    #[serde(rename = "Muted", default)]
    muted: Vec<String>,
    #[serde(rename = "Imported", default)]
    imported: bool,
}

/// "2026-12-16T00:09:20.6924319+01:00" → Unix milliseconds.
pub fn parse_at(s: &str) -> Option<i64> {
    let secs = time::parse_iso(s)?;
    let ms = s.find('.').map_or(0, |dot| {
        let digits: Vec<i64> = s[dot + 1..].bytes().take_while(u8::is_ascii_digit).take(3).map(|b| (b - b'0') as i64).collect();
        digits.iter().chain([0, 0, 0].iter()).take(3).fold(0, |n, d| n * 10 + d)
    });
    Some(secs * 1000 + ms)
}

/// Unix milliseconds → "2026-12-16T00:09:20.692Z".
pub fn format_at(ms: i64) -> String {
    let z = time::iso_utc(ms.div_euclid(1000));
    format!("{}.{:03}Z", z.trim_end_matches('Z'), ms.rem_euclid(1000))
}

// FNV-1a over the instant (UTC), the app and the title: the same on every PC, in every time zone
pub(crate) fn new_id(at_ms: i64, app: &str, title: &str) -> String {
    let mut h: u32 = 2166136261;
    for c in format!("{at_ms}|{app}|{title}").encode_utf16() {
        h = (h ^ c as u32).wrapping_mul(16777619);
    }
    format!("{h:08x}")
}

fn line_of(e: &Entry, with_id: bool, body_max: usize) -> String {
    let body = if e.body.chars().count() > body_max { e.body.chars().take(body_max).collect() } else { e.body.clone() };
    let line = Line { at: format_at(e.at_ms), app: e.app.clone(), title: e.title.clone(), body, id: with_id.then(|| e.id.clone()) };
    serde_json::to_string(&line).unwrap_or_default()
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// A person writing (a chat or mail app), not an app telling you something. Instant.
pub fn from_person(e: &Entry) -> bool {
    if !chat_app(&e.app) || not_person(&format!("{} {}", e.title, e.body)) {
        return false;
    }
    // Ordinary chat can discuss a bot, backup or sync. Still reject service
    // senders and automated mail, and never relax security-code filtering.
    let automated = rx!(r"\b(backup|sync|bot)\b");
    !automated.is_match(&e.title)
        && (!automated.is_match(&e.body)
            || (!e.title.trim().is_empty() && !e.title.eq_ignore_ascii_case(&e.app)
                && matches!(crate::text::chat_app_key(&e.app).as_str(),
                    "discord" | "teams" | "telegram" | "whatsapp" | "signal" | "slack" | "messenger")))
}

/// Is this a person asking you something (in a chat or mail app)? Instant.
pub fn asks_you(e: &Entry) -> bool {
    let all = format!("{} {}", e.title, e.body);
    from_person(e)
        && rx!(r"\?|\b(can you|could you|would you|please|pls|plz|send me|call me|let me know|are you|did you|when will|need you|reply|answer|tu peux|vous pouvez|peux[- ]tu|stp|svp|est[- ]ce que|tu es|t'es|réponds|envoie[- ]moi|appelle[- ]moi|wach|3afak|ila b9iti|b3at|sift|kteb)\b").is_match(&all)
}

fn chat_app(app: &str) -> bool {
    rx!(r"discord|whatsapp|teams|slack|telegram|messenger|signal|skype|outlook|mail|gmail|instagram|viber|wechat|\bline\b|thunderbird|zoom|snapchat|phone link|your phone|\bmessages\b|\bsms\b").is_match(app)
}

/// What stands in the history for a one-time code.
const CODE_HIDDEN: &str = "[one-time code hidden]";

fn not_person(all: &str) -> bool {
    crate::text::find_code(all).is_some() || all.contains(CODE_HIDDEN) || rx!(r"\b(security|sécurité|verification|vérification|code (?:is|de|[0-9]{4,8})|password|mot de passe|newsletter|promo|limited time offer|offre limitée|flash sale|soldes|update available|mise à jour)\b|no-?reply").is_match(all)
}

// ───────────────────────────── the disk, in turn ─────────────────────────────

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Queue {
    jobs: VecDeque<Job>,
    /// Coalesce snapshots only on the same side of a clear operation.
    whole: HashMap<(PathBuf, u64), Job>,
    writing: bool,
}

#[derive(Default)]
struct Writer {
    q: Mutex<Queue>,
    idle: Condvar,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Writer {
    fn later(self: &Arc<Self>, job: Job) {
        {
            let mut q = lock(&self.q);
            q.jobs.push_back(job);
            if q.writing {
                return;
            }
            q.writing = true;
        }
        let w = self.clone();
        if std::thread::Builder::new().name("Notification history".into()).spawn(move || w.drain()).is_err() {
            self.drain(); // (no thread: written here)
        }
    }

    fn later_whole(self: &Arc<Self>, path: PathBuf, epoch: u64, job: Job) {
        let key = (path, epoch);
        if lock(&self.q).whole.insert(key.clone(), job).is_some() {
            return;
        }
        let w = self.clone();
        self.later(Box::new(move || {
            let job = lock(&w.q).whole.remove(&key);
            if let Some(job) = job {
                job();
            }
        }));
    }

    fn drain(&self) {
        loop {
            let job = {
                let mut q = lock(&self.q);
                match q.jobs.pop_front() {
                    Some(job) => job,
                    None => {
                        q.writing = false;
                        self.idle.notify_all();
                        return;
                    }
                }
            };
            job();
        }
    }

    fn flush(&self, ms: u64) -> bool {
        let (q, _) = self.idle.wait_timeout_while(lock(&self.q), Duration::from_millis(ms), |q| q.writing).unwrap_or_else(PoisonError::into_inner);
        !q.writing
    }
}

// ───────────────────────────── the history ─────────────────────────────

#[derive(Default)]
struct Inner {
    generation: u64,
    clear_epoch: u64,
    needs_separator: bool,
    all: Vec<Entry>,
    loaded: bool,
    done: HashSet<String>,
    snoozed: HashMap<String, i64>,
    muted: Vec<String>,
    imported: bool,
    /// The file had a line that couldn't be read: it's never written again whole (that line would go).
    unreadable: bool,
    /// The history file couldn't be opened at all: nothing is written over it.
    load_failed: bool,
    keep_days: i64,
}

impl Inner {
    fn can_rewrite(&self) -> bool {
        !self.unreadable && !self.load_failed
    }
    fn is_muted(&self, app: &str) -> bool {
        self.muted.iter().any(|m| m.to_lowercase() == app.trim().to_lowercase())
    }
}

/// See the module's description. Shared between threads as it is (`&self` everywhere).
pub struct History {
    folder: PathBuf,
    inner: Mutex<Inner>,
    writer: Arc<Writer>,
}

impl Default for History {
    fn default() -> Self {
        Self::new()
    }
}

impl History {
    /// The history in Pixo's data folder. Instant: the files are read at the first question (or by [`Self::preload`]).
    pub fn new() -> Self {
        Self::in_folder(pixo_core::paths::data_dir())
    }

    /// The history kept in another folder. Instant.
    pub fn in_folder(folder: &Path) -> Self {
        History { folder: folder.to_path_buf(), inner: Mutex::new(Inner { keep_days: 14, ..Inner::default() }), writer: Arc::default() }
    }

    fn file(&self) -> PathBuf {
        self.folder.join("notifications-history.jsonl")
    }
    fn state_file(&self) -> PathBuf {
        self.folder.join("notifications-state.json")
    }
    fn today_file(&self) -> PathBuf {
        self.folder.join("notifications-today.json")
    }

    /// How many days are kept (1 to 365; 14 unless told). Instant.
    pub fn set_keep_days(&self, days: u32) {
        lock(&self.inner).keep_days = days.clamp(1, 365) as i64;
    }

    /// Reads the files now, so the first notification never waits for the disk. **May block** (a few milliseconds;
    /// up to half a second when another program holds the file): call it from a worker thread as Pixo starts.
    pub fn preload(&self) {
        drop(self.all());
    }

    // the history, read from the disk the first time
    fn all(&self) -> MutexGuard<'_, Inner> {
        let mut g = lock(&self.inner);
        if g.loaded {
            return g;
        }
        g.loaded = true;
        let (file, now) = (self.file(), now_ms());
        if std::fs::metadata(&file).is_ok_and(|m| m.len() > 0) {
            match store::read_text_path(&file) {
                None => {
                    g.load_failed = true;
                    pixo_core::log!("notification history: couldn't be opened (kept as it is)");
                }
                Some(text) => {
                    g.needs_separator = !text.ends_with('\n');
                    let cut = now - g.keep_days * DAY_MS;
                    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
                    let (mut old, mut unreadable, mut cut_tail) = (0, 0, false);
                    for (i, l) in lines.iter().enumerate() {
                        let entry = serde_json::from_str::<Line>(l).ok().and_then(|l| {
                            let at_ms = parse_at(&l.at)?;
                            let id = l.id.filter(|id| !id.is_empty()).unwrap_or_else(|| new_id(at_ms, &l.app, &l.title));
                            Some(Entry { at_ms, app: l.app, title: l.title, body: l.body, id })
                        });
                        match entry {
                            // (only the last line, cut short by a crash: dropped, nothing else lost)
                            None if i + 1 == lines.len() && g.needs_separator
                                && serde_json::from_str::<Line>(l).is_err_and(|err| err.is_eof()) => cut_tail = true,
                            None => unreadable += 1,
                            Some(e) if e.at_ms < cut => old += 1,
                            Some(e) => g.all.push(e),
                        }
                    }
                    g.all.sort_by_key(|e| e.at_ms); // (a late one was added after newer ones)
                    g.unreadable = unreadable > 0;
                    // older than two weeks: they go. A line that couldn't be read never leads to rewriting
                    if (old > 0 || cut_tail) && g.can_rewrite() {
                        self.write_later(&g, false);
                    }
                }
            }
        }
        if let Some(s) = store::load_path::<State>(&self.state_file()) {
            g.done = s.done.into_iter().collect();
            g.snoozed = s.snoozed.into_iter().filter_map(|(id, until)| Some((id, parse_at(&until)?))).collect();
            g.muted = s.muted;
            g.imported = s.imported;
        }
        g
    }

    /// Rewrite the snapshot atomically. Preserve a recovery copy for maintenance
    /// but discard it when the user explicitly removed notifications.
    fn write_later(&self, g: &Inner, forget: bool) {
        let entries = g.all.clone();
        let path = self.file();
        self.writer.later(Box::new(move || {
            let text: String = entries.iter().map(|e| line_of(e, true, usize::MAX) + "\n").collect();
            if !store::write_text_path(&path, &text) {
                pixo_core::log!("notification history: couldn't be written");
            } else if forget {
                store::delete_backup(&path);
            }
        }));
    }

    fn save_state(&self, g: &mut Inner) {
        let now = now_ms();
        g.snoozed.retain(|_, until| *until >= now - 3 * DAY_MS);
        let live: HashSet<&str> = g.all.iter().map(|e| e.id.as_str()).collect();
        g.done.retain(|id| live.contains(id.as_str()));
        let mut done: Vec<String> = g.done.iter().cloned().collect();
        done.sort();
        let state = State { done, snoozed: g.snoozed.iter().map(|(id, until)| (id.clone(), format_at(*until))).collect(), muted: g.muted.clone(), imported: true };
        let path = self.state_file();
        self.writer.later_whole(path.clone(), g.clear_epoch, Box::new(move || {
            store::save_path(&path, &state);
        }));
    }

    fn today_of(g: &Inner) -> Vec<Entry> {
        let mut midnight = time::local_now();
        (midnight.hour, midnight.minute, midnight.second) = (0, 0, 0);
        let from = time::unix_from_local(&midnight) * 1000;
        let mut today: Vec<_> = g.all.iter().rev().take_while(|e| e.at_ms >= from)
            .filter(|e| !e.is_alert()).take(200).cloned().collect();
        today.reverse();
        today
    }

    fn save_today(&self, g: &Inner) {
        let path = self.today_file();
        let today = Self::today_of(g);
        self.writer.later_whole(path.clone(), g.clear_epoch, Box::new(move || {
            let items: Vec<_> = today.iter().map(|e| line_of(e, false, 300)).collect();
            // This is a derived cache. Never retain deleted conversations in a backup.
            if store::write_bytes(&path, format!("[{}]", items.join(",")).as_bytes(), false) {
                store::delete_backup(&path);
            }
        }));
    }

    /// Keeps a notification that happened at `at_ms` (Unix milliseconds). `false`: not kept (no words, its app is
    /// muted here, the very same one came within 30 seconds before it, or it's older than the days kept). Instant
    /// once the history is read (see [`Self::preload`]); the disk is written by the writer.
    pub fn add(&self, at_ms: i64, app: &str, title: &str, body: &str) -> bool {
        self.add_with_id(at_ms, app, title, body).is_some()
    }

    /// Return the actual stored ID so a banner can open its exact message.
    pub(crate) fn add_with_id(&self, at_ms: i64, app: &str, title: &str, body: &str) -> Option<String> {
        if title.trim().is_empty() && body.trim().is_empty() {
            return None;
        }
        let (app, mut title) = (app.trim().to_string(), title.trim().to_string());
        let mut body: String = if body.chars().count() > 600 { body.chars().take(600).collect() } else { body.trim().to_string() };
        // a one-time code is used once, on the spot: it isn't written to disk or handed to the AI later
        if let Some(code) = crate::text::find_code(&format!("{title} {body}")) {
            title = title.replace(&code, CODE_HIDDEN);
            body = body.replace(&code, CODE_HIDDEN);
        }
        let mut e = Entry { at_ms, id: new_id(at_ms, &app, &title), app, title, body };
        let mut g = self.all();
        let now = now_ms();
        if g.is_muted(&e.app) || e.at_ms < now - g.keep_days * DAY_MS {
            return None;
        }
        // in its place by time (one that waited in Windows while Pixo was closed is older than the last one kept)
        let pos = g.all.partition_point(|x| x.at_ms <= e.at_ms);
        if g.all[..pos].last().is_some_and(|l| l.app == e.app && l.title == e.title && l.body == e.body && e.at_ms - l.at_ms < 30_000) {
            return None; // the same one twice
        }
        // Windows can publish two messages with identical timestamps and
        // titles. Only inspect this millisecond, preserving existing IDs.
        let same_time = g.all[..pos].iter().rev().take_while(|x| x.at_ms == at_ms);
        if same_time.clone().any(|x| x.app == e.app && x.title == e.title && x.body == e.body) {
            return None;
        }
        let mut ordinal = 0;
        while same_time.clone().any(|x| x.id == e.id) {
            ordinal += 1;
            e.id = new_id(at_ms, &e.app, &format!("{}\0{ordinal}", e.title));
        }
        if pos != g.all.len() { g.generation += 1; }
        g.all.insert(pos, e.clone());
        if !g.load_failed {
            let (folder, path, mut line) = (self.folder.clone(), self.file(), line_of(&e, true, usize::MAX) + "\n");
            // Even a damaged file that we cannot rewrite must start a fresh record.
            if std::mem::take(&mut g.needs_separator) {
                line.insert(0, '\n');
            }
            self.writer.later(Box::new(move || {
                use std::io::Write;
                let _ = std::fs::create_dir_all(&folder);
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
                    let _ = f.write_all(line.as_bytes());
                }
            }));
        }
        // the notch can run for weeks without a restart: the two weeks are kept then too (checked against a day more,
        // so the file is written again at most once a day, not with every notification)
        if g.all.first().is_some_and(|first| first.at_ms < now - (g.keep_days + 1) * DAY_MS) {
            let cut = now - g.keep_days * DAY_MS;
            g.generation += 1;
            g.all.retain(|x| x.at_ms >= cut);
            if g.can_rewrite() {
                self.write_later(&g, false);
            }
        }
        if !e.is_alert() {
            self.save_today(&g);
        }
        Some(e.id)
    }

    /// What changed, without cloning the full history: how many are kept and the newest id. A toast that waited
    /// in Windows lands in the middle (the count moves); one removed moves it too.
    pub fn flow_changed(&self, cursor: Option<(u64, usize)>) -> Option<bool> {
        let g = self.inner.try_lock().ok()?;
        Some(cursor != Some((g.generation, g.all.len())))
    }

    /// Return only newer rows unless a removal or a late insert invalidated the prefix.
    pub fn flow_delta(&self, cursor: &mut Option<(u64, usize)>) -> (bool, Vec<Entry>) {
        let g = self.all();
        let start = cursor.filter(|&(generation, len)| generation == g.generation && len <= g.all.len());
        *cursor = Some((g.generation, g.all.len()));
        (start.is_none(), g.all[start.map_or(0, |(_, len)| len)..].iter().rev().cloned().collect())
    }

    pub fn stamp(&self) -> (usize, String) {
        let g = self.all();
        (g.all.len(), g.all.last().map(|e| e.id.clone()).unwrap_or_default())
    }

    /// Resolve a local draft hint without loading the history file on the UI
    /// thread. Only exact title matches leave the lock, never the whole inbox.
    pub fn matching_titles(&self, who: &str, since: i64) -> Option<Vec<Entry>> {
        let g = self.inner.try_lock().ok()?;
        if !g.loaded || g.load_failed || g.unreadable { return None; }
        let key = who.trim().trim_start_matches('@').to_lowercase();
        let matches: Vec<_> = g.all.iter().rev().filter(|e|
            e.at_ms >= since && !e.is_alert()
                && e.title.trim().trim_start_matches('@').to_lowercase() == key
                && !g.is_muted(&e.app)
        ).take(65).cloned().collect();
        (matches.len() <= 64).then_some(matches)
    }

    /// The last two weeks, newest first. Instant once read.
    pub fn recent(&self) -> Vec<Entry> {
        self.all().all.iter().rev().cloned().collect()
    }

    /// Today's notifications from apps (the notch's own alerts left out), oldest first, 200 at most. Instant once read.
    pub fn today(&self) -> Vec<Entry> {
        Self::today_of(&self.all())
    }

    /// The apps seen in the last two weeks (the notch's own alerts left out), the busiest first: (app, how many,
    /// when the last came). Instant once read.
    pub fn apps(&self) -> Vec<(String, usize, i64)> {
        let g = self.all();
        let mut apps: Vec<(String, usize, i64)> = Vec::new();
        for e in g.all.iter().filter(|e| !e.is_alert() && !e.app.is_empty()) {
            match apps.iter_mut().find(|a| a.0.to_lowercase() == e.app.to_lowercase()) {
                Some(a) => (a.1, a.2) = (a.1 + 1, a.2.max(e.at_ms)),
                None => apps.push((e.app.clone(), 1, e.at_ms)),
            }
        }
        apps.sort_by(|a, b| b.1.cmp(&a.1));
        apps
    }

    /// Is this app muted here (its notifications neither kept nor shown)? Instant once read.
    pub fn is_muted(&self, app: &str) -> bool {
        self.all().is_muted(app)
    }

    /// Apps whose notifications aren't kept. Instant once read.
    pub fn muted(&self) -> Vec<String> {
        self.all().muted.clone()
    }

    /// Mutes an app here (what was kept from it goes too), or lets it back in. Instant once read.
    pub fn mute(&self, app: &str, on: bool) {
        let mut g = self.all();
        let was = g.is_muted(app);
        g.muted.retain(|m| m.to_lowercase() != app.trim().to_lowercase());
        if on {
            g.muted.push(app.trim().to_string());
            self.remove_in(&mut g, &|e| e.app.to_lowercase() == app.trim().to_lowercase());
        }
        if was != on {
            self.save_state(&mut g);
        }
    }

    fn remove_in(&self, g: &mut Inner, which: &dyn Fn(&Entry) -> bool) {
        g.generation += 1;
        let before = g.all.len();
        g.all.retain(|e| !which(e));
        if g.all.len() == before {
            return;
        }
        if g.can_rewrite() {
            self.write_later(g, true);
        } else {
            pixo_core::log!("notification history: not rewritten (a part of the file couldn't be read; it's kept as it is)");
        }
        self.save_today(g);
    }

    /// Takes some notifications out of the history (one, a person's, a whole app's). Instant once read.
    pub fn remove_where(&self, which: impl Fn(&Entry) -> bool) {
        self.remove_in(&mut self.all(), &which);
    }

    /// People still waiting on you: asked within two days, not marked done, not snoozed; one per person (their
    /// latest), newest first, twelve at most. Instant once read.
    pub fn waiting(&self) -> Vec<Entry> {
        let g = self.all();
        let now = now_ms();
        let mut latest: Vec<&Entry> = Vec::new();
        for e in g.all.iter().rev().take_while(|e| now - e.at_ms < 2 * DAY_MS).filter(|e| asks_you(e) && !g.done.contains(&e.id) && !g.snoozed.get(&e.id).is_some_and(|until| *until > now)) {
            match latest.iter_mut().find(|l| l.app == e.app && l.title == e.title) {
                Some(l) if e.at_ms >= l.at_ms => *l = e,
                Some(_) => {}
                None => { latest.push(e); if latest.len() == 12 { break; } },
            }
        }
        latest.sort_by(|a, b| b.at_ms.cmp(&a.at_ms));
        latest.into_iter().take(12).cloned().collect()
    }

    /// Marks one as answered ([`Entry::id`]). Instant once read.
    pub fn done(&self, id: &str) {
        let mut g = self.all();
        g.done.insert(id.to_string());
        self.save_state(&mut g);
    }

    /// "Later": out of [`Self::waiting`] until then (Unix milliseconds). It comes back in that list, never as a
    /// pop-up. Instant once read.
    pub fn snooze(&self, id: &str, until_ms: i64) {
        let mut g = self.all();
        g.snoozed.insert(id.to_string(), until_ms);
        self.save_state(&mut g);
    }

    /// "Clear all": every notification kept goes, the file and its backup too. Instant once read.
    pub fn clear(&self) {
        let mut g = self.all();
        g.generation += 1;
        g.all.clear();
        g.clear_epoch += 1;
        g.needs_separator = false;
        g.done.clear();
        g.snoozed.clear();
        self.save_state(&mut g);
        g.unreadable = false;
        let (path, today) = (self.file(), self.today_file());
        // in turn, after the lines still on their way (so none of them lands after the clear)
        self.writer.later(Box::new(move || {
            let _ = std::fs::remove_file(&path);
            store::delete_backup(&path);
            let _ = std::fs::remove_file(&today);
            store::delete_backup(&today);
        }));
    }

    /// Waits (`ms` at most) for the writes still on their way: call it as Pixo closes. `false`: still writing.
    /// **Blocks.**
    pub fn flush(&self, ms: u64) -> bool {
        self.writer.flush(ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        crate::sandbox();
        let dir = std::env::temp_dir().join(format!("pixo-notify-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn appending_after_a_missing_newline_or_crash_keeps_the_next_message() {
        for (name, tail) in [("missing-newline", ""), ("interrupted", "\n{\"At\":\"")] {
            let dir = folder(name);
            let h = History::in_folder(&dir);
            let at = now_ms();
            let line = line_of(&Entry { at_ms: at, app: "Discord".into(), title: "Sam".into(),
                body: "First".into(), ..Entry::default() }, false, 300);
            std::fs::write(h.file(), line + tail).unwrap();
            assert!(h.add(at + 1, "Discord", "Sam", "Second"));
            assert!(h.flush(5000));
            let rows = History::in_folder(&dir).recent();
            assert_eq!(rows.iter().map(|e| e.body.as_str()).collect::<Vec<_>>(), ["Second", "First"]);
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn deleting_and_muting_also_remove_daily_copies() {
        let dir = folder("daily-removal");
        let h = History::in_folder(&dir);
        let at = now_ms();
        h.add(at, "Discord", "Sam", "message one");
        h.add(at + 1, "Teams", "Jo", "message two");
        h.add(at + 2, "Mail", "Pat", "message three");
        assert!(h.flush(5000));
        h.mute("Discord", true);
        h.remove_where(|e| e.title == "Jo");
        assert!(h.flush(5000));
        let daily: Vec<Line> = store::load_path(&h.today_file()).unwrap();
        assert_eq!(daily.len(), 1);
        assert_eq!(daily[0].title, "Pat");
        assert!(!dir.join("notifications-history.jsonl.bak").exists());
        assert!(!dir.join("notifications-today.json.bak").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn clear_does_not_erase_a_later_message_queued_while_the_disk_is_busy() {
        let dir = folder("daily-clear");
        let h = History::in_folder(&dir);
        let (tx, rx) = std::sync::mpsc::channel();
        h.writer.later(Box::new(move || { let _ = rx.recv_timeout(Duration::from_secs(5)); }));
        let at = now_ms();
        h.add(at, "Discord", "Sam", "old");
        h.clear();
        h.add(at + 1, "Discord", "Sam", "new");
        tx.send(()).unwrap();
        assert!(h.flush(5000));
        let daily: Vec<Line> = store::load_path(&h.today_file()).unwrap();
        assert_eq!(daily.len(), 1);
        assert_eq!(daily[0].body, "new");
        assert_eq!(History::in_folder(&dir).recent(), h.today());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn flow_delta_handles_append_late_events_and_clear() {
        let dir = folder("delta");
        let h = History::in_folder(&dir);
        let now = now_ms();
        let mut cursor = None;
        assert!(h.flow_delta(&mut cursor).0);
        assert!(h.add(now - 100, "Discord", "A", "hello"));
        let (reset, rows) = h.flow_delta(&mut cursor);
        assert!(!reset && rows.len() == 1);
        assert_eq!(h.flow_changed(cursor), Some(false));
        assert!(h.flow_delta(&mut cursor).1.is_empty());
        assert!(h.add(now - 200, "Discord", "B", "earlier"));
        let (reset, rows) = h.flow_delta(&mut cursor);
        assert!(reset && rows.len() == 2);
        assert_eq!(rows[0].title, "A");
        h.clear();
        let (reset, rows) = h.flow_delta(&mut cursor);
        assert!(reset && rows.is_empty());
        assert!(h.flush(3000));
    }

    #[test]
    fn ordinary_dm_topics_do_not_expose_codes() {
        let mut row = Entry { title: "Sam".into(), app: "Discord".into(), ..Default::default() };
        for text in ["Can you sync the folder?", "Did the bot run?", "Got a backup?"] {
            row.body = text.into();
            assert!(from_person(&row) && asks_you(&row));
        }
        row.body = "Verification code is 123456".into();
        assert!(!from_person(&row));
    }

    #[test]
    fn times_round_trip_whatever_the_zone() {
        // the same instant written by Pixo 2 in two time zones, and by Pixo 3
        let a = parse_at("2026-12-16T01:09:20.6924319+01:00").unwrap();
        assert_eq!(parse_at("2026-12-16T00:09:20.6924319Z"), Some(a));
        assert_eq!(parse_at("2026-12-15T19:09:20.692-05:00"), Some(a));
        assert_eq!(a % 1000, 692);
        assert_eq!(format_at(a), "2026-12-16T00:09:20.692Z");
        assert_eq!(parse_at(&format_at(a)), Some(a));
        assert_eq!(parse_at("2026-12-16T00:09:20.5Z").map(|t| t % 1000), Some(500));
        assert_eq!(parse_at("2026-12-16T00:09:20Z").map(|t| t % 1000), Some(0));
        assert_eq!(parse_at("yesterday"), None);
        // an id depends on the instant, not on the wall clock
        assert_eq!(new_id(a, "Mail", "Hello"), new_id(parse_at("2026-12-15T19:09:20.692-05:00").unwrap(), "Mail", "Hello"));
        assert_ne!(new_id(a, "Mail", "Hello"), new_id(a + 1, "Mail", "Hello"));
        assert_eq!(new_id(a, "Mail", "Hello").len(), 8);
    }

    #[test]
    fn simultaneous_messages_keep_unique_reply_targets() {
        let dir = folder("simultaneous");
        let at = now_ms();
        let h = History::in_folder(&dir);
        let first = h.add_with_id(at, "Discord", "Alex", "hello").unwrap();
        let second = h.add_with_id(at, "Discord", "Alex", "still there?").unwrap();
        assert_ne!(first, second);
        assert!(!h.add(at, "Discord", "Alex", "hello"));
        assert!(h.flush(5000));
        drop(h);
        let entries = History::in_folder(&dir).recent();
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().any(|e| e.id == second && e.body == "still there?"));
    }

    #[test]
    fn keeps_reads_back_and_never_twice() {
        let dir = folder("keep");
        let now = now_ms();
        {
            let h = History::in_folder(&dir);
            assert!(h.add(now - 5000, " WhatsApp ", "Alex", "can you call me?"));
            assert!(!h.add(now - 4000, "WhatsApp", "Alex", "can you call me?"), "the same one within 30 s");
            assert!(h.add(now - 3000, "Mail", "Invoice", &"x".repeat(900)));
            assert!(!h.add(now, "Mail", " ", ""), "no words");
            assert!(h.add(now - 1000, PIXO_APP, "Download complete", "a.zip"));
            assert!(h.flush(5000));
        }
        // the files are Pixo 2's: one JSON object a line, a JSON array for today
        let text = std::fs::read_to_string(dir.join("notifications-history.jsonl")).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3);
        let first: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
        assert_eq!((first["App"].as_str(), first["Title"].as_str(), first["Body"].as_str()), (Some("WhatsApp"), Some("Alex"), Some("can you call me?")));
        assert!(first["At"].as_str().unwrap().ends_with('Z') && first["Id"].as_str().unwrap().len() == 8);
        let today: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("notifications-today.json")).unwrap()).unwrap();
        let today = today.as_array().unwrap();
        assert!(today.len() <= 2 && today.iter().all(|t| t["App"] != PIXO_APP && t.get("Id").is_none() && t["Body"].as_str().unwrap().len() <= 300));

        let h = History::in_folder(&dir);
        let recent = h.recent();
        assert_eq!(recent.iter().map(|e| e.app.as_str()).collect::<Vec<_>>(), ["Pixo", "Mail", "WhatsApp"]);
        assert_eq!(recent[1].body.len(), 600);
        assert_eq!(recent[2].id, first["Id"].as_str().unwrap());
        assert!(recent[0].is_alert() && !recent[1].is_alert());
        assert_eq!(h.apps().iter().map(|a| (a.0.as_str(), a.1)).collect::<Vec<_>>(), [("WhatsApp", 1), ("Mail", 1)]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn reads_pixo_2_files_and_keeps_their_ids() {
        let dir = folder("legacy");
        let recent = format_at(now_ms() - 3_600_000).replace('Z', "+00:00");
        let lines = [
            format!(r#"{{"At":"{recent}","App":"Discord","Title":"Sam","Body":"are you there?","Id":"0badf00d"}}"#),
            r#"{"At":"2001-01-01T10:00:00.0000000+01:00","App":"Mail","Title":"Old","Body":"long ago","Id":"11111111"}"#.to_string(),
            format!(r#"{{"At":"{recent}","App":"Mail","Title":null,"Body":"no title"}}"#),
            r#"{"At":"2026-12-16T00:09:2"#.to_string(), // cut short by a crash
        ];
        std::fs::write(dir.join("notifications-history.jsonl"), lines.join("\n")).unwrap();
        std::fs::write(dir.join("notifications-state.json"), r#"{"Done":["0badf00d","gone0000"],"Snoozed":{},"Muted":["Steam"],"Imported":true}"#).unwrap();
        let h = History::in_folder(&dir);
        let all = h.recent();
        assert_eq!(all.len(), 2, "the old one and the half line are left out");
        assert_eq!(all.iter().find(|e| e.app == "Discord").map(|e| e.id.as_str()), Some("0badf00d"));
        assert!(h.is_muted("steam") && !h.is_muted("Discord"));
        assert!(h.waiting().is_empty(), "marked done in Pixo 2: still done");
        assert!(!h.add(now_ms(), "Steam", "Sale", "now"), "muted here");
        assert!(h.flush(5000));
        // the old entry went: the file was written again without it, the last version kept beside it
        let text = std::fs::read_to_string(dir.join("notifications-history.jsonl")).unwrap();
        assert_eq!(text.lines().count(), 2);
        assert!(dir.join("notifications-history.jsonl.bak").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_damaged_file_is_never_rewritten() {
        let dir = folder("damaged");
        let recent = format_at(now_ms() - 3_600_000);
        let text = format!("{{\"At\":\"{recent}\",\"App\":\"Mail\",\"Title\":\"A\",\"Body\":\"a\",\"Id\":\"aaaaaaaa\"}}\nnot json at all\n{{\"At\":\"{recent}\",\"App\":\"Mail\",\"Title\":\"B\",\"Body\":\"b\",\"Id\":\"bbbbbbbb\"}}\n");
        std::fs::write(dir.join("notifications-history.jsonl"), &text).unwrap();
        let h = History::in_folder(&dir);
        assert_eq!(h.recent().len(), 2);
        h.remove_where(|e| e.title == "A");
        assert_eq!(h.recent().len(), 1);
        assert!(h.add(now_ms(), "Mail", "C", "c"));
        assert!(h.flush(5000));
        let after = std::fs::read_to_string(dir.join("notifications-history.jsonl")).unwrap();
        assert!(after.starts_with(&text) && after.lines().count() == 4, "only a line was added: the unread one is still there");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn waiting_done_and_later() {
        let dir = folder("waiting");
        let now = now_ms();
        let h = History::in_folder(&dir);
        h.add(now - 3 * DAY_MS, "WhatsApp", "Old friend", "are you coming?");
        h.add(now - 7_200_000, "WhatsApp", "Alex", "can you send me the file?");
        h.add(now - 3_600_000, "WhatsApp", "Alex", "please, before noon");
        h.add(now - 1_800_000, "Discord", "Sam", "nice weather today");
        h.add(now - 900_000, "Outlook", "Security", "Your verification code?");
        h.add(now - 600_000, "Notepad", "Question", "save the file?");
        h.add(now - 300_000, "Teams", "Lina", "tu peux regarder ?");
        let waiting = h.waiting();
        assert_eq!(waiting.iter().map(|e| (e.title.as_str(), e.body.as_str())).collect::<Vec<_>>(), [("Lina", "tu peux regarder ?"), ("Alex", "please, before noon")]);
        assert!(from_person(&waiting[0]) && asks_you(&waiting[0]));

        // "Later": out of the list until then, then back in it; nothing else happens
        h.snooze(&waiting[0].id, now + 3_600_000);
        assert_eq!(h.waiting().len(), 1);
        h.snooze(&waiting[0].id, now - 1);
        assert_eq!(h.waiting().len(), 2);
        // done: gone from the list, and still gone after a restart
        h.done(&waiting[1].id);
        assert_eq!(h.waiting().iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), ["Lina", "Alex"], "their earlier question still waits");
        let earlier = h.waiting()[1].id.clone();
        h.done(&earlier);
        assert_eq!(h.waiting().len(), 1);
        assert!(h.flush(5000));
        let again = History::in_folder(&dir);
        assert_eq!(again.waiting().iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), ["Lina"]);
        let state: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("notifications-state.json")).unwrap()).unwrap();
        assert!(state["Done"].as_array().unwrap().len() == 2 && state["Snoozed"].is_object() && state["Muted"].is_array() && state["Imported"] == true);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn mute_remove_clear_and_prune() {
        let dir = folder("mute");
        let now = now_ms();
        let h = History::in_folder(&dir);
        h.set_keep_days(2);
        assert!(!h.add(now - 4 * DAY_MS, "Mail", "Ancient", "older than the days kept"));
        h.add(now - 4000, "Mail", "Hello", "there");
        h.add(now - 5000, "Steam", "Sale", "came late: in its place by time");
        assert_eq!(h.recent().iter().map(|e| e.app.as_str()).collect::<Vec<_>>(), ["Mail", "Steam"]);
        h.mute("steam", true);
        assert_eq!(h.recent().iter().map(|e| e.app.as_str()).collect::<Vec<_>>(), ["Mail"]);
        assert!(!h.add(now, "Steam", "Sale", "again") && h.muted() == ["steam"]);
        h.mute("Steam", false);
        assert!(h.add(now, "Steam", "Sale", "again"));
        h.remove_where(|e| e.app == "Mail");
        assert_eq!(h.recent().len(), 1);
        assert!(h.flush(5000));
        assert_eq!(std::fs::read_to_string(dir.join("notifications-history.jsonl")).unwrap().lines().count(), 1);
        h.clear();
        assert!(h.flush(5000) && h.recent().is_empty());
        assert!(!dir.join("notifications-history.jsonl").exists() && !dir.join("notifications-history.jsonl.bak").exists());
        assert!(History::in_folder(&dir).recent().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}
