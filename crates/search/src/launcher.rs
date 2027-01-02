//! What the notch's search knows: every app in the Start menu (desktop and Store apps, through the shell's own
//! Apps folder), your recent files, what's in Downloads, Desktop and Documents, and the Windows settings pages
//! people look for most. Built in the background on a thread of its own, refreshed at most every few minutes, never
//! while you type; how often you open each thing is remembered so the usual ones come first.

use crate::file_index::is_junk;
use crate::fold::{fold, initials, stem};
use crate::shell;
use pixo_core::{log_err, store, Wake};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Recent, FOLDERID_Videos};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Kind {
    #[default]
    App,
    File,
    Folder,
    Setting,
}

impl Kind {
    /// The name it's saved under (the same as Pixo 2's, whose files are read as they are).
    pub fn name(self) -> &'static str {
        match self {
            Kind::App => "App",
            Kind::File => "File",
            Kind::Folder => "Folder",
            Kind::Setting => "Setting",
        }
    }
}

/// One thing the search can open. `target`: what to start ("shell:AppsFolder\…", a path, "ms-settings:…").
/// `detail`: where a file is ("Downloads › Invoices"), or a settings page's other words.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub target: String,
    pub kind: Kind,
    pub detail: Option<String>,
    /// The name folded for matching: lower case, no accents (made once).
    pub key: String,
    /// Its initials, word starts and CamelCase humps alike ("InvoiceCalc" → "ic").
    pub initials: String,
}

impl Entry {
    pub fn new(name: impl Into<String>, target: impl Into<String>, kind: Kind, detail: Option<&str>) -> Entry {
        let name = name.into();
        Entry { key: fold(&name).into_owned(), initials: initials(stem(&name)), name, target: target.into(), kind, detail: detail.map(str::to_string) }
    }

    /// Desktop app IDs may start with a Windows known-folder GUID.
    pub fn local_path(&self) -> Option<String> {
        let raw = self.target.strip_prefix("shell:AppsFolder\\").unwrap_or(&self.target);
        let path = if let Some((guid, tail)) = raw.strip_prefix('{').and_then(|s| s.split_once("}\\")) {
            let hex = guid.replace('-', "");
            if hex.len() != 32 || tail.contains(':') || tail.starts_with(['\\','/']) { return None; }
            let id = windows::core::GUID::from_u128(u128::from_str_radix(&hex, 16).ok()?);
            shell::known_folder(&id)?.join(tail)
        } else {
            PathBuf::from(raw)
        };
        path.is_absolute().then(|| path.to_string_lossy().into_owned())
    }

    /// "App|shell:AppsFolder\…": what its habits are filed under.
    pub fn id(&self) -> String {
        format!("{}|{}", self.kind.name(), self.target)
    }
}

/// How often, and when last (minutes since 1970, as Pixo 2 saved it).
type Seen = (i32, i64);

#[derive(Default, Clone, Serialize)]
#[serde(rename_all = "PascalCase")]
struct Picks {
    #[serde(rename = "Picks")]
    by_start: HashMap<String, HashMap<String, Seen>>,
    recent: Vec<String>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct PicksData {
    picks: HashMap<String, HashMap<String, Vec<i64>>>,
    recent: Vec<String>,
}

struct Inner {
    entries: Mutex<Arc<Vec<Entry>>>,
    desktop_apps: Mutex<Arc<Vec<Entry>>>,
    /// When the list was last built (`tick_ms`).
    built_at: AtomicU64,
    revision: AtomicU64,
    building: AtomicBool,
    /// Keys in lower case: capitals in a path don't make it another thing.
    usage: Arc<Mutex<HashMap<String, Seen>>>,
    picks: Arc<Mutex<Picks>>,
    usage_writes: Mutex<store::SaveQueue>,
    pick_writes: Mutex<store::SaveQueue>,
    wake: Wake,
}

const USAGE_FILE: &str = "launcher.json";
const PICKS_FILE: &str = "launcher-picks.json";
const MAX_PREFIXES: usize = 1500;
const MAX_RECENT: usize = 25;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn minutes_now() -> i64 {
    pixo_core::time::now_unix() / 60
}

#[derive(Clone)]
pub struct LauncherIndex {
    inner: Arc<Inner>,
}

impl Inner {
    fn publish(&self, entries: Vec<Entry>) {
        // Releasing the old list can free thousands of strings. Never make
        // an input frame wait on that work while cloning the shared pointer.
        let previous = std::mem::replace(&mut *lock(&self.entries), Arc::new(entries));
        self.revision.fetch_add(1, Ordering::Release);
        drop(previous);
    }
}

impl LauncherIndex {
    /// A refresh may replace a shortcut without changing the list length.
    pub fn revision(&self) -> u64 {
        self.inner.revision.load(Ordering::Acquire)
    }

    /// Reads what was learned before (two small files: a millisecond or two). `wake` is called, from the index's
    /// own thread, each time a new list is ready.
    pub fn new(wake: Wake) -> LauncherIndex {
        let mut usage = HashMap::new();
        if let Some(saved) = store::load::<HashMap<String, Vec<i64>>>(USAGE_FILE) {
            for (k, v) in saved {
                if let [count, last] = v[..] {
                    usage.insert(k.to_lowercase(), (count as i32, last));
                }
            }
        }
        let mut picks = Picks::default();
        if let Some(data) = store::load::<PicksData>(PICKS_FILE) {
            for (start, map) in data.picks {
                let m: HashMap<String, Seen> = map.into_iter().filter_map(|(k, v)| if let [count, last] = v[..] { Some((k, (count as i32, last))) } else { None }).collect();
                if !m.is_empty() {
                    picks.by_start.insert(start, m);
                }
            }
            picks.recent = data.recent.into_iter().filter(|r| !r.trim().is_empty()).take(MAX_RECENT).collect();
        }
        Self::with(usage, picks, wake)
    }

    fn with(usage: HashMap<String, Seen>, picks: Picks, wake: Wake) -> LauncherIndex {
        LauncherIndex {
            inner: Arc::new(Inner {
                entries: Mutex::default(),
                desktop_apps: Mutex::default(),
                built_at: AtomicU64::new(0),
                revision: AtomicU64::new(0),
                building: AtomicBool::new(false),
                usage: Arc::new(Mutex::new(usage)),
                picks: Arc::new(Mutex::new(picks)),
                usage_writes: Mutex::default(),
                pick_writes: Mutex::default(),
                wake,
            }),
        }
    }

    #[cfg(test)]
    pub(crate) fn for_test(entries: Vec<Entry>) -> LauncherIndex {
        let index = Self::with(HashMap::new(), Picks::default(), pixo_core::no_wake());
        *lock(&index.inner.entries) = Arc::new(entries);
        index
    }

    #[cfg(test)]
    pub(crate) fn build_now(&self) {
        *lock(&self.inner.entries) = Arc::new(build(|_| {}));
    }

    /// Everything known, as last built. Instant (a counted pointer).
    pub fn entries(&self) -> Arc<Vec<Entry>> {
        lock(&self.inner.entries).clone()
    }

    pub fn desktop_apps(&self) -> Arc<Vec<Entry>> {
        lock(&self.inner.desktop_apps).clone()
    }

    pub fn loading_apps(&self) -> bool {
        self.inner.building.load(Ordering::Acquire) && self.entries().is_empty()
    }

    /// Builds (or refreshes) the list in the background when it's missing or older than 5 minutes. Instant: the
    /// work (about a second) is on a thread of its own, at the lowest priority, that ends when it's done.
    pub fn refresh(&self, force: bool) {
        let inner = &self.inner;
        let built = inner.built_at.load(Ordering::Relaxed);
        let fresh = built != 0 && pixo_core::time::tick_ms().saturating_sub(built) < 5 * 60_000;
        if !force && fresh || inner.building.swap(true, Ordering::AcqRel) {
            return;
        }
        let inner = inner.clone();
        let started = std::thread::Builder::new().name("Launcher index".into()).spawn(move || {
            shell::thread_priority(-2);
            // A shell extension failure must not leave the launcher in
            // "loading" forever or discard the last good catalogue.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let list = build(|registered| {
                    // Publish launch targets before walking Documents and Downloads.
                    // Keep the previous complete snapshot during later refreshes.
                    let shortcuts = desktop_shortcuts();
                    *lock(&inner.desktop_apps) = Arc::new(shortcuts);
                    if !registered.is_empty() && lock(&inner.entries).is_empty() {
                        inner.publish(registered.to_vec());
                        (inner.wake)();
                    }
                });
                inner.publish(list);
                inner.built_at.store(pixo_core::time::tick_ms(), Ordering::Relaxed);
            }));
            if result.is_err() {
                inner.built_at.store(0, Ordering::Relaxed);
                log_err!("launcher index: scan interrupted");
            }
            inner.building.store(false, Ordering::Release);
            (inner.wake)();
        });
        if started.is_err() {
            self.inner.building.store(false, Ordering::Release);
            log_err!("launcher index: no thread");
        }
    }

    // ───── how often you open things

    /// Counts one more opening. Instant; the count is saved on a short-lived thread.
    pub fn used(&self, e: &Entry) {
        {
            let mut usage = lock(&self.inner.usage);
            let u = usage.entry(e.id().to_lowercase()).or_insert((0, 0));
            *u = (u.0.saturating_add(1), minutes_now());
        }
        self.save_usage();
    }

    fn save_usage(&self) {
        if cfg!(test) { return; }
        let usage = self.inner.usage.clone();
        lock(&self.inner.usage_writes).replace_after(std::time::Duration::ZERO, move || {
            let snapshot = lock(&usage).clone();
            if snapshot.is_empty() {
                let path = pixo_core::paths::data(USAGE_FILE);
                let _ = std::fs::remove_file(&path);
                store::delete_backup(&path);
            } else {
                store::save(USAGE_FILE, &snapshot);
            }
        });
    }

    /// 0 for never, rising with how often and how recently it was opened. Instant.
    pub fn habit(&self, e: &Entry) -> f64 {
        let Some(&(count, last)) = lock(&self.inner.usage).get(&e.id().to_lowercase()) else { return 0.0 };
        let days = (minutes_now() - last) as f64 / 1440.0;
        (1.0 + count as f64).ln() * 18.0 + (14.0 - days).max(0.0)
    }

    /// What you open most, for the empty search. `hidden`: targets the user took out. Instant.
    pub fn favourites(&self, n: usize, hidden: &[String]) -> Vec<Entry> {
        let entries = self.entries();
        let mut liked: Vec<(&Entry, f64)> = entries.iter().filter(|e| e.kind == Kind::App && !hidden.contains(&e.target)).map(|e| (e, self.habit(e))).filter(|x| x.1 > 0.0).collect();
        liked.sort_by(|a, b| b.1.total_cmp(&a.1));
        liked.into_iter().take(n).map(|x| x.0.clone()).collect()
    }

    // ───── what you picked for what you typed ("ch" + Enter was Chrome twice: "ch" means Chrome now)

    /// Remembers that, for what was typed (and every shorter start of it), this was the one you wanted. Instant.
    pub fn picked(&self, query: &str, e: &Entry) {
        let q: Vec<char> = query.trim().to_lowercase().chars().take(24).collect();
        if q.is_empty() {
            return;
        }
        let (key, now) = (e.id(), minutes_now());
        {
            let mut picks = lock(&self.inner.picks);
            for len in 1..=q.len().min(24) {
                let map = picks.by_start.entry(q[..len].iter().collect()).or_default();
                let count = map.get(&key).map_or(1, |v| v.0.saturating_add(1).min(50));
                map.insert(key.clone(), (count, now));
                if map.len() > 4 {
                    // a few per start is plenty
                    if let Some(oldest) = map.iter().filter(|x| *x.0 != key).min_by_key(|x| x.1 .1).map(|x| x.0.clone()) {
                        map.remove(&oldest);
                    }
                }
            }
            if picks.by_start.len() > MAX_PREFIXES {
                let mut by_age: Vec<(i64, String)> = picks.by_start.iter().map(|(k, m)| (m.values().map(|v| v.1).max().unwrap_or(0), k.clone())).collect();
                by_age.sort();
                for (_, old) in by_age.into_iter().take(picks.by_start.len() - MAX_PREFIXES) {
                    picks.by_start.remove(&old);
                }
            }
        }
        self.save_picks();
    }

    /// A lift for what you usually pick when you type this: big enough to put it first, fading over a few weeks.
    /// Instant.
    pub fn pick_boost(&self, query: &str, e: &Entry) -> f64 {
        let q: String = query.trim().to_lowercase().chars().take(24).collect();
        if q.is_empty() {
            return 0.0;
        }
        let Some((count, last)) = lock(&self.inner.picks).by_start.get(&q).and_then(|m| m.get(&e.id()).copied()) else { return 0.0 };
        let fresh = (1.0 - (minutes_now() - last) as f64 / 1440.0 / 45.0).max(0.4);
        (180.0 + 60.0 * count.min(4) as f64 / 4.0) * fresh
    }

    /// What you searched for and then ran something, newest first (↑ in the empty box brings them back). Instant.
    pub fn recent(&self) -> Vec<String> {
        lock(&self.inner.picks).recent.clone()
    }

    /// Puts a search at the top of the recent ones. Instant.
    pub fn searched(&self, query: &str) {
        let q = query.trim();
        if q.chars().count() < 2 {
            return;
        }
        {
            let recent = &mut lock(&self.inner.picks).recent;
            let lower = q.to_lowercase();
            recent.retain(|r| r.to_lowercase() != lower);
            recent.insert(0, q.to_string());
            recent.truncate(MAX_RECENT);
        }
        self.save_picks();
    }

    /// Instant.
    pub fn forget_recent(&self) {
        lock(&self.inner.picks).recent.clear();
        self.save_picks();
    }

    /// Back to knowing nothing about you: no picks, no counts (Frequent starts over). Instant.
    pub fn forget_learned(&self) {
        lock(&self.inner.picks).by_start.clear();
        lock(&self.inner.usage).clear();
        self.save_picks();
        self.save_usage();
    }

    /// Picking and recording a query normally happen in the same frame.
    /// Capture both in one write without spawning a sleeper per change.
    fn save_picks(&self) {
        if cfg!(test) { return; }
        let picks = self.inner.picks.clone();
        lock(&self.inner.pick_writes).replace_after(std::time::Duration::from_millis(150), move || {
            let snapshot = lock(&picks).clone();
            store::save(PICKS_FILE, &snapshot);
        });
    }
}

#[test]
fn compact_snapshot_still_reads_as_legacy_picks() {
    let mut picks = Picks::default();
    picks.by_start.entry("pi".into()).or_default().insert("app".into(), (3, 99999));
    picks.recent.push("pixo".into());
    let data: PicksData = serde_json::from_slice(&serde_json::to_vec(&picks).unwrap()).unwrap();
    assert_eq!(data.picks["pi"]["app"], [3, 99999]);
    assert_eq!(data.recent, ["pixo"]);
}

// ───────────────────────────── building ─────────────────────────────

fn build(publish: impl FnOnce(&[Entry])) -> Vec<Entry> {
    let mut list = apps();
    publish(&list);
    list.extend(SETTINGS_PAGES.iter().map(|&(name, target, words)| Entry::new(name, target, Kind::Setting, Some(words))));
    list.extend(places());
    files(&mut list);
    // one entry per target, apps first
    let mut seen = HashSet::new();
    list.retain(|e| seen.insert(e.id().to_lowercase()));
    list.shrink_to_fit();
    list
}

/// Apps: the shell's Apps folder has them all, desktop and Store, with names as the Start menu shows them.
fn apps() -> Vec<Entry> {
    let _com = shell::Com::sta(); // the shell's Apps folder is a COM object that wants STA
    shell::apps().into_iter().filter(|(name, path)| !name.trim().is_empty() && !path.trim().is_empty() && !is_noise(name)).map(|(name, path)| Entry::new(name, format!("shell:AppsFolder\\{path}"), Kind::App, None)).collect()
}

/// Read only the shortcut's stored target on the indexing thread. Never
/// resolve a missing link or start the target. A folder or document link
/// must not get the launch priority of an application.
fn desktop_shortcuts() -> Vec<Entry> {
    use windows::Win32::UI::Shell::FOLDERID_PublicDesktop;
    let _com = shell::Com::sta();
    let mut links = Vec::new();
    for id in [FOLDERID_Desktop, FOLDERID_PublicDesktop] {
        let Some(dir) = folder(&id) else { continue };
        let Ok(files) = std::fs::read_dir(dir) else { continue };
        for file in files.flatten().take(1500) {
            let path = file.path();
            if !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("lnk")) {
                continue;
            }
            let Ok(meta) = file.metadata() else { continue };
            if meta.is_dir() || meta.file_attributes() & (0x2 | 0x4 | 0x400 | 0x1000) != 0 {
                continue;
            }
            let Some(name) = path.file_stem().and_then(|n| n.to_str()) else { continue };
            if !is_noise(name) && shell::app_shortcut(&path) {
                links.push(Entry::new(name, path.to_string_lossy(), Kind::App, Some("Desktop")));
            }
        }
    }
    links
}

/// Start menu clutter nobody searches for.
fn is_noise(name: &str) -> bool {
    let n = name.to_lowercase();
    n.starts_with("uninstall") || n.contains("readme") || n.ends_with(" help") || n.ends_with(" website") || n.contains("release notes") || n.ends_with(" documentation") || n.ends_with(" manual") || n.ends_with(" license")
}

fn folder(id: &windows::core::GUID) -> Option<PathBuf> {
    shell::known_folder(id).filter(|p| p.is_dir())
}

/// The folders everybody has ("open downloads"), wherever they were moved to.
fn places() -> Vec<Entry> {
    let mut list = Vec::new();
    for (name, id) in [("Downloads", &FOLDERID_Downloads), ("Documents", &FOLDERID_Documents), ("Desktop", &FOLDERID_Desktop), ("Pictures", &FOLDERID_Pictures), ("Music", &FOLDERID_Music), ("Videos", &FOLDERID_Videos)] {
        if let Some(path) = folder(id) {
            list.push(Entry::new(name, path.to_string_lossy(), Kind::Folder, Some("Place")));
        }
    }
    list.push(Entry::new("This PC", "shell:MyComputerFolder", Kind::Folder, Some("Place")));
    list.push(Entry::new("Recycle Bin", "shell:RecycleBinFolder", Kind::Folder, Some("Place")));
    list
}

/// Files: recent ones, and the three folders people keep things in.
fn files(found: &mut Vec<Entry>) {
    if let Some(recent) = folder(&FOLDERID_Recent) {
        let mut links: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(recent)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")))
            .filter_map(|e| Some((e.metadata().ok().filter(|m| !m.is_dir())?.modified().ok()?, e.path())))
            .collect();
        links.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, path) in links.into_iter().take(150) {
            let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let name = stem(&file);
            // ("report.docx.lnk" is a file; "Projects.lnk" a folder)
            let kind = if stem(name).len() == name.len() { Kind::Folder } else { Kind::File };
            found.push(Entry::new(name, path.to_string_lossy(), kind, Some("Recent")));
        }
    }
    for (id, label) in [(&FOLDERID_Downloads, "Downloads"), (&FOLDERID_Desktop, "Desktop"), (&FOLDERID_Documents, "Documents")] {
        if let Some(dir) = folder(id) {
            walk(&dir, label, 0, found);
        }
    }
}

/// Two levels deep, at most 1500 things per folder, no hidden or system files.
fn walk(dir: &Path, label: &str, depth: u32, into: &mut Vec<Entry>) {
    let Ok(list) = std::fs::read_dir(dir) else { return };
    for e in list.flatten().take(1500) {
        let Ok(meta) = e.metadata() else { continue };
        let name = e.file_name().to_string_lossy().into_owned();
        if meta.file_attributes() & (0x2 | 0x4) != 0 || name.starts_with('.') {
            continue;
        }
        let path = e.path();
        if meta.is_dir() {
            into.push(Entry::new(name.as_str(), path.to_string_lossy(), Kind::Folder, Some(label)));
            // Show the link itself. Following junctions can block a local
            // refresh on an unavailable network drive or hydrate cloud data.
            if depth < 1 && meta.file_attributes() & (0x400 | 0x1000) == 0 {
                walk(&path, &format!("{label} › {name}"), depth + 1, into);
            }
        } else if !is_junk(&name, false) {
            into.push(Entry::new(name, path.to_string_lossy(), Kind::File, Some(label)));
        }
    }
}

/// The settings pages people look for: name, what opens it, and other words for it.
const SETTINGS_PAGES: [(&str, &str, &str); 23] = [
    ("Bluetooth & devices", "ms-settings:bluetooth", "bluetooth headphones mouse"),
    ("Wi-Fi", "ms-settings:network-wifi", "wifi wireless internet network"),
    ("Display", "ms-settings:display", "screen resolution scale brightness monitor"),
    ("Night light", "ms-settings:nightlight", "blue light"),
    ("Sound", "ms-settings:sound", "audio speakers microphone volume"),
    ("Battery & power", "ms-settings:powersleep", "power sleep battery saver energy"),
    ("Apps", "ms-settings:appsfeatures", "uninstall installed programs"),
    ("Startup apps", "ms-settings:startupapps", "start with windows boot"),
    ("Notifications", "ms-settings:notifications", "alerts do not disturb"),
    ("Personalization", "ms-settings:personalization", "wallpaper background colors theme"),
    ("Windows Update", "ms-settings:windowsupdate", "updates upgrade"),
    ("Storage", "ms-settings:storagesense", "disk space cleanup"),
    ("Mouse", "ms-settings:mousetouchpad", "pointer cursor"),
    ("Touchpad", "ms-settings:devices-touchpad", "gestures trackpad"),
    ("Keyboard & language", "ms-settings:regionlanguage", "input layout language"),
    ("Printers & scanners", "ms-settings:printers", "print"),
    ("Accounts", "ms-settings:yourinfo", "user profile sign in"),
    ("Privacy & security", "ms-settings:privacy", "camera microphone location permissions"),
    ("Date & time", "ms-settings:dateandtime", "clock timezone"),
    ("Gaming", "ms-settings:gaming-gamebar", "game bar xbox"),
    ("Control Panel", "control.exe", "control panel classic"),
    ("Task Manager", "taskmgr.exe", "processes performance kill"),
    ("Device Manager", "devmgmt.msc", "drivers hardware"),
];

// ───────────────────────────── matching ─────────────────────────────

/// A score with what's known about the user added (`bonus`: habit, picks…, 450 at most). An exact name wins across
/// sections, even against a habitual or recent fuzzy match. Instant.
pub fn ranked(e: &Entry, terms: &str, score: f64, bonus: f64) -> f64 {
    if score <= 0.0 {
        return 0.0;
    }
    rank_folded(e, &fold(terms.trim()), score, bonus)
}

pub(crate) fn rank_folded(e: &Entry, terms: &str, score: f64, bonus: f64) -> f64 {
    if e.key == terms {
        return 2000.0 + score;
    }
    score + bonus.min(450.0)
}

/// Lower bound of a direct Alt+Space match, above every fuzzy score.
pub const DIRECT_HIT: f64 = 1500.;

/// Alt+Space uses broad intent bands, then learned picks and recency
/// within each band. Weak substring/typo matches keep the ordinary score.
pub(crate) fn quick_rank(e: &Entry, q: &str, score: f64, bonus: f64) -> f64 {
    let key = e.key.as_str();
    let exact = key == q;
    let prefix = key.starts_with(q);
    let direct = prefix || (q.len() > 1 && word_start(key, q));
    let band = match e.kind {
        Kind::File if exact && stem(key) != key => 7000.,
        Kind::App if exact => 6000.,
        Kind::App if ["activate ", "deactivate ", "check for ", "update ", "repair ", "install "]
            .iter().any(|verb| key.starts_with(verb) && !q.starts_with(verb.trim())) => 0.,
        Kind::App if prefix => 5000.,
        Kind::App if direct => 4500.,
        Kind::App if q.len() >= 2 && (e.initials.starts_with(q) || initials_start_with(key, q)
            || q.contains(' ') && all_words(key, &e.initials, q) >= 520.) => 4000.,
        Kind::Setting if exact => 3500.,
        Kind::Folder if exact => 3200.,
        Kind::File if exact || stem(key) == q => 2800.,
        Kind::Folder if direct => 2200.,
        Kind::File if direct => 1600.,
        Kind::Setting if direct => DIRECT_HIT,
        _ => 0.,
    };
    band + score + bonus.clamp(0., 450.)
}

/// How well a query fits a name: the whole name first, then the start of a word, then the initials ("vsc" →
/// Visual Studio Code), then inside a word, then the letters in order. 0 means no match. Instant (well under a
/// microsecond for most names; nothing is allocated unless the query has capitals or accents).
pub fn score(query: &str, e: &Entry) -> f64 {
    score_folded(&fold(query.trim()), e)
}

pub(crate) fn score_folded(q: &str, e: &Entry) -> f64 {
    let k = e.key.as_str();
    if q.is_empty() {
        return 0.0;
    }
    let len = |s: &str| s.chars().count() as f64;
    let q_len = q.chars().count();
    let mut s = if k == q {
        1000.0
    } else if k.starts_with(q) {
        800.0 - (len(k) - q_len as f64).min(100.0)
    } else if word_start(k, q) {
        650.0 - len(k).min(100.0)
    } else if q_len >= 2 && (e.initials.starts_with(q) || initials_start_with(k, q)) {
        600.0 // "vsc", "ic" (InvoiceCalc)
    } else if let Some(at) = k.find(q) {
        450.0 - len(&k[..at])
    } else if let Some(all) = Some(q).filter(|q| q.contains(' ')).map(|q| all_words(k, &e.initials, q)).filter(|a| *a > 0.0) {
        all // words in any order: "notch dynamic"
    } else if e.kind == Kind::Setting && e.detail.as_deref().is_some_and(|d| d.contains(q)) {
        420.0
    } else if (4..=64).contains(&q_len) && matches!(e.kind, Kind::App | Kind::Setting) && near(k, q) {
        330.0
    } else if q_len >= 3 && !q.contains(' ') && in_order(k, q) {
        200.0 - len(k).min(100.0) // a typo: "spotfy", "dicord"
    } else {
        return 0.0;
    };
    // apps and settings matter more than files of the same name
    s += match e.kind {
        Kind::App => 60.0,
        Kind::Setting => 30.0,
        Kind::Folder => 5.0,
        Kind::File => 0.0,
    };
    s
}

/// Every word typed is in the name (any order): 520 when each starts a word, 400 when they're only inside.
fn all_words(k: &str, initials: &str, q: &str) -> f64 {
    let mut starts = true;
    for w in q.split(' ').filter(|w| !w.is_empty()) {
        if k.starts_with(w) || word_start(k, w) {
            continue;
        }
        if k.contains(w) || initials.starts_with(w) {
            starts = false;
            continue;
        }
        return 0.0;
    }
    if starts {
        520.0
    } else {
        400.0
    }
}

fn word_start(k: &str, q: &str) -> bool {
    let mut prev: Option<char> = None;
    for (i, c) in k.char_indices() {
        if prev.is_some_and(|p| !p.is_alphanumeric()) && k[i..].starts_with(q) {
            return true;
        }
        prev = Some(c);
    }
    false
}

// Compare in place. Most names miss on the first character.
fn initials_start_with(key: &str, prefix: &str) -> bool {
    let mut initials = key.split(|c: char| !c.is_alphanumeric())
        .filter_map(|word| word.chars().next());
    prefix.chars().all(|c| initials.next() == Some(c))
}

/// A word in the name that's one slip away from what was typed (two for long words).
fn near(k: &str, q: &str) -> bool {
    // At most 64 query characters. Evaluate every allowed prefix length
    // in one pass per word, keeping only the two previous rows for swaps.
    let mut query = ['\0'; 64];
    let n = q.chars().count();
    if !(4..=64).contains(&n) || k.len() + 2 < n { return false; }
    for (slot, ch) in query.iter_mut().zip(q.chars()) { *slot = ch; }
    let max = if n >= 8 { 2 } else { 1 };
    let mut start = true;
    for (offset, ch) in k.char_indices() {
        let candidate = start;
        start = !ch.is_alphanumeric();
        if !candidate { continue; }
        if k.len() - offset < n - max { break; }
        let mut rows = [[0u8; 65]; 3];
        for j in 0..=n { rows[0][j] = j as u8; }
        let mut last = None;
        for (at, c) in k[offset..].chars().take(n + max).enumerate() {
            let i = at + 1;
            let (cur, prev, older) = (i % 3, at % 3, (i + 1) % 3);
            rows[cur][0] = i as u8;
            let mut best = i as u8;
            for j in 1..=n {
                let mut cost = (rows[prev][j] + 1).min(rows[cur][j - 1] + 1)
                    .min(rows[prev][j - 1] + u8::from(c != query[j - 1]));
                if j > 1 && c == query[j - 2] && last == Some(query[j - 1]) {
                    cost = cost.min(rows[older][j - 2] + 1);
                }
                rows[cur][j] = cost;
                best = best.min(cost);
            }
            if rows[cur][n] <= max as u8 { return true; }
            if best > max as u8 { break; }
            last = Some(c);
        }
    }
    false
}

#[test]
fn bounded_typo_search_matches_full_distance() {
    for key in ["spotify", "visual studio code", "notes • été", "code🦀rust", "字幕ツール", "ab cde", "ab", &"a".repeat(66)] {
        let k: Vec<_> = key.chars().collect();
        for term in ["spot", "spoitfy", "stiduo", "tsudio", "code", "cdoe", "rußt", "字幕ーツル", "abcdefgh", "visaul studoi", "☀☀☀☀", &"a".repeat(64)] {
            let q: Vec<_> = term.chars().collect();
            let max = if q.len() >= 8 { 2 } else { 1 };
            let expected = (0..k.len()).any(|i| (i == 0 || !k[i-1].is_alphanumeric())
                && (q.len()-max..=q.len()+max).any(|len|
                    i + len <= k.len() && distance(&k[i..i+len], &q, &mut Vec::new()) <= max));
            assert_eq!(near(key, term), expected, "{key} / {term}");
        }
    }
}

#[cfg(test)]
/// Edits between two short strings, a swap of neighbours counting as one.
fn distance(a: &[char], b: &[char], d: &mut Vec<usize>) -> usize {
    let (n, m) = (a.len(), b.len());
    let w = m + 1;
    d.clear();
    d.resize((n + 1) * w, 0);
    for i in 0..=n {
        d[i * w] = i;
    }
    for (j, cell) in d.iter_mut().enumerate().take(m + 1) {
        *cell = j;
    }
    for i in 1..=n {
        for j in 1..=m {
            let cost = usize::from(a[i - 1] != b[j - 1]);
            let mut v = (d[(i - 1) * w + j] + 1).min(d[i * w + j - 1] + 1).min(d[(i - 1) * w + j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                v = v.min(d[(i - 2) * w + j - 2] + 1);
            }
            d[i * w + j] = v;
        }
    }
    d[n * w + m]
}

fn in_order(k: &str, q: &str) -> bool {
    let mut want = q.chars().peekable();
    for c in k.chars() {
        if want.peek() == Some(&c) {
            want.next();
        }
    }
    want.peek().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str) -> Entry {
        Entry::new(name, format!("shell:AppsFolder\\{name}"), Kind::App, None)
    }

    fn file(name: &str) -> Entry {
        Entry::new(name, format!("C:\\x\\{name}"), Kind::File, Some("Documents"))
    }

    #[test]
    fn refresh_replaces_same_length_catalog_and_preserves_an_open_snapshot() {
        let apps = LauncherIndex::for_test(vec![app("First")]);
        let old = apps.entries();
        let revision = apps.revision();
        apps.inner.publish(vec![app("Other")]);
        assert_ne!(revision, apps.revision());
        assert_eq!(old[0].name, "First");
        assert_eq!(apps.entries()[0].name, "Other");
    }

    #[test]
    fn initials_match_word_boundaries_without_building_another_string() {
        assert!(initials_start_with("...visual––studio code", "vsc"));
        assert!(initials_start_with("7-zip file manager", "7zf"));
        assert!(initials_start_with("图 片", "图片"));
        assert!(!initials_start_with("visual studio", "vsc"));
        assert!(!initials_start_with("vscode", "vs"));
    }

    #[test]
    fn scores() {
        let code = app("Visual Studio Code");
        assert_eq!(score("visual studio code", &code), 1060.0);
        assert_eq!(score("Visual", &code), 800.0 - 12.0 + 60.0);
        assert_eq!(score("studio", &code), 650.0 - 18.0 + 60.0);
        assert_eq!(score("vsc", &code), 660.0); // initials
        assert_eq!(score("isual", &code), 450.0 - 1.0 + 60.0);
        assert_eq!(score("code visual", &code), 580.0); // words in any order, each starting a word
        assert_eq!(score("code isual", &code), 460.0);
        assert_eq!(score("vizual", &code), 390.0); // one slip away
        assert_eq!(score("vslstdcd", &code), 200.0 - 18.0 + 60.0); // the letters in order
        assert_eq!(score("xyz", &code), 0.0);
        assert_eq!(score("  ", &code), 0.0);
        // accents and capitals don't matter
        assert_eq!(score("resume", &file("Résumé.pdf")), 800.0 - 4.0);
        assert_eq!(score("ic", &file("InvoiceCalc.xlsx")), 600.0); // CamelCase humps
        // a typo finds an app, not a file
        assert_eq!(score("spotfy", &app("Spotify")), 390.0);
        assert_eq!(score("sptfy", &file("Spotify.txt")), 200.0 - 11.0);
        assert_eq!(score("dicsord", &app("Discord")), 390.0); // a swap of neighbours is one slip
        let bt = Entry::new("Bluetooth & devices", "ms-settings:bluetooth", Kind::Setting, Some("bluetooth headphones mouse"));
        assert_eq!(score("headphones", &bt), 450.0);
        assert_eq!(score("x", &Entry::new("X", "x", Kind::Folder, None)), 1005.0);
    }

    #[test]
    fn exact_names_win() {
        let e = app("Notes");
        assert_eq!(ranked(&e, " NOTES ", 1060.0, 9999.0), 3060.0);
        assert_eq!(ranked(&e, "note", 795.0, 9999.0), 1245.0);
        assert_eq!(ranked(&e, "note", 795.0, 20.0), 815.0);
        assert_eq!(ranked(&e, "zzz", 0.0, 500.0), 0.0);
    }

    #[test]
    fn noise_and_names() {
        assert!(is_noise("Uninstall Foo") && is_noise("Foo Help") && is_noise("Foo README") && is_noise("Bar release notes 2") && !is_noise("Helper") && !is_noise("Notes"));
        let e = file("Budget 2026.xlsx");
        assert_eq!((e.key.as_str(), e.initials.as_str(), e.id().as_str()), ("budget 2026.xlsx", "b2", "File|C:\\x\\Budget 2026.xlsx"));
        assert_eq!(distance(&['a', 'b'], &['b', 'a'], &mut Vec::new()), 1);
    }

    #[test]
    fn learns_in_memory() {
        // (nothing here saves: only `picked`, `used` and the like write, to this copy's own data folder)
        let index = LauncherIndex::with(HashMap::new(), Picks::default(), pixo_core::no_wake());
        let (chrome, chess) = (app("Chrome"), app("Chess"));
        assert_eq!(index.pick_boost("ch", &chrome), 0.0);
        {
            let mut picks = lock(&index.inner.picks);
            picks.by_start.entry("ch".into()).or_default().insert(chrome.id(), (2, minutes_now()));
            picks.by_start.entry("ch".into()).or_default().insert(chess.id(), (9, minutes_now() - 100 * 1440));
        }
        assert_eq!(index.pick_boost(" CH ", &chrome), 210.0);
        assert_eq!(index.pick_boost("ch", &chess), 240.0 * 0.4); // faded, never below 40%
        assert_eq!(index.pick_boost("c", &chrome), 0.0);
        lock(&index.inner.usage).insert(chrome.id().to_lowercase(), (3, minutes_now()));
        assert!((index.habit(&chrome) - (4f64.ln() * 18.0 + 14.0)).abs() < 0.01 && index.habit(&chess) == 0.0);
        *lock(&index.inner.entries) = Arc::new(vec![chess.clone(), chrome.clone()]);
        assert_eq!(index.favourites(5, &[]), [chrome.clone()]);
        assert!(index.favourites(5, &[chrome.target.clone()]).is_empty());
    }

    #[test]
    fn shortcut_prefers_apps_then_folders_and_respects_literal_files() {
        let rank = |q: &str, e: &Entry, bonus| quick_rank(e, q, score(q, e), bonus);
        let folder = Entry::new("Studio", r"C:\Documents\Studio", Kind::Folder, None);
        let software = app("Studio Editor");
        let report = file("Studio.pdf");
        for q in ["s", "st", "stu", "studio"] {
            assert!(rank(q, &software, 0.) > rank(q, &folder, 450.));
            assert!(rank(q, &folder, 0.) > rank(q, &report, 0.));
        }
        assert!(rank("studio.pdf", &report, 0.) > rank("studio.pdf", &app("Studio.pdf Tool"), 450.));
        assert!(rank("studio", &folder, 0.) > rank("studio", &app("Check for Studio Updates"), 450.));
        assert!(rank("studio", &folder, 0.) > rank("studio", &app("SuperStudio"), 450.));
        assert!(rank("studio", &app("Studio Video Editor"), 200.) > rank("studio", &software, 0.));
    }

    #[test]
    fn launcher_keeps_registered_apps_and_adds_desktop_only_apps_once() {
        use crate::engine::SearchEngine;
        let (tx, rx) = std::sync::mpsc::channel();
        let (main, extra) = (r"C:\Desktop\Studio Editor.lnk", r"C:\Desktop\Studio Player.lnk");
        let mut entries: Vec<_> = (0..65).map(|i| Entry::new("Studio", format!("test{i}"), Kind::Folder, None)).collect();
        entries.extend([app("Studio Editor"),
            Entry::new("Studio Editor.lnk", main, Kind::File, Some("Desktop")),
            Entry::new("Studio Player.lnk", extra, Kind::File, Some("Desktop"))]);
        let index = LauncherIndex::for_test(entries);
        *lock(&index.inner.desktop_apps) = Arc::new(vec![
            Entry::new("Studio Editor", main, Kind::App, Some("Desktop")),
            Entry::new("Studio Player", extra, Kind::App, Some("Desktop")),
        ]);
        let engine = SearchEngine::new(index, crate::file_index::FileIndex::new(), Arc::new(move || { let _ = tx.send(()); }));
        let result = |gen| {
            rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
            let plan = engine.plan().unwrap();
            assert_eq!(plan.gen, gen);
            plan
        };
        let plan = result(engine.query_kind("studio", None));
        assert_eq!(plan.entries[0].0.kind, Kind::App);
        assert_ne!(plan.entries[0].0.target, main);
        assert_eq!(plan.entries[1].0.target, extra);
        assert_eq!(plan.entries[2].0.kind, Kind::Folder);
        assert_eq!(result(engine.query_kind("studio", Some(Kind::App))).entries.len(), 2);
        assert_eq!(result(engine.query_kind("studio", Some(Kind::File))).entries.len(), 2);
        let regular = result(engine.query("studio"));
        assert_eq!(regular.entries[0].0.kind, Kind::Folder);
    }

    /// Builds the real list. Counts and time only.
    #[test]
    #[ignore]
    fn probe_build() {
        let t = std::time::Instant::now();
        let list = build(|_| {});
        let count = |k: Kind| list.iter().filter(|e| e.kind == k).count();
        let bytes: usize = list.iter().map(|e| std::mem::size_of::<Entry>() + e.name.capacity() + e.target.capacity() + e.key.capacity() + e.initials.capacity() + e.detail.as_ref().map_or(0, String::capacity)).sum();
        println!("launcher build: {} ms, {} apps, {} files, {} folders, {} settings, ~{} KB", t.elapsed().as_millis(), count(Kind::App), count(Kind::File), count(Kind::Folder), count(Kind::Setting), bytes / 1024);
        assert!(count(Kind::App) > 10 && count(Kind::Setting) == 23);
        assert!(list.iter().filter(|e| e.kind == Kind::App).all(|e| !e.target.contains("::{")), "an app's target is its id or path, not a shell namespace path");
        let t = std::time::Instant::now();
        let hits = list.iter().filter(|e| score("set", e) > 0.0).count();
        println!("launcher score pass over {} entries: {} µs, {hits} hits", list.len(), t.elapsed().as_micros());
    }
}
