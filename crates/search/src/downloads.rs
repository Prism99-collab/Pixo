//! "the pdf I downloaded yesterday", "setup in my downloads": the Downloads folders, searched by when each file
//! arrived. Downloads use the local arrival time: a server can supply a much older modified date.

use crate::file_index::is_junk;
use crate::fold::fold;
use crate::rx;
use crate::search_filter::FileFilter;
use std::collections::HashMap;
use std::os::windows::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

/// A file in a Downloads folder. `arrived`: when it was made there, unix seconds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DownloadHit {
    pub name: String,
    pub path: String,
    pub arrived: i64,
    pub size: u64,
}

const DOWNLOAD_WORDS: &str = r"(?i)\b(?:downloaded|(?:in|from|under) (?:my )?downloads|téléchargé(?:e|s|es)?|dans (?:mes )?téléchargements)\b";

/// Is this asking for something in the downloads (and not asking to do something with it)? Instant.
pub fn requested(query: &str) -> bool {
    let h = rx::Hay::new(query);
    h.is(DOWNLOAD_WORDS)
        && !h.is(r"(?i)\b(?:explain|summari[sz]e|install|execute|delete|send|upload|copy|move|safe|dangerous|virus|why|how|translate)\b")
        && !h.is(r"(?i)^\s*(?:how|why|what if|can i|explain|delete|move|rename|send|open|play|run|install|remind|note|tell|message|write)\b")
}

/// What's left to look for once the words that only say "in my downloads" are gone. Instant.
pub fn clean(query: &str) -> String {
    let s = rx::replace_all(query, DOWNLOAD_WORDS, |_| " ".into());
    let s = s.trim().trim_end_matches('?');
    let s = rx::remove_all(s, r"(?i)^(?:please |can you |could you |where (?:is|are) |where's |look for |show me |find me |retrouve |trouve |montre-moi )+");
    let s = rx::replace_all(&s, r"(?i)\b(?:i|we|that|which|named|called|got|have|le|les|la|un|une|des|que|j['’]ai|dans|mes|du)\b", |_| " ".into());
    rx::replace_all(&s, r"(?i)\bhier\b", |_| "yesterday".into()).replace("aujourd’hui", "today").replace("aujourd'hui", "today")
}

/// Windows' Downloads folder, wherever the user moved it. Instant.
pub fn default_folder() -> PathBuf {
    crate::shell::known_folder(&windows::Win32::UI::Shell::FOLDERID_Downloads).unwrap_or_else(pixo_core::paths::downloads_dir)
}

struct Listed {
    at_ms: u64,
    modified: Option<SystemTime>,
    items: Arc<Vec<DownloadHit>>,
}

/// The Downloads folders' files, read at most once every five seconds while nothing in them changes.
#[derive(Default)]
pub struct DownloadSearch {
    cache: Mutex<HashMap<String, Listed>>,
}

impl DownloadSearch {
    pub fn new() -> Self {
        Self::default()
    }

    fn files(&self, root: &str) -> Arc<Vec<DownloadHit>> {
        let Ok(meta) = std::fs::metadata(root) else { return Arc::default() };
        if !meta.is_dir() {
            return Arc::default();
        }
        let (modified, key, now) = (meta.modified().ok(), root.to_lowercase(), pixo_core::time::tick_ms());
        {
            let cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(known) = cache.get(&key) {
                if known.modified == modified && now.saturating_sub(known.at_ms) < 5000 {
                    return known.items.clone();
                }
            }
        }
        let mut results = Vec::new();
        // (hidden, system and link files are left out)
        const SKIP: u32 = 0x2 | 0x4 | 0x400;
        for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
            let Ok(m) = entry.metadata() else { continue };
            let name = entry.file_name().to_string_lossy().into_owned();
            if m.is_dir() || m.file_attributes() & SKIP != 0 || is_junk(&name, false) {
                continue;
            }
            let arrived = m.created().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
            results.push(DownloadHit { name, path: entry.path().to_string_lossy().into_owned(), arrived, size: m.len() });
        }
        let items = Arc::new(results);
        let mut cache = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        if cache.len() >= 4 {
            cache.clear();
        }
        cache.insert(key, Listed { at_ms: now, modified, items: items.clone() });
        items
    }

    /// The files in `roots` (each folder once, whatever its capitals) whose name holds every word of `terms` and
    /// that pass `filter`, the newest arrival first, 40 at most. Blocks while the folders are listed: a few
    /// milliseconds for a Downloads folder on a local disk, and nothing when asked again within five seconds.
    pub fn find(&self, roots: &[&str], terms: &str, filter: &FileFilter) -> Vec<DownloadHit> {
        let folded = fold(terms);
        let words: Vec<&str> = folded.split(' ').filter(|w| !w.is_empty()).collect();
        let mut seen: Vec<String> = Vec::new();
        let mut found: Vec<DownloadHit> = Vec::new();
        for root in roots.iter().filter(|r| !r.trim().is_empty()) {
            let key = root.to_lowercase();
            if seen.contains(&key) {
                continue;
            }
            seen.push(key);
            for f in self.files(root).iter() {
                if f.size < filter.min_size || !filter.allows(&f.name, false, f.arrived) {
                    continue;
                }
                let name = fold(&f.name);
                if words.iter().all(|w| name.contains(w)) {
                    found.push(f.clone());
                }
            }
        }
        found.sort_by(|a, b| b.arrived.cmp(&a.arrived));
        found.truncate(40);
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_for_downloads() {
        for q in ["the pdf i downloaded yesterday", "setup in my downloads", "photos from downloads", "le fichier téléchargé hier", "dans mes téléchargements", "Downloaded today"] {
            assert!(requested(q), "{q}");
        }
        // doing something with a download is the assistant's, not a search
        for q in ["how do i open what i downloaded", "delete what i downloaded", "explain the pdf i downloaded", "downloads", "is the file i downloaded safe", "open the pdf in my downloads", "download a video"] {
            assert!(!requested(q), "{q}");
        }
    }

    #[test]
    fn cleans() {
        let words = |q: &str| clean(q).split_whitespace().collect::<Vec<_>>().join(" ");
        assert_eq!(words("the pdf i downloaded yesterday"), "the pdf yesterday");
        assert_eq!(words("where is the invoice that i downloaded?"), "the invoice");
        assert_eq!(words("Can you find me the zip in my downloads"), "the zip");
        assert_eq!(words("le fichier que j'ai téléchargé hier"), "fichier yesterday");
        assert_eq!(words("pdf téléchargés aujourd'hui"), "pdf today");
    }

    #[test]
    fn finds_by_arrival() {
        let dir = std::env::temp_dir().join(format!("pixo-search-dl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).expect("folder");
        for name in ["Invoice März.pdf", "invoice-2.PDF", "holiday.jpg", "part.crdownload", "desktop.ini"] {
            std::fs::write(dir.join(name), b"12345").expect("file");
        }
        let root = dir.to_string_lossy().into_owned();
        let upper = root.to_uppercase();
        let search = DownloadSearch::new();
        let all = FileFilter::default();
        let names = |terms: &str, f: &FileFilter| {
            let mut n: Vec<String> = search.find(&[&root, &upper, ""], terms, f).into_iter().map(|h| h.name).collect();
            n.sort();
            n
        };
        assert_eq!(names("", &all), ["Invoice März.pdf", "holiday.jpg", "invoice-2.PDF"]);
        assert_eq!(names("INVOICE marz", &all), ["Invoice März.pdf"]);
        let pdf = FileFilter { exts: Some(["pdf".to_string()].into()), ..Default::default() };
        assert_eq!(names("", &pdf), ["Invoice März.pdf", "invoice-2.PDF"]);
        assert!(names("", &FileFilter { min_size: 6, ..Default::default() }).is_empty());
        assert!(names("", &FileFilter { before: Some(1), ..Default::default() }).is_empty());
        assert!(search.find(&["Z:\\no\\such\\folder"], "", &all).is_empty());
        let hit = &search.find(&[&root], "holiday", &all)[0];
        assert!(hit.size == 5 && hit.arrived > 1_700_000_000 && hit.path.ends_with("holiday.jpg"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
