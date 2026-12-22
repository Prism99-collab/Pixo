//! Downloads in progress / finished, new screenshots, and the "recent files" shelf.
//!
//! One parked thread watches the Downloads and Screenshots folders. It only wakes when Windows tells of a file made,
//! renamed or deleted there, and once a second while a download is in progress (to measure it): nothing runs
//! otherwise.

use crate::browser;
use crate::fold::stem;
use crate::icons::is_image;
use crate::shell::known_folder;
use crate::watch::{self, Change, Watcher};
use pixo_core::time::{now_unix, tick_ms};
use pixo_core::Wake;
use std::collections::HashMap;
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::UNIX_EPOCH;
use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Downloads, FOLDERID_Screenshots};

const TEMP_EXTS: [&str; 6] = ["crdownload", "part", "partial", "download", "opdownload", "tmp"];

/// One download in progress: what it is, how much has arrived, how fast (bytes a second), and its full size when
/// the browser says (0: not known). `started`: unix seconds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Download {
    pub path: String,
    pub started: i64,
    pub bytes: u64,
    pub speed: f64,
    pub total: i64,
    pub target: Option<String>,
}

fn file_name(path: &str) -> &str {
    path.rsplit('\\').next().unwrap_or(path)
}

fn ext(path: &str) -> &str {
    let name = file_name(path);
    name.rfind('.').map_or("", |dot| &name[dot + 1..])
}

fn is_temp(path: &str) -> bool {
    TEMP_EXTS.iter().any(|t| t.eq_ignore_ascii_case(ext(path)))
}

fn unconfirmed(path: &str) -> bool {
    file_name(path).get(..11).is_some_and(|s| s.eq_ignore_ascii_case("Unconfirmed"))
}

impl Download {
    /// The file's real name: the browser's target, else the partial file's name without ".crdownload".
    pub fn name(&self) -> &str {
        if let Some(target) = &self.target {
            return file_name(target);
        }
        if unconfirmed(&self.path) {
            "Starting download…"
        } else {
            stem(file_name(&self.path))
        }
    }

    /// 0 to 1, when the full size is known.
    pub fn progress(&self) -> Option<f64> {
        (self.total > 0).then(|| (self.bytes as f64 / self.total as f64).clamp(0.0, 1.0))
    }

    /// Seconds left, when the full size is known and it's moving.
    pub fn left(&self) -> Option<f64> {
        (self.total > 0 && self.speed > 1024.0).then(|| (self.total as f64 - self.bytes as f64).max(0.0) / self.speed)
    }
}

/// What happened, for the notch to tell: a download done (its path), one that disappeared before finishing (its
/// file name), a screenshot saved (its path).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileEvent {
    DownloadCompleted(String),
    DownloadFailed(String),
    ScreenshotSaved(String),
}

/// The downloads in progress, newest first, and their sum.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Downloads {
    pub items: Vec<Download>,
    /// Partial files being watched (a browser's, or a ".tmp" that may turn out not to be a download).
    pub active: usize,
    pub active_bytes: u64,
    pub bytes_per_second: f64,
}

/// A file for the "recent files" shelf. `modified`: unix seconds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecentFile {
    pub path: String,
    pub name: String,
    pub modified: i64,
    pub size: u64,
}

#[derive(Default)]
struct Shared {
    downloads: Arc<Downloads>,
    events: Vec<FileEvent>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the watcher's thread knows (its own: nobody else touches it).
#[derive(Default)]
struct Tracker {
    /// a download in progress (its path in lower case) → its path, its size at the last look, when it last grew
    active: HashMap<String, (String, u64, u64)>,
    items: HashMap<String, Download>,
    active_bytes: u64,
    bytes_per_second: f64,
    last_lookup: u64,
    /// screenshots to tell about, and when (a moment after they appear: the file is still being written)
    shots: Vec<(u64, String)>,
    events: Vec<FileEvent>,
    changed: bool,
}

impl Tracker {
    fn track(&mut self, path: &str) {
        let key = path.to_lowercase();
        if self.active.contains_key(&key) {
            return;
        }
        self.active.insert(key.clone(), (path.to_string(), 0, tick_ms()));
        // a rename from "Unconfirmed 123.crdownload" to "name.crdownload" is the same download: keep its history
        let carried = self.items.iter().find(|(k, d)| !self.active.contains_key(*k) && !Path::new(&d.path).exists()).map(|(k, _)| k.clone()).and_then(|k| self.items.remove(&k));
        let carried = carried.unwrap_or_else(|| Download { started: now_unix(), ..Default::default() });
        self.items.insert(key, Download { path: path.to_string(), ..carried });
        self.changed = true;
    }

    fn renamed(&mut self, old: &str, new: &str) {
        let (was_temp, is_temp) = (is_temp(old), is_temp(new));
        if was_temp {
            self.active.remove(&old.to_lowercase());
        }
        if was_temp && !is_temp {
            self.items.remove(&old.to_lowercase());
        }
        if is_temp {
            self.track(new);
        } else if was_temp {
            self.completed(new);
        }
        self.changed |= was_temp || is_temp;
        self.stop_if_idle();
    }

    fn deleted(&mut self, path: &str) {
        let key = path.to_lowercase();
        self.items.remove(&key);
        if self.active.remove(&key).is_none() {
            return;
        }
        // Firefox: "file.zip.part" disappears once "file.zip" is complete
        let done = &path[..path.len() - ext(path).len()].trim_end_matches('.');
        if Path::new(done).is_file() && !is_temp(done) {
            self.completed(done);
        } else if !ext(path).eq_ignore_ascii_case("tmp") && !unconfirmed(path) {
            // a browser's partial file vanished with nothing to show for it: cancelled, blocked or failed
            // (plain .tmp files come and go for all sorts of reasons, so they don't count)
            self.events.push(FileEvent::DownloadFailed(file_name(done).to_string()));
        }
        self.changed = true;
        self.stop_if_idle();
    }

    fn completed(&mut self, path: &str) {
        if !unconfirmed(path) {
            self.events.push(FileEvent::DownloadCompleted(path.to_string()));
        }
    }

    fn stop_if_idle(&mut self) {
        if self.active.is_empty() {
            self.changed |= !self.items.is_empty();
            self.items.clear();
            self.active_bytes = 0;
            self.bytes_per_second = 0.0;
        }
    }

    /// Once a second while something is coming down: how big each partial file is now.
    fn measure(&mut self) {
        let now = tick_ms();
        let mut total = 0u64;
        let keys: Vec<String> = self.active.keys().cloned().collect();
        for key in keys {
            let Some((path, size, grew_at)) = self.active.get(&key).cloned() else { continue };
            let length = match std::fs::metadata(&path) {
                Ok(m) => m.len(),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    self.active.remove(&key); // it's gone
                    continue;
                }
                Err(_) => {
                    total += size; // unreadable this time: left as it was
                    continue;
                }
            };
            if length != size {
                self.active.insert(key.clone(), (path, length, now));
            } else if ext(&path).eq_ignore_ascii_case("tmp") && now.saturating_sub(grew_at) > 60_000 {
                // a ".tmp" any app left behind (not a download after all): once it hasn't grown for a minute it's
                // let go, else the one-second check would run for as long as the file stays there
                self.active.remove(&key);
                continue;
            }
            total += length;
            if let Some(d) = self.items.get_mut(&key) {
                d.speed = d.speed * 0.5 + length.saturating_sub(d.bytes) as f64 * 0.5;
                d.bytes = length;
            }
        }
        let active = &self.active;
        self.items.retain(|k, _| active.contains_key(k));
        self.bytes_per_second = self.bytes_per_second * 0.5 + total.saturating_sub(self.active_bytes) as f64 * 0.5;
        self.active_bytes = total;
        self.stop_if_idle();
        self.look_up_totals(now);
        self.changed = true;
    }

    /// Asks the browsers for the full size of downloads that don't have one yet. They save it a few seconds after
    /// a download starts, so this retries every few seconds and stops once every size is known.
    fn look_up_totals(&mut self, now: u64) {
        let unix = now_unix();
        if now.saturating_sub(self.last_lookup) < 6000 || !self.items.values().any(|d| d.total <= 0 && unix - d.started < 120) {
            return;
        }
        self.last_lookup = now;
        let known = browser::in_progress();
        for (key, d) in self.items.iter_mut().filter(|(_, d)| d.total <= 0) {
            if let Some(info) = known.get(key) {
                if info.total > 0 {
                    d.total = info.total;
                }
                if info.target.is_some() {
                    d.target = info.target.clone();
                }
            }
        }
    }

    fn snapshot(&self) -> Downloads {
        let mut items: Vec<Download> = self.items.values().cloned().collect();
        items.sort_by(|a, b| b.started.cmp(&a.started).then_with(|| a.path.cmp(&b.path)));
        Downloads { items, active: self.active.len(), active_bytes: self.active_bytes, bytes_per_second: self.bytes_per_second }
    }

    /// One thing Windows told (or the clock): what to do, then in how long to be woken again.
    fn handle(&mut self, root: usize, change: Change, measure_at: &mut u64) -> u32 {
        let now = tick_ms();
        match (root, change) {
            (0, Change::Added(path)) if is_temp(&path) => self.track(&path),
            (0, Change::Renamed(old, new)) => self.renamed(&old, &new),
            (0, Change::Removed(path)) => self.deleted(&path),
            (1, Change::Added(path)) if is_image(&path) => self.shots.push((now + 400, path)),
            _ => {}
        }
        let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.shots).into_iter().partition(|s| s.0 <= now);
        self.shots = later;
        self.events.extend(due.into_iter().map(|s| FileEvent::ScreenshotSaved(s.1)));
        if self.active.is_empty() {
            *measure_at = 0;
        } else if *measure_at == 0 {
            *measure_at = now + 1000;
        } else if *measure_at <= now {
            self.measure();
            *measure_at = if self.active.is_empty() { 0 } else { now + 1000 };
        }
        let next = self.shots.iter().map(|s| s.0).chain((*measure_at != 0).then_some(*measure_at)).min();
        next.map_or(watch::NEVER, |at| at.saturating_sub(now).max(1) as u32)
    }
}

// Keep only the requested paths while enumerating. The sequence number
// preserves discovery order for files with the same modification second.
#[derive(Default)]
struct Newest {
    files: std::collections::BTreeMap<(std::cmp::Reverse<i64>, usize), RecentFile>,
    sequence: usize,
}

impl Newest {
    fn consider(&mut self, limit: usize, modified: i64, make: impl FnOnce() -> RecentFile) {
        if limit == 0 { return; }
        let key = (std::cmp::Reverse(modified), self.sequence);
        self.sequence += 1;
        if self.files.len() == limit {
            if self.files.last_key_value().is_some_and(|(oldest, _)| *oldest <= key) {
                return;
            }
            self.files.pop_last();
        }
        self.files.insert(key, make());
    }
}

pub struct FilesService {
    shared: Arc<Mutex<Shared>>,
    wake: Wake,
    watcher: Mutex<Option<Watcher>>,
    downloads_dir: Option<String>,
    screenshots_dir: Option<String>,
}

impl FilesService {
    /// Finds the Downloads and Screenshots folders, wherever the user moved them. Nothing is watched until
    /// `start`. `wake` is called, from the watcher's thread, when `downloads` changed or `take_events` has
    /// something. Instant.
    pub fn new(wake: Wake) -> FilesService {
        let dir = |id| known_folder(id).map(|p| p.to_string_lossy().into_owned());
        Self::with_dirs(dir(&FOLDERID_Downloads), dir(&FOLDERID_Screenshots), wake)
    }

    fn with_dirs(downloads_dir: Option<String>, screenshots_dir: Option<String>, wake: Wake) -> FilesService {
        FilesService { shared: Arc::default(), wake, watcher: Mutex::new(None), downloads_dir, screenshots_dir }
    }

    pub fn downloads_dir(&self) -> Option<&str> {
        self.downloads_dir.as_deref()
    }

    pub fn screenshots_dir(&self) -> Option<&str> {
        self.screenshots_dir.as_deref()
    }

    /// Starts watching the two folders (those that exist). Instant; a second call starts over.
    pub fn start(&self) {
        let root = |dir: &Option<String>| watch::Root { path: dir.clone().filter(|d| Path::new(d).is_dir()).unwrap_or_default(), subtree: false };
        let roots = vec![root(&self.downloads_dir), root(&self.screenshots_dir)];
        let (shared, wake) = (self.shared.clone(), self.wake.clone());
        let mut tracker = Tracker::default();
        let mut measure_at = 0u64;
        let mut slot = lock(&self.watcher);
        *slot = None;
        *slot = Watcher::start("Files watch", roots, watch::FILE_NAMES, move |root, change| {
            let next = tracker.handle(root, change, &mut measure_at);
            if tracker.changed || !tracker.events.is_empty() {
                tracker.changed = false;
                let mut s = lock(&shared);
                s.downloads = Arc::new(tracker.snapshot());
                s.events.append(&mut tracker.events);
                drop(s);
                wake();
            }
            next
        });
    }

    /// Downloads in progress, newest first, as last measured. Instant (a counted pointer).
    pub fn downloads(&self) -> Arc<Downloads> {
        lock(&self.shared).downloads.clone()
    }

    /// What finished, failed or was saved since the last call, oldest first. Instant.
    pub fn take_events(&self) -> Vec<FileEvent> {
        std::mem::take(&mut lock(&self.shared).events)
    }

    /// Newest files across Downloads, Screenshots and Desktop. Blocks while the three folders are listed (a few
    /// milliseconds on a local disk): call it off the screen's thread.
    pub fn recent(&self, count: usize) -> Vec<RecentFile> {
        let desktop = known_folder(&FOLDERID_Desktop).map(|p| p.to_string_lossy().into_owned());
        let mut dirs: Vec<&str> = Vec::new();
        for d in [&self.downloads_dir, &self.screenshots_dir, &desktop].into_iter().flatten() {
            if !dirs.iter().any(|known| known.eq_ignore_ascii_case(d)) {
                dirs.push(d);
            }
        }
        let mut newest = Newest::default();
        for dir in dirs {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let Ok(meta) = e.metadata() else { continue };
                let name = e.file_name().to_string_lossy().into_owned();
                if meta.is_dir() || meta.file_attributes() & (0x2 | 0x4) != 0 || is_temp(&name) || name.eq_ignore_ascii_case("desktop.ini") || ext(&name).eq_ignore_ascii_case("lnk") {
                    continue;
                }
                let modified = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
                newest.consider(count, modified, || RecentFile {
                    path: e.path().to_string_lossy().into_owned(), name, modified, size: meta.len(),
                });
            }
        }
        newest.files.into_values().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn folder(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("pixo-search-files-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("folder");
        dir
    }

    #[test]
    fn recent_files_are_bounded_and_preserve_tie_order() {
        let mut recent = Newest::default();
        recent.consider(0, 5, || panic!("zero results"));
        for (name, modified) in [("A", 2), ("B", 3), ("C", 3), ("D", 4), ("E", 3)] {
            recent.consider(3, modified, || RecentFile { name: name.into(), modified, ..Default::default() });
            assert!(recent.files.len() <= 3);
        }
        recent.consider(3, 1, || panic!("older paths should not be allocated"));
        assert_eq!(recent.files.into_values().map(|v| v.name).collect::<Vec<_>>(), ["D","B","C"]);
    }

    #[test]
    fn names_and_progress() {
        assert!(is_temp("C:\\d\\a.zip.CRDOWNLOAD") && is_temp("x.part") && is_temp("x.tmp") && !is_temp("x.zip") && !is_temp("crdownload"));
        let mut d = Download { path: "C:\\d\\Unconfirmed 123.crdownload".into(), ..Default::default() };
        assert_eq!((d.name(), d.progress(), d.left()), ("Starting download…", None, None));
        d.path = "C:\\d\\movie.mkv.crdownload".into();
        assert_eq!(d.name(), "movie.mkv");
        d = Download { target: Some("C:\\d\\Real Name.mkv".into()), total: 1000, bytes: 250, speed: 2048.0, ..d };
        assert_eq!((d.name(), d.progress()), ("Real Name.mkv", Some(0.25)));
        assert!(d.left().is_some_and(|s| (s - 750.0 / 2048.0).abs() < 1e-9));
        d.bytes = 5000;
        assert_eq!((d.progress(), d.left()), (Some(1.0), Some(0.0)));
    }

    #[test]
    fn follows_a_download() {
        let dir = folder("track");
        let p = |name: &str| dir.join(name).to_string_lossy().into_owned();
        let mut t = Tracker::default();
        let mut at = 0u64;

        // Chromium: "Unconfirmed 1.crdownload" → "a.zip.crdownload" → "a.zip"
        std::fs::write(p("Unconfirmed 1.crdownload"), b"12").expect("file");
        assert_eq!(t.handle(0, Change::Added(p("Unconfirmed 1.crdownload")), &mut at), 1000);
        assert_eq!(t.handle(0, Change::Added(p("notes.txt")), &mut at) > 0, true);
        assert_eq!((t.active.len(), t.snapshot().items[0].name().to_string()), (1, "Starting download…".to_string()));
        t.measure();
        assert_eq!((t.active_bytes, t.snapshot().items[0].bytes), (2, 2));
        let started = t.snapshot().items[0].started;
        std::fs::rename(p("Unconfirmed 1.crdownload"), p("a.zip.crdownload")).expect("rename");
        t.handle(0, Change::Renamed(p("Unconfirmed 1.crdownload"), p("a.zip.crdownload")), &mut at);
        let s = t.snapshot();
        assert_eq!((s.items.len(), s.items[0].name(), s.items[0].bytes, s.items[0].started), (1, "a.zip", 2, started)); // the same download: its history kept
        std::fs::write(p("a.zip.crdownload"), b"1234567890").expect("file");
        t.measure();
        assert_eq!((t.snapshot().items[0].bytes, t.snapshot().items[0].speed, t.bytes_per_second), (10, 4.5, 4.5)); // (each look weighs half)
        std::fs::rename(p("a.zip.crdownload"), p("a.zip")).expect("rename");
        assert_eq!(t.handle(0, Change::Renamed(p("a.zip.crdownload"), p("a.zip")), &mut at), watch::NEVER);
        assert_eq!(std::mem::take(&mut t.events), [FileEvent::DownloadCompleted(p("a.zip"))]);
        assert_eq!(t.snapshot(), Downloads::default());

        // Firefox: "b.iso.part" disappears once "b.iso" is complete
        std::fs::write(p("b.iso.part"), b"1").expect("file");
        std::fs::write(p("b.iso"), b"1").expect("file");
        t.handle(0, Change::Added(p("b.iso.part")), &mut at);
        std::fs::remove_file(p("b.iso.part")).expect("delete");
        t.handle(0, Change::Removed(p("b.iso.part")), &mut at);
        assert_eq!(std::mem::take(&mut t.events), [FileEvent::DownloadCompleted(p("b.iso"))]);

        // cancelled: the partial file vanishes with nothing to show for it
        t.handle(0, Change::Added(p("c.mp4.crdownload")), &mut at);
        t.handle(0, Change::Removed(p("c.mp4.crdownload")), &mut at);
        assert_eq!(std::mem::take(&mut t.events), [FileEvent::DownloadFailed("c.mp4".into())]);
        // plain .tmp files and unnamed starts come and go: not failures; a file never tracked: nothing
        for name in ["d.tmp", "Unconfirmed 9.crdownload"] {
            t.handle(0, Change::Added(p(name)), &mut at);
            t.handle(0, Change::Removed(p(name)), &mut at);
        }
        t.handle(0, Change::Removed(p("e.crdownload")), &mut at);
        assert!(t.events.is_empty() && t.active.is_empty());
        // gone without a word from Windows: dropped at the next look
        t.handle(0, Change::Added(p("f.zip.part")), &mut at);
        t.measure();
        assert!(t.active.is_empty() && t.items.is_empty() && t.events.is_empty());

        // a screenshot is told a moment after it appears; other files in that folder never
        assert_eq!(t.handle(1, Change::Added(p("shot.png")), &mut at), 400);
        t.handle(1, Change::Added(p("shot.txt")), &mut at);
        std::thread::sleep(Duration::from_millis(410));
        assert_eq!(t.handle(usize::MAX, Change::Tick, &mut at), watch::NEVER);
        assert_eq!(t.events, [FileEvent::ScreenshotSaved(p("shot.png"))]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn watches_the_real_folders() {
        let (dl, shots) = (folder("dl"), folder("shots"));
        let (tx, rx) = std::sync::mpsc::channel();
        let files = FilesService::with_dirs(Some(dl.to_string_lossy().into_owned()), Some(shots.to_string_lossy().into_owned()), Arc::new(move || {
            let _ = tx.send(());
        }));
        files.start();
        std::thread::sleep(Duration::from_millis(150));
        let woken = || rx.recv_timeout(Duration::from_secs(5)).expect("a wake");
        std::fs::write(dl.join("Été.zip.crdownload"), b"123").expect("file");
        woken();
        assert_eq!((files.downloads().active, files.downloads().items[0].name().to_string()), (1, "Été.zip".to_string()));
        woken(); // (the one-second measure)
        assert_eq!(files.downloads().active_bytes, 3);
        std::fs::rename(dl.join("Été.zip.crdownload"), dl.join("Été.zip")).expect("rename");
        woken();
        assert_eq!(files.take_events(), [FileEvent::DownloadCompleted(dl.join("Été.zip").to_string_lossy().into_owned())]);
        assert!(files.downloads().items.is_empty() && files.take_events().is_empty());
        std::fs::write(shots.join("Screenshot 1.png"), b"x").expect("file");
        woken();
        assert_eq!(files.take_events(), [FileEvent::ScreenshotSaved(shots.join("Screenshot 1.png").to_string_lossy().into_owned())]);
        assert!(rx.recv_timeout(Duration::from_millis(1300)).is_err()); // idle again: no more ticks
        drop(files);
        let _ = std::fs::remove_dir_all(&dl);
        let _ = std::fs::remove_dir_all(&shots);
    }

    /// The shelf on this PC. Counts and times only.
    #[test]
    #[ignore]
    fn probe_recent() {
        let files = FilesService::new(pixo_core::no_wake());
        let t = std::time::Instant::now();
        let recent = files.recent(12);
        println!("recent files: {} of 12, {} ms; downloads folder found: {}, screenshots folder found: {}", recent.len(), t.elapsed().as_millis(), files.downloads_dir().is_some(), files.screenshots_dir().is_some());
        assert!(recent.windows(2).all(|w| w[0].modified >= w[1].modified) && recent.iter().all(|r| !is_temp(&r.name)));
    }
}
