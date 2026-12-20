//! Filters said in plain words, taken out of what's typed: "pdf invoice", "pictures today", "excel last week",
//! "big videos", "screenshots yesterday", "invoices march", "folders downloads", ".psd", "ext:svg".
//! Only clear words filter: a date, a size, ".ext", a plural type ("pictures", "videos") or "pdf". "video editor",
//! "word" or "music" stay normal searches (the app, the folder); a singular type joins in when something else filters
//! ("photo today").

use crate::date::Wall;
use crate::downloads;
use pixo_core::time::LocalTime;
use std::collections::BTreeSet;

/// What a file must be to show: of these types, a folder, changed within these dates, at least this big.
/// `after` and `before` are unix seconds (`after` included, `before` not).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FileFilter {
    /// Extensions, lower case, no dot. `None`: any.
    pub exts: Option<BTreeSet<String>>,
    pub folders_only: bool,
    pub after: Option<i64>,
    pub before: Option<i64>,
    /// In bytes (0: any size). Not checked by `allows`: sizes are read only for the few results that count.
    pub min_size: u64,
    /// What the filter is, to show above the results ("Pictures · today").
    pub label: String,
    /// "…in my downloads": only the Downloads folders, by when each file arrived.
    pub downloads: bool,
}

impl FileFilter {
    /// Does a file (or folder) of this name, last changed at `modified` (unix seconds), pass? Instant.
    pub fn allows(&self, name: &str, folder: bool, modified: i64) -> bool {
        if self.folders_only != folder && (self.folders_only || self.exts.is_some()) {
            return false;
        }
        if let (Some(exts), false) = (&self.exts, folder) {
            match name.rfind('.') {
                Some(dot) if exts.contains(&name[dot + 1..].to_lowercase()) => {}
                _ => return false,
            }
        }
        if self.after.is_some_and(|a| modified < a) {
            return false;
        }
        if self.before.is_some_and(|b| modified >= b) {
            return false;
        }
        true
    }

    /// The same filter gives the same key (answers kept for one filter are not used for another).
    pub fn key(&self) -> String {
        let exts = self.exts.as_ref().map(|e| e.iter().map(String::as_str).collect::<Vec<_>>().join(",")).unwrap_or_default();
        format!("{exts}|{}|{:?}|{:?}|{}", self.folders_only, self.after, self.before, self.min_size)
    }
}

const IMAGES: &[&str] = &["jpg", "jpeg", "png", "gif", "webp", "bmp", "heic", "heif", "tif", "tiff", "raw", "cr2", "nef", "arw", "dng", "avif", "svg", "psd"];
const VIDEOS: &[&str] = &["mp4", "mkv", "mov", "avi", "webm", "wmv", "m4v", "flv", "mpg", "mpeg", "3gp"];
const AUDIO: &[&str] = &["mp3", "wav", "flac", "m4a", "ogg", "aac", "wma", "opus", "aiff"];
const DOCS: &[&str] = &["pdf", "doc", "docx", "odt", "rtf", "txt", "md", "xls", "xlsx", "csv", "ods", "ppt", "pptx", "odp", "pages", "numbers", "key", "epub"];
const WORDS: &[&str] = &["doc", "docx", "odt", "rtf"];
const SHEETS: &[&str] = &["xls", "xlsx", "xlsm", "csv", "ods", "numbers"];
const SLIDES: &[&str] = &["ppt", "pptx", "odp", "key"];
const ARCHIVES: &[&str] = &["zip", "rar", "7z", "tar", "gz", "bz2", "xz", "iso"];
const INSTALLERS: &[&str] = &["exe", "msi", "msix", "appx"];
const CODE: &[&str] = &[
    "cs", "js", "ts", "tsx", "jsx", "py", "java", "kt", "cpp", "c", "h", "hpp", "go", "rs", "php", "rb", "swift", "html", "css", "scss", "json", "xml", "yaml", "yml", "sql", "sh", "ps1", "xaml", "lua",
    "dart",
];
const TEXTS: &[&str] = &["txt", "md", "rtf", "log"];

/// Each type word: its extensions, its name in the label, and whether it filters on its own.
fn type_word(word: &str) -> Option<(&'static [&'static str], &'static str, bool)> {
    Some(match word {
        "pdf" | "pdfs" => (&["pdf"], "PDF", true),
        "picture" => (IMAGES, "Pictures", false),
        "pictures" | "pics" => (IMAGES, "Pictures", true),
        "photo" => (IMAGES, "Photos", false),
        "photos" => (IMAGES, "Photos", true),
        "image" => (IMAGES, "Images", false),
        "images" => (IMAGES, "Images", true),
        "screenshot" => (IMAGES, "Screenshots", false),
        "screenshots" => (IMAGES, "Screenshots", true),
        "video" | "movie" => (VIDEOS, "Videos", false),
        "videos" | "movies" => (VIDEOS, "Videos", true),
        "clip" => (VIDEOS, "Clips", false),
        "clips" => (VIDEOS, "Clips", true),
        "recording" => (VIDEOS, "Recordings", false),
        "recordings" => (VIDEOS, "Recordings", true),
        "music" => (AUDIO, "Music", false),
        "song" => (AUDIO, "Songs", false),
        "songs" => (AUDIO, "Songs", true),
        "audio" => (AUDIO, "Audio", false),
        "mp3" => (&["mp3"], "MP3", false),
        "document" => (DOCS, "Documents", false),
        "documents" | "docs" => (DOCS, "Documents", true),
        "word" | "doc" | "docx" => (WORDS, "Word files", false),
        "excel" | "sheet" | "spreadsheet" | "xlsx" => (SHEETS, "Spreadsheets", false),
        "sheets" | "spreadsheets" => (SHEETS, "Spreadsheets", true),
        "powerpoint" | "presentation" | "pptx" => (SLIDES, "Presentations", false),
        "slides" | "presentations" => (SLIDES, "Presentations", true),
        "zip" | "archive" => (ARCHIVES, "Archives", false),
        "zips" | "archives" => (ARCHIVES, "Archives", true),
        "installer" | "setup" => (INSTALLERS, "Installers", false),
        "installers" => (INSTALLERS, "Installers", true),
        "code" => (CODE, "Code", false),
        "text" => (TEXTS, "Text files", false),
        "notes" => (TEXTS, "Notes", false),
        _ => return None,
    })
}

const MONTHS: [&str; 11] = ["january", "february", "march", "april", "june", "july", "august", "september", "october", "november", "december"]; // ("may" is a word too)

fn is_little_word(w: &str) -> bool {
    matches!(w, "files" | "file" | "my" | "from" | "of" | "the" | "in" | "on" | "all" | "show" | "find")
}

fn capital(word: &str) -> String {
    let mut c = word.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// The words that are still the name, and the filter (`None` when nothing typed is a filter: the words are then
/// the query as it was typed). `now`: the wall clock, so "today" and "last week" are the user's. Instant.
pub fn parse(query: &str, now: &LocalTime) -> (String, Option<FileFilter>) {
    let wants_downloads = downloads::requested(query);
    let cleaned = if wants_downloads { downloads::clean(query) } else { query.to_string() };
    let lowered = cleaned.trim().to_lowercase();
    let tokens: Vec<&str> = lowered.split(' ').filter(|t| !t.is_empty()).collect();
    if !wants_downloads && tokens.is_empty() {
        return (query.to_string(), None);
    }
    let mut exts: Option<BTreeSet<String>> = None;
    let mut type_name: Option<String> = None;
    let (mut folders, mut dated, mut sized, mut explicit_type, mut alone_type) = (false, false, false, false, false);
    let (mut after, mut before): (Option<Wall>, Option<Wall>) = (None, None);
    let mut when: Option<String> = None;
    let mut min_size = 0u64;
    let mut keep: Vec<&str> = Vec::new();
    let mut extra_terms: Vec<&str> = Vec::new();
    let today = Wall::from_local(now).date();
    let monday = today.add_days(-((today.weekday() + 6) % 7));
    let (year, month, _) = today.civil();

    let mut i = 0;
    while i < tokens.len() {
        let t = tokens[i];
        let next = tokens.get(i + 1).copied().unwrap_or("");
        i += 1;
        // explicit types: ".psd", "ext:svg"
        let dotted = t.starts_with('.') && (2..=6).contains(&t.chars().count()) && t[1..].chars().all(char::is_alphanumeric);
        if t.starts_with("ext:") && t.len() > 4 || dotted {
            let ext = t.strip_prefix("ext:").map(|e| e.trim_start_matches('.')).unwrap_or_else(|| &t[1..]);
            exts.get_or_insert_with(BTreeSet::new).insert(ext.to_string());
            type_name.get_or_insert_with(|| format!(".{}", ext.to_uppercase()));
            explicit_type = true;
            continue;
        }
        if matches!(t, "folder" | "folders") {
            folders = true;
            type_name.get_or_insert_with(|| "Folders".into());
            continue;
        }
        if let Some((list, name, alone)) = type_word(t) {
            exts.get_or_insert_with(BTreeSet::new).extend(list.iter().map(|e| e.to_string()));
            type_name.get_or_insert_with(|| name.into());
            alone_type |= alone;
            if t.starts_with("screenshot") {
                extra_terms.push("screenshot");
            }
            continue;
        }
        // dates
        match t {
            "today" => {
                (after, before, when, dated) = (Some(today), None, Some("today".into()), true);
                continue;
            }
            "yesterday" => {
                (after, before, when, dated) = (Some(today.add_days(-1)), Some(today), Some("yesterday".into()), true);
                continue;
            }
            "recent" | "recently" | "latest" => {
                (after, when, dated) = (Some(today.add_days(-7)), Some("recent".into()), true);
                continue;
            }
            _ => {}
        }
        if matches!(t, "this" | "last" | "past") && matches!(next, "week" | "month" | "year") {
            let month_start = Wall::ymd(year, month, 1);
            let (a, b, w) = match (next, t) {
                ("week", "this") => (monday, None, "this week"),
                ("week", "past") => (today.add_days(-7), None, "past week"),
                ("week", _) => (monday.add_days(-7), Some(monday), "last week"),
                ("month", "this") => (month_start, None, "this month"),
                ("month", "past") => (today.add_days(-30), None, "past month"),
                ("month", _) => (month_start.add_months(-1), Some(month_start), "last month"),
                (_, "this") => (Wall::ymd(year, 1, 1), None, "this year"),
                (_, "past") => (today.add_days(-365), None, "past year"),
                _ => (Wall::ymd(year - 1, 1, 1), Some(Wall::ymd(year, 1, 1)), "last year"),
            };
            (after, before, when, dated) = (Some(a), b, Some(w.into()), true);
            i += 1;
            continue;
        }
        if matches!(t, "last" | "past") {
            if let (Ok(n @ 1..=999), Some(unit @ ("days" | "day" | "weeks" | "week"))) = (next.parse::<i64>(), tokens.get(i + 1).copied()) {
                let days = if unit.starts_with("week") { n * 7 } else { n };
                (after, when, dated) = (Some(today.add_days(-days + 1)), Some(format!("last {n} {unit}")), true);
                i += 2;
                continue;
            }
        }
        if let Some(at) = MONTHS.iter().position(|&m| m == t) {
            let m = if at < 4 { at as i64 + 1 } else { at as i64 + 2 }; // the list skips May
            let y = if m > month { year - 1 } else { year };
            let start = Wall::ymd(y, m, 1);
            (after, before, when, dated) = (Some(start), Some(start.add_months(1)), Some(capital(t)), true);
            continue;
        }
        // sizes
        if matches!(t, "big" | "large" | "biggest" | "largest") {
            (min_size, sized) = (100 << 20, true);
            continue;
        }
        if t == "huge" {
            (min_size, sized) = (1 << 30, true);
            continue;
        }
        keep.push(t); // (the little words around a filter too: they're dropped below, once it's sure there is one)
    }

    // only filter when the words clearly mean it
    let mut names: Vec<&str> = keep.into_iter().filter(|w| !is_little_word(w)).collect();
    // a singular type word ("video editor") is a name, not a filter, unless something else says filter ("photo today")
    let active = wants_downloads || dated || sized || explicit_type || alone_type || folders && !names.is_empty();
    if !active {
        return (query.to_string(), None);
    }

    names.extend(extra_terms);
    let what = if sized {
        format!("{}{}", if min_size >= 1 << 30 { "Huge" } else { "Big" }, type_name.as_ref().map(|t| format!(" {}", t.to_lowercase())).unwrap_or_else(|| " files".into()))
    } else {
        type_name.unwrap_or_else(|| "Files".into())
    };
    let mut label = [Some(what), when].into_iter().flatten().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ");
    if wants_downloads {
        label = format!("Downloads · {label}");
    }
    let filter = FileFilter { exts, folders_only: folders, after: after.map(Wall::to_unix), before: before.map(Wall::to_unix), min_size, label, downloads: wants_downloads };
    (names.join(" "), Some(filter))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Saturday 19 December 2026, 15:00.
    fn now() -> LocalTime {
        Wall::ymd(2026, 12, 19).add_secs(15 * 3600).to_local()
    }

    fn at(y: i64, m: i64, d: i64) -> i64 {
        Wall::ymd(y, m, d).to_unix()
    }

    fn filter(q: &str) -> (String, FileFilter) {
        let (terms, f) = parse(q, &now());
        (terms, f.unwrap_or_else(|| panic!("no filter for {q}")))
    }

    #[test]
    fn plain_searches_stay_plain() {
        for q in ["video editor", "word", "music", "invoice", "my files", "folder", "folders", "may", "the bog one", ""] {
            assert_eq!(parse(q, &now()), (q.to_string(), None), "{q}");
        }
    }

    #[test]
    fn types() {
        let (terms, f) = filter("pdf invoice");
        assert_eq!((terms.as_str(), f.label.as_str(), f.exts.as_ref().map(|e| e.len())), ("invoice", "PDF", Some(1)));
        assert!(f.allows("Invoice 12.PDF", false, 0) && !f.allows("invoice.docx", false, 0) && !f.allows("pdf", true, 0) && !f.allows("noext", false, 0));

        let (terms, f) = filter(".psd");
        assert_eq!((terms.as_str(), f.label.as_str()), ("", ".PSD"));
        assert!(f.allows("a.psd", false, 0));
        let (terms, f) = filter("logo ext:svg ext:.png");
        assert_eq!((terms.as_str(), f.label.as_str()), ("logo", ".SVG"));
        assert!(f.allows("a.svg", false, 0) && f.allows("a.png", false, 0) && !f.allows("a.jpg", false, 0));

        let (terms, f) = filter("folders downloads");
        assert_eq!((terms.as_str(), f.label.as_str(), f.folders_only), ("downloads", "Folders", true));
        assert!(f.allows("Downloads", true, 0) && !f.allows("downloads.txt", false, 0));

        // "screenshots": pictures whose name says screenshot
        let (terms, f) = filter("screenshots yesterday");
        assert_eq!((terms.as_str(), f.label.as_str()), ("screenshot", "Screenshots · yesterday"));
        assert_eq!((f.after, f.before), (Some(at(2026, 12, 18)), Some(at(2026, 12, 19))));
    }

    #[test]
    fn dates() {
        let (terms, f) = filter("pictures today");
        assert_eq!((terms.as_str(), f.label.as_str(), f.after, f.before), ("", "Pictures · today", Some(at(2026, 12, 19)), None));
        assert!(f.allows("a.jpg", false, at(2026, 12, 19) + 60) && !f.allows("a.jpg", false, at(2026, 12, 19) - 60));

        // a singular type joins in when something else filters
        let (terms, f) = filter("photo today");
        assert_eq!((terms.as_str(), f.label.as_str()), ("", "Photos · today"));
        let (terms, f) = filter("excel last week");
        assert_eq!((terms.as_str(), f.label.as_str()), ("", "Spreadsheets · last week"));
        assert_eq!((f.after, f.before), (Some(at(2026, 12, 7)), Some(at(2026, 12, 14)))); // Monday to Monday

        assert_eq!(filter("report this week").1.after, Some(at(2026, 12, 14)));
        assert_eq!(filter("report past week").1.after, Some(at(2026, 12, 12)));
        let f = filter("report last month").1;
        assert_eq!((f.after, f.before, f.label.as_str()), (Some(at(2026, 11, 1)), Some(at(2026, 12, 1)), "Files · last month"));
        assert_eq!(filter("this month").1.after, Some(at(2026, 12, 1)));
        let f = filter("last year").1;
        assert_eq!((f.after, f.before), (Some(at(2025, 1, 1)), Some(at(2026, 1, 1))));
        assert_eq!(filter("this year").1.after, Some(at(2026, 1, 1)));
        let (terms, f) = filter("notes last 3 days");
        assert_eq!((terms.as_str(), f.after, f.label.as_str()), ("", Some(at(2026, 12, 17)), "Notes · last 3 days"));
        assert_eq!(filter("past 2 weeks").1.after, Some(at(2026, 12, 6)));
        assert_eq!(filter("recent").1.after, Some(at(2026, 12, 12)));

        // a month: the last one that began
        let (terms, f) = filter("invoices march");
        assert_eq!((terms.as_str(), f.label.as_str(), f.after, f.before), ("invoices", "Files · March", Some(at(2026, 3, 1)), Some(at(2026, 4, 1))));
        let f = filter("invoices december").1;
        assert_eq!((f.after, f.before), (Some(at(2026, 12, 1)), Some(at(2027, 1, 1))));
        let march = Wall::ymd(2026, 3, 10).to_local();
        assert_eq!(parse("invoices june", &march).1.map(|f| f.after), Some(Some(at(2025, 6, 1))));
    }

    #[test]
    fn sizes_and_little_words() {
        let (terms, f) = filter("big videos");
        assert_eq!((terms.as_str(), f.label.as_str(), f.min_size), ("", "Big videos", 100 << 20));
        let (terms, f) = filter("huge files on my pc");
        assert_eq!((terms.as_str(), f.label.as_str(), f.min_size), ("pc", "Huge files", 1 << 30));
        let (terms, f) = filter("show all the pictures of rome");
        assert_eq!((terms.as_str(), f.label.as_str()), ("rome", "Pictures"));
    }

    #[test]
    fn downloads_and_keys() {
        let (terms, f) = filter("the pdf i downloaded yesterday");
        assert!(f.downloads && f.label == "Downloads · PDF · yesterday", "{}", f.label);
        assert_eq!(terms, "");
        let (terms, f) = filter("setup in my downloads");
        assert!(f.downloads && terms.is_empty() && f.label == "Downloads · Installers", "{terms} / {}", f.label);
        assert_ne!(filter("pictures today").1.key(), filter("pictures yesterday").1.key());
        assert_eq!(filter("pictures today").1.key(), filter("today photos").1.key());
    }
}
