//! What the browsers on this PC remember: downloads and visited pages, from the History database of Chromium
//! browsers (Brave, Chrome, Edge, Vivaldi, Chromium, Opera, Opera GX), every profile. Read from a copy (the browser
//! keeps the file open), with Windows' own SQLite (winsqlite3.dll): nothing to install. Only read when asked to.

use crate::date::{self, Wall};
use crate::num;
use crate::sqlite;
use pixo_core::log_err;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// A browser's name, whether its folder is under Roaming (else Local) app data, and the folder.
const BROWSERS: [(&str, bool, &str); 7] = [
    ("brave", false, r"BraveSoftware\Brave-Browser\User Data"),
    ("chrome", false, r"Google\Chrome\User Data"),
    ("edge", false, r"Microsoft\Edge\User Data"),
    ("vivaldi", false, r"Vivaldi\User Data"),
    ("chromium", false, r"Chromium\User Data"),
    ("opera", true, r"Opera Software\Opera Stable"),
    ("opera gx", true, r"Opera Software\Opera GX Stable"),
];

/// Microseconds from 1601 (the browsers' clock) to 1970.
const CHROME_EPOCH: i64 = 11_644_473_600_000_000;

fn root(roaming: bool, folder: &str) -> Option<PathBuf> {
    let base = std::env::var_os(if roaming { "APPDATA" } else { "LOCALAPPDATA" })?;
    Some(Path::new(&base).join(folder)).filter(|p| p.is_dir())
}

/// The History files of a browser: its own (Opera: no profiles), "Default" and every "Profile N".
fn history_files(root: &Path) -> Vec<PathBuf> {
    let mut files = vec![root.join("History")];
    for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name == "Default" || name.starts_with("Profile ") {
            files.push(e.path().join("History"));
        }
    }
    files.retain(|f| f.is_file());
    files
}

/// A copy of a History database (with its "-wal", where the newest rows wait), deleted when dropped.
struct Copy(PathBuf);

impl Copy {
    fn of(history: &Path) -> std::io::Result<Copy> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join("Pixo3");
        std::fs::create_dir_all(&dir)?;
        // copies an earlier Pixo left behind (killed, crashed, power cut) don't stay: they're the whole history
        static SWEPT: std::sync::Once = std::sync::Once::new();
        SWEPT.call_once(|| {
            let mine = format!("history-{}-", std::process::id());
            for f in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let name = f.file_name().to_string_lossy().into_owned();
                if name.starts_with("history-") && !name.starts_with(&mine) {
                    let _ = std::fs::remove_file(f.path());
                }
            }
        });
        let copy = Copy(dir.join(format!("history-{}-{}.db", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))));
        // the browser holds the file open; it shares reading, so a plain copy works
        std::fs::copy(history, &copy.0)?;
        let wal = with_suffix(history, "-wal");
        if wal.is_file() {
            std::fs::copy(wal, with_suffix(&copy.0, "-wal"))?;
        }
        Ok(copy)
    }
}

impl Drop for Copy {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let _ = std::fs::remove_file(with_suffix(&self.0, suffix));
        }
    }
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(suffix);
    s.into()
}

fn read(history: &Path, sql: &str, arg: Option<i64>) -> Result<Vec<Vec<String>>, String> {
    let copy = Copy::of(history).map_err(|e| format!("{:?}", e.kind()))?;
    sqlite::read(&copy.0, sql, arg)
}

/// The browsers' time (microseconds since 1601) as unix seconds; 0 for none.
fn from_chrome(micro: &str) -> i64 {
    micro.parse::<i64>().ok().filter(|v| *v > 0).map_or(0, |v| (v - CHROME_EPOCH).div_euclid(1_000_000))
}

fn bytes(b: f64) -> String {
    const KB: f64 = 1024.0;
    if b >= KB * KB * KB {
        date::local_decimal(format!("{} GB", num::fixed(b / (KB * KB * KB), 1, false)))
    } else if b >= KB * KB {
        date::local_decimal(format!("{} MB", num::fixed(b / (KB * KB), 1, false)))
    } else if b >= KB {
        format!("{} KB", num::fixed(b / KB, 0, false))
    } else {
        format!("{} B", num::fixed(b, 0, false))
    }
}

fn short(url: &str) -> String {
    if url.chars().count() > 90 {
        format!("{}…", url.chars().take(87).collect::<String>())
    } else {
        url.to_string()
    }
}

fn stamp(unix: i64) -> String {
    let at = Wall::from_unix(unix);
    let t = at.to_local();
    format!("{} {:02}:{:02}", at.text("ddd d MMM"), t.hour, t.minute)
}

fn has(text: &str, lower_part: &str) -> bool {
    text.to_lowercase().contains(lower_part)
}

/// What was downloaded (`kind` "downloads") or visited (anything else) in the last `days` (7 when 0; 365 at most),
/// in `browser` ("" / "any" / "all": every one), with `text` in its address, title or path; newest first, `limit`
/// lines at most (100 at the very most), ready to read. Blocks while each profile's History is copied and read:
/// 20 to 300 ms a profile. Never call it from the screen's thread.
pub fn query(browser: &str, kind: &str, text: &str, days: i32, limit: usize) -> String {
    let browser = browser.trim().to_lowercase();
    let days = if days <= 0 { 7 } else { days.min(365) } as i64;
    let since = (pixo_core::time::now_unix() - days * 86400) * 1_000_000 + CHROME_EPOCH;
    let downloads = kind == "downloads";
    let wanted = text.to_lowercase();
    let mut rows: Vec<(i64, String)> = Vec::new();
    let mut found: Vec<&str> = Vec::new();
    for (name, roaming, folder) in BROWSERS {
        if !browser.is_empty() && browser != "any" && browser != "all" && !name.starts_with(&browser) && !browser.starts_with(name) {
            continue;
        }
        let Some(root) = root(roaming, folder) else { continue };
        let files = history_files(&root);
        if !files.is_empty() {
            found.push(name);
        }
        for file in files {
            let profile = file.parent().and_then(Path::file_name).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
            let tag = if profile == "Default" || profile.is_empty() || profile.starts_with("Opera") { name.to_string() } else { format!("{name} · {profile}") };
            let read = if downloads {
                read(&file, "SELECT target_path, tab_url, start_time, total_bytes, state FROM downloads WHERE start_time > ?1 ORDER BY start_time DESC LIMIT 200", Some(since)).map(|list| {
                    for r in list {
                        let (path, url) = (&r[0], &r[1]);
                        if !wanted.is_empty() && !has(path, &wanted) && !has(url, &wanted) {
                            continue;
                        }
                        let at = from_chrome(&r[2]);
                        let state = match r[4].as_str() {
                            "2" => " (cancelled)",
                            "4" => " (interrupted)",
                            _ => "",
                        };
                        let still = !path.is_empty() && Path::new(path).is_file();
                        let file_name = path.rsplit('\\').next().unwrap_or_default();
                        let size = bytes(r[3].parse::<i64>().unwrap_or(0) as f64);
                        let place = if still { path.clone() } else { format!("(file no longer there) {path}") };
                        rows.push((at, format!("{} · {tag} · {file_name} · {size}{state} · {place} · from {}", stamp(at), short(url))));
                    }
                })
            } else {
                read(&file, "SELECT u.url, u.title, v.visit_time FROM visits v JOIN urls u ON u.id = v.url WHERE v.visit_time > ?1 ORDER BY v.visit_time DESC LIMIT 800", Some(since)).map(|list| {
                    let mut seen = HashSet::new();
                    for r in list {
                        let (url, title) = (&r[0], &r[1]);
                        if !wanted.is_empty() && !has(url, &wanted) && !has(title, &wanted) || !seen.insert(url.clone()) {
                            continue;
                        }
                        let at = from_chrome(&r[2]);
                        rows.push((at, format!("{} · {tag} · {} · {url}", stamp(at), if title.is_empty() { "(no title)" } else { title })));
                    }
                })
            };
            if let Err(e) = read {
                rows.push((i64::MIN, format!("({name}: couldn't read its history: {e})")));
            }
        }
    }
    if found.is_empty() {
        return if matches!(browser.as_str(), "" | "any" | "all") { "No Chromium browser history found on this PC (Brave, Chrome, Edge, Vivaldi, Opera).".to_string() } else { format!("No history found for “{browser}” on this PC.") };
    }
    if rows.is_empty() {
        let matching = if text.is_empty() { String::new() } else { format!(" matching “{text}”") };
        return format!("Nothing {}{matching} in the last {days} day{} ({}).", if downloads { "downloaded" } else { "visited" }, if days == 1 { "" } else { "s" }, found.join(", "));
    }
    rows.sort_by(|a, b| b.0.cmp(&a.0));
    let lines: Vec<String> = rows.into_iter().take(limit.clamp(1, 100)).map(|r| r.1).collect();
    format!("{}, last {days} days, newest first ({}):\n{}", if downloads { "Downloads" } else { "Visits" }, found.join(", "), lines.join("\n"))
}

/// The address of each page title (the page last visited with that title, in the last `days`; 14 is usual), from
/// the browsers' history: for a tab seen by its title that now has to be opened again. Keyed by the titles as
/// given (trimmed; capitals don't matter in the match). Only read when asked. Blocks like `query`.
pub fn urls_for(titles: &[&str], days: i64) -> HashMap<String, String> {
    let want: HashMap<String, &str> = titles.iter().map(|t| t.trim()).filter(|t| t.chars().count() > 1).map(|t| (t.to_lowercase(), t)).collect();
    let mut found: HashMap<String, (String, i64)> = HashMap::new();
    if want.is_empty() {
        return HashMap::new();
    }
    let since = (pixo_core::time::now_unix() - days * 86400) * 1_000_000 + CHROME_EPOCH;
    for (_, roaming, folder) in BROWSERS {
        let Some(root) = root(roaming, folder) else { continue };
        for file in history_files(&root) {
            let Ok(list) = read(&file, "SELECT url, title, last_visit_time FROM urls WHERE last_visit_time > ?1 ORDER BY last_visit_time DESC LIMIT 3000", Some(since)) else { continue };
            for r in list {
                let Some(title) = want.get(&r[1].trim().to_lowercase()).filter(|_| r[0].starts_with("http")) else { continue };
                let at = from_chrome(&r[2]);
                if found.get(*title).is_none_or(|was| at > was.1) {
                    found.insert(title.to_string(), (r[0].clone(), at));
                }
            }
        }
    }
    found.into_iter().map(|(title, (url, _))| (title, url)).collect()
}

/// A download in progress, as its browser knows it: the full size (0 or less: not known yet), where it will be
/// saved, and where it comes from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DownloadInfo {
    pub total: i64,
    pub target: Option<String>,
    pub url: Option<String>,
}

/// The real size of each download in progress in any Chromium browser, by the partial file's full path in lower
/// case. A ".crdownload" file only says how much has arrived; the browsers write the total into their History
/// database as soon as the download starts. Only profiles that wrote to their history in the last six hours are
/// read (a download in progress always does). Blocks like `query`: never call it from the screen's thread.
pub fn in_progress() -> HashMap<String, DownloadInfo> {
    let mut result = HashMap::new();
    for (_, roaming, folder) in BROWSERS {
        let Some(root) = root(roaming, folder) else { continue };
        let mut candidates = vec![root.join("History")]; // Opera keeps it at the root
        candidates.extend(std::fs::read_dir(&root).into_iter().flatten().flatten().map(|e| e.path().join("History")));
        for history in candidates.into_iter().filter(|h| recent(h)) {
            // state 0 = in progress
            match read(&history, "SELECT current_path, target_path, total_bytes, tab_url FROM downloads WHERE state = 0", None) {
                Ok(rows) => {
                    for r in rows.into_iter().filter(|r| !r[0].is_empty()) {
                        let some = |s: &String| (!s.is_empty()).then(|| s.clone());
                        result.insert(r[0].to_lowercase(), DownloadInfo { total: r[2].parse().unwrap_or(0), target: some(&r[1]), url: some(&r[3]) });
                    }
                }
                Err(e) => log_err!("browser downloads: {e}"),
            }
        }
    }
    result
}

fn recent(history: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(history) else { return false };
    let age = meta.modified().ok().and_then(|t| t.elapsed().ok());
    meta.is_file() && meta.len() < 300_000_000 && age.is_some_and(|a| a.as_secs() < 6 * 3600)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_things() {
        assert_eq!(from_chrome("13350000000000000"), 13_350_000_000 - 11_644_473_600);
        assert_eq!((from_chrome("0"), from_chrome(""), from_chrome("x")), (0, 0, 0));
        assert_eq!((bytes(0.0), bytes(1023.0), bytes(1536.0), bytes(5.0 * 1024.0 * 1024.0)), ("0 B".into(), "1023 B".into(), "2 KB".into(), "5 MB".into()));
        assert!(bytes(1.5 * 1024.0 * 1024.0 * 1024.0).starts_with('1') && bytes(1.5 * 1024.0 * 1024.0 * 1024.0).ends_with("5 GB"));
        let long = "x".repeat(100);
        assert_eq!((short(&long).chars().count(), short("https://a.b/")), (88, "https://a.b/".to_string()));
        assert_eq!(with_suffix(Path::new("C:\\a\\History"), "-wal"), PathBuf::from("C:\\a\\History-wal"));
        assert_eq!(query("netscape", "visits", "", 7, 40), "No history found for “netscape” on this PC.");
        assert!(urls_for(&[" ", "x"], 14).is_empty());
    }

    /// Reads this PC's browsers. Counts and times only.
    #[test]
    #[ignore]
    fn probe_reads_browsers() {
        let browsers = BROWSERS.iter().filter_map(|b| root(b.1, b.2)).map(|r| history_files(&r).len()).collect::<Vec<_>>();
        println!("browser history: {} browsers with {} profiles in all", browsers.len(), browsers.iter().sum::<usize>());
        for kind in ["visits", "downloads"] {
            let t = std::time::Instant::now();
            let out = query("", kind, "", 30, 100);
            let failed = out.lines().filter(|l| l.contains("couldn't read")).count();
            println!("browser {kind}, 30 days: {} lines ({failed} unreadable), {} ms", out.lines().count().saturating_sub(1), t.elapsed().as_millis());
        }
        let t = std::time::Instant::now();
        let n = in_progress().len();
        println!("browser downloads in progress: {n}, {} ms", t.elapsed().as_millis());
        let t = std::time::Instant::now();
        let n = urls_for(&["Google", "YouTube", "New Tab"], 14).len();
        println!("browser urls for 3 common titles: {n} found, {} ms", t.elapsed().as_millis());
        let left = std::fs::read_dir(std::env::temp_dir().join("Pixo3")).map_or(0, |d| d.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(&format!("history-{}-", std::process::id()))).count());
        assert_eq!(left, 0, "copies are deleted");
    }
}
