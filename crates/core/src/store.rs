//! How every file of the user's is saved and read, so nothing is ever lost (Pixo 2's SafeFile):
//! - a save goes to `name.tmp` first, is pushed all the way to the disk, then takes the old file's place in one step,
//!   the old one kept as `name.bak`: a crash, a power cut or a full disk in the middle leaves the last good file;
//! - an empty or damaged file never becomes the backup, so `name.bak` is always the last *good* version;
//! - a file that's there but can't be read is never treated as "empty": it's tried again (another app may hold it for
//!   a moment), then its backup is used, and the broken one is set aside (`name.unreadable-date`) before anything is
//!   saved over it. A file that couldn't even be opened is not saved over this session.

use serde::de::{DeserializeOwned, IgnoredAny};
use serde::Serialize;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use windows::core::HSTRING;
use windows::Win32::Storage::FileSystem::{ReplaceFileW, REPLACEFILE_IGNORE_MERGE_ERRORS};

/// Reads `name` in the data folder. `None`: not there (or blank), or unreadable with no good backup.
pub fn load<T: DeserializeOwned>(name: &str) -> Option<T> {
    load_path(&crate::paths::data(name))
}

/// Saves `value` as `name` in the data folder. `false`: nothing was changed on the disk.
pub fn save<T: Serialize>(name: &str, value: &T) -> bool {
    save_path(&crate::paths::data(name), value)
}

/// One queue per saved document. Keep only the latest pending snapshot while
/// Windows flushes a write. No worker stays alive when the queue is empty.
#[derive(Default)]
pub struct SaveQueue {
    worker: Option<std::thread::JoinHandle<()>>,
    pending: Arc<Mutex<PendingSave>>,
}

#[derive(Default)]
struct PendingSave {
    running: bool,
    latest: Option<Box<dyn FnOnce() + Send>>,
}

impl SaveQueue {
    pub fn save<T: Serialize + Send + 'static>(&mut self, name: &'static str, snapshot: T) {
        self.replace_after(std::time::Duration::ZERO, move || { save(name, &snapshot); });
    }

    /// Group changes arriving together before taking the next snapshot.
    /// The callback must not retain its own queue.
    pub fn replace_after(&mut self, delay: std::time::Duration, job: impl FnOnce() + Send + 'static) {
        let mut state = lock(&self.pending);
        state.latest = Some(Box::new(job));
        if state.running { return; }
        state.running = true;
        let pending = self.pending.clone();
        let drain = move || loop {
            if !delay.is_zero() { std::thread::park_timeout(delay); }
            let job = {
                let mut state = lock(&pending);
                let Some(job) = state.latest.take() else {
                    state.running = false;
                    return;
                };
                job
            };
            job();
            let mut state = lock(&pending);
            if state.latest.is_none() {
                state.running = false;
                return;
            }
        };
        match std::thread::Builder::new().name("pixo-save".into()).spawn(drain) {
            Ok(worker) => self.worker = Some(worker),
            Err(_) => {
                state.running = false;
                let job = state.latest.take();
                drop(state);
                if let Some(job) = job { job(); }
            }
        }
    }
}

impl Drop for SaveQueue {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

#[test]
fn queued_snapshots_keep_newest_and_drain_at_shutdown() {
    use std::sync::mpsc::channel;
    let (begun, running) = channel();
    let (release, wait) = channel();
    let (tx, results) = channel();
    let mut q = SaveQueue::default();
    q.replace_after(std::time::Duration::ZERO, move || {
        begun.send(()).unwrap();
        wait.recv().unwrap();
    });
    running.recv().unwrap();
    for n in 1..=3 {
        let tx = tx.clone();
        q.replace_after(std::time::Duration::ZERO, move || tx.send(n).unwrap());
    }
    release.send(()).unwrap();
    drop(q);
    assert_eq!(results.try_iter().collect::<Vec<_>>(), vec![3]);
}

pub fn read_text(name: &str) -> Option<String> {
    read_text_path(&crate::paths::data(name))
}

pub fn write_text(name: &str, text: &str) -> bool {
    write_text_path(&crate::paths::data(name), text)
}

pub fn load_path<T: DeserializeOwned>(path: &Path) -> Option<T> {
    load_with(path, |bytes| serde_json::from_slice(bytes).ok())
}

pub fn save_path<T: Serialize>(path: &Path, value: &T) -> bool {
    match serde_json::to_vec(value) {
        Ok(json) => write(path, &json, Old::KeepIfJson),
        Err(_) => false,
    }
}

pub fn read_text_path(path: &Path) -> Option<String> {
    load_with(path, |bytes| String::from_utf8(bytes.to_vec()).ok())
}

pub fn write_text_path(path: &Path, text: &str) -> bool {
    write(path, text.as_bytes(), Old::KeepIfText)
}

/// Saves raw bytes the same safe way. Without a backup (keys, private links): the old version is never kept beside
/// it, so forgetting it really forgets it.
pub fn write_bytes(path: &Path, data: &[u8], backup: bool) -> bool {
    write(path, data, if backup { Old::KeepIfNotEmpty } else { Old::Drop })
}

/// Something was forgotten or cleared: its old version beside it goes too (nothing deleted stays behind).
pub fn delete_backup(path: &Path) {
    let _ = fs::remove_file(with_suffix(path, ".bak"));
}

/// Files that couldn't be read since the last call (kept as they are): the notch tells the user once.
pub fn take_troubles() -> Vec<String> {
    std::mem::take(&mut *lock(&TROUBLES))
}

// ───────────────────────────── inside ─────────────────────────────

/// What happens to the file a save replaces.
#[derive(Clone, Copy)]
enum Old {
    Drop,
    KeepIfNotEmpty,
    KeepIfText,
    KeepIfJson,
}

struct PathState {
    gate: Arc<Mutex<()>>,
    /// Couldn't be opened, or is broken and couldn't be set aside: saving over it would lose it.
    untouchable: bool,
    set_aside: bool,
}

static PATHS: Mutex<BTreeMap<String, PathState>> = Mutex::new(BTreeMap::new());
static TROUBLES: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn full(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

fn state<R>(full: &Path, f: impl FnOnce(&mut PathState) -> R) -> R {
    let key = full.to_string_lossy().to_lowercase();
    f(lock(&PATHS).entry(key).or_insert_with(|| PathState { gate: Arc::new(Mutex::new(())), untouchable: false, set_aside: false }))
}

pub(crate) fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s = OsString::from(path.as_os_str());
    s.push(suffix);
    PathBuf::from(s)
}

fn name_of(full: &Path) -> String {
    full.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn body(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes) // (Notepad's mark)
}

fn blank(bytes: &[u8]) -> bool {
    body(bytes).iter().all(u8::is_ascii_whitespace)
}

fn load_with<T>(path: &Path, parse: impl Fn(&[u8]) -> Option<T>) -> Option<T> {
    let full = full(path);
    let bak = with_suffix(&full, ".bak");
    let try_parse = |bytes: &[u8]| if blank(bytes) { None } else { parse(body(bytes)) };

    let size = match fs::metadata(&full) {
        Ok(m) => m.len(),
        Err(_) => return None, // not there: fine to save
    };
    if size == 0 && !bak.exists() {
        return None; // (empty, nothing to lose: as if missing)
    }
    let mut bytes = None;
    for attempt in 0..4 {
        match fs::read(&full) {
            Ok(b) => {
                bytes = Some(b);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
            // another app (antivirus, a sync tool) has it this moment
            Err(_) if attempt < 3 => std::thread::sleep(std::time::Duration::from_millis(150)),
            Err(_) => {}
        }
    }
    let Some(bytes) = bytes else {
        crate::log::write(&format!("{}: couldn't be opened (kept as it is, not saved over)", name_of(&full)));
        lock(&TROUBLES).push(name_of(&full));
        state(&full, |s| s.untouchable = true);
        return None;
    };
    if let Some(value) = try_parse(&bytes) {
        state(&full, |s| s.untouchable = false);
        return Some(value);
    }
    if blank(&bytes) && !bak.exists() {
        return None; // (blank, nothing to lose)
    }

    // broken (cut short by a crash, or edited by hand): set aside (once), then the backup
    let aside = (!blank(&bytes) && state(&full, |s| !std::mem::replace(&mut s.set_aside, true))).then(|| {
        let t = crate::time::local_now();
        let stamp = format!(".unreadable-{:04}{:02}{:02}-{:02}{:02}{:02}", t.year, t.month, t.day, t.hour, t.minute, t.second);
        fs::copy(&full, with_suffix(&full, &stamp)).is_ok()
    });
    if let Some(saved) = fs::read(&bak).ok().and_then(|b| try_parse(&b)) {
        crate::log::write(&format!("{}: couldn't be read, restored from its backup (the broken one is kept beside it)", name_of(&full)));
        return Some(saved);
    }
    if aside == Some(false) {
        state(&full, |s| s.untouchable = true);
    }
    crate::log::write(&format!("{}: couldn't be read and has no good backup (the broken one is kept beside it)", name_of(&full)));
    lock(&TROUBLES).push(name_of(&full));
    None
}

fn write(path: &Path, data: &[u8], old: Old) -> bool {
    let full = full(path);
    let (gate, untouchable) = state(&full, |s| (s.gate.clone(), s.untouchable));
    if untouchable {
        return false;
    }
    let _one_at_a_time = lock(&gate);
    let keep = |current: &Path| match old {
        Old::Drop => false,
        Old::KeepIfNotEmpty => fs::metadata(current).is_ok_and(|m| m.len() > 0),
        Old::KeepIfText => fs::read(current).is_ok_and(|b| !blank(&b)),
        Old::KeepIfJson => fs::read(current).is_ok_and(|b| serde_json::from_slice::<IgnoredAny>(body(&b)).is_ok()),
    };
    write_atomic(&full, data, &with_suffix(&full, ".bak"), keep)
}

/// The save itself: `full.tmp`, flushed to the disk, then swapped in. When `keep_old` says the file being replaced
/// is worth keeping, it becomes `bak` in the same step. `false`: the file on the disk is as it was.
pub(crate) fn write_atomic(full: &Path, data: &[u8], bak: &Path, keep_old: impl FnOnce(&Path) -> bool) -> bool {
    if let Some(dir) = full.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let tmp = with_suffix(full, ".tmp");
    let done = (|| {
        let mut f = File::create(&tmp).ok()?;
        f.write_all(data).ok()?;
        f.sync_all().ok()?; // all the way to the disk before it replaces anything
        drop(f);
        if keep_old(full) {
            let replaced = unsafe { ReplaceFileW(&HSTRING::from(full), &HSTRING::from(tmp.as_path()), &HSTRING::from(bak), REPLACEFILE_IGNORE_MERGE_ERRORS, None, None) };
            if replaced.is_ok() {
                return Some(());
            }
            let _ = fs::copy(full, bak);
        }
        fs::rename(&tmp, full).ok()
    })();
    if done.is_none() {
        let _ = fs::remove_file(&tmp);
    }
    done.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_and_loads() {
        let dir = crate::test_dir("store-basic");
        let file = dir.join("deep").join("list.json");
        assert_eq!(load_path::<Vec<u32>>(&file), None);
        assert!(save_path(&file, &vec![1u32, 2, 3]));
        assert_eq!(load_path::<Vec<u32>>(&file), Some(vec![1, 2, 3]));
        assert!(!with_suffix(&file, ".bak").exists() && !with_suffix(&file, ".tmp").exists());
        assert!(save_path(&file, &vec![4u32]));
        assert_eq!(load_path::<Vec<u32>>(&file), Some(vec![4]));
        assert_eq!(fs::read_to_string(with_suffix(&file, ".bak")).ok().as_deref(), Some("[1,2,3]"));
    }

    #[test]
    fn broken_file_falls_back_to_backup_and_is_set_aside() {
        let dir = crate::test_dir("store-broken");
        let file = dir.join("notes.json");
        assert!(save_path(&file, &vec!["old"]));
        assert!(save_path(&file, &vec!["good"]));
        fs::write(&file, "[\"cut sho").unwrap();
        assert_eq!(load_path::<Vec<String>>(&file), Some(vec!["old".to_string()]));
        let aside = || fs::read_dir(&dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains(".unreadable-")).count();
        assert_eq!(aside(), 1);
        assert_eq!(load_path::<Vec<String>>(&file), Some(vec!["old".to_string()]));
        assert_eq!(aside(), 1, "set aside once a session");
        // a save over the broken file: the backup keeps the last good version, not the broken one
        assert!(save_path(&file, &vec!["new"]));
        assert_eq!(load_path::<Vec<String>>(&file), Some(vec!["new".to_string()]));
        assert_eq!(fs::read_to_string(with_suffix(&file, ".bak")).unwrap(), "[\"old\"]");
    }

    #[test]
    fn empty_file_is_as_if_missing_and_never_becomes_the_backup() {
        let dir = crate::test_dir("store-empty");
        let file = dir.join("a.json");
        fs::write(&file, "").unwrap();
        assert_eq!(load_path::<Vec<u32>>(&file), None);
        assert!(save_path(&file, &vec![1u32]));
        assert!(!with_suffix(&file, ".bak").exists());
        assert!(save_path(&file, &vec![2u32]));
        // emptied behind our back: the backup answers, and the next save leaves that backup alone
        fs::write(&file, "  \r\n").unwrap();
        assert_eq!(load_path::<Vec<u32>>(&file), Some(vec![1]));
        assert!(save_path(&file, &vec![3u32]));
        assert_eq!(fs::read_to_string(with_suffix(&file, ".bak")).unwrap(), "[1]");
        assert_eq!(load_path::<Vec<u32>>(&file), Some(vec![3]));
    }

    #[test]
    fn broken_without_backup_is_kept_beside() {
        let dir = crate::test_dir("store-nobak");
        let file = dir.join("b.json");
        fs::write(&file, "{{{{").unwrap();
        assert_eq!(load_path::<Vec<u32>>(&file), None);
        assert!(take_troubles().contains(&"b.json".to_string()));
        assert!(save_path(&file, &vec![9u32]));
        assert!(!with_suffix(&file, ".bak").exists(), "the broken file is not a backup");
        let kept = fs::read_dir(&dir).unwrap().flatten().find(|e| e.file_name().to_string_lossy().contains(".unreadable-")).unwrap();
        assert_eq!(fs::read_to_string(kept.path()).unwrap(), "{{{{");
    }

    #[test]
    fn text_and_bytes() {
        let dir = crate::test_dir("store-text");
        let file = dir.join("t.txt");
        assert_eq!(read_text_path(&file), None);
        assert!(write_text_path(&file, "héllo"));
        assert!(write_text_path(&file, "\u{FEFF}second"));
        assert_eq!(read_text_path(&file).as_deref(), Some("second"));
        assert_eq!(fs::read_to_string(with_suffix(&file, ".bak")).unwrap(), "héllo");
        delete_backup(&file);
        assert!(!with_suffix(&file, ".bak").exists());

        let key = dir.join("k.bin");
        assert!(write_bytes(&key, &[1, 2, 3], false) && write_bytes(&key, &[4], false));
        assert!(!with_suffix(&key, ".bak").exists());
        assert_eq!(fs::read(&key).unwrap(), [4]);
        assert!(write_bytes(&key, &[5], true));
        assert_eq!(fs::read(with_suffix(&key, ".bak")).unwrap(), [4]);
    }

    #[test]
    fn by_name_in_the_data_folder() {
        let _ = crate::test_dir("store-named");
        assert!(save("store-test.json", &BTreeMap::from([("a", 1)])));
        assert_eq!(load::<BTreeMap<String, i32>>("store-test.json"), Some(BTreeMap::from([("a".to_string(), 1)])));
        assert!(write_text("store-test.txt", "x") && read_text("store-test.txt").as_deref() == Some("x"));
    }
}
