//! The first start of Pixo 3 brings the user's own things over from Pixo 2's folder. They are copied: Pixo 2's
//! folder is only ever read, and it keeps working beside Pixo 3.

use std::fs;
use std::path::Path;

const FLAG: &str = "imported.flag";

const FILES: &[&str] = &[
    "settings.json",
    "notes.json",
    "reminders.json",
    "clipboard.json",
    "shelf.json",
    "launcher.json",
    "launcher-picks.json",
    "converter.json",
    "weather.json",
    "calls.json",
    "work.json",
    "work-projects.json",
    "notifications-history.jsonl",
    "strain-log.json",
    "app-time.json",
    "fx.json",
];

// (`clips`: the pictures clipboard.json points at)
const FOLDERS: &[&str] = &["shelf", "clips", "chats", "lyrics", "backgrounds"];

/// Call before `Settings::load`. Does its work once: when the data folder has no settings.json and no
/// `imported.flag` yet. Never fails loudly; what can't be copied is left out.
pub fn import_from_pixo2_once() {
    import(&crate::paths::legacy_data_dir(), crate::paths::data_dir());
}

fn import(from: &Path, to: &Path) {
    if to.join("settings.json").exists() || to.join(FLAG).exists() || same_folder(from, to) {
        return;
    }
    let mut copied = 0;
    for entry in fs::read_dir(from).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().to_lowercase();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            if FOLDERS.contains(&name.as_str()) {
                copied += copy_folder(&entry.path(), &to.join(entry.file_name()));
            }
        } else if kind.is_file() && wanted(&name) {
            copied += copy_file(&entry.path(), &to.join(entry.file_name()));
        }
    }
    let _ = fs::create_dir_all(to);
    let _ = fs::write(to.join(FLAG), format!("{} from {}\r\n", crate::time::iso_utc(crate::time::now_unix()), from.display()));
    if copied > 0 {
        crate::log::write(&format!("brought {copied} files over from Pixo 2 ({})", from.display()));
    }
}

fn same_folder(a: &Path, b: &Path) -> bool {
    matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

/// The user's own files (lower-case name): the listed ones, every key, every `ai-*.json`.
fn wanted(name: &str) -> bool {
    FILES.contains(&name) || name.ends_with(".key") || (name.starts_with("ai-") && name.ends_with(".json"))
}

/// Backups, half-written files, logs and files set aside stay behind.
fn leftover(name: &str) -> bool {
    [".bak", ".tmp", ".part", ".log", ".old"].iter().any(|end| name.ends_with(end)) || name.contains(".unreadable-")
}

/// Copies one file unless it's already there. 1: copied.
fn copy_file(from: &Path, to: &Path) -> usize {
    if to.exists() {
        return 0;
    }
    if let Some(dir) = to.parent() {
        let _ = fs::create_dir_all(dir);
    }
    usize::from(fs::copy(from, to).is_ok())
}

fn copy_folder(from: &Path, to: &Path) -> usize {
    let mut copied = 0;
    for entry in fs::read_dir(from).into_iter().flatten().flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copied += copy_folder(&entry.path(), &target);
        } else if kind.is_file() && !leftover(&entry.file_name().to_string_lossy().to_lowercase()) {
            copied += copy_file(&entry.path(), &target);
        }
    }
    copied
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(root: &Path, name: &str, text: &str) {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn list(root: &Path) -> Vec<String> {
        fn walk(dir: &Path, root: &Path, out: &mut Vec<String>) {
            for e in fs::read_dir(dir).unwrap().flatten() {
                if e.path().is_dir() {
                    walk(&e.path(), root, out);
                } else {
                    out.push(e.path().strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"));
                }
            }
        }
        let mut out = Vec::new();
        walk(root, root, &mut out);
        out.sort();
        out
    }

    #[test]
    fn copies_the_users_things_once_and_only_those() {
        let dir = crate::test_dir("import");
        let (old, new) = (dir.join("Pixo"), dir.join("Pixo3"));
        let keep = [
            "settings.json", "gemini.key", "groq.key", "notes.json", "reminders.json", "clipboard.json", "shelf.json", "shelf/a/pic.png", "clips/1.png", "launcher.json",
            "launcher-picks.json", "converter.json", "weather.json", "calls.json", "work.json", "work-projects.json", "ai-usage.json", "ai-memory.json",
            "chats/2026/one.json", "lyrics/song.lrc", "Backgrounds/sea.jpg", "notifications-history.jsonl", "strain-log.json", "app-time.json", "fx.json",
        ];
        let skip = [
            "app.log", "error.log", "settings.bak.json", "settings.json.tmp", "notes.json.bak", "files.idx", "download-thumbs/x.jpg", "speech/model.bin",
            "voice/v.onnx", "chats/one.json.bak", "chats/two.json.tmp", "random.json", "ai-notes.txt", "notes.json.unreadable-20260101-000000",
        ];
        for name in keep.iter().chain(&skip) {
            put(&old, name, name);
        }
        let before = list(&old);

        import(&old, &new);
        let mut expected: Vec<String> = keep.iter().map(|s| s.to_string()).chain([FLAG.to_string()]).collect();
        expected.sort();
        assert_eq!(list(&new), expected);
        assert_eq!(fs::read_to_string(new.join("chats/2026/one.json")).unwrap(), "chats/2026/one.json");
        assert_eq!(list(&old), before, "the old folder is only read");

        // the second start: nothing again, even with new things in the old folder
        fs::remove_file(new.join("settings.json")).unwrap();
        put(&old, "openrouter.key", "k");
        import(&old, &new);
        assert!(!new.join("openrouter.key").exists() && !new.join("settings.json").exists());
    }

    #[test]
    fn leaves_a_folder_with_settings_alone_and_survives_no_old_folder() {
        let dir = crate::test_dir("import-none");
        let (old, used, fresh) = (dir.join("Pixo"), dir.join("used"), dir.join("fresh"));
        put(&old, "notes.json", "[]");
        put(&used, "settings.json", "{}");
        import(&old, &used);
        assert_eq!(list(&used), ["settings.json"]);
        import(&dir.join("nowhere"), &fresh);
        assert_eq!(list(&fresh), [FLAG]);
        import(&old, &old);
        assert_eq!(list(&old), ["notes.json"]);
    }
}
