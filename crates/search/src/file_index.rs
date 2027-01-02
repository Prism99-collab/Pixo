//! The notch's own list of file and folder names on every fixed drive, so the search finds anything on any PC, even
//! where Windows' index is off or doesn't cover a drive. Only names, folders and dates are kept (never what's
//! inside), in a compact list on this PC (files.idx in the settings folder).
//!  • Built in the background on a low-priority thread (a few seconds after the very first start, so a new PC finds
//!    everything almost at once); read back from disk on later starts, refreshed when it's a day old.
//!  • Kept up to date while the notch runs: Windows tells it when a file is made, renamed or deleted.
//!  • Leaves out what nobody searches for: Windows, Program Files, app data, caches, code dependencies, the Recycle
//!    Bin, hidden and system folders, and system or game-data files (.dll, .sys, .pak, .pyd, caches…).
//!  • Asked on every key, in a few milliseconds: every name lives folded (lower case, no accents) in one block of
//!    text that's scanned at memory speed, the matches for what you typed a moment ago are narrowed instead of
//!    searched again, and recent answers are kept for Backspace.
//!
//! Memory: about 2.2 × the names' own length plus 20 bytes per entry (Pixo 2: about 6 × plus 50). A name that is
//! already lower case without accents is stored once, not twice.

use crate::fold::{fold, initials, stem};
use crate::search_filter::FileFilter;
use crate::shell;
use crate::watch::{self, Change, Watcher};
use miniz_oxide::deflate::core::CompressorOxide;
use miniz_oxide::inflate::stream::InflateState;
use miniz_oxide::{DataFormat, MZError, MZFlush, MZStatus};
use pixo_core::{log, log_err};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::hash::Hasher;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::{Duration, UNIX_EPOCH};
use windows::Win32::UI::Shell::{FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Profile, FOLDERID_Videos};

/// A file or folder found. `modified`: unix seconds (to the minute).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hit {
    pub path: String,
    pub name: String,
    pub folder: bool,
    pub modified: i64,
    /// From the existence check, only for the few selected hits.
    pub size: u64,
}

/// May the index work now (not in a game, not on battery saver…)? Asked from the index's own thread.
pub type MayWork = Arc<dyn Fn() -> bool + Send + Sync>;

/// 1 January 2000, in unix seconds: dates are kept as minutes since then.
const EPOCH: i64 = 946_684_800;
const MAX_ENTRIES: usize = 900_000;
const MAX_PER_FOLDER: usize = 6000;
const MATCH_CAP: usize = 40_000;
/// (in `name_at`) the name as typed is the folded name: kept once.
const SAME: u32 = u32::MAX;
const MAGIC: &[u8; 4] = b"PXI4";

// ───────────────────────────── what's never worth showing ─────────────────────────────

const JUNK_EXT: &[&str] = &[
    "dll", "sys", "drv", "ocx", "cpl", "efi", "mui", "nls", "cat", "inf", "manifest", "mum", "winmd", "tlb", "ax", "rll", "resources",
    "pyd", "pyc", "pyo", "so", "dylib", "lib", "a", "obj", "o", "pdb", "ilk", "exp", "idb", "ipdb", "iobj", "tlog", "class", "map", "nupkg",
    "cache", "tmp", "temp", "dmp", "mdmp", "hprof", "etl", "blf", "regtrans-ms", "edb", "jfm", "chk", "log1", "log2", "ldb", "wal", "shm",
    "db-wal", "db-shm", "db-journal", "lock", "crdownload", "part", "partial", "!ut", "download",
    "dat", "bin", "pak", "uasset", "umap", "ucas", "utoc", "bundle", "assets", "ress", "resource", "vpk", "bsa", "ba2", "sig", "cab", "msp",
    "blob", "pack", "idx", "vdf", "acf", "bik", "bk2", "wem", "bnk", "pck", "rpf", "forge", "ff", "big", "arc", "ytd", "ydr", "ydd",
];

const JUNK_NAME: &[&str] = &["desktop.ini", "thumbs.db", ".ds_store", "ntuser.dat", "iconcache.db"];

/// System, build and game-data files: nobody searches for these, and they drown what you're looking for. Instant.
pub fn is_junk(name: &str, folder: bool) -> bool {
    if folder {
        return false;
    }
    if name.starts_with("~$") || JUNK_NAME.iter().any(|j| j.eq_ignore_ascii_case(name)) {
        return true;
    }
    match name.rfind('.') {
        Some(dot) if dot > 0 && dot < name.len() - 1 => JUNK_EXT.iter().any(|j| j.eq_ignore_ascii_case(&name[dot + 1..])),
        _ => false,
    }
}

const SKIP_TOP: &[&str] = &[
    "Windows", "Program Files", "Program Files (x86)", "ProgramData", "Users", "$Recycle.Bin", "System Volume Information", "Recovery",
    "PerfLogs", "MSOCache", "Windows.old", "$WinREAgent", "$SysReset", "$Windows.~BT", "$Windows.~WS", "OneDriveTemp", "Config.Msi", "Intel", "AMD", "NVIDIA",
];

const SKIP_ANYWHERE: &[&str] = &[
    "AppData", "node_modules", "$Recycle.Bin", "System Volume Information", "__pycache__", ".git", ".svn", ".hg", ".vs", ".idea", ".gradle",
    "venv", ".venv", "site-packages", "obj", "Windows", "Program Files", "Program Files (x86)", "ProgramData", "WindowsApps", "WpSystem",
    "$WinREAgent", "Config.Msi", "packages", ".nuget", ".cache", ".npm", "bower_components", "Temp",
    "Cache", "Caches", "GPUCache", "Code Cache", "ShaderCache", "CachedData", "Crashpad", "CrashDumps", "DerivedDataCache", "Intermediate",
];

fn listed(list: &[&str], name: &str) -> bool {
    list.iter().any(|s| s.eq_ignore_ascii_case(name))
}

/// A program's build output ("bin\Debug", "bin\Release"): rewritten wholesale on every build, so it would flood the
/// list with the same names again and again, and nobody searches for it (like "obj", already left out).
fn is_build_output(parent_folder: &str, name: &str) -> bool {
    (name.eq_ignore_ascii_case("Debug") || name.eq_ignore_ascii_case("Release")) && parent_folder.trim_end_matches('\\').rsplit('\\').next().is_some_and(|p| p.eq_ignore_ascii_case("bin"))
}

fn skipped(path: &str) -> bool {
    let mut before: Option<&str> = None;
    for part in path.split('\\') {
        if listed(SKIP_ANYWHERE, part) || part.starts_with('.') && part.len() > 1 || before.is_some_and(|b| is_build_output(b, part)) {
            return true;
        }
        before = Some(part);
    }
    false
}

fn minutes(unix: i64) -> i32 {
    if unix < EPOCH {
        0
    } else {
        ((unix - EPOCH) / 60).min(i32::MAX as i64 - 2) as i32
    }
}

fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('\\') {
        format!("{dir}{name}")
    } else {
        format!("{dir}\\{name}")
    }
}

/// "D:\a\b.txt" → ("D:\a", "b.txt"); "D:\b.txt" → ("D:\", "b.txt").
fn split(path: &str) -> Option<(&str, &str)> {
    let at = path.rfind('\\')?;
    let (folder, name) = (&path[..at], &path[at + 1..]);
    if name.is_empty() || folder.is_empty() {
        return None;
    }
    Some((if folder.ends_with(':') { &path[..=at] } else { folder }, name))
}

fn lower_eq(a: &str, b: &str) -> bool {
    a.chars().flat_map(char::to_lowercase).eq(b.chars().flat_map(char::to_lowercase))
}

/// A folder's path as a number, capitals aside (the paths themselves are kept once, in the list).
fn dir_key(path: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for c in path.chars().flat_map(char::to_lowercase) {
        h.write_u32(c as u32);
    }
    h.finish()
}

// Vectors normally double when full. With a big list that would keep tens of megabytes more for the rest of the
// day, for a few new names: these grow in small steps instead.
fn push<T>(v: &mut Vec<T>, item: T) {
    if v.len() == v.capacity() {
        v.reserve_exact((v.len() / 16).max(1024));
    }
    v.push(item);
}

fn push_text(s: &mut String, text: &str) {
    if s.len() + text.len() + 1 > s.capacity() {
        s.reserve_exact((s.len() / 8).max(text.len() + 1).max(4096));
    }
    s.push_str(text);
    s.push('\n');
}

/// Your Desktop, Documents, Downloads, Pictures, Videos and Music (lower case), and your profile.
fn your_places() -> &'static (Vec<String>, String) {
    static PLACES: OnceLock<(Vec<String>, String)> = OnceLock::new();
    PLACES.get_or_init(|| {
        let lower = |id| shell::known_folder(id).map(|p| p.to_string_lossy().to_lowercase()).filter(|p| !p.is_empty());
        let places = [&FOLDERID_Desktop, &FOLDERID_Documents, &FOLDERID_Pictures, &FOLDERID_Videos, &FOLDERID_Music, &FOLDERID_Downloads].into_iter().filter_map(lower).collect();
        (places, lower(&FOLDERID_Profile).unwrap_or_default())
    })
}

/// Your Desktop, Documents, Downloads, Pictures, Videos and Music lift a little; deep folders sink a little.
fn dir_bonus(dir: &str) -> i16 {
    let (places, profile) = your_places();
    let lower = dir.to_lowercase();
    let bonus = if places.iter().any(|p| lower.starts_with(p.as_str())) {
        160
    } else if !profile.is_empty() && lower.starts_with(profile.as_str()) {
        60
    } else {
        0
    };
    let depth = dir.bytes().filter(|b| *b == b'\\').count() as i32;
    (bonus - ((depth - 3).max(0) * 14).min(150)) as i16
}

// ───────────────────────────── the list ─────────────────────────────

/// What was asked a moment ago, and what matched.
struct Kept {
    terms: String,
    filter_key: String,
    matches: Vec<u32>,
    complete: bool,
    version: u32,
}

/// The filter in the list's own terms: extensions, and dates as minutes.
struct FilterRt<'f> {
    folder_scope: Option<bool>,
    exts: Option<&'f std::collections::BTreeSet<String>>,
    folders: bool,
    after: i32,
    before: i32,
}

// one entry per file or folder: its name, the folder it's in, when it last changed (negative: a folder)
#[derive(Default)]
struct State {
    // Incremental saves must not postpone the next full scan.
    scanned_at: i64,
    dirs: Vec<Box<str>>,
    /// per folder: your own folders up, deep folders down
    dir_bonus: Vec<i16>,
    /// folders by `dir_key`: made the first time Windows tells of a change
    dir_index: Option<HashMap<u64, u32>>,
    /// the names whose capitals or accents the folded block doesn't show, "\n" after each
    names: String,
    name_at: Vec<u32>,
    // the names, folded, one after another ("\n" after each), and where each one starts; the same for initials
    folded: String,
    start: Vec<u32>,
    ini: String,
    ini_start: Vec<u32>,
    parent: Vec<u32>,
    minutes: Vec<i32>,
    // One bit per entry. Only allocate up to the highest deleted index.
    gone: Vec<u64>,
    // each folder's entries chained together (the newest first), so the entry a name already has is found by walking
    // one folder, not the whole list: a file saved again (most apps write a temporary file and rename it over the old
    // one) is then the same entry, not one more copy each time. Two numbers per entry, made the first time Windows
    // tells of a change.
    /// per folder: its newest entry (-1: none); per entry: the one before it in the same folder (-1: none)
    chains: Option<(Vec<i32>, Vec<i32>)>,
    /// entries marked gone since the list was built: past a fifth of it, the next round rebuilds
    dead: usize,
    /// changes whenever the list does (answers kept for later are only good for one version)
    version: u32,
    /// changes when the whole list is replaced
    generation: u32,
    kept: HashMap<String, Arc<Kept>>,
    last: Option<Arc<Kept>>,
}

impl State {
    fn count(&self) -> usize {
        self.parent.len()
    }

    fn add_dir(&mut self, path: &str) -> u32 {
        let id = self.dirs.len() as u32;
        push(&mut self.dirs, path.into());
        push(&mut self.dir_bonus, dir_bonus(path));
        if let Some(index) = &mut self.dir_index {
            index.insert(dir_key(path), id);
        }
        id
    }

    fn dir_id(&mut self, path: &str) -> Option<u32> {
        if self.dir_index.is_none() {
            self.dir_index = Some(self.dirs.iter().enumerate().map(|(i, d)| (dir_key(d), i as u32)).collect());
        }
        let id = *self.dir_index.as_ref()?.get(&dir_key(path))?;
        lower_eq(&self.dirs[id as usize], path).then_some(id)
    }

    fn append(&mut self, name: &str, parent: u32, minutes: i32) {
        let f = fold(name);
        if f == name {
            push(&mut self.name_at, SAME);
        } else {
            push(&mut self.name_at, self.names.len() as u32);
            push_text(&mut self.names, name);
        }
        push(&mut self.start, self.folded.len() as u32);
        push_text(&mut self.folded, &f);
        push(&mut self.ini_start, self.ini.len() as u32);
        push_text(&mut self.ini, &initials(stem(name)));
        push(&mut self.parent, parent);
        push(&mut self.minutes, minutes);
    }

    fn removed(&self, i: usize) -> bool {
        self.gone.get(i / 64).is_some_and(|bits| bits & (1u64 << (i % 64)) != 0)
    }

    fn set_removed(&mut self, i: usize, removed: bool) {
        let mask = 1u64 << (i % 64);
        if removed {
            if self.gone.len() <= i / 64 { self.gone.resize(i / 64 + 1, 0); }
            self.gone[i / 64] |= mask;
        } else if let Some(bits) = self.gone.get_mut(i / 64) {
            *bits &= !mask;
        }
    }

    fn span<'a>(block: &'a str, starts: &[u32], i: usize) -> &'a str {
        let s = starts[i] as usize;
        let e = starts.get(i + 1).map_or(block.len(), |n| *n as usize) - 1;
        &block[s..e]
    }

    fn folded_name(&self, i: usize) -> &str {
        Self::span(&self.folded, &self.start, i)
    }

    fn initials(&self, i: usize) -> &str {
        Self::span(&self.ini, &self.ini_start, i)
    }

    fn name(&self, i: usize) -> &str {
        match self.name_at[i] {
            SAME => self.folded_name(i),
            at => {
                let rest = &self.names[at as usize..];
                &rest[..rest.find('\n').unwrap_or(rest.len())]
            }
        }
    }

    fn entry_at(starts: &[u32], pos: usize) -> usize {
        starts.partition_point(|s| *s as usize <= pos).saturating_sub(1)
    }

    /// The entry a name already has in a folder.
    fn entry_in(&mut self, di: u32, name: &str) -> Option<usize> {
        if self.chains.is_none() {
            let mut head = vec![-1i32; self.dirs.len()];
            let mut next = Vec::with_capacity(self.count() + 1024);
            for (i, d) in self.parent.iter().enumerate() {
                next.push(head[*d as usize]);
                head[*d as usize] = i as i32;
            }
            self.chains = Some((head, next));
        }
        let folded = fold(name);
        let (head, next) = self.chains.as_ref()?;
        let mut i = head.get(di as usize).copied().unwrap_or(-1);
        while i >= 0 {
            let at = i as usize;
            // (the folded names first: no accents there, so a second look at the real names settles it)
            if self.folded_name(at) == folded && lower_eq(self.name(at), name) {
                return Some(at);
            }
            i = next[at];
        }
        None
    }

    /// A new entry joins its folder's chain (right after it's added to the list).
    fn chain(&mut self, i: usize, di: u32) {
        // (not made yet: they're made from the whole list when first asked)
        let Some((head, next)) = &mut self.chains else { return };
        if head.len() <= di as usize {
            head.resize(di as usize + 1, -1);
        }
        push(next, head[di as usize]);
        head[di as usize] = i as i32;
    }

    fn allowed(&self, i: usize, rt: Option<&FilterRt>) -> bool {
        if self.removed(i) {
            return false;
        }
        let Some(rt) = rt else { return true };
        let m = self.minutes[i];
        let folder = m < 0;
        if rt.folder_scope.is_some_and(|v| v != folder) || rt.folders != folder && (rt.folders || rt.exts.is_some()) {
            return false;
        }
        let when = if folder { -1 - m } else { m };
        if when < rt.after || when >= rt.before {
            return false;
        }
        if let (Some(exts), false) = (rt.exts, folder) {
            // (the folded name: lower case already, like the extensions asked for)
            let name = self.folded_name(i);
            return name.rfind('.').is_some_and(|dot| exts.contains(&name[dot + 1..]));
        }
        true
    }

    fn has_all(&self, i: usize, words: &[&str], skip_first: bool) -> bool {
        let name = self.folded_name(i);
        words.iter().skip(usize::from(skip_first)).all(|w| name.contains(w) || self.initials(i).starts_with(w))
    }

    fn matches(&mut self, folded: &str, words: &[&str], filter_key: &str, rt: Option<&FilterRt>) -> Arc<Kept> {
        let key = format!("{folded}|{filter_key}");
        if let Some(known) = self.kept.get(&key).filter(|k| k.version == self.version) {
            return known.clone();
        }
        let mut result: Vec<u32> = Vec::new();
        let mut complete = true;
        // a letter added to what was just asked: only those can still match
        let narrowed = self.last.clone().filter(|l| l.complete && l.version == self.version && l.filter_key == filter_key && l.terms.chars().count() > 2 && folded.starts_with(&l.terms));
        if let Some(last) = narrowed {
            result.extend(last.matches.iter().filter(|i| self.has_all(**i as usize, words, false)));
        } else if words.is_empty() {
            for i in 0..self.count() {
                if self.allowed(i, rt) {
                    result.push(i as u32);
                    if result.len() >= MATCH_CAP {
                        complete = false;
                        break;
                    }
                }
            }
        } else {
            // the longest word, found across every name in one pass over the block
            let w0 = words[0];
            let buf = self.folded.as_str();
            let long = folded.chars().count() > 2;
            let step = w0.chars().next().map_or(1, char::len_utf8);
            let mut p = 0;
            while p < buf.len() {
                let Some(at) = buf[p..].find(w0) else { break };
                let pos = p + at;
                let i = Self::entry_at(&self.start, pos);
                // one or two letters: only where a word starts ("in" → Invoice, not "main"); more: anywhere
                let starts_word = pos == self.start[i] as usize || !buf[..pos].chars().next_back().is_some_and(char::is_alphanumeric);
                if starts_word || long {
                    if self.allowed(i, rt) && self.has_all(i, words, true) {
                        result.push(i as u32);
                        if result.len() >= MATCH_CAP {
                            complete = false;
                            break;
                        }
                    }
                    p = self.start.get(i + 1).map_or(buf.len(), |n| *n as usize); // on to the next name
                } else {
                    p = pos + step; // a later word in the same name may still start with it
                }
            }
            // initials: "ic" finds InvoiceCalc (one short word only)
            if words.len() == 1 && (2..=6).contains(&w0.chars().count()) && complete {
                let mut have: HashSet<u32> = result.iter().copied().collect();
                let ini = self.ini.as_str();
                let mut p = 0;
                while p < ini.len() {
                    let Some(at) = ini[p..].find(w0) else { break };
                    let pos = p + at;
                    let i = Self::entry_at(&self.ini_start, pos);
                    if self.ini_start[i] as usize == pos && have.insert(i as u32) && self.allowed(i, rt) {
                        result.push(i as u32);
                    }
                    p = self.ini_start.get(i + 1).map_or(ini.len(), |n| *n as usize);
                }
            }
        }
        let kept = Arc::new(Kept { terms: folded.to_string(), filter_key: filter_key.to_string(), matches: result, complete, version: self.version });
        self.last = Some(kept.clone());
        if self.kept.len() >= 24 {
            self.kept.clear();
        }
        self.kept.insert(key, kept.clone());
        kept
    }

    /// The best of the matches: how well the name fits, your own folders, how recent; only the top few are sorted.
    fn rank(&self, matches: &[u32], folded: &str, typed: &[&str], take: usize) -> Vec<u32> {
        let now = minutes(pixo_core::time::now_unix());
        let first = typed.first().copied().unwrap_or("");
        let mut top: BinaryHeap<Reverse<(i64, Reverse<u32>)>> = BinaryHeap::with_capacity(take + 1);
        for &i in matches.iter().take(MATCH_CAP) {
            let at = i as usize;
            let m = self.minutes[at];
            let when = if m < 0 { -1 - m } else { m };
            let score = if first.is_empty() {
                when as i64 // with no words (a filter alone), the newest first
            } else {
                let name = self.folded_name(at);
                let stem = match name.rfind('.') {
                    Some(dot) if dot > 0 => &name[..dot],
                    _ => name,
                };
                let fit = if stem == folded || name == folded {
                    5
                } else if name.starts_with(first) {
                    4
                } else if word_start(name, first) || self.initials(at).starts_with(first) {
                    3
                } else {
                    1
                };
                let age = now - when;
                let fresh = if age < 7 * 1440 {
                    140
                } else if age < 30 * 1440 {
                    70
                } else if age < 365 * 1440 {
                    25
                } else {
                    0
                };
                fit * 1000 + self.dir_bonus[self.parent[at] as usize] as i64 + fresh
            };
            top.push(Reverse((score, Reverse(i))));
            if top.len() > take {
                top.pop();
            }
        }
        let mut best: Vec<(i64, Reverse<u32>)> = top.into_iter().map(|r| r.0).collect();
        best.sort_by(|a, b| b.cmp(a));
        best.into_iter().map(|b| b.1 .0).collect()
    }

    #[cfg(test)]
    fn bytes(&self) -> usize {
        let dirs: usize = self.dirs.iter().map(|d| d.len() + 16).sum();
        let chains = self.chains.as_ref().map_or(0, |c| (c.0.capacity() + c.1.capacity()) * 4);
        dirs + self.dir_bonus.capacity() * 2 + self.names.capacity() + self.folded.capacity() + self.ini.capacity() + (self.name_at.capacity() + self.start.capacity() + self.ini_start.capacity() + self.parent.capacity() + self.minutes.capacity()) * 4 + self.gone.capacity() * 8 + chains
    }
}

fn word_start(name: &str, w: &str) -> bool {
    let mut prev: Option<char> = None;
    for (i, c) in name.char_indices() {
        if prev.is_some_and(|p| !p.is_alphanumeric()) && name[i..].starts_with(w) {
            return true;
        }
        prev = Some(c);
    }
    false
}

// ───────────────────────────── building ─────────────────────────────

struct RootSpec {
    path: String,
    /// Only the files lying in this folder itself (its folders are roots of their own, or left out).
    files_only: bool,
}

/// Where to look: every fixed drive; on the Windows drive, your own folders and anything that isn't Windows or apps.
fn roots() -> Vec<RootSpec> {
    const SKIP_ATTR: u32 = 0x2 | 0x4 | 0x400; // hidden, system, a link
    let mut roots = Vec::new();
    let sys = format!("{}\\", std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()));
    let profile = shell::known_folder(&FOLDERID_Profile);
    let tops = |dir: &Path, skip: &dyn Fn(&str) -> bool, roots: &mut Vec<RootSpec>| {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let Ok(meta) = e.metadata() else { continue };
            let name = e.file_name().to_string_lossy().into_owned();
            if meta.is_dir() && !skip(&name) && meta.file_attributes() & SKIP_ATTR == 0 {
                roots.push(RootSpec { path: e.path().to_string_lossy().into_owned(), files_only: false });
            }
        }
    };
    for (drive, _, _) in shell::fixed_drives() {
        let root = format!("{drive}\\");
        if !root.eq_ignore_ascii_case(&sys) {
            roots.push(RootSpec { path: root, files_only: false });
            continue;
        }
        // your own folders (each one, so app data's constant churn is never watched), and files lying in the profile itself
        if let Some(profile) = profile.as_deref().filter(|p| p.is_dir()) {
            tops(profile, &|name| listed(SKIP_ANYWHERE, name) || name.starts_with('.'), &mut roots);
            roots.push(RootSpec { path: profile.to_string_lossy().into_owned(), files_only: true });
        }
        tops(Path::new(&root), &|name| listed(SKIP_TOP, name), &mut roots);
        roots.push(RootSpec { path: root, files_only: true });
    }
    roots
}

fn build(roots: &[RootSpec], may_work: &dyn Fn() -> bool) -> State {
    const SKIP_ATTR: u32 = 0x2 | 0x4 | 0x100; // hidden, system, temporary
    let mut s = State { scanned_at: pixo_core::time::now_unix(), ..Default::default() };
    let mut visited = 0u32;
    for root in roots {
        let mut stack = vec![root.path.clone()];
        while let Some(folder) = stack.pop() {
            if s.count() >= MAX_ENTRIES {
                break;
            }
            // The user can enter a game or battery saver partway through a long scan.
            if visited & 63 == 0 {
                while !may_work() {
                    std::thread::sleep(Duration::from_secs(10));
                }
            }
            visited = visited.wrapping_add(1);
            let di = s.add_dir(&folder);
            let Ok(list) = std::fs::read_dir(&folder) else { continue };
            for e in list.flatten().take(MAX_PER_FOLDER) {
                if s.count() >= MAX_ENTRIES {
                    break;
                }
                // (what Windows already read with the name: no second look at the disk)
                let Ok(meta) = e.metadata() else { continue };
                let attr = meta.file_attributes();
                if attr & SKIP_ATTR != 0 {
                    continue;
                }
                let name = e.file_name();
                let name = name.to_string_lossy();
                let when = minutes(meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64));
                if attr & 0x10 != 0 {
                    if attr & 0x400 != 0 || listed(SKIP_ANYWHERE, &name) || name.starts_with('.') || name.starts_with('$') || is_build_output(&folder, &name) {
                        continue;
                    }
                    s.append(&name, di, -1 - when);
                    if !root.files_only {
                        stack.push(join(&folder, &name));
                    }
                } else if !is_junk(&name, false) {
                    s.append(&name, di, when);
                }
            }
        }
    }
    s
}

// ───────────────────────────── on disk ─────────────────────────────

/// Compresses what's written to it, a block at a time (the list is never in memory a second time).
struct Deflater<W: Write> {
    comp: Box<CompressorOxide>,
    out: W,
    buf: Vec<u8>,
}

impl<W: Write> Deflater<W> {
    fn new(out: W) -> Self {
        let mut comp = Box::<CompressorOxide>::default();
        comp.set_format_and_level(DataFormat::Zlib, 1);
        Deflater { comp, out, buf: vec![0; 64 * 1024] }
    }

    fn pump(&mut self, mut data: &[u8], flush: MZFlush) -> io::Result<()> {
        loop {
            let r = miniz_oxide::deflate::stream::deflate(&mut self.comp, data, &mut self.buf, flush);
            self.out.write_all(&self.buf[..r.bytes_written])?;
            data = &data[r.bytes_consumed..];
            match r.status {
                Ok(MZStatus::StreamEnd) => return Ok(()),
                Ok(_) | Err(MZError::Buf) if flush == MZFlush::Finish || !data.is_empty() => {
                    if r.bytes_written == 0 && r.bytes_consumed == 0 {
                        return Err(io::Error::other("deflate stalled"));
                    }
                }
                Ok(_) | Err(MZError::Buf) => return Ok(()),
                Err(_) => return Err(io::Error::other("deflate failed")),
            }
        }
    }

    fn finish(mut self) -> io::Result<W> {
        self.pump(&[], MZFlush::Finish)?;
        self.out.flush()?;
        Ok(self.out)
    }
}

impl<W: Write> Write for Deflater<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.pump(data, MZFlush::None)?;
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Inflater<R: Read> {
    state: Box<InflateState>,
    src: R,
    buf: Vec<u8>,
    pos: usize,
    len: usize,
    eof: bool,
}

impl<R: Read> Inflater<R> {
    fn new(src: R) -> Self {
        Inflater { state: InflateState::new_boxed(DataFormat::Zlib), src, buf: vec![0; 64 * 1024], pos: 0, len: 0, eof: false }
    }
}

impl<R: Read> Read for Inflater<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        loop {
            if self.pos == self.len && !self.eof {
                self.len = self.src.read(&mut self.buf)?;
                self.pos = 0;
                self.eof = self.len == 0;
            }
            let r = miniz_oxide::inflate::stream::inflate(&mut self.state, &self.buf[self.pos..self.len], out, MZFlush::None);
            self.pos += r.bytes_consumed;
            match r.status {
                _ if r.bytes_written > 0 => return Ok(r.bytes_written),
                Ok(MZStatus::StreamEnd) => return Ok(0),
                Ok(_) | Err(MZError::Buf) if !self.eof => {}
                _ => return Err(io::Error::new(io::ErrorKind::InvalidData, "bad index file")),
            }
        }
    }
}

fn read_u32(r: &mut impl Read) -> io::Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

fn read_text(r: &mut impl Read, len: usize) -> io::Result<String> {
    let mut b = vec![0u8; len];
    r.read_exact(&mut b)?;
    String::from_utf8(b).map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "bad text"))
}

fn bad(what: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

fn load(file: &Path) -> io::Result<State> {
    let mut f = std::fs::File::open(file)?;
    let mut magic = [0u8; 4];
    f.read_exact(&mut magic)?;
    let scanned_at = match &magic {
        MAGIC => {
            let mut stamp = [0; 8];
            f.read_exact(&mut stamp)?;
            i64::from_le_bytes(stamp)
        }
        // Older caches still serve searches while a fresh scan is scheduled.
        b"PXI3" => 0,
        _ => return Err(bad("another format")),
    };
    let mut r = BufReader::with_capacity(64 * 1024, Inflater::new(f));
    let nd = read_u32(&mut r)? as usize;
    if nd > MAX_ENTRIES * 2 {
        return Err(bad("too many folders"));
    }
    let mut s = State { scanned_at, ..Default::default() };
    for _ in 0..nd {
        let len = read_u32(&mut r)? as usize;
        if len > 64 * 1024 {
            return Err(bad("a path too long"));
        }
        let path = read_text(&mut r, len)?;
        s.add_dir(&path);
    }
    loop {
        let mut one = [0u8; 3];
        r.read_exact(&mut one[..1])?;
        if one[0] == 0 {
            break;
        }
        r.read_exact(&mut one[1..])?;
        let name = read_text(&mut r, u16::from_le_bytes([one[1], one[2]]) as usize)?;
        let (p, m) = (read_u32(&mut r)?, read_u32(&mut r)? as i32);
        if one[0] != 1 || name.is_empty() || name.contains(['\n','\r','\0','/','\\'])
            || p as usize >= nd || s.count() >= MAX_ENTRIES {
            return Err(bad("an entry out of place"));
        }
        // a list saved before the junk was left out: cleaned on the way in
        if !is_junk(&name, m < 0) {
            s.append(&name, p, m);
        }
    }
    Ok(s)
}

// ───────────────────────────── the index ─────────────────────────────

struct Inner {
    state: Mutex<State>,
    ready: AtomicBool,
    dirty: AtomicBool,
    rescan_wanted: AtomicBool,
    started: AtomicBool,
    count: AtomicUsize,
    revision: AtomicU32,
    watcher: Mutex<Option<Watcher>>,
    save_gate: Mutex<()>,
    file: PathBuf,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Inner {
    /// The new list takes the old one's place (a search under way finished on the old one first).
    fn publish(&self, mut next: State) {
        let mut s = lock(&self.state);
        next.version = s.version.wrapping_add(1);
        next.generation = s.generation.wrapping_add(1);
        self.count.store(next.count(), Ordering::Relaxed);
        let old = std::mem::replace(&mut *s, next);
        self.revision.store(s.version, Ordering::Release);
        drop(s);
        drop(old);
    }

    fn watch(self: &Arc<Self>, roots: &[RootSpec]) {
        let mut slot = lock(&self.watcher);
        *slot = None; // (the old watcher's thread ends here)
        let weak = Arc::downgrade(self);
        let roots = roots.iter().filter(|r| !r.files_only).map(|r| watch::Root { path: r.path.clone(), subtree: true }).collect();
        *slot = Watcher::start("File index watch", roots, watch::FILE_NAMES | watch::DIR_NAMES, move |_, change| {
            if let Some(inner) = weak.upgrade() {
                match change {
                    Change::Added(path) => inner.added(&path),
                    Change::Removed(path) => inner.removed(&path), // (results are checked on disk before they're shown anyway)
                    Change::Renamed(old, new) => {
                        inner.removed(&old);
                        inner.added(&new);
                    }
                    Change::Overflow => inner.rescan_wanted.store(true, Ordering::Relaxed), // too much at once: the next round rebuilds
                    Change::Tick => {}
                }
            }
            watch::NEVER
        });
    }

    fn added(&self, path: &str) {
        if skipped(path) {
            return;
        }
        let Some((folder, name)) = split(path) else { return };
        let is_dir = Path::new(path).is_dir();
        if is_junk(name, is_dir) {
            return;
        }
        let when = minutes(pixo_core::time::now_unix());
        let field = if is_dir { -1 - when } else { when };
        let mut s = lock(&self.state);
        let di = match s.dir_id(folder) {
            Some(di) => di,
            None if s.count() >= MAX_ENTRIES => return,
            None => s.add_dir(folder),
        };
        match s.entry_in(di, name) {
            Some(at) => {
                // already listed: it's that entry again, made new (and back, if it had gone)
                if s.removed(at) {
                    s.set_removed(at, false);
                    s.dead = s.dead.saturating_sub(1);
                }
                s.minutes[at] = field;
                // (only its capitals can differ: what's searched, folded, stays the same)
                if s.name(at) != name {
                    s.name_at[at] = s.names.len() as u32;
                    push_text(&mut s.names, name);
                }
            }
            None if s.count() >= MAX_ENTRIES => return,
            None => {
                s.append(name, di, field);
                let i = s.count() - 1;
                s.chain(i, di);
                self.count.store(s.count(), Ordering::Relaxed);
            }
        }
        if is_dir && s.dir_id(path).is_none() {
            s.add_dir(path);
        }
        s.version = s.version.wrapping_add(1);
        self.revision.store(s.version, Ordering::Release);
        drop(s);
        self.dirty.store(true, Ordering::Relaxed);
    }

    /// A file or folder deleted (or renamed away): its entry is marked gone, so it stops being searched and isn't
    /// saved. What was inside a deleted folder stays listed until the next rebuild (each result is checked on disk
    /// first).
    fn removed(&self, path: &str) {
        let Some((folder, name)) = split(path) else { return };
        let mut s = lock(&self.state);
        let Some(di) = s.dir_id(folder) else { return };
        let Some(at) = s.entry_in(di, name).filter(|at| !s.removed(*at)) else { return };
        s.set_removed(at, true);
        s.version = s.version.wrapping_add(1); // (answers kept from before may hold it)
        self.revision.store(s.version, Ordering::Release);
        s.dead += 1;
        // many gone: the list is mostly holes, and the next round builds it again
        if s.dead > (s.count() / 5).max(1000) {
            self.rescan_wanted.store(true, Ordering::Relaxed);
        }
        drop(s);
        self.dirty.store(true, Ordering::Relaxed);
    }

    fn needs_scan(&self, now: i64) -> bool {
        let stamp = lock(&self.state).scanned_at;
        self.rescan_wanted.load(Ordering::Relaxed)
            || stamp <= 0 || stamp > now || now.saturating_sub(stamp) >= 24 * 3600
    }

    fn save(&self) {
        let _one_at_a_time = lock(&self.save_gate);
        if let Err(e) = self.save_snapshot() {
            self.dirty.store(true, Ordering::Relaxed);
            log_err!("file index save: {:?}", e.kind());
        }
    }

    /// The list goes to the disk a few thousand entries at a time, each lot copied under the lock (well under a
    /// millisecond) and compressed outside it: a search never waits for the save, and the list is never in memory
    /// twice. Entries only ever join at the end, so the lots still add up to one list.
    fn save_snapshot(&self) -> io::Result<()> {
        const LOT: usize = 4096;
        if let Some(dir) = self.file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.file.with_extension("idx.tmp");
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(MAGIC)?;
        let (generation, nd, n, stamp) = {
            let s = lock(&self.state);
            self.dirty.store(false, Ordering::Relaxed); // (a change from now on marks it again)
            (s.generation, s.dirs.len(), s.count(), s.scanned_at)
        };
        f.write_all(&stamp.to_le_bytes())?;
        let mut w = BufWriter::with_capacity(64 * 1024, Deflater::new(f));
        let mut raw: Vec<u8> = Vec::with_capacity(LOT * 48);
        w.write_all(&(nd as u32).to_le_bytes())?;
        for from in (0..nd.max(1)).step_by(LOT).chain((0..n).step_by(LOT).map(|i| i + nd.max(1))) {
            raw.clear();
            {
                let s = lock(&self.state);
                if s.generation != generation {
                    return Err(io::Error::other("the list was rebuilt meanwhile"));
                }
                if from < nd.max(1) {
                    for d in s.dirs[from.min(nd)..(from + LOT).min(nd)].iter() {
                        raw.extend_from_slice(&(d.len() as u32).to_le_bytes());
                        raw.extend_from_slice(d.as_bytes());
                    }
                } else {
                    let from = from - nd.max(1);
                    for i in from..(from + LOT).min(n) {
                        let name = s.name(i);
                        if s.removed(i) || name.len() > u16::MAX as usize {
                            continue;
                        }
                        raw.push(1);
                        raw.extend_from_slice(&(name.len() as u16).to_le_bytes());
                        raw.extend_from_slice(name.as_bytes());
                        raw.extend_from_slice(&s.parent[i].to_le_bytes());
                        raw.extend_from_slice(&s.minutes[i].to_le_bytes());
                    }
                }
            }
            w.write_all(&raw)?;
        }
        w.write_all(&[0])?;
        let deflater = w.into_inner().map_err(|e| e.into_error())?;
        deflater.finish()?.sync_all()?;
        std::fs::rename(&tmp, &self.file)
    }

    fn load(&self) -> bool {
        if !self.file.exists() {
            return false;
        }
        match load(&self.file) {
            Ok(state) => {
                self.publish(state);
                true
            }
            Err(e) => {
                log_err!("file index load: {:?}", e.kind());
                false
            }
        }
    }
}

fn nap(d: Duration) {
    std::thread::sleep(d);
}

fn run(weak: Weak<Inner>, may_work: MayWork) {
    shell::thread_priority(-2);
    let Some(inner) = weak.upgrade() else { return };
    let mut loaded = inner.load();
    if loaded {
        inner.ready.store(true, Ordering::Release);
        inner.watch(&roots());
    }
    drop(inner);
    // the first build only waits a moment (a new PC should find everything soon); a refresh waits for the PC to settle
    nap(Duration::from_secs(if loaded { 90 } else { 8 }));
    loop {
        let Some(inner) = weak.upgrade() else { return };
        let stale = !loaded || inner.needs_scan(pixo_core::time::now_unix());
        if stale && !may_work() {
            drop(inner);
            nap(Duration::from_secs(30));
            continue;
        }
        if stale {
            let t = std::time::Instant::now();
            let roots = roots();
            // Keep any watcher overflow that occurs during the scan.
            inner.rescan_wanted.store(false, Ordering::Relaxed);
            let state = build(&roots, &*may_work);
            let (names, folders) = (state.count(), state.dirs.len());
            inner.publish(state);
            inner.save();
            loaded = true;
            inner.ready.store(true, Ordering::Release);
            inner.watch(&roots);
            log!("file index: {names} names in {folders} folders, {:.1} s", t.elapsed().as_secs_f64());
        }
        drop(inner);
        nap(Duration::from_secs(20 * 60));
        let Some(inner) = weak.upgrade() else { return };
        inner.save_if_changed();
    }
}

impl Inner {
    fn save_if_changed(&self) {
        if self.dirty.load(Ordering::Relaxed) && self.ready.load(Ordering::Acquire) {
            self.save();
        }
    }
}

#[derive(Clone)]
pub struct FileIndex {
    inner: Arc<Inner>,
}

impl Default for FileIndex {
    fn default() -> Self {
        Self::new()
    }
}

impl FileIndex {
    /// An empty index that does nothing until `start`. Instant.
    pub fn new() -> FileIndex {
        Self::at(pixo_core::paths::data("files.idx"))
    }

    fn at(file: PathBuf) -> FileIndex {
        FileIndex {
            inner: Arc::new(Inner {
                state: Mutex::default(),
                ready: AtomicBool::new(false),
                dirty: AtomicBool::new(false),
                rescan_wanted: AtomicBool::new(false),
                started: AtomicBool::new(false),
                count: AtomicUsize::new(0),
                revision: AtomicU32::new(0),
                watcher: Mutex::new(None),
                save_gate: Mutex::new(()),
                file,
            }),
        }
    }

    /// Reads the saved list (if any), then builds a new one when it's missing or a day old. All in the background,
    /// on one low-priority thread that sleeps between rounds (it wakes every 20 minutes to save what changed, and
    /// ends within that time once the index is dropped). Instant; a second call does nothing.
    pub fn start(&self, may_work: MayWork) {
        if self.inner.started.swap(true, Ordering::AcqRel) {
            return;
        }
        let weak = Arc::downgrade(&self.inner);
        if std::thread::Builder::new().name("File index".into()).spawn(move || run(weak, may_work)).is_err() {
            self.inner.started.store(false, Ordering::Release);
            log_err!("file index: no thread");
        }
    }

    #[cfg(test)]
    pub(crate) fn build_now(&self) {
        self.inner.publish(build(&roots(), &|| true));
        self.inner.ready.store(true, Ordering::Release);
    }

    /// Is there a list to ask (read from disk or built)? Instant.
    pub fn ready(&self) -> bool {
        self.inner.ready.load(Ordering::Acquire)
    }

    /// Also changes for deletions and replacements that reuse an index slot.
    pub fn revision(&self) -> u32 {
        self.inner.revision.load(Ordering::Acquire)
    }

    /// How many names are listed. Instant.
    pub fn count(&self) -> usize {
        self.inner.count.load(Ordering::Relaxed)
    }

    /// Release the backspace results, not the searchable names or directory
    /// watcher. Closing a page must never wait for an index scan.
    pub(crate) fn release_matches(&self) {
        if let Ok(mut s) = self.inner.state.try_lock() {
            s.last = None;
            s.kept = HashMap::new();
        }
    }

    /// Saves what changed since (called now and then, and when the notch closes). Returns at once when nothing
    /// did; else blocks while the list is compressed to disk (about 0.1 s per 100,000 names).
    pub fn save_if_changed(&self) {
        self.inner.save_if_changed();
    }

    /// Files and folders whose name holds every word typed (in any order, accents ignored), or whose initials start
    /// with it ("ic" → InvoiceCalc), and that pass the filter; best first: the whole name, its start, a word's
    /// start, anywhere; your own folders and recent things before deep and old ones. Thread-safe. Blocks for a few
    /// milliseconds: the scan, then a look at the disk for each of the few results shown (deleted things stop
    /// showing at once; sizes are only read for the few that count).
    pub fn find(&self, terms: &str, filter: Option<&FileFilter>, max: usize) -> Vec<Hit> {
        self.find_scoped(terms, filter, max, None, || false)
    }

    pub(crate) fn find_scoped(&self, terms: &str, filter: Option<&FileFilter>, max: usize, folder_scope: Option<bool>, stale: impl Fn() -> bool) -> Vec<Hit> {
        if max == 0 || stale() { return Vec::new(); }
        let folded = fold(terms.trim());
        let mut typed: Vec<&str> = Vec::new();
        for w in folded.split(' ').filter(|w| !w.is_empty()) {
            if !typed.contains(&w) {
                typed.push(w);
            }
        }
        if filter.is_none() && typed.iter().map(|w| w.chars().count()).sum::<usize>() < 2 {
            return Vec::new();
        }
        let mut by_length = typed.clone();
        by_length.sort_by_key(|w| Reverse(w.chars().count()));
        let mut key = filter.map(FileFilter::key).unwrap_or_default();
        let any = FileFilter::default();
        let criteria = if let Some(folders) = folder_scope {
            key.push_str(if folders { "|folders" } else { "|files" });
            Some(filter.unwrap_or(&any))
        } else {
            filter
        };
        let rt = criteria.map(|f| FilterRt { folder_scope, exts: f.exts.as_ref(), folders: f.folders_only, after: f.after.map_or(i32::MIN, minutes), before: f.before.map_or(i32::MAX, minutes) });
        let min_size = filter.map_or(0, |f| f.min_size);
        let picked: Vec<Hit> = {
            let mut s = lock(&self.inner.state);
            if stale() { return Vec::new(); }
            let kept = s.matches(&folded, &by_length, &key, rt.as_ref());
            if stale() { return Vec::new(); }
            let want = (if min_size > 0 { 300 } else { max.saturating_mul(2) }).min(kept.matches.len());
            s.rank(&kept.matches, &folded, &typed, want)
                .into_iter()
                .map(|i| {
                    let at = i as usize;
                    let m = s.minutes[at];
                    let name = s.name(at);
                    Hit { path: join(&s.dirs[s.parent[at] as usize], name), name: name.to_string(), folder: m < 0, size: 0, modified: EPOCH + (if m < 0 { -1 - m } else { m }) as i64 * 60 }
                })
                .collect()
        };
        // still there, and big enough?
        let mut hits = Vec::with_capacity(max.min(picked.len()));
        for mut p in picked {
            if stale() { return Vec::new(); }
            if hits.len() >= max {
                break;
            }
            let Ok(meta) = std::fs::metadata(&p.path) else { continue };
            if meta.is_dir() != p.folder || min_size > 0 && (p.folder || meta.len() < min_size) {
                continue;
            }
            if !p.folder { p.size = meta.len(); }
            hits.push(p);
        }
        hits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(tag: &str) -> PathBuf {
        // (beside the test program, not in the temporary folder: that one is under AppData, which is never listed)
        let exe = std::env::current_exe().expect("exe");
        let dir = exe.parent().expect("folder").join(format!("pixo-search-index-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for d in ["Work\\Invoices", "Work\\node_modules\\left-pad", "Work\\app\\bin\\Debug", "Work\\app\\bin\\tools", "Photos", ".hidden"] {
            std::fs::create_dir_all(dir.join(d)).expect("folder");
        }
        for f in [
            "Work\\Invoices\\Invoice March.pdf",
            "Work\\Invoices\\InvoiceCalc.xlsx",
            "Work\\Invoices\\main notes.txt",
            "Work\\Invoices\\Résumé Élodie.docx",
            "Work\\Invoices\\~$Invoice March.pdf",
            "Work\\Invoices\\engine.dll",
            "Work\\node_modules\\left-pad\\invoice.js",
            "Work\\app\\bin\\Debug\\invoice.exe",
            "Work\\app\\bin\\tools\\invoice tool.exe",
            "Photos\\holiday in rome.jpg",
            "Photos\\big.bin",
            ".hidden\\invoice secret.txt",
            "invoice at the top.txt",
        ] {
            std::fs::write(dir.join(f), b"12345").expect("file");
        }
        dir
    }

    fn index_of(dir: &Path) -> FileIndex {
        let index = FileIndex::at(dir.join("files.idx"));
        index.inner.publish(build(&[RootSpec { path: dir.to_string_lossy().into_owned(), files_only: false }], &|| true));
        index.inner.ready.store(true, Ordering::Release);
        index
    }

    fn names(index: &FileIndex, terms: &str, filter: Option<&FileFilter>) -> Vec<String> {
        index.find(terms, filter, 40).into_iter().map(|h| h.name).collect()
    }

    #[test]
    fn sparse_deletions_keep_adjacent_names_and_restore_individually() {
        let mut state = State::default();
        for i in [0, 63, 64, 130] {
            assert!(!state.removed(i));
            state.set_removed(i, true);
            assert!(state.removed(i));
        }
        state.set_removed(63, false);
        for i in 0..150 { assert_eq!(state.removed(i), matches!(i, 0 | 64 | 130)); }
    }

    #[test]
    fn junk_and_skipped() {
        assert!(is_junk("x.DLL", false) && is_junk("~$doc.docx", false) && is_junk("Desktop.ini", false) && is_junk("a.crdownload", false));
        assert!(!is_junk("x.dll", true) && !is_junk(".gitignore", false) && !is_junk("notes.", false) && !is_junk("report.pdf", false));
        assert!(skipped("C:\\Users\\me\\AppData\\Local\\x.txt") && skipped("D:\\code\\.git\\HEAD") && skipped("D:\\app\\bin\\Release\\a.exe") && skipped("D:\\a\\node_modules\\b"));
        assert!(!skipped("D:\\app\\bin\\tools\\a.exe") && !skipped("D:\\Release\\notes.txt") && !skipped("D:\\a.b\\c"));
        assert_eq!(split("D:\\a\\b.txt"), Some(("D:\\a", "b.txt")));
        assert_eq!(split("D:\\b.txt"), Some(("D:\\", "b.txt")));
        assert_eq!((split("D:\\a\\"), split("b.txt")), (None, None));
        assert_eq!((minutes(0), minutes(EPOCH + 120), join("D:\\", "a"), join("D:\\x", "a")), (0, 2, "D:\\a".into(), "D:\\x\\a".into()));
    }

    #[test]
    fn finds_what_was_typed() {
        let dir = tree("find");
        let index = index_of(&dir);
        // build output, dependencies, hidden folders and junk never get in
        let all = names(&index, "invoice", None);
        assert_eq!(all.len(), 5, "{all:?}");
        assert!(["Invoice March.pdf", "InvoiceCalc.xlsx", "Invoices", "invoice tool.exe", "invoice at the top.txt"].iter().all(|n| all.iter().any(|a| a == n)), "{all:?}");
        // Same text, different scopes. A cached list must never leak across tabs.
        let folders = index.find_scoped("invoice", None, 1, Some(true), || false);
        assert_eq!(folders[0].name, "Invoices");
        let files = index.find_scoped("invoice", None, 40, Some(false), || false);
        let checks = std::cell::Cell::new(0);
        let superseded = index.find_scoped("invoice", None, 40, Some(false), || {
            checks.set(checks.get() + 1);
            checks.get() >= 5
        });
        assert!(superseded.is_empty());
        assert_eq!(checks.get(), 5);
        assert!(files.len() == 4 && files.iter().all(|f| !f.folder));
        assert_eq!(names(&index, "invoice", None), all);
        // the whole name (or its stem) first
        assert_eq!(names(&index, "invoicecalc", None)[0], "InvoiceCalc.xlsx");
        assert_eq!(names(&index, "invoices", None)[0], "Invoices");
        // words in any order, accents and capitals ignored
        assert_eq!(names(&index, "march invoice", None), ["Invoice March.pdf"]);
        assert_eq!(names(&index, "ELODIE resume", None), ["Résumé Élodie.docx"]);
        // initials, CamelCase humps included
        assert_eq!(names(&index, "ic", None), ["InvoiceCalc.xlsx"]);
        assert_eq!(names(&index, "hir", None), ["holiday in rome.jpg"]);
        // one or two letters: only where a word starts ("in" → Invoice…, "holiday in rome", not "main notes")
        let two = names(&index, "in", None);
        assert!(two.len() == 6 && !two.iter().any(|n| n == "main notes.txt"), "{two:?}");
        assert!(names(&index, "ain", None).contains(&"main notes.txt".to_string()));
        assert!(names(&index, "i", None).is_empty() && names(&index, "  ", None).is_empty() && names(&index, "zzzz", None).is_empty());

        // a letter added narrows what was just found; Backspace gets the kept answer: both the same as asking afresh
        let (a, b) = (names(&index, "invo", None), names(&index, "invoi", None));
        {
            let s = lock(&index.inner.state);
            assert!(s.last.is_some() && !s.kept.is_empty());
            index.release_matches(); // a concurrent scan must never stall closing
        }
        index.release_matches();
        {
            let s = lock(&index.inner.state);
            assert!(s.last.is_none() && s.kept.capacity() == 0);
        }
        assert_eq!((names(&index, "invoi", None), names(&index, "invo", None)), (b, a));

        let hit = &index.find("rome", None, 40)[0];
        assert_eq!(hit.size, std::fs::metadata(&hit.path).unwrap().len());
        assert!(hit.path.ends_with("\\Photos\\holiday in rome.jpg") && !hit.folder && (hit.modified - pixo_core::time::now_unix()).abs() < 3600, "{}", hit.modified);
        assert!(index.find("photos", None, 40)[0].folder);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn filters() {
        let dir = tree("filter");
        let index = index_of(&dir);
        let pdf = FileFilter { exts: Some(["pdf".to_string()].into()), ..Default::default() };
        assert_eq!(names(&index, "", Some(&pdf)), ["Invoice March.pdf"]);
        assert_eq!(names(&index, "invoice", Some(&pdf)), ["Invoice March.pdf"]);
        let folders = FileFilter { folders_only: true, ..Default::default() };
        let mut found = names(&index, "", Some(&folders));
        found.sort();
        assert_eq!(found, ["Invoices", "Photos", "Work", "app", "bin", "tools"]);
        assert!(names(&index, "", Some(&FileFilter { before: Some(EPOCH), ..Default::default() })).is_empty());
        assert_eq!(names(&index, "", Some(&FileFilter { after: Some(EPOCH), ..Default::default() })).len(), 13);
        assert!(names(&index, "", Some(&FileFilter { min_size: 6, ..Default::default() })).is_empty());
        assert_eq!(names(&index, "rome", Some(&FileFilter { min_size: 5, ..Default::default() })), ["holiday in rome.jpg"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn follows_changes_and_comes_back_from_disk() {
        let dir = tree("live");
        let index = index_of(&dir);
        let root = dir.to_string_lossy().into_owned();
        let inner = &index.inner;

        // deleted behind its back: stops showing at once
        std::fs::remove_file(dir.join("Photos\\holiday in rome.jpg")).expect("delete");
        assert!(names(&index, "rome", None).is_empty());

        // what Windows tells: made, saved again, renamed, deleted
        std::fs::write(dir.join("Photos\\Plan Été.txt"), b"x").expect("file");
        inner.added(&format!("{root}\\Photos\\Plan Été.txt"));
        inner.added(&format!("{root}\\Photos\\Plan Été.txt"));
        inner.added(&format!("{root}\\Photos\\PLAN ÉTÉ.txt")); // (only the capitals changed)
        assert_eq!(names(&index, "plan ete", None), ["PLAN ÉTÉ.txt"]);
        assert_eq!(index.count(), 14);
        std::fs::create_dir_all(dir.join("Photos\\Trips\\2026")).expect("folder");
        std::fs::write(dir.join("Photos\\Trips\\2026\\map.png"), b"x").expect("file");
        inner.added(&format!("{root}\\Photos\\Trips"));
        inner.added(&format!("{root}\\Photos\\Trips\\2026\\map.png")); // (a folder never told about joins the list)
        assert_eq!(names(&index, "map", None), ["map.png"]);
        assert!(index.find("trips", None, 40)[0].folder);
        inner.added(&format!("{root}\\Photos\\thumbs.db"));
        inner.added(&format!("{root}\\Photos\\.cache\\x.txt"));
        assert_eq!(index.count(), 16);
        let before = index.revision();
        inner.removed(&format!("{root}\\Photos\\plan été.TXT"));
        inner.removed(&format!("{root}\\Photos\\never there.txt"));
        assert!(names(&index, "plan", None).is_empty() && inner.dirty.load(Ordering::Relaxed));
        inner.added(&format!("{root}\\Photos\\Plan Été.txt")); // back again: the same entry
        assert_ne!(index.revision(), before);
        assert_eq!((names(&index, "plan", None), index.count()), (vec!["Plan Été.txt".to_string()], 16));
        inner.removed(&format!("{root}\\Work\\Invoices\\main notes.txt"));

        // saved without what's gone, and read back the same
        let now = pixo_core::time::now_unix();
        lock(&inner.state).scanned_at = now - 23 * 3600;
        index.save_if_changed();
        assert!(!inner.dirty.load(Ordering::Relaxed) && dir.join("files.idx").is_file());
        let again = FileIndex::at(dir.join("files.idx"));
        assert!(again.inner.load());
        assert!(!again.inner.needs_scan(now));
        assert!(again.inner.needs_scan(now + 3600));
        assert_eq!(again.count(), 15);
        for q in ["invoice", "plan ete", "ic", "map", "main"] {
            assert_eq!(names(&again, q, None), names(&index, q, None), "{q}");
        }
        let file = dir.join("files.idx");
        let bytes = std::fs::read(&file).unwrap();
        std::fs::write(&file, [&b"PXI3"[..], &bytes[12..]].concat()).unwrap();
        let old = FileIndex::at(file.clone());
        assert!(old.inner.load() && old.inner.needs_scan(now));
        assert_eq!(old.count(), again.count());
        std::fs::write(&file, b"PXI3 not a list").expect("file");
        assert!(load(&file).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn packs_and_unpacks() {
        let data: Vec<u8> = (0..300_000u32).flat_map(|i| (i % 251).to_le_bytes()).collect();
        let mut w = Deflater::new(Vec::new());
        for chunk in data.chunks(7919) {
            w.write_all(chunk).expect("write");
        }
        let packed = w.finish().expect("finish");
        assert!(packed.len() < data.len() / 4);
        let mut back = Vec::new();
        Inflater::new(&packed[..]).read_to_end(&mut back).expect("read");
        assert!(back == data);
        assert!(Inflater::new(&packed[..packed.len() / 2]).read_to_end(&mut Vec::new()).is_err());
    }

    /// The real thing on this PC: counts, times and sizes only.
    #[test]
    #[ignore]
    fn probe_this_pc() {
        let file = std::env::temp_dir().join(format!("pixo-search-probe-{}.idx", std::process::id()));
        let index = FileIndex::at(file.clone());
        let t = std::time::Instant::now();
        let roots = roots();
        let state = build(&roots, &|| true);
        println!("file index build: {} names in {} folders from {} roots, {:.1} s, ~{:.1} MB held", state.count(), state.dirs.len(), roots.len(), t.elapsed().as_secs_f64(), state.bytes() as f64 / 1048576.0);
        let same = state.name_at.iter().filter(|a| **a == SAME).count();
        println!("file index: {same} names kept once, {} twice", state.count() - same);
        index.inner.publish(state);
        index.inner.ready.store(true, Ordering::Release);
        for q in ["a", "re", "report", "doc 2026", "img", "setup", "repor", "zzzzqq"] {
            let t = std::time::Instant::now();
            let n = index.find(q, None, 40).len();
            println!("file index find ({} letters): {n} hits, {:.2} ms", q.len(), t.elapsed().as_secs_f64() * 1000.0);
        }
        let pdf = FileFilter { exts: Some(["pdf".to_string()].into()), ..Default::default() };
        let t = std::time::Instant::now();
        let n = index.find("", Some(&pdf), 40).len();
        println!("file index find (filter alone): {n} hits, {:.2} ms", t.elapsed().as_secs_f64() * 1000.0);
        let t = std::time::Instant::now();
        index.inner.save();
        println!("file index save: {:.2} s, {:.1} MB on disk", t.elapsed().as_secs_f64(), std::fs::metadata(&file).map_or(0, |m| m.len()) as f64 / 1048576.0);
        let again = FileIndex::at(file.clone());
        let t = std::time::Instant::now();
        assert!(again.inner.load());
        println!("file index load: {:.2} s, {} names", t.elapsed().as_secs_f64(), again.count());
        assert_eq!(again.count(), index.count());
        index.inner.watch(&roots);
        std::thread::sleep(Duration::from_millis(300));
        println!("file index watch: {} folders watched", roots.iter().filter(|r| !r.files_only).count());
        let _ = std::fs::remove_file(&file);
    }
}
