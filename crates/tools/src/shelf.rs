//! The shelf's memory: up to twelve files, folders or pieces of text kept until they're dragged out again, saved in
//! `shelf.json` (the same file Pixo 2 wrote). The drop zone and the drag out are the UI's; getting things in and out
//! in the shape each app wants is `shelf_transfer`.
//!
//! A file the shelf saved itself (a dropped picture, a web image: it lives in `<data>\shelf`) is deleted when it
//! leaves the shelf; the user's own files are never touched, and nothing in Pixo 2's folder is ever changed.

use crate::lock;
use pixo_core::{log_err, Wake};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use windows::core::HSTRING;
use windows::Win32::Storage::FileSystem::GetDriveTypeW;

pub const SHELF_MAX: usize = 12;
const FILE: &str = "shelf.json";

/// One thing on the shelf: a file / folder (`path`), or a piece of text.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct ShelfItem {
    pub path: Option<String>,
    pub text: Option<String>,
}

impl ShelfItem {
    pub fn file(path: impl Into<String>) -> ShelfItem {
        ShelfItem { path: Some(path.into()), text: None }
    }

    pub fn text(text: impl Into<String>) -> ShelfItem {
        ShelfItem { path: None, text: Some(text.into()) }
    }

    /// The file's name, or the text on one line. Instant.
    pub fn name(&self) -> String {
        match &self.path {
            Some(p) => match p.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next() {
                Some(n) if !n.is_empty() => n.to_string(),
                _ => p.clone(),
            },
            None => self.text.as_deref().unwrap_or("").split(['\r', '\n', '\t']).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" "),
        }
    }

    /// Still there. A file on a network share is taken as there (asking an offline share can keep the caller
    /// waiting half a minute). BLOCKS for a look at the disk (a sleeping USB drive can take seconds).
    pub fn exists(&self) -> bool {
        self.path.as_deref().is_none_or(|p| on_network(p) || Path::new(p).exists())
    }

    /// Really gone: its drive is there but the file isn't (one on an unplugged USB stick or network drive stays
    /// kept). BLOCKS like `exists`.
    pub fn gone(&self) -> bool {
        self.path.as_deref().is_some_and(|p| !self.exists() && root_of(p).is_some_and(|root| Path::new(&root).is_dir()))
    }
}

/// `C:\` of `C:\a\b`.
fn root_of(path: &str) -> Option<String> {
    let b = path.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/')).then(|| format!("{}:\\", b[0] as char))
}

/// On a network share or a mapped network drive (Windows answers that at once, without asking the share). Instant.
pub fn on_network(path: &str) -> bool {
    // (4: DRIVE_REMOTE)
    path.starts_with("\\\\") || root_of(path).is_some_and(|root| unsafe { GetDriveTypeW(&HSTRING::from(root)) } == 4)
}

/// `<data>\shelf`: where pictures and web files dropped on the shelf are written (made if missing). Instant.
pub fn folder() -> PathBuf {
    let dir = pixo_core::paths::data("shelf");
    let _ = fs::create_dir_all(&dir);
    dir
}

/// True for a file the shelf saved itself (inside `<data>\shelf`): the only kind it ever deletes. Instant.
pub fn is_owned(path: &str) -> bool {
    owned_in(path, &pixo_core::paths::data("shelf")) && !crate::is_legacy(Path::new(path))
}

fn owned_in(path: &str, folder: &Path) -> bool {
    crate::inside(path, folder).is_some_and(|rest| !rest.is_empty() && !rest.split(['\\', '/']).any(|part| part == ".."))
}

/// A row of the shelf as the page shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShelfEntry {
    pub item: ShelfItem,
    pub name: String,
    /// The file's size as the last look at the disk found it (`None`: a folder, a text, on a network, or not looked
    /// at yet: see `known`).
    pub size: Option<u64>,
    /// False until `look` has asked the disk about this file (draw the row once it's true, so a size never shows
    /// as "Folder" for a moment). Always true for a text.
    pub known: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShelfSnapshot {
    /// Newest first.
    pub items: Vec<ShelfEntry>,
}

#[derive(Default)]
struct State {
    revision: u64,
    items: Vec<ShelfItem>,
    /// What the disk last said about each kept file (by its path in lower case): gone or not, and its size.
    facts: HashMap<String, (bool, Option<u64>)>,
}

struct Inner {
    wake: Wake,
    state: Mutex<State>,
    save_gate: Mutex<()>,
}

/// The shelf. One for the app's life.
pub struct Shelf {
    inner: Arc<Inner>,
}

impl Shelf {
    /// Reads `shelf.json`. BLOCKS (the file, and a look at the disk for each kept file: call it off the UI thread
    /// if a slow drive may be involved). Paths Pixo 2 saved into its own folder follow the files the import copied.
    pub fn load(wake: Wake) -> Shelf {
        let mut items: Vec<ShelfItem> = pixo_core::store::load(FILE).unwrap_or_default();
        for item in &mut items {
            if let Some(p) = &item.path {
                item.path = Some(crate::remap_legacy(p).to_string_lossy().into_owned());
            }
        }
        items.retain(|i| (i.path.is_some() || i.text.is_some()) && !i.gone());
        items.truncate(SHELF_MAX);
        Shelf { inner: Arc::new(Inner { wake, state: Mutex::new(State { revision: 1, items, facts: HashMap::new() }), save_gate: Mutex::new(()) }) }
    }

    /// Instant.
    pub fn snapshot(&self) -> ShelfSnapshot {
        self.snapshot_if_changed(&mut 0).expect("nonzero shelf revision")
    }

    /// Reuse the previous UI snapshot until contents or file facts change.
    pub fn snapshot_if_changed(&self, revision: &mut u64) -> Option<ShelfSnapshot> {
        let st = lock(&self.inner.state);
        if *revision == st.revision {
            return None;
        }
        *revision = st.revision;
        let items = st.items.iter().map(|item| {
            let fact = item.path.as_ref().map(|p| st.facts.get(&p.to_lowercase()));
            ShelfEntry { name: item.name(), size: fact.flatten().and_then(|f| f.1), known: !matches!(fact, Some(None)), item: item.clone() }
        });
        Some(ShelfSnapshot { items: items.collect() })
    }

    /// Instant.
    pub fn len(&self) -> usize {
        lock(&self.inner.state).items.len()
    }

    /// Instant.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Puts things on the shelf, newest first (the same file or the same text again moves to the front). Past
    /// twelve, the oldest leave. Instant (the save happens on a short-lived thread). Returns how many are kept now.
    pub fn add(&self, added: &[ShelfItem]) -> usize {
        let mut st = lock(&self.inner.state);
        for item in added.iter().filter(|i| i.path.is_some() || i.text.is_some()) {
            st.items.retain(|s| !(same_path(&s.path, &item.path) || (s.text.is_some() && s.text == item.text)));
            st.items.insert(0, item.clone());
            if let Some(p) = &item.path {
                st.facts.remove(&p.to_lowercase()); // (the same file dropped again: asked afresh)
            }
        }
        while st.items.len() > SHELF_MAX {
            if let Some(last) = st.items.pop() {
                forget(&last);
            }
        }
        st.revision += 1;
        let count = st.items.len();
        drop(st);
        self.changed();
        count
    }

    /// Takes one thing off the shelf (a picture the shelf saved itself is deleted with it). Instant.
    pub fn remove(&self, item: &ShelfItem) {
        let mut st = lock(&self.inner.state);
        let before = st.items.len();
        st.items.retain(|s| s != item);
        if st.items.len() != before {
            st.revision += 1;
            forget(item);
            drop(st);
            self.changed();
        }
    }

    /// Empties the shelf. Instant.
    pub fn clear(&self) {
        let mut st = lock(&self.inner.state);
        for item in st.items.drain(..) {
            forget(&item);
        }
        st.facts.clear();
        st.revision += 1;
        drop(st);
        self.changed();
    }

    /// Asks the disk about the kept files (there or gone, how big) and drops the ones moved or deleted elsewhere
    /// since. BLOCKS (a sleeping USB stick or network drive can take seconds): call it from a worker when the shelf
    /// is shown, after a drop, and after a drag out (a file moved into a folder leaves the shelf). Wakes when
    /// something changed.
    pub fn look(&self) {
        let paths: Vec<String> = lock(&self.inner.state).items.iter().filter_map(|i| i.path.clone()).collect();
        let answers: Vec<(String, (bool, Option<u64>))> = paths
            .into_iter()
            .map(|p| {
                let gone = ShelfItem::file(p.clone()).gone();
                let size = if gone || on_network(&p) { None } else { fs::metadata(&p).ok().filter(|m| m.is_file()).map(|m| m.len()) };
                (p, (gone, size))
            })
            .collect();
        let mut st = lock(&self.inner.state);
        let mut changed = false;
        for (path, fact) in answers {
            changed |= st.facts.insert(path.to_lowercase(), fact) != Some(fact);
        }
        let before = st.items.len();
        let State { items, facts, .. } = &mut *st;
        items.retain(|i| !i.path.as_ref().is_some_and(|p| facts.get(&p.to_lowercase()).is_some_and(|f| f.0)));
        // only the kept files' answers are worth keeping
        facts.retain(|k, _| items.iter().any(|i| i.path.as_ref().is_some_and(|p| p.to_lowercase() == *k)));
        let pruned = items.len() != before;
        if changed || pruned {
            st.revision += 1;
        }
        drop(st);
        if pruned {
            self.changed();
        } else if changed {
            (self.inner.wake)();
        }
    }

    fn changed(&self) {
        (self.inner.wake)();
        let inner = self.inner.clone();
        let save = move || {
            // (one save at a time, each writing the shelf as it is at that moment: the last one written is the newest)
            let _gate = lock(&inner.save_gate);
            let items = lock(&inner.state).items.clone();
            if !pixo_core::store::save(FILE, &items) {
                log_err!("shelf: not saved");
            }
        };
        if cfg!(test) {
            save();
        } else if std::thread::Builder::new().name("pixo-shelf-save".into()).spawn(save).is_err() {
            log_err!("shelf: no thread to save on");
        }
    }
}

fn same_path(a: &Option<String>, b: &Option<String>) -> bool {
    matches!((a, b), (Some(a), Some(b)) if a.to_lowercase() == b.to_lowercase())
}

/// A picture the shelf saved itself is deleted with it; the user's own files are never touched.
fn forget(item: &ShelfItem) {
    if let Some(p) = item.path.as_deref().filter(|p| is_owned(p)) {
        let _ = fs::remove_file(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_what_is_owned() {
        assert_eq!(ShelfItem::file("C:\\a\\b ü.txt").name(), "b ü.txt");
        assert_eq!(ShelfItem::file("C:\\a\\folder\\").name(), "folder");
        assert_eq!(ShelfItem::file("C:\\").name(), "C:");
        assert_eq!(ShelfItem::text("one\r\ntwo\t three").name(), "one two  three");
        assert_eq!((root_of("d:/x").as_deref(), root_of("\\\\srv\\share\\f"), root_of("relative")), (Some("d:\\"), None, None));
        assert!(on_network("\\\\server\\share\\file.txt") && !on_network("C:\\Windows"));
        let dir = Path::new("C:\\Users\\me\\AppData\\Roaming\\Pixo3\\shelf");
        assert!(owned_in("C:\\Users\\me\\AppData\\Roaming\\Pixo3\\shelf\\Picture 1.png", dir));
        assert!(owned_in("c:/users/ME/appdata/roaming/pixo3/SHELF/a.png", dir));
        // what Pixo 2 took for its own by mistake: a neighbour whose name starts the same, and a way back out
        for not in ["C:\\Users\\me\\AppData\\Roaming\\Pixo3\\shelf-backup\\a.png", "C:\\Users\\me\\AppData\\Roaming\\Pixo3\\shelf\\..\\settings.json", "C:\\Users\\me\\AppData\\Roaming\\Pixo3\\shelf", "C:\\Users\\me\\Pictures\\a.png", ""] {
            assert!(!owned_in(not, dir), "{not}");
        }
        // a text is always there; a file whose drive is missing is kept, not gone
        assert!(ShelfItem::text("x").exists() && !ShelfItem::text("x").gone());
        assert!(!ShelfItem::file("\\\\offline-server\\share\\f.txt").gone());
    }

    #[test]
    fn keeps_twelve_newest_first_and_survives_a_restart() {
        let dir = crate::test_dir("shelf-store");
        let _ = fs::remove_file(pixo_core::paths::data(FILE));
        let mine = dir.join("my own é.txt");
        fs::write(&mine, b"12345").unwrap();
        let mine_s = mine.to_string_lossy().into_owned();
        let saved = folder().join("Picture 1.png");
        fs::write(&saved, b"png").unwrap();
        let saved_s = saved.to_string_lossy().into_owned();

        let shelf = Shelf::load(pixo_core::no_wake());
        assert!(shelf.is_empty());
        let mut revision = 0;
        assert!(shelf.snapshot_if_changed(&mut revision).unwrap().items.is_empty());
        assert!(shelf.snapshot_if_changed(&mut revision).is_none());
        assert_eq!(shelf.add(&[ShelfItem::file(&mine_s), ShelfItem::text("a text"), ShelfItem::default()]), 2);
        assert_eq!(shelf.add(&[ShelfItem::file(&saved_s)]), 3);
        // the same again (in another case) moves to the front instead of showing twice
        assert_eq!(shelf.add(&[ShelfItem::file(mine_s.to_uppercase()), ShelfItem::text("a text")]), 3);
        let snap = shelf.snapshot_if_changed(&mut revision).unwrap();
        assert!(shelf.snapshot_if_changed(&mut revision).is_none());
        assert_eq!(snap.items.iter().map(|e| e.name.clone()).collect::<Vec<_>>(), ["a text", "MY OWN É.TXT", "Picture 1.png"]);
        assert_eq!(snap.items.iter().map(|e| e.known).collect::<Vec<_>>(), [true, false, false]);
        shelf.look();
        let snap = shelf.snapshot();
        assert_eq!(snap.items.iter().map(|e| (e.known, e.size)).collect::<Vec<_>>(), [(true, None), (true, Some(5)), (true, Some(3))]);

        // the file is what Pixo 2 wrote
        let json = fs::read_to_string(pixo_core::paths::data(FILE)).unwrap();
        assert!(json.starts_with("[{\"Path\":null,\"Text\":\"a text\"},{\"Path\":"), "{json}");
        let again = Shelf::load(pixo_core::no_wake());
        assert_eq!(again.snapshot().items.iter().map(|e| e.item.clone()).collect::<Vec<_>>(), snap.items.iter().map(|e| e.item.clone()).collect::<Vec<_>>());

        // past twelve the oldest leave; one the shelf saved itself is deleted, the user's own file never
        let texts: Vec<ShelfItem> = (0..SHELF_MAX).map(|i| ShelfItem::text(format!("t{i}"))).collect();
        assert_eq!(shelf.add(&texts), SHELF_MAX);
        assert!(!saved.exists() && mine.exists());
        assert_eq!(shelf.snapshot().items[0].name, "t11");
        shelf.remove(&ShelfItem::text("t11"));
        shelf.remove(&ShelfItem::text("not there"));
        assert_eq!(shelf.len(), SHELF_MAX - 1);

        // moved or deleted elsewhere: gone at the next look, and not read back after a restart
        let moved = dir.join("moved.bin");
        fs::write(&moved, b"x").unwrap();
        shelf.add(&[ShelfItem::file(moved.to_string_lossy()), ShelfItem::file("\\\\offline-server\\share\\kept.txt")]);
        fs::remove_file(&moved).unwrap();
        shelf.look();
        let names: Vec<String> = shelf.snapshot().items.iter().map(|e| e.name.clone()).collect();
        assert!(!names.contains(&"moved.bin".to_string()) && names.contains(&"kept.txt".to_string()));
        shelf.clear();
        assert!(shelf.is_empty() && mine.exists());
        assert_eq!(fs::read_to_string(pixo_core::paths::data(FILE)).unwrap(), "[]");
    }

    #[test]
    fn reads_what_pixo_2_saved() {
        let items: Vec<ShelfItem> = serde_json::from_str(r#"[{"Path":"C:\\Users\\me\\AppData\\Roaming\\Pixo\\shelf\\Picture 2026-01-02 03.04.05.png","Text":null},{"Path":null,"Text":"hello"},{"Text":"only text"},{}]"#).unwrap();
        assert_eq!(items.len(), 4);
        assert_eq!((items[0].name().as_str(), items[1].text.as_deref(), items[2].path.as_deref(), &items[3]), ("Picture 2026-01-02 03.04.05.png", Some("hello"), None, &ShelfItem::default()));
        // (the path itself is moved to Pixo 3's folder by `crate::remap_legacy`, tested with it)
    }
}
