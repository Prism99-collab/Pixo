//! Files anywhere on the PC, from the index Windows already keeps (the one File Explorer's search box uses): by
//! name, and by the words inside documents. Nothing is scanned here; Windows has done the work. Asked on a thread of
//! its own, a moment after you stop typing, and only the newest question is answered. If indexing is off on this PC
//! the search simply keeps to what it knew before.

use crate::date::wide;
use crate::rx;
use crate::shell;
use pixo_core::{log, Wake};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use windows::core::{BSTR, GUID, PCWSTR};
use windows::Win32::System::Com::{CLSIDFromProgID, CoCreateInstance, IDispatch, CLSCTX_INPROC_SERVER, DISPATCH_FLAGS, DISPATCH_METHOD, DISPATCH_PROPERTYGET, DISPPARAMS};
use windows::Win32::System::Variant::{VariantChangeType, VARIANT, VAR_CHANGE_FLAGS, VT_BOOL, VT_BSTR, VT_DATE, VT_DISPATCH, VT_I8};

/// A file Windows' index found. `modified`: unix seconds (0 when Windows didn't say). `by_content`: found by the
/// words inside it, not by its name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Item {
    pub path: String,
    pub name: String,
    pub folder: bool,
    pub modified: i64,
    pub size: u64,
    pub by_content: bool,
}

#[derive(Default)]
struct Shared {
    /// The question not answered yet, and its number (a newer one replaces it).
    pending: Option<String>,
    asked: u64,
    stop: bool,
    /// The last answer: the question, and what was found.
    answer: (String, Arc<Vec<Item>>),
    worker: bool,
}

struct Inner {
    shared: Mutex<Shared>,
    wake_worker: Condvar,
    dead: AtomicBool,
    inside: AtomicBool,
    names_too: AtomicBool,
    wake: Wake,
}

fn lock(m: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct WindowsSearch {
    inner: Arc<Inner>,
}

impl WindowsSearch {
    /// Nothing happens until the first `query`. `wake` is called, from the search's own thread, each time an answer
    /// is ready for `results`. Instant.
    pub fn new(wake: Wake) -> WindowsSearch {
        WindowsSearch { inner: Arc::new(Inner { shared: Mutex::default(), wake_worker: Condvar::new(), dead: AtomicBool::new(false), inside: AtomicBool::new(true), names_too: AtomicBool::new(true), wake }) }
    }

    /// False once Windows Search turned out to be off or missing on this PC (for the rest of the session). Instant.
    pub fn available(&self) -> bool {
        !self.inner.dead.load(Ordering::Relaxed)
    }

    /// Also look for the words inside documents (not only in file names). On at first. Instant.
    pub fn set_inside(&self, on: bool) {
        self.inner.inside.store(on, Ordering::Relaxed);
    }

    /// Also look by name (off once the notch's own list of names is ready: it's faster and covers every drive).
    /// On at first. Instant.
    pub fn set_names_too(&self, on: bool) {
        self.inner.names_too.store(on, Ordering::Relaxed);
    }

    /// Ask (replacing any question not answered yet). Instant: the answer comes 0.11 s after the typing pauses,
    /// plus Windows' own time (10 to 200 ms), on a thread that otherwise sleeps.
    pub fn query(&self, query: &str) {
        if !self.available() {
            return;
        }
        let mut s = lock(&self.inner.shared);
        s.pending = Some(query.to_string());
        s.asked += 1;
        if !s.worker {
            let inner = self.inner.clone();
            s.worker = std::thread::Builder::new().name("Windows Search".into()).spawn(move || work(&inner)).is_ok();
        }
        drop(s);
        self.inner.wake_worker.notify_one();
    }

    /// The last answer: the question it was for, and what was found. Instant (a counted pointer).
    pub fn results(&self) -> (String, Arc<Vec<Item>>) {
        lock(&self.inner.shared).answer.clone()
    }
}

impl Drop for WindowsSearch {
    fn drop(&mut self) {
        lock(&self.inner.shared).stop = true;
        self.inner.wake_worker.notify_one();
    }
}

fn work(inner: &Inner) {
    shell::thread_priority(-1);
    let _com = shell::Com::sta();
    let mut conn: Option<Disp> = None;
    let mut failures = 0;
    while !inner.dead.load(Ordering::Relaxed) {
        let mut s = lock(&inner.shared);
        while s.pending.is_none() && !s.stop {
            s = inner.wake_worker.wait(s).unwrap_or_else(PoisonError::into_inner);
        }
        if s.stop {
            return;
        }
        // wait for a short pause in the typing: one question per pause, not one per key
        let mut number = s.asked;
        loop {
            drop(s);
            std::thread::sleep(Duration::from_millis(110));
            s = lock(&inner.shared);
            if s.asked == number || s.stop {
                break;
            }
            number = s.asked;
        }
        let Some(q) = s.pending.take() else { continue };
        drop(s);
        match ask(inner, &mut conn, &q) {
            Ok(found) => {
                failures = 0;
                let mut s = lock(&inner.shared);
                // (else: something newer was asked meanwhile)
                if s.pending.is_none() && !s.stop {
                    s.answer = (q, Arc::new(found));
                    drop(s);
                    (inner.wake)();
                }
            }
            Err(e) => {
                conn = None;
                failures += 1;
                if failures >= 3 {
                    inner.dead.store(true, Ordering::Relaxed);
                    log!("windows search off for this session: {:#x}", e.code().0);
                }
            }
        }
    }
}

/// The words of a question Windows' index can be asked for: five at most, lower case.
fn words(query: &str) -> Vec<String> {
    let lower = query.to_lowercase();
    rx::find_all(&lower, r"[\p{L}\p{N}][\p{L}\p{N}._+-]*").into_iter().map(|w| w.trim_matches(['.', '-', '_']).to_string()).filter(|w| !w.is_empty()).take(5).collect()
}

fn esc(w: &str) -> String {
    w.chars().filter(|c| c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | '+')).collect()
}

/// Places people never mean: app data, caches, code dependencies, the Recycle Bin.
const SKIP: &str = concat!(
    "System.ItemUrl NOT LIKE '%/AppData/%' AND System.ItemUrl NOT LIKE '%/node_modules/%' ",
    "AND System.ItemUrl NOT LIKE '%/.git/%' AND System.ItemUrl NOT LIKE '%$Recycle.Bin%' ",
    "AND System.ItemUrl NOT LIKE '%/.%' ", // hidden tool folders: .cargo, .vscode…
    "AND System.ItemUrl NOT LIKE '%/obj/%' AND System.ItemUrl NOT LIKE '%/bin/Debug/%' AND System.ItemUrl NOT LIKE '%/bin/Release/%'"
);

const COLUMNS: &str = "System.ItemUrl, System.ItemNameDisplay, System.ItemType, System.DateModified, System.Size";

/// By name: every word starts a word of the file's name.
fn sql_by_name(words: &[String]) -> String {
    let by_name: Vec<String> = words.iter().map(|w| format!("CONTAINS(System.FileName, '\"{}*\"')", esc(w))).collect();
    format!("SELECT TOP 24 {COLUMNS} FROM SystemIndex WHERE SCOPE='file:' AND {} AND {SKIP} ORDER BY System.DateModified DESC", by_name.join(" AND "))
}

/// By what's inside: the documents that best fit (not code or data files).
fn sql_inside(words: &[String]) -> String {
    let inside: Vec<String> = words.iter().map(|w| format!("\"{}*\"", esc(w))).collect();
    format!("SELECT TOP 10 {COLUMNS} FROM SystemIndex WHERE SCOPE='file:' AND CONTAINS(*, '{}') AND System.Kind = 'document' AND System.ItemType <> 'Directory' AND {SKIP} ORDER BY System.Search.Rank DESC", inside.join(" AND "))
}

fn ask(inner: &Inner, conn: &mut Option<Disp>, query: &str) -> windows::core::Result<Vec<Item>> {
    let words = words(query);
    if words.is_empty() {
        return Ok(Vec::new());
    }
    if conn.is_none() {
        let opened = Disp::create("ADODB.Connection").and_then(|c| c.call("Open", &mut [VARIANT::from("Provider=Search.CollatorDSO;Extended Properties='Application=Windows';")]).map(|_| c));
        match opened {
            Ok(c) => *conn = Some(c),
            Err(e) => {
                // the Windows Search service is off or missing on this PC
                inner.dead.store(true, Ordering::Relaxed);
                log!("windows search unavailable: {:#x}", e.code().0);
                return Ok(Vec::new());
            }
        }
    }
    let Some(conn) = conn.as_ref() else { return Ok(Vec::new()) };
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    if inner.names_too.load(Ordering::Relaxed) {
        read(conn, &sql_by_name(&words), false, &mut found, &mut seen)?;
    }
    // by what's inside, for three letters or more
    if inner.inside.load(Ordering::Relaxed) && words.iter().map(|w| w.chars().count()).sum::<usize>() >= 3 && found.len() < 20 {
        read(conn, &sql_inside(&words), true, &mut found, &mut seen)?;
    }
    Ok(found)
}

fn read(conn: &Disp, sql: &str, by_content: bool, into: &mut Vec<Item>, seen: &mut HashSet<String>) -> windows::core::Result<()> {
    let rs = conn.call("Execute", &mut [VARIANT::from(sql)])?.object()?;
    let rows = (|| {
        while !rs.get("EOF")?.truth() {
            let fields = rs.get("Fields")?.object()?;
            let value = |i: i32| fields.call("Item", &mut [VARIANT::from(i)])?.object()?.get("Value");
            if let Some(path) = from_url(&value(0)?.text()).filter(|p| !p.is_empty() && seen.insert(p.to_lowercase())) {
                // the real name, with its extension
                let name = path.trim_end_matches('\\').rsplit('\\').next().filter(|n| !n.is_empty()).unwrap_or(&path).to_string();
                into.push(Item { name, folder: value(2)?.text() == "Directory", modified: value(3)?.unix_time(), size: value(4).map(|v| v.number()).unwrap_or(0).max(0) as u64, by_content, path });
            }
            rs.call("MoveNext", &mut [])?;
        }
        Ok(())
    })();
    let _ = rs.call("Close", &mut []);
    rows
}

/// "file:C:/Users/…" to a real path (the display path is translated, C:\Usuarios\…, and can't be opened).
fn from_url(url: &str) -> Option<String> {
    if !url.get(..5)?.eq_ignore_ascii_case("file:") {
        return None;
    }
    let p = unescape(&url[5..]).trim_start_matches('/').replace('/', "\\");
    if p.as_bytes().get(1) == Some(&b':') {
        return Some(p); // C:\…
    }
    url[5..].starts_with("//").then(|| format!("\\\\{p}")) // a network share
}

/// "%20" back to the space it stands for.
pub(crate) fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())).flatten();
        match hex {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ───────────────────────────── a scripting object, asked by name ─────────────────────────────

struct Disp(IDispatch);

impl Disp {
    fn create(prog_id: &str) -> windows::core::Result<Disp> {
        let name = wide(prog_id);
        // SAFETY: the name is null-terminated; COM is initialised on this thread by the caller.
        unsafe {
            let class = CLSIDFromProgID(PCWSTR(name.as_ptr()))?;
            Ok(Disp(CoCreateInstance(&class, None, CLSCTX_INPROC_SERVER)?))
        }
    }

    fn invoke(&self, name: &str, flags: DISPATCH_FLAGS, args: &mut [VARIANT]) -> windows::core::Result<VARIANT> {
        let wname = wide(name);
        let names = [PCWSTR(wname.as_ptr())];
        let mut id = 0i32;
        args.reverse(); // (arguments go in last first)
        let params = DISPPARAMS { rgvarg: args.as_mut_ptr(), cArgs: args.len() as u32, ..Default::default() };
        let mut result = VARIANT::default();
        // SAFETY: every pointer is to a local that outlives the two calls; `args` are owned VARIANTs.
        unsafe {
            self.0.GetIDsOfNames(&GUID::zeroed(), names.as_ptr(), 1, 0x0400, &mut id)?;
            self.0.Invoke(id, &GUID::zeroed(), 0x0400, flags, &params, Some(&mut result), None, None)?;
        }
        Ok(result)
    }

    fn get(&self, name: &str) -> windows::core::Result<VARIANT> {
        self.invoke(name, DISPATCH_PROPERTYGET, &mut [])
    }

    fn call(&self, name: &str, args: &mut [VARIANT]) -> windows::core::Result<VARIANT> {
        self.invoke(name, DISPATCH_METHOD | DISPATCH_PROPERTYGET, args)
    }
}

trait Value {
    fn changed_to(&self, vt: windows::Win32::System::Variant::VARENUM) -> Option<VARIANT>;
    fn object(&self) -> windows::core::Result<Disp>;
    fn truth(&self) -> bool;
    fn text(&self) -> String;
    fn number(&self) -> i64;
    fn unix_time(&self) -> i64;
}

impl Value for VARIANT {
    fn changed_to(&self, vt: windows::Win32::System::Variant::VARENUM) -> Option<VARIANT> {
        if self.vt() != vt && (self.is_empty() || self.vt().0 == 1) {
            return None; // (empty or null: nothing to read)
        }
        let mut out = VARIANT::default();
        // SAFETY: two valid VARIANTs; the copy owns what it holds and frees it on drop.
        unsafe { VariantChangeType(&mut out, self, VAR_CHANGE_FLAGS(0), vt) }.ok().map(|_| out)
    }

    fn object(&self) -> windows::core::Result<Disp> {
        let v = self.changed_to(VT_DISPATCH).ok_or_else(|| windows::core::Error::from_hresult(windows::core::HRESULT(0x8000_4002u32 as i32)))?;
        // SAFETY: the type was just made VT_DISPATCH, so this is the field in use; the clone takes its own reference.
        unsafe { (*v.Anonymous.Anonymous.Anonymous.pdispVal).clone() }.map(Disp).ok_or_else(|| windows::core::Error::from_hresult(windows::core::HRESULT(0x8000_4003u32 as i32)))
    }

    fn truth(&self) -> bool {
        // SAFETY: the field read is the one its type says.
        self.changed_to(VT_BOOL).is_none_or(|v| unsafe { v.Anonymous.Anonymous.Anonymous.boolVal }.as_bool())
    }

    fn text(&self) -> String {
        // SAFETY: as above.
        self.changed_to(VT_BSTR).map(|v| unsafe { BSTR::clone(&v.Anonymous.Anonymous.Anonymous.bstrVal) }.to_string()).unwrap_or_default()
    }

    fn number(&self) -> i64 {
        // SAFETY: as above.
        self.changed_to(VT_I8).map_or(0, |v| unsafe { v.Anonymous.Anonymous.Anonymous.llVal })
    }

    /// (a date as scripts count it: days since 30 December 1899; Windows' index keeps them in world time)
    fn unix_time(&self) -> i64 {
        // SAFETY: as above.
        self.changed_to(VT_DATE).map_or(0, |v| ((unsafe { v.Anonymous.Anonymous.Anonymous.date } - 25569.0) * 86400.0).round() as i64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_and_questions() {
        assert_eq!(words("Rapport_final.PDF  2026 — été"), ["rapport_final.pdf", "2026", "été"]);
        assert_eq!(words("-a. b c d e f"), ["a", "b", "c", "d", "e"]);
        assert!(words("—  …").is_empty());
        assert_eq!(esc("a'b\"c;d.e-f_g+h é"), "abcd.e-f_g+hé");
        let sql = sql_by_name(&["it's".into(), "c++".into()]);
        assert!(sql.starts_with("SELECT TOP 24 System.ItemUrl,") && sql.contains("CONTAINS(System.FileName, '\"its*\"') AND CONTAINS(System.FileName, '\"c++*\"') AND System.ItemUrl NOT LIKE '%/AppData/%'") && sql.ends_with("ORDER BY System.DateModified DESC"));
        let sql = sql_inside(&["tax".into(), "2026".into()]);
        assert!(sql.contains("CONTAINS(*, '\"tax*\" AND \"2026*\"') AND System.Kind = 'document'") && sql.ends_with("ORDER BY System.Search.Rank DESC"));
    }

    #[test]
    fn addresses_to_paths() {
        assert_eq!(from_url("file:C:/Users/me/My%20Docs/%C3%A9t%C3%A9.txt").as_deref(), Some("C:\\Users\\me\\My Docs\\été.txt"));
        assert_eq!(from_url("FILE:///D:/a/b").as_deref(), Some("D:\\a\\b"));
        assert_eq!(from_url("file://server/share/a.txt").as_deref(), Some("\\\\server\\share\\a.txt"));
        assert_eq!((from_url("file:relative/x"), from_url("mapi://x"), from_url("")), (None, None, None));
        assert_eq!(unescape("100%"), "100%");
    }

    /// Asks Windows' index on this PC. Counts and times only.
    #[test]
    #[ignore]
    fn probe_asks_windows() {
        let (tx, rx) = std::sync::mpsc::channel();
        let search = WindowsSearch::new(Arc::new(move || {
            let _ = tx.send(());
        }));
        for q in ["re", "report", "the plan", "zzzzqqqq"] {
            let t = std::time::Instant::now();
            search.query("x");
            search.query(q); // (the newer question wins)
            match rx.recv_timeout(Duration::from_secs(20)) {
                Ok(()) => {
                    let (asked, items) = search.results();
                    assert_eq!(asked, q);
                    println!("windows search ({} letters): {} found ({} by what's inside, {} folders), {} ms", q.len(), items.len(), items.iter().filter(|i| i.by_content).count(), items.iter().filter(|i| i.folder).count(), t.elapsed().as_millis());
                    assert!(items.iter().all(|i| !i.name.is_empty() && i.path.len() > 2));
                }
                Err(_) => println!("windows search: no answer (available: {})", search.available()),
            }
        }
        println!("windows search available: {}", search.available());
    }
}
