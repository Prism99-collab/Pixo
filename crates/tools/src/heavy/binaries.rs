//! Detect damage or replacement after extraction. The local manifest records
//! the contents of a publisher-verified archive. It is not a signature and
//! cannot protect against someone who controls the whole Windows account.
use super::*;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};

pub(super) const RECORD: &str = "pixo-sha256.txt";
type Stamp = (String, u64, u64, u64);

pub(super) fn runtime(name: &str) -> bool {
    matches!(name, "ffmpeg.exe" | "ffprobe.exe")
        || Path::new(name)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("dll"))
}

fn files(dir: &Path) -> Option<(Vec<Stamp>, Vec<fs::File>)> {
    let regular = |m: &fs::Metadata| m.file_attributes() & 0x400 == 0; // no reparse points
    if !regular(&fs::symlink_metadata(dir).ok()?) {
        return None;
    }
    let mut list = vec![];
    let mut locks = vec![];
    for entry in fs::read_dir(dir).ok()? {
        let entry = entry.ok()?;
        let name = entry.file_name().into_string().ok()?;
        if !runtime(&name) {
            continue;
        }
        if list.len() >= 64 || !regular(&entry.metadata().ok()?) {
            return None;
        }
        let file = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(entry.path())
            .ok()?;
        let m = file.metadata().ok()?;
        if !m.is_file() || m.len() == 0 {
            return None;
        }
        list.push((name, m.len(), m.last_write_time(), m.creation_time()));
        locks.push(file);
    }
    if !["ffmpeg.exe", "ffprobe.exe"]
        .iter()
        .all(|exe| list.iter().any(|item| item.0 == *exe))
    {
        return None;
    }
    list.sort_unstable();
    Some((list, locks))
}

fn hashes(dir: &Path, list: &[Stamp], cancel: &Cancel) -> Option<String> {
    let mut out = String::new();
    for (name, ..) in list {
        let hash = sha256_file(&dir.join(name), &|| cancel.load(Ordering::Relaxed))?;
        out.push_str(&format!("{}  {name}\n", hex(&hash)));
    }
    Some(out)
}

pub(super) fn record(dir: &Path, cancel: &Cancel) -> Result<(), ToolError> {
    let (list, _locks) =
        files(dir).ok_or_else(|| ToolError::Failed("Incomplete FFmpeg tools".into()))?;
    let text = hashes(dir, &list, cancel).ok_or_else(|| {
        if cancel.load(Ordering::Relaxed) {
            ToolError::Cancelled
        } else {
            ToolError::Failed("Could not verify the extracted FFmpeg files".into())
        }
    })?;
    fs::write(dir.join(RECORD), text)
        .map_err(|e| ToolError::Failed(format!("Could not save FFmpeg checksums ({e})")))
}

/// Worker only. Recheck on first use and after any library, size, time
/// or manifest change. Keep read locks through process launch.
pub(crate) fn checked_ffmpeg(cancel: &Cancel) -> Option<Vec<fs::File>> {
    checked(&ffmpeg_dir(), cancel)
}

fn checked(dir: &Path, cancel: &Cancel) -> Option<Vec<fs::File>> {
    static LAST: Mutex<Option<(PathBuf, Vec<Stamp>, String)>> = Mutex::new(None);
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let record = dir.join(RECORD);
    let m = fs::symlink_metadata(&record).ok()?;
    if !m.is_file() || m.len() > 32 * 1024 || m.file_attributes() & 0x400 != 0 {
        return None;
    }
    let expected = fs::read_to_string(record).ok()?;
    let (list, locks) = files(dir)?;
    let mut last = LAST.lock().ok()?;
    if !last
        .as_ref()
        .is_some_and(|(folder, stamps, text)| dir == folder && *stamps == list && *text == expected)
    {
        if hashes(dir, &list, cancel)? != expected {
            return None;
        }
        *last = Some((dir.to_path_buf(), list, expected));
    }
    (!cancel.load(Ordering::Relaxed)).then_some(locks)
}

#[test]
fn check_the_whole_runtime_before_reuse() {
    let dir = crate::test_dir("ffmpeg-integrity");
    let cancel = Cancel::default();
    for file in ["ffmpeg.exe", "ffprobe.exe", "codec.dll"] {
        fs::write(dir.join(file), b"fixture").unwrap();
    }
    assert!(checked(&dir, &cancel).is_none());
    record(&dir, &cancel).unwrap();
    let guard = checked(&dir, &cancel).unwrap();
    assert!(fs::write(dir.join("codec.dll"), b"changed").is_err());
    drop(guard);
    fs::write(dir.join("extra.dll"), b"extra").unwrap();
    assert!(checked(&dir, &cancel).is_none());
    fs::remove_file(dir.join("extra.dll")).unwrap();
    fs::write(dir.join("codec.dll"), b"different").unwrap();
    assert!(checked(&dir, &cancel).is_none());
}
