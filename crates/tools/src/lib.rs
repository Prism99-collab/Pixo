//! Pixo's tools without their screens: toolbox, downloads, phone link, terminal, weather, notes, work log, clipboard, updates.
//!
//! No UI in here: plain data out (`Clone + Debug + Default` structs; pictures as file paths or raw BGRA), a cheap
//! `snapshot()` behind a mutex where a service keeps state, and `Wake` called when that state changed. Every public
//! function says whether it returns at once or blocks.

pub mod hash;
pub mod heavy;
pub mod qr;
pub mod zip;

#[cfg(feature = "m-toolbox")]
pub mod toolbox;

#[cfg(feature = "m-grab")]
pub mod grab;

#[cfg(feature = "m-phone")]
pub mod phone_link;
#[cfg(feature = "m-phone")]
pub mod phone_page;
#[cfg(feature = "m-phone")]
pub mod shelf;
#[cfg(feature = "m-phone")]
pub mod shelf_transfer;

#[cfg(feature = "m-desk")]
pub mod clipboard;
#[cfg(feature = "m-desk")]
pub mod notes;
#[cfg(feature = "m-desk")]
pub mod recovery;
#[cfg(feature = "m-desk")]
pub mod reminders;
#[cfg(feature = "m-desk")]
pub mod timer;

#[cfg(feature = "m-info")]
pub mod calendar;
#[cfg(feature = "m-info")]
pub mod terminal;
#[cfg(feature = "m-info")]
pub mod updates;
#[cfg(feature = "m-info")]
pub mod weather;
#[cfg(feature = "m-info")]
pub mod work_log;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Set to true (from any thread) to stop a long job; the job notices within a moment.
pub type Cancel = Arc<AtomicBool>;

/// A fresh, not-cancelled flag. Instant.
pub fn new_cancel() -> Cancel {
    Arc::new(AtomicBool::new(false))
}

#[allow(dead_code)]
pub(crate) fn is_cancelled(cancel: &Cancel) -> bool {
    cancel.load(Ordering::Relaxed)
}

/// A lock that never panics: a thread that died holding it doesn't take the service down with it.
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A path saved by Pixo 2 that points into its data folder (`%APPDATA%\Pixo\clips\…`, `…\shelf\…`), as the same
/// file in Pixo 3's folder when the import copied it there; any other path comes back as it is. Instant (one look
/// at the disk). Pixo 2's folder is only ever read.
pub fn remap_legacy(path: &str) -> PathBuf {
    remap(path, &pixo_core::paths::legacy_data_dir(), pixo_core::paths::data_dir())
}

/// True for a path inside Pixo 2's data folder: such a file is never changed or deleted. Instant.
pub fn is_legacy(path: &Path) -> bool {
    inside(&path.to_string_lossy(), &pixo_core::paths::legacy_data_dir()).is_some()
}

/// The part of `path` after `folder\`, when it's inside it (compared as Windows does: any case, either slash).
fn inside(path: &str, folder: &Path) -> Option<String> {
    let norm = |s: &str| s.replace('/', "\\").to_lowercase();
    let folder = norm(&folder.to_string_lossy());
    let folder = folder.trim_end_matches('\\');
    let lowered = norm(path);
    // (lowercasing can change a text's length in a few alphabets: then the cut below would be off, so no match)
    if folder.is_empty() || lowered.len() != path.len() || !lowered.starts_with(folder) || lowered.as_bytes().get(folder.len()) != Some(&b'\\') {
        return None;
    }
    path.get(folder.len() + 1..).map(str::to_string)
}

fn remap(path: &str, legacy: &Path, data: &Path) -> PathBuf {
    match inside(path, legacy) {
        Some(rest) if !rest.split(['\\', '/']).any(|part| part == "..") => {
            let moved = data.join(rest);
            if moved.exists() {
                moved
            } else {
                PathBuf::from(path)
            }
        }
        _ => PathBuf::from(path),
    }
}

/// Tests never touch the real data folder: the first call points `PIXO_DATA` at a scratch folder under the build
/// folder, and every call hands out a fresh empty folder beside it.
#[cfg(test)]
pub(crate) fn test_dir(name: &str) -> PathBuf {
    static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    let root = ROOT.get_or_init(|| {
        let root = std::env::current_exe().unwrap().parent().unwrap().join(format!("pixo-tools-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir(&root).unwrap();
        let data = root.join("data");
        std::env::set_var("PIXO_DATA", &data);
        assert_eq!(pixo_core::paths::data_dir(), data, "refusing to run against an existing profile");
        root
    });
    let dir = root.join(name);
    assert_eq!(dir.parent(), Some(root.as_path()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_paths_move_to_the_new_folder_when_the_file_is_there() {
        let dir = test_dir("lib-remap");
        let (old, new) = (dir.join("Roaming").join("Pixo"), dir.join("Roaming").join("Pixo3"));
        std::fs::create_dir_all(new.join("clips")).unwrap();
        std::fs::write(new.join("clips").join("é1.png"), b"x").unwrap();
        let old_s = old.to_string_lossy().into_owned();
        assert_eq!(remap(&format!("{old_s}\\clips\\é1.png"), &old, &new), new.join("clips").join("é1.png"));
        assert_eq!(remap(&format!("{}/CLIPS/é1.png", old_s.to_uppercase()), &old, &new), new.join("CLIPS").join("é1.png"), "any case, either slash");
        // not copied over: stays where it was (read-only there)
        let missing = format!("{old_s}\\clips\\2.png");
        assert_eq!(remap(&missing, &old, &new), PathBuf::from(&missing));
        // other places are left alone, also ones that only look alike
        for other in ["C:\\Users\\me\\Pictures\\a.png".to_string(), format!("{old_s}3\\clips\\é1.png"), format!("{old_s}"), format!("{old_s}\\..\\Pixo3\\clips\\é1.png"), String::new()] {
            assert_eq!(remap(&other, &old, &new), PathBuf::from(&other), "{other}");
        }
        assert_eq!(inside(&format!("{old_s}\\shelf\\a\\b.txt"), &old).as_deref(), Some("shelf\\a\\b.txt"));
    }
}
