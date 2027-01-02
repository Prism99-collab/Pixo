//! The search's thinking, done off the screen's thread so typing never waits for it:
//!  • every key hands what's typed to one worker thread; the worker works out the commands it understood, the
//!    answer, the apps and settings that fit, and the files from the notch's own list (a few milliseconds, every
//!    key, no pause needed), then the screen only draws the result, on the very next frame;
//!  • only the newest question counts: an answer that's out of date by the time it's ready is dropped;
//!  • Enter, Tab and the arrows never act on an old list: if the newest answer isn't drawn yet (`plan().gen` is not
//!    what `query` returned), it's worked out on the spot first with `compute`.

mod apps;
use crate::answers::{self, Answer};
use crate::command_scope;
use crate::downloads::{self, DownloadSearch};
use crate::file_index::FileIndex;
use crate::intent::{self, Do, Intent};
use crate::launcher::{self, Entry, Kind, LauncherIndex};
use crate::rx;
use crate::search_filter::{self, FileFilter};
use crate::shell;
use crate::win_search::Item;
use pixo_core::time::LocalTime;
use pixo_core::{log_err, Wake};
use std::collections::HashMap;
use std::os::windows::fs::MetadataExt;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::UNIX_EPOCH;
use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_PublicDesktop};

/// The settings the search goes by (kept in step with the user's by `set_options`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EngineOptions {
    /// Understand commands and give quick answers.
    pub commands: bool,
    /// Let habits and earlier picks lift results.
    pub learn: bool,
    /// Files across the PC (the notch's own list of names).
    pub whole_pc: bool,
    /// The desktop's icons are hidden: what's on it comes first (it's the only way to reach them).
    pub desktop_hidden: bool,
    /// The folder downloads are saved to, when it isn't Windows' own.
    pub dl_folder: String,
}

/// Everything the search needs to draw its results, worked out away from the screen. `entries` and `files`: best
/// first, each with its score. `ms`: how long it took.
#[derive(Clone, Debug, Default)]
pub struct SearchPlan {
    pub gen: u64,
    pub query: String,
    pub terms: String,
    pub filter: Option<FileFilter>,
    pub intents: Vec<Intent>,
    pub fact: Option<Answer>,
    pub entries: Vec<(Entry, f64)>,
    pub files: Vec<(Entry, f64, Item)>,
    pub ms: f64,
    /// App matches are ready while the worker is still searching disk.
    pub pending_files: bool,
    /// The worker failed before it could produce a trustworthy result.
    pub failed: bool,
}

/// A file's date (unix seconds; 0: it isn't there) and size (-1: a folder, or not there).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FileFacts {
    pub modified: i64,
    pub size: i64,
}

#[derive(Clone, Copy)]
enum SearchMode {
    Regular,
    Literal,
    Launcher(Option<Kind>),
}

impl SearchPlan {
    fn failure(gen: u64, query: String) -> Self {
        Self { gen, query, failed: true, ..Default::default() }
    }
}

#[derive(Default)]
struct Job {
    wanted: Option<(u64, String, SearchMode)>,
    asked: u64,
    plan: Option<Arc<SearchPlan>>,
    worker: bool,
    stop: bool,
}

struct Inner {
    index: LauncherIndex,
    files: FileIndex,
    downloads: DownloadSearch,
    options: Mutex<EngineOptions>,
    facts: Mutex<HashMap<String, FileFacts>>,
    job: Mutex<Job>,
    wake_worker: Condvar,
    wake: Wake,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct SearchEngine {
    inner: Arc<Inner>,
}

impl SearchEngine {
    /// `wake` is called, from the search's own thread, when a new plan is ready for `plan`. Instant.
    pub fn new(index: LauncherIndex, files: FileIndex, wake: Wake) -> SearchEngine {
        SearchEngine { inner: Arc::new(Inner { index, files, downloads: DownloadSearch::new(), options: Mutex::default(), facts: Mutex::default(), job: Mutex::default(), wake_worker: Condvar::new(), wake }) }
    }

    /// Instant.
    pub fn set_options(&self, options: EngineOptions) {
        *lock(&self.inner.options) = options;
    }

    /// A key was typed: the results follow as soon as they're worked out (a few milliseconds, on the search's own
    /// thread, which otherwise sleeps). Returns this question's number; a newer one replaces it. Instant.
    pub fn query(&self, text: &str) -> u64 {
        self.enqueue(text, SearchMode::Regular)
    }

    /// Keep the shortcut's scope local to this request. Filter before ranking
    /// so an app cannot crowd a folder out of the result set or vice versa.
    pub fn query_kind(&self, text: &str, kind: Option<Kind>) -> u64 {
        self.enqueue(text, SearchMode::Launcher(kind))
    }

    fn enqueue(&self, text: &str, mode: SearchMode) -> u64 {
        let mut job = lock(&self.inner.job);
        job.asked += 1;
        let gen = job.asked;
        job.wanted = Some((gen, text.to_string(), mode));
        if !job.worker {
            let inner = self.inner.clone();
            job.worker = std::thread::Builder::new().name("Search".into()).spawn(move || work(&inner)).is_ok();
            if !job.worker {
                job.wanted = None;
                job.plan = Some(Arc::new(SearchPlan::failure(gen, text.to_owned())));
                drop(job);
                (self.inner.wake)();
                return gen;
            }
        }
        drop(job);
        self.inner.wake_worker.notify_one();
        gen
    }

    /// The newest plan worked out (its `gen` says for which question). Instant (a counted pointer).
    pub fn plan(&self) -> Option<Arc<SearchPlan>> {
        lock(&self.inner.job).plan.clone()
    }

    /// What's typed, worked out here and now: the commands and the answer, the apps, settings and places that fit
    /// (with your habits), and the files on every drive. `literal`: look for the words as they are (no commands, no
    /// answers). Safe on any thread: it only reads. Blocks 1 to 20 ms (more the first time files' dates are read
    /// from a sleeping disk).
    pub fn compute(&self, query: &str, gen: u64, literal: bool) -> SearchPlan {
        self.inner.compute(query, gen, if literal { SearchMode::Literal } else { SearchMode::Regular })
    }

    /// A file's date and size, read once per search session (not on every key). Instant when known; else one look
    /// at the disk.
    pub fn file_facts(&self, path: &str, folder: bool) -> FileFacts {
        self.inner.file_facts(path, folder)
    }

    /// The search was closed: the dates and sizes kept for it are let go. Instant.
    pub fn end_session(&self) {
        {
            let mut job = lock(&self.inner.job);
            job.asked += 1;
            job.wanted = None;
        }
        self.inner.files.release_matches();
        if let Ok(mut facts) = self.inner.facts.try_lock() {
            *facts = HashMap::new();
        }
    }
}

impl Drop for SearchEngine {
    fn drop(&mut self) {
        lock(&self.inner.job).stop = true;
        self.inner.wake_worker.notify_one();
    }
}

fn work(inner: &Inner) {
    shell::thread_priority(1);
    loop {
        let mut job = lock(&inner.job);
        while job.wanted.is_none() && !job.stop {
            job = inner.wake_worker.wait(job).unwrap_or_else(PoisonError::into_inner);
        }
        if job.stop {
            return;
        }
        let Some((gen, query, mode)) = job.wanted.take() else { continue };
        drop(job);
        let plan = match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| inner.compute_plan(&query, gen, mode, true))) {
            Ok(plan) => plan,
            Err(_) => {
                log_err!("search: a question could not be worked out");
                SearchPlan::failure(gen, query)
            }
        };
        let mut job = lock(&inner.job);
        if job.stop || job.asked != gen {
            continue; // already out of date or the user has closed Search
        }
        job.plan = Some(Arc::new(plan));
        drop(job);
        (inner.wake)();
    }
}

/// Enumerate only the two desktop roots. The launcher index deliberately
/// skips shortcuts, so a hidden desktop needs its own non-recursive listing.
/// Run on a worker because a known folder may point to network storage.
pub fn desktop_items() -> Option<Vec<Entry>> {
    let _com = shell::Com::sta();
    let mut seen = std::collections::HashSet::new();
    let mut available = false;
    let mut items = Vec::new();
    for root in [&FOLDERID_Desktop, &FOLDERID_PublicDesktop].into_iter().filter_map(shell::known_folder) {
        let Ok(dir) = std::fs::read_dir(root) else { continue };
        available = true;
        for item in dir.flatten() {
            let Ok(metadata) = item.metadata() else { continue };
            if metadata.file_attributes() & (0x2 | 0x4) != 0 { continue }
            let path = item.path();
            let Some(target) = path.to_str() else { continue };
            if !seen.insert(target.to_lowercase()) { continue }
            let Some(mut name) = path.file_name().and_then(|s|s.to_str()) else { continue };
            if name.eq_ignore_ascii_case("desktop.ini") {continue}
            if !metadata.is_dir() && path.extension().and_then(|s|s.to_str()).is_some_and(|s|s.eq_ignore_ascii_case("lnk") || s.eq_ignore_ascii_case("url")) {
                name = path.file_stem().and_then(|s|s.to_str()).unwrap_or(name);
            }
            let kind = if metadata.is_dir() {Kind::Folder} else {Kind::File};
            items.push(Entry::new(name, target, kind, Some("Desktop")));
        }
    }
    items.sort_by(|a,b| (a.kind != Kind::Folder).cmp(&(b.kind != Kind::Folder))
        .then_with(|| a.key.cmp(&b.key)).then_with(|| a.target.cmp(&b.target)));
    available.then_some(items)
}

/// Your desktop and the shared one, in lower case.
fn desktops() -> &'static [String] {
    static DESKTOPS: OnceLock<Vec<String>> = OnceLock::new();
    DESKTOPS.get_or_init(|| [&FOLDERID_Desktop, &FOLDERID_PublicDesktop].into_iter().filter_map(shell::known_folder).map(|p| p.to_string_lossy().to_lowercase()).filter(|p| !p.is_empty()).collect())
}

fn parent(path: &str) -> Option<&str> {
    let path = path.trim_end_matches('\\');
    path.rfind('\\').map(|at| &path[..at])
}

/// Right on the desktop (what would be an icon there), not somewhere deep inside a folder that's on it.
pub fn on_desktop(path: &str) -> bool {
    parent(path).is_some_and(|dir| {
        let dir = dir.to_lowercase();
        desktops().contains(&dir)
    })
}

fn is_shortcut(path: &str) -> bool {
    let ends = |e: &str| path.len() >= e.len() && path.is_char_boundary(path.len() - e.len()) && path[path.len() - e.len()..].eq_ignore_ascii_case(e);
    ends(".lnk") || ends(".url")
}

fn parent_name(path: &str) -> &str {
    parent(path).and_then(|p| p.rsplit('\\').next()).filter(|n| !n.is_empty()).unwrap_or(path)
}

fn on_disk(e: &Entry) -> bool {
    matches!(e.kind, Kind::File | Kind::Folder) && !e.target.starts_with("shell:") && !is_shortcut(&e.target)
}

/// What the list should look for, given the commands understood: for "open spotify", "spotify".
fn find_for<'q>(q: &'q str, list: &'q [Intent]) -> (&'q str, bool) {
    let [Intent { kind: Do::Open, op: "open", text: Some(text), .. }] = list else { return (q, !list.is_empty()) };
    if rx::is_match(text, r"\s+and\s+|,") {
        return (q, true);
    }
    if answers::for_query(text).is_some_and(|a| a.url.is_some()) {
        return (q, true);
    }
    let end = rx::captures(text, r"\s*\b(?:settings?|app|folder)$").map_or(text.len(), |m| m.start());
    let name = text[..end].trim();
    (if name.is_empty() { q } else { name }, false)
}

impl Inner {
    fn file_facts(&self, path: &str, folder: bool) -> FileFacts {
        let key = path.to_lowercase();
        if let Some(known) = lock(&self.facts).get(&key) {
            return *known;
        }
        let facts = std::fs::metadata(path).ok().filter(|m| m.is_dir() == folder).map_or(FileFacts { modified: 0, size: -1 }, |m| FileFacts {
            modified: m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(1, |d| (d.as_secs() as i64).max(1)),
            size: if folder { -1 } else { m.file_size() as i64 },
        });
        lock(&self.facts).insert(key, facts);
        facts
    }

    /// What's on the desktop gets a lift: a big one while its icons are hidden (it's the only way to reach them), a
    /// small one otherwise.
    fn desktop_lift(e: &Entry, hidden: bool) -> f64 {
        if matches!(e.kind, Kind::File | Kind::Folder) && on_desktop(&e.target) {
            if hidden {
                250.0
            } else {
                40.0
            }
        } else {
            0.0
        }
    }

    fn compute(&self, q: &str, gen: u64, mode: SearchMode) -> SearchPlan {
        self.compute_plan(q, gen, mode, false)
    }

    fn compute_plan(&self, q: &str, gen: u64, mode: SearchMode, queued: bool) -> SearchPlan {
        // Synchronous callers (including AI) have their own generation space.
        // Only a queued type-ahead search can be superseded by the next key.
        let stale = || queued && {
            let job = lock(&self.job);
            job.stop || job.asked != gen
        };
        let kind = match mode { SearchMode::Launcher(k) => k, _ => None };
        let literal = kind.is_some() || matches!(mode, SearchMode::Literal);
        let launcher = matches!(mode, SearchMode::Launcher(_));
        let started = std::time::Instant::now();
        let now: LocalTime = pixo_core::time::local_now();
        let now_unix = pixo_core::time::now_unix();
        let trimmed = q.trim();
        let mut plan = SearchPlan { gen, query: q.to_string(), terms: q.to_string(), ..Default::default() };
        let desktop_only = trimmed.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("desktop:"));
        if stale() || trimmed.is_empty() || !literal && (desktop_only || command_scope::is_message(trimmed) || command_scope::is_retry(trimmed)) {
            return plan;
        }
        let opts = lock(&self.options).clone();
        let ms = |started: std::time::Instant| started.elapsed().as_secs_f64() * 1000.0;

        if matches!(kind, None | Some(Kind::File)) && downloads::requested(trimmed) {
            let (words, filter) = search_filter::parse(trimmed, &now);
            if let Some(filter) = filter {
                let default = downloads::default_folder().to_string_lossy().into_owned();
                let found = self.downloads.find(&[&default, &opts.dl_folder], &words, &filter);
                plan.files = found.into_iter().enumerate().map(|(i, f)| (Entry::new(f.name.as_str(), f.path.as_str(), Kind::File, Some("Downloads")), 900.0 - i as f64, Item { path: f.path, name: f.name, folder: false, modified: f.arrived, size: f.size, by_content: false })).collect();
                plan.terms = words;
                plan.filter = Some(filter);
                plan.ms = ms(started);
                return plan;
            }
        }
        if !literal && opts.commands {
            plan.intents = intent::parse(q, &now);
            plan.fact = intent::fact(q, &now).or_else(|| answers::for_query(q));
        }
        let (find, understood) = find_for(q, &plan.intents);
        let understood = understood || plan.fact.is_some();
        let (terms, filter) = if understood || matches!(kind, Some(Kind::App | Kind::Setting | Kind::Folder)) { (find.to_string(), None) } else { search_filter::parse(find, &now) };
        let quick = launcher && filter.is_none() && !terms.trim().is_empty();
        let folded = crate::fold::fold(terms.trim());
        // "Photos" and "Documents" double as file filters. In All, keep the
        // exact launch target alongside the filtered files, even for "open …".
        let exact_target = (filter.is_some() && !literal).then(|| crate::fold::fold(find.trim()));
        let bonus = |e: &Entry| Self::desktop_lift(e, opts.desktop_hidden) + if opts.learn { self.index.habit(e) + self.index.pick_boost(q, e) } else { 0.0 };

        let rank = |e: &Entry, score: f64| {
            if quick {
                launcher::quick_rank(e, &folded, score, bonus(e))
            } else {
                launcher::rank_folded(e, &folded, score, bonus(e))
            }
        };

        // apps, settings, places and the files the notch knows by heart
        let known = self.index.entries();
        let links = (launcher && matches!(kind, None | Some(Kind::App)) && !folded.ends_with(".lnk"))
            .then(|| self.index.desktop_apps());
        let mut entries: Vec<(&Entry, f64)> = Vec::new();
        for (i, e) in known.iter().chain(links.iter().flat_map(|list| list.iter())).enumerate() {
            if i % 64 == 0 && stale() { return plan; }
            if kind.is_some_and(|k| k != e.kind) {
                continue;
            }
            if exact_target.as_deref() == Some(e.key.as_str())
                && (e.kind == Kind::App || e.kind == Kind::Folder && e.detail.as_deref() == Some("Place"))
            {
                entries.push((e, launcher::ranked(e, find, launcher::score(find, e), bonus(e))));
                continue;
            }
            let s = match &filter {
                // a filter: only files and folders that pass it (dates read once, then kept)
                Some(filter) => {
                    if !on_disk(e) {
                        continue;
                    }
                    // Reject by name before touching a possibly sleeping disk.
                    let score = if terms.is_empty() { 300. } else { launcher::score_folded(&folded, e) };
                    if score <= 0. { continue; }
                    let folder = e.kind == Kind::Folder;
                    if stale() { return plan; }
                    let facts = self.file_facts(&e.target, folder);
                    if facts.modified == 0 || !filter.allows(&e.name, folder, facts.modified) || filter.min_size > 0 && facts.size < filter.min_size as i64 {
                        continue;
                    }
                    score
                }
                None => launcher::score_folded(&folded, e),
            };
            if s > 0.0 {
                entries.push((e, rank(e, s)));
            }
        }
        // Keep the registered app above a duplicate desktop shortcut. The
        // original .lnk remains searchable with an explicit extension or Files.
        let duplicate_link = |e: &Entry| {
            let Some(links) = &links else { return false };
            if !quick && e.kind != Kind::App {
                return false; // explicit file filters such as .lnk keep the file
            }
            if !e.key.ends_with(".lnk") && !(e.kind == Kind::App && e.detail.as_deref() == Some("Desktop")) {
                return false;
            }
            if !links.iter().any(|link| link.target.eq_ignore_ascii_case(&e.target)) {
                return false;
            }
            e.kind == Kind::File || known.iter().any(|app| app.kind == Kind::App && app.key == e.key)
        };
        entries.retain(|(e, _)| !duplicate_link(e));
        entries.sort_by(|a, b| b.1.total_cmp(&a.1));
        entries.truncate(48);
        // Don't make a confident application hit wait behind metadata
        // lookups or a drive scan. The complete list uses the same generation.
        if queued && quick && kind.is_none() && opts.whole_pc && self.files.ready() && folded.chars().nth(1).is_some()
            && entries.first().is_some_and(|(e, _)| e.kind == Kind::App && e.key.starts_with(folded.as_ref()))
            && !folded.contains('.') {
            let mut first = plan.clone();
            first.terms.clone_from(&terms);
            first.pending_files = true;
            first.entries = entries.iter().take_while(|(e, _)| e.kind == Kind::App)
                .map(|(e, score)| ((*e).clone(), *score)).collect();
            let mut job = lock(&self.job);
            if job.stop || job.asked != gen { return plan; }
            job.plan = Some(Arc::new(first));
            drop(job);
            (self.wake)();
        }
        if stale() {
            return plan;
        }
        // Alt+Space has a separate details worker for its four visible rows.
        // Don't block typing to prefetch dozens of unseen paths.
        if !launcher {
            for (e, _) in entries.iter().filter(|(e, _)| on_disk(e)) {
                if stale() { return plan; }
                self.file_facts(&e.target, e.kind == Kind::Folder);
            }
        }
        plan.entries = entries.into_iter().map(|(e, s)| (e.clone(), s)).collect();

        // files on every drive (a few milliseconds: the list narrows as you type)
        let no_words = terms.trim().is_empty();
        if stale() { return plan; }
        if !understood && matches!(kind, None | Some(Kind::File | Kind::Folder)) && opts.whole_pc && self.files.ready() && (terms.trim().chars().count() >= 2 || filter.is_some()) {
            for (i, f) in self.files.find_scoped(&terms, filter.as_ref(), 40, kind.map(|k| k == Kind::Folder), stale).into_iter().enumerate() {
                if stale() { return plan; }
                if is_shortcut(&f.path) && !on_desktop(&f.path) {
                    continue; // shortcuts are the apps' own lines
                }
                let e = Entry::new(f.name.as_str(), f.path.as_str(), if f.folder { Kind::Folder } else { Kind::File }, Some(parent_name(&f.path)));
                if duplicate_link(&e) { continue; }
                let mut s = if no_words { 300.0 + (40.0 - i as f64) } else { launcher::score_folded(&folded, &e) };
                if s <= 0.0 {
                    s = 160.0; // found by the list's own rules (a word's initials, a word inside)
                }
                if !f.folder && now_unix - f.modified < 14 * 86400 {
                    s += 30.0;
                }
                // The index just validated this exact path and read its current length.
                let size = f.size;
                let score = rank(&e, s);
                plan.files.push((e, score, Item { path: f.path, name: f.name, folder: f.folder, modified: f.modified, size, by_content: false }));
            }
        }
        plan.terms = terms;
        plan.filter = filter;
        plan.ms = ms(started);
        plan
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn engine(wake: Wake) -> SearchEngine {
        let entries = vec![
            Entry::new("Spotify", "shell:AppsFolder\\Spotify", Kind::App, None),
            Entry::new("Sound", "ms-settings:sound", Kind::Setting, Some("audio speakers microphone volume")),
            Entry::new("Notepad", "shell:AppsFolder\\Notepad", Kind::App, None),
            Entry::new("spotify notes.txt", "Z:\\gone\\spotify notes.txt", Kind::File, Some("Documents")),
            Entry::new("Calculator", "shell:AppsFolder\\Calc", Kind::App, None),
        ];
        let e = SearchEngine::new(LauncherIndex::for_test(entries), FileIndex::new(), wake);
        e.set_options(EngineOptions { commands: true, learn: true, whole_pc: true, ..Default::default() });
        e
    }

    fn names(plan: &SearchPlan) -> Vec<&str> {
        plan.entries.iter().map(|e| e.0.name.as_str()).collect()
    }

    #[test]
    fn works_out_what_was_typed() {
        let e = engine(pixo_core::no_wake());
        let plan = e.compute("spot", 7, false);
        assert_eq!((plan.gen, plan.query.as_str(), plan.terms.as_str(), names(&plan)), (7, "spot", "spot", vec!["Spotify", "spotify notes.txt"]));
        assert!(plan.intents.is_empty() && plan.fact.is_none() && plan.files.is_empty() && plan.entries[0].1 > plan.entries[1].1);

        // "open spotify": the command is understood, and the list looks for "spotify"
        let plan = e.compute("open spotify app", 1, false);
        assert_eq!((plan.intents.len(), plan.intents[0].kind, plan.terms.as_str(), names(&plan)[0]), (1, Do::Open, "spotify", "Spotify"));
        assert!(plan.entries[0].1 > 3000.0); // the exact name
        // the same words taken as they are
        let plan = e.compute("open spotify app", 1, true);
        assert!(plan.intents.is_empty() && plan.entries.is_empty() && plan.terms == "open spotify app");
        // commands off: a plain search
        e.set_options(EngineOptions { commands: false, whole_pc: true, ..Default::default() });
        assert!(e.compute("volume 30", 1, false).intents.is_empty());
        e.set_options(EngineOptions { commands: true, whole_pc: true, ..Default::default() });
        assert_eq!(e.compute("volume 30", 1, false).intents[0].kind, Do::Volume);

        // an answer is something understood: no filter is read into it
        let plan = e.compute("2+2", 1, false);
        assert!(plan.fact.as_ref().is_some_and(|a| a.copy == "4") && plan.filter.is_none());
        // a filter: only files that are there and pass it ("spotify notes.txt" is on no disk)
        let plan = e.compute("pdf", 1, false);
        assert!(plan.filter.is_some() && plan.entries.is_empty());
        // the notch's own business, a message, a retry: nothing to look up
        for q in ["", "   ", "desktop: x", "Desktop:", "tell sam on discord: hi", "try again"] {
            let plan = e.compute(q, 3, false);
            assert!(plan.entries.is_empty() && plan.intents.is_empty() && plan.fact.is_none() && plan.gen == 3 && plan.terms == q, "{q}");
        }
        assert_eq!(names(&e.compute("desktop: note", 1, true)), Vec::<&str>::new());

        // downloads, by when they arrived (nothing in the list matters)
        let plan = e.compute("zzqqxx files i downloaded today", 1, false);
        assert!(plan.filter.as_ref().is_some_and(|f| f.downloads) && plan.entries.is_empty() && plan.files.is_empty());
    }

    #[test]
    fn filtered_search_skips_metadata_for_unrelated_names() {
        let e = engine(pixo_core::no_wake());
        let plan = e.compute("zzqqxx pdf", 1, false);
        assert!(plan.filter.is_some());
        assert_eq!(plan.terms, "zzqqxx");
        assert!(lock(&e.inner.facts).is_empty());
    }

    #[test]
    fn small_things() {
        let open = |text: &str| vec![Intent { kind: Do::Open, op: "open", text: Some(text.into()), ..Default::default() }];
        assert_eq!(find_for("open spotify", &open("spotify")), ("spotify", false));
        assert_eq!(find_for("open sound settings", &open("sound settings")), ("sound", false));
        assert_eq!(find_for("open settings", &open("settings")), ("open settings", false));
        assert_eq!(find_for("open a and b", &open("a and b")), ("open a and b", true));
        assert_eq!(find_for("open github.com", &open("github.com")), ("open github.com", true));
        assert_eq!(find_for("x", &[]), ("x", false));
        assert_eq!(find_for("mute", &[Intent { kind: Do::Volume, op: "mute", ..Default::default() }]), ("mute", true));
        assert!(is_shortcut("C:\\a\\b.LNK") && is_shortcut("x.url") && !is_shortcut("x.lnk.txt") && !is_shortcut("é"));
        assert_eq!((parent_name("C:\\a\\b\\c.txt"), parent_name("C:\\a\\b\\"), parent_name("c.txt")), ("b", "a", "c.txt"));
        assert!(!on_desktop("C:\\nowhere\\x.txt"));
        if let Some(desk) = shell::known_folder(&FOLDERID_Desktop) {
            let desk = desk.to_string_lossy().into_owned();
            assert!(on_desktop(&format!("{desk}\\x.txt")) && !on_desktop(&format!("{desk}\\folder\\x.txt")));
            let e = Entry::new("x.txt", format!("{desk}\\x.txt"), Kind::File, None);
            assert_eq!((Inner::desktop_lift(&e, true), Inner::desktop_lift(&e, false)), (250.0, 40.0));
        }
        let e = engine(pixo_core::no_wake());
        assert_eq!(e.file_facts("Z:\\gone\\x.txt", false), FileFacts { modified: 0, size: -1 });
        let exe = std::env::current_exe().expect("exe").to_string_lossy().into_owned();
        let facts = e.file_facts(&exe, false);
        assert!(facts.modified > 1_600_000_000 && facts.size > 1000 && e.file_facts(&exe, true).modified == facts.modified); // (kept: the second ask is not a second look)
        e.end_session();
        assert_eq!(e.file_facts(&exe, true), FileFacts { modified: 0, size: -1 }); // a file is not a folder
    }

    #[test]
    fn filter_words_keep_exact_launch_targets_in_all_results() {
        let index = LauncherIndex::for_test(vec![
            Entry::new("Photos", "shell:AppsFolder\\Photos", Kind::App, None),
            Entry::new("Photos Editor", "shell:AppsFolder\\Editor", Kind::App, None),
            Entry::new("Documents", r"Z:\Documents", Kind::Folder, Some("Place")),
        ]);
        let engine = SearchEngine::new(index, FileIndex::new(), pixo_core::no_wake());
        engine.set_options(EngineOptions { commands: true, ..Default::default() });
        for (q, expected) in [(" PHOTOS ", "Photos"), ("documents", "Documents")] {
            let all = engine.inner.compute(q, 1, SearchMode::Launcher(None));
            assert_eq!(names(&all), [expected]);
            assert!(all.filter.is_some());
            let files = engine.inner.compute(q, 1, SearchMode::Launcher(Some(Kind::File)));
            assert!(files.filter.is_some() && files.entries.is_empty());
        }
        assert_eq!(names(&engine.compute("open photos", 1, false)), ["Photos"]);
        assert!(engine.compute("photos yesterday", 1, false).entries.is_empty());
    }

    #[test]
    fn shortcut_scope_precedes_ranking_and_does_not_leak() {
        let mut entries: Vec<_> = (0..60).map(|n| Entry::new("PDF", format!("app{n}"), Kind::App, None)).collect();
        entries.push(Entry::new("PDF guides", r"Z:\gone\PDF guides", Kind::Folder, None));
        entries.push(Entry::new("PDF notes.txt", r"Z:\gone\PDF notes.txt", Kind::File, None));
        let (tx, rx) = std::sync::mpsc::channel();
        let e = SearchEngine::new(LauncherIndex::for_test(entries), FileIndex::new(), Arc::new(move || { let _ = tx.send(()); }));
        for (term, kind, expected) in [("pdf", Some(Kind::Folder), "PDF guides"), ("pd", Some(Kind::File), "PDF notes.txt"), ("pdf", Some(Kind::App), "PDF"), ("pd", None, "PDF")] {
            let gen = e.query_kind(term, kind);
            rx.recv_timeout(Duration::from_secs(5)).expect("search result");
            let plan = e.plan().unwrap();
            assert_eq!(plan.gen, gen);
            assert_eq!(names(&plan)[0], expected);
            assert!(plan.entries.iter().all(|(e, _)| kind.is_none_or(|k| k == e.kind)));
        }
    }

    #[test]
    fn leaving_search_stops_old_queries_without_cancelling_independent_work() {
        let e = engine(Arc::new(|| {}));
        {
            let mut job = lock(&e.inner.job);
            job.asked = 3;
            job.wanted = Some((3, "spot".into(), SearchMode::Regular));
        }
        e.end_session();
        assert!(lock(&e.inner.job).wanted.is_none());
        let old = e.inner.compute_plan("spot", 3, SearchMode::Regular, true);
        assert!(old.entries.is_empty() && lock(&e.inner.facts).is_empty());
        assert_eq!(names(&e.compute("spot", 3, false)), ["Spotify", "spotify notes.txt"]);
    }

    #[test]
    fn the_newest_question_wins() {
        let (tx, rx) = std::sync::mpsc::channel();
        let e = engine(Arc::new(move || {
            let _ = tx.send(());
        }));
        assert!(e.plan().is_none());
        let mut last = 0;
        for q in ["s", "sp", "spo", "spot", "note"] {
            last = e.query(q);
        }
        // one or more plans come; the last one is for the last question
        let mut plan = None;
        while rx.recv_timeout(Duration::from_millis(if plan.is_none() { 5000 } else { 200 })).is_ok() {
            plan = e.plan();
        }
        let plan = plan.expect("a plan");
        assert_eq!((plan.gen, plan.query.as_str(), names(&plan)), (last, "note", vec!["Notepad", "spotify notes.txt"]));
        assert_eq!(e.query("calc"), last + 1);
        rx.recv_timeout(Duration::from_secs(5)).expect("a wake");
        assert_eq!(names(&e.plan().expect("a plan")), ["Calculator"]);
    }

    /// The whole search on this PC's real lists. Counts and times only.
    #[test]
    #[ignore]
    fn probe_whole_search() {
        let (index, files) = (LauncherIndex::for_test(Vec::new()), FileIndex::new());
        index.build_now();
        files.build_now();
        let e = SearchEngine::new(index, files, pixo_core::no_wake());
        e.set_options(EngineOptions { commands: true, learn: true, whole_pc: true, ..Default::default() });
        for q in ["a", "se", "set", "sett", "setti", "report", "open notepad", "2+2", "pdf last week", "pictures", "time in tokyo", "zzzzqq"] {
            let first = e.compute(q, 0, false);
            let again = e.compute(q, 0, false);
            println!("search ({:>2} letters): {:>2} entries, {:>2} files, {} commands, answer: {:<5}, {:.2} ms, then {:.2} ms", q.len(), first.entries.len(), first.files.len(), first.intents.len(), first.fact.is_some(), first.ms, again.ms);
        }
    }
}
