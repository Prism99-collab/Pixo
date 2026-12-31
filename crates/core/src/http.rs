//! HTTP through Windows' own client (WinHTTP): the system proxy, Windows' TLS and certificates, gzip undone by
//! Windows, redirects followed. Everything here blocks: call it from a worker thread.

use std::ffi::c_void;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use windows::core::{w, Error, PCWSTR, PWSTR};
use windows::Win32::Networking::WinHttp::*;

const DEFAULT_TIMEOUT_MS: u32 = 30_000;

#[derive(Clone, Default)]
pub struct Request {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// For each step (finding the server, connecting, sending, waiting for the answer, each piece of the body), not
    /// for the whole exchange: a long stream never times out while it keeps coming. 0: wait for ever.
    pub timeout_ms: u32,
}

impl Request {
    pub fn get(url: &str) -> Self {
        Request { method: "GET".into(), url: url.into(), headers: Vec::new(), body: Vec::new(), timeout_ms: DEFAULT_TIMEOUT_MS }
    }

    pub fn post(url: &str, body: Vec<u8>) -> Self {
        Request { method: "POST".into(), body, ..Self::get(url) }
    }

    pub fn header(mut self, k: &str, v: &str) -> Self {
        self.headers.push((k.into(), v.into()));
        self
    }

    pub fn timeout(mut self, ms: u32) -> Self {
        self.timeout_ms = ms;
        self
    }

    /// Sets the body to `v` and `Content-Type: application/json`.
    pub fn json(mut self, v: &serde_json::Value) -> Self {
        self.body = v.to_string().into_bytes();
        self.header("Content-Type", "application/json")
    }
}

#[derive(Clone, Debug, Default)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    /// 200 to 299.
    pub fn ok(&self) -> bool {
        (200..300).contains(&self.status)
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn json<T: serde::de::DeserializeOwned>(&self) -> Result<T, String> {
        serde_json::from_slice(&self.body).map_err(|e| e.to_string())
    }

    /// A header's value, whatever the case of its name (the first one when it's repeated).
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// Sends and waits for the whole answer. An answer with an error status (404, 500…) is still `Ok`: see `Response::ok`.
pub fn send(req: &Request) -> Result<Response, String> {
    send_limited(req, 128 << 20)
}

/// Limit actual decoded bytes, including when the server omits Content-Length.
pub fn send_limited(req: &Request, max_bytes: usize) -> Result<Response, String> {
    let mut body = Vec::new();
    let mut overflow = false;
    let decompress = !req.headers.iter().any(|(k,v)| k.eq_ignore_ascii_case("Accept-Encoding") && v.eq_ignore_ascii_case("identity"));
    let mut res = run(req, decompress, &mut |_, chunk| {
        if chunk.len() > max_bytes.saturating_sub(body.len()) || body.try_reserve(chunk.len()).is_err() {
            overflow = true;
            return false;
        }
        body.extend_from_slice(chunk);
        true
    })?;
    if overflow { return Err("response too large".into()); }
    res.body = body;
    Ok(res)
}

/// Streams the body: `on_chunk` gets each piece as it arrives; return false to stop early. The returned Response has
/// status+headers and an empty body.
pub fn send_stream(req: &Request, on_chunk: &mut dyn FnMut(&[u8]) -> bool) -> Result<Response, String> {
    run(req, true, &mut |_, chunk| on_chunk(chunk))
}

pub fn get(url: &str) -> Result<Response, String> {
    send(&Request::get(url))
}

/// The body of a GET as text; an error status is an `Err` ("HTTP 404").
pub fn get_text(url: &str) -> Result<String, String> {
    let res = get(url)?;
    if res.ok() {
        Ok(res.text())
    } else {
        Err(format!("HTTP {}", res.status))
    }
}

/// Download to a private sibling file then rename. Only clean up a file we created.
pub fn download(url: &str, dest: &Path, progress: &mut dyn FnMut(u64, Option<u64>) -> bool) -> Result<(), String> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let part = crate::store::with_suffix(dest, &format!(".{}.{}.part", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    if let Some(dir) = dest.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let mut file = File::create_new(&part).map_err(|e| format!("{}: {e}", part.display()))?;
    let (mut done, mut total, mut stopped) = (0u64, None, None::<String>);
    // (asked for as it is, not gzipped: the length the server announces is then the file's)
    let result = run(&Request::get(url), false, &mut |head, chunk| {
        if !head.ok() {
            return false;
        }
        if done == 0 {
            total = head.header("content-length").and_then(|v| v.trim().parse::<u64>().ok());
        }
        if let Err(e) = file.write_all(chunk) {
            stopped = Some(e.to_string());
        }
        done += chunk.len() as u64;
        if stopped.is_none() && !progress(done, total) {
            stopped = Some("cancelled".into());
        }
        stopped.is_none()
    });
    let outcome = match result {
        Err(e) => Err(e),
        Ok(res) if !res.ok() => Err(format!("HTTP {}", res.status)),
        Ok(_) if stopped.is_some() => Err(stopped.unwrap_or_default()),
        Ok(res) if res.header("content-length").and_then(|v| v.trim().parse::<u64>().ok()).is_some_and(|n| n != done) => Err("the download stopped before the end".into()),
        Ok(_) => file.sync_all().map_err(|e| format!("{}: {e}", dest.display())),
    };
    drop(file);
    let outcome = outcome.and_then(|()| fs::rename(&part, dest).map_err(|e| format!("{}: {e}", dest.display())));
    if outcome.is_err() {
        let _ = fs::remove_file(&part);
    }
    outcome
}

/// Percent-encodes everything but letters, digits and `-._~` (a value for a query string or a path segment).
pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(char::from(b"0123456789ABCDEF"[(b >> 4) as usize]));
            out.push(char::from(b"0123456789ABCDEF"[(b & 15) as usize]));
        }
    }
    out
}

// ───────────────────────────── WinHTTP ─────────────────────────────

/// A connection or request handle, closed when dropped.
struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void, what: &str) -> Result<Self, String> {
        if raw.is_null() {
            Err(fail(what, &Error::from_win32()))
        } else {
            Ok(Handle(raw))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = WinHttpCloseHandle(self.0);
        }
    }
}

/// The one session every request shares (its connections are reused); it lives as long as Pixo.
fn session() -> Result<*mut c_void, String> {
    static SESSION: AtomicUsize = AtomicUsize::new(0);
    let current = SESSION.load(Ordering::Acquire);
    if current != 0 {
        return Ok(current as *mut c_void);
    }
    let opened = unsafe { WinHttpOpen(w!("Pixo/3.0"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0) };
    if opened.is_null() {
        return Err(fail("WinHttpOpen", &Error::from_win32()));
    }
    // (HTTP/2 is left off on purpose: with it on, WinHTTP ignores the receive time-outs, and a server that goes
    // quiet would hold a worker thread for ever. Checked on Windows 11 26300.)
    match SESSION.compare_exchange(0, opened as usize, Ordering::AcqRel, Ordering::Acquire) {
        Ok(_) => Ok(opened),
        Err(theirs) => {
            // another thread opened one at the same moment: use theirs
            unsafe {
                let _ = WinHttpCloseHandle(opened);
            }
            Ok(theirs as *mut c_void)
        }
    }
}

fn fail(what: &str, e: &Error) -> String {
    let code = e.code().0 as u32 & 0xFFFF;
    let why = match code {
        ERROR_WINHTTP_TIMEOUT => "timed out",
        ERROR_WINHTTP_NAME_NOT_RESOLVED => "server not found",
        ERROR_WINHTTP_CANNOT_CONNECT => "couldn't connect",
        ERROR_WINHTTP_CONNECTION_ERROR => "connection lost",
        ERROR_WINHTTP_SECURE_FAILURE => "secure connection refused",
        ERROR_WINHTTP_INVALID_URL | ERROR_WINHTTP_UNRECOGNIZED_SCHEME => "not a web address",
        _ => "failed",
    };
    format!("{why} ({what} {code})")
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// "Name: value" lines after the status line.
fn parse_headers(raw: &str) -> Vec<(String, String)> {
    raw.lines().skip(1).filter_map(|line| line.split_once(':')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect()
}

/// One exchange. `on_chunk(head, piece)` gets the body as it arrives (`head`: status and headers) and stops it by
/// returning false.
fn run(req: &Request, decompress: bool, on_chunk: &mut dyn FnMut(&Response, &[u8]) -> bool) -> Result<Response, String> {
    // the address, taken apart by Windows
    let url = wide(req.url.trim());
    let url = &url[..url.len() - 1]; // (its length is passed, the 0 after it stays for safety)
    if url.is_empty() {
        return Err("not a web address (empty)".into());
    }
    let mut host = [0u16; 256];
    let mut path = vec![0u16; url.len() + 1];
    let mut extra = vec![0u16; url.len() + 1];
    let mut parts = URL_COMPONENTS {
        dwStructSize: std::mem::size_of::<URL_COMPONENTS>() as u32,
        lpszHostName: PWSTR(host.as_mut_ptr()),
        dwHostNameLength: host.len() as u32,
        lpszUrlPath: PWSTR(path.as_mut_ptr()),
        dwUrlPathLength: path.len() as u32,
        lpszExtraInfo: PWSTR(extra.as_mut_ptr()),
        dwExtraInfoLength: extra.len() as u32,
        ..Default::default()
    };
    unsafe { WinHttpCrackUrl(url, 0, &mut parts) }.map_err(|e| fail("address", &e))?;
    let secure = parts.nScheme == WINHTTP_INTERNET_SCHEME_HTTPS;
    if !secure && parts.nScheme != WINHTTP_INTERNET_SCHEME_HTTP {
        return Err("not a web address (http or https only)".into());
    }
    let private = req.headers.iter().any(|(name, _)| {
        ["x-webapi-key", "x-goog-api-key", "x-api-key", "authorization", "cookie"]
            .iter().any(|key| name.trim().eq_ignore_ascii_case(key))
    });
    if private && !secure { return Err("Credentials require HTTPS".into()); }
    let mut object: Vec<u16> = path[..parts.dwUrlPathLength as usize].to_vec();
    object.extend(extra[..parts.dwExtraInfoLength as usize].iter().take_while(|&&c| c != u16::from(b'#')));
    object.push(0);

    let connection = Handle::new(unsafe { WinHttpConnect(session()?, PCWSTR(host.as_ptr()), parts.nPort, 0) }, "WinHttpConnect")?;
    let verb = wide(if req.method.is_empty() { "GET" } else { &req.method });
    let flags = if secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
    let request = Handle::new(
        unsafe { WinHttpOpenRequest(connection.0, PCWSTR(verb.as_ptr()), PCWSTR(object.as_ptr()), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), flags) },
        "WinHttpOpenRequest",
    )?;

    unsafe {
        // Keep credentials on the original HTTPS request.
        if private {
            WinHttpSetOption(Some(request.0), WINHTTP_OPTION_DISABLE_FEATURE, Some(&WINHTTP_DISABLE_REDIRECTS.to_ne_bytes()))
                .map_err(|e| fail("redirect policy", &e))?;
        }
        if decompress {
            let _ = WinHttpSetOption(Some(request.0), WINHTTP_OPTION_DECOMPRESSION, Some(&(WINHTTP_DECOMPRESSION_FLAG_GZIP | WINHTTP_DECOMPRESSION_FLAG_DEFLATE).to_ne_bytes()));
        }
        let ms = req.timeout_ms.min(i32::MAX as u32) as i32;
        let _ = WinHttpSetTimeouts(request.0, ms, ms, ms, ms);
        // (the wait for the answer's first line has its own clock, 90 s unless told)
        let wait = if req.timeout_ms == 0 { u32::MAX } else { req.timeout_ms };
        let _ = WinHttpSetOption(Some(request.0), WINHTTP_OPTION_RECEIVE_RESPONSE_TIMEOUT, Some(&wait.to_ne_bytes()));
    }

    let mut lines = String::new();
    for (k, v) in &req.headers {
        // (a line break inside a header would start another header)
        let clean = |s: &str| s.replace(['\r', '\n'], " ").trim().to_string();
        if !clean(k).is_empty() {
            lines += &format!("{}: {}\r\n", clean(k), clean(v));
        }
    }
    if !lines.is_empty() {
        let lines: Vec<u16> = lines.encode_utf16().collect();
        unsafe { WinHttpAddRequestHeaders(request.0, &lines, WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE) }.map_err(|e| fail("headers", &e))?;
    }

    let length = u32::try_from(req.body.len()).map_err(|_| "the body is too large".to_string())?;
    let body = (length > 0).then_some(req.body.as_ptr() as *const c_void);
    let mut attempt = 0;
    loop {
        let sent = unsafe { WinHttpSendRequest(request.0, None, body, length, length, 0) }.map_err(|e| ("WinHttpSendRequest", e));
        match sent.and_then(|()| unsafe { WinHttpReceiveResponse(request.0, std::ptr::null_mut()) }.map_err(|e| ("WinHttpReceiveResponse", e))) {
            Ok(()) => break,
            // Windows asks for the same request again (a proxy that wanted a sign-in, a connection reused too late)
            Err((_, e)) if e.code().0 as u32 & 0xFFFF == ERROR_WINHTTP_RESEND_REQUEST && attempt < 2 => attempt += 1,
            Err((what, e)) => return Err(fail(what, &e)),
        }
    }

    let mut head = Response::default();
    unsafe {
        let (mut status, mut size) = (0u32, 4u32);
        WinHttpQueryHeaders(request.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut status as *mut u32 as *mut c_void), &mut size, std::ptr::null_mut())
            .map_err(|e| fail("status", &e))?;
        head.status = status as u16;

        let mut bytes = 0u32;
        let _ = WinHttpQueryHeaders(request.0, WINHTTP_QUERY_RAW_HEADERS_CRLF, PCWSTR::null(), None, &mut bytes, std::ptr::null_mut()); // (says how long they are)
        let mut raw = vec![0u16; bytes as usize / 2 + 1];
        let mut bytes = (raw.len() * 2) as u32;
        if WinHttpQueryHeaders(request.0, WINHTTP_QUERY_RAW_HEADERS_CRLF, PCWSTR::null(), Some(raw.as_mut_ptr() as *mut c_void), &mut bytes, std::ptr::null_mut()).is_ok() {
            head.headers = parse_headers(&String::from_utf16_lossy(&raw[..(bytes as usize / 2).min(raw.len())]));
        }
    }

    let mut piece = vec![0u8; 64 * 1024];
    loop {
        // Asking what's there first is what makes a stream arrive piece by piece: a read on its own waits until the
        // whole buffer is full. (Nothing there: the end.)
        let (mut waiting, mut got) = (0u32, 0u32);
        unsafe { WinHttpQueryDataAvailable(request.0, &mut waiting) }.map_err(|e| fail("WinHttpQueryDataAvailable", &e))?;
        if waiting == 0 {
            break;
        }
        unsafe { WinHttpReadData(request.0, piece.as_mut_ptr() as *mut c_void, waiting.min(piece.len() as u32), &mut got) }.map_err(|e| fail("WinHttpReadData", &e))?;
        if got == 0 || !on_chunk(&head, &piece[..got as usize]) {
            break;
        }
    }
    Ok(head)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_require_secure_transport() {
        for name in ["X-WebAPI-Key", "X-Goog-API-Key", "Authorization", "Cookie", "X-API-Key"] {
            let req = Request::get("http://localhost/").header(name, "fixture");
            assert_eq!(send(&req).unwrap_err(), "Credentials require HTTPS");
        }
    }

    #[test]
    fn failed_download_preserves_existing_files() {
        let dir = crate::test_dir("http-no-clobber");
        let dest = dir.join("item.bin");
        fs::write(&dest, "original").unwrap();
        fs::write(dir.join("item.bin.part"), "other job").unwrap();
        assert!(download("", &dest, &mut |_, _| true).is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"original");
        assert_eq!(fs::read(dir.join("item.bin.part")).unwrap(), b"other job");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn encodes_urls() {
        assert_eq!(url_encode("abc-XYZ_0.9~"), "abc-XYZ_0.9~");
        assert_eq!(url_encode("a b&c=d/e?f"), "a%20b%26c%3Dd%2Fe%3Ff");
        assert_eq!(url_encode("café ☕"), "caf%C3%A9%20%E2%98%95");
        assert_eq!(url_encode(""), "");
    }

    #[test]
    fn builds_requests() {
        let r = Request::post("https://x.test/a", b"hi".to_vec()).header("X-A", "1").timeout(5);
        assert_eq!((r.method.as_str(), r.url.as_str(), r.body.as_slice(), r.timeout_ms), ("POST", "https://x.test/a", &b"hi"[..], 5));
        let r = Request::get("https://x.test").json(&serde_json::json!({"a": 1}));
        assert_eq!((r.method.as_str(), r.timeout_ms, r.body.as_slice()), ("GET", 30_000, &br#"{"a":1}"#[..]));
        assert_eq!(r.headers, [("Content-Type".to_string(), "application/json".to_string())]);
    }

    #[test]
    fn reads_responses() {
        let headers = parse_headers("HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nX-Empty:\r\nLocation: https://a.test/x:1\r\n\r\n");
        let res = Response { status: 204, headers, body: br#"{"n":7}"#.to_vec() };
        assert!(res.ok());
        assert_eq!(res.header("content-type"), Some("text/plain; charset=utf-8"));
        assert_eq!(res.header("LOCATION"), Some("https://a.test/x:1"));
        assert_eq!((res.header("x-empty"), res.header("nope")), (Some(""), None));
        assert_eq!(res.json::<serde_json::Value>().map(|v| v["n"].as_i64()), Ok(Some(7)));
        assert!(!Response { status: 404, ..Default::default() }.ok() && Response::default().json::<u8>().is_err());
    }

    #[test]
    fn bad_addresses_are_errors_not_panics() {
        for url in ["", "notaurl", "ftp://example.com/x", "file:///c:/x"] {
            assert!(send(&Request::get(url)).is_err(), "{url}");
        }
    }

    // The ones below talk to the internet: `cargo test -p pixo-core -- --ignored`.

    #[test]
    #[ignore]
    fn live_get() {
        let text = get_text("https://api.github.com/zen").expect("zen");
        assert!(!text.trim().is_empty());
        let res = get("https://api.github.com/this/is/not/there").expect("404 is an answer");
        assert_eq!(res.status, 404);
        assert!(res.header("Content-Type").is_some_and(|v| v.contains("json")));
        // gzip undone by Windows, a redirect followed, a JSON body posted
        let res = get("https://httpbin.org/gzip").expect("gzip");
        assert_eq!(res.json::<serde_json::Value>().expect("json")["gzipped"], true);
        let res = get("https://httpbin.org/redirect-to?url=https%3A%2F%2Fhttpbin.org%2Fget%3Fa%3Db%2520c").expect("redirect");
        assert_eq!(res.json::<serde_json::Value>().expect("json")["args"]["a"], "b c");
        let res = send(&Request::post("https://httpbin.org/post", Vec::new()).json(&serde_json::json!({"hello": "wörld"})).header("X-Pixo", "1")).expect("post");
        let echo = res.json::<serde_json::Value>().expect("json");
        assert_eq!((&echo["json"]["hello"], &echo["headers"]["X-Pixo"], &echo["headers"]["User-Agent"]), (&"wörld".into(), &"1".into(), &"Pixo/3.0".into()));
        let slow = send(&Request::get("https://httpbin.org/delay/5").timeout(1500));
        assert!(slow.as_ref().is_err_and(|e| e.contains("timed out")), "{:?}", slow.map(|r| r.status));
        assert!(get("https://no-such-host.invalid/").is_err_and(|e| e.contains("server not found")));
    }

    #[test]
    #[ignore]
    fn live_stream_arrives_in_pieces() {
        let start = std::time::Instant::now();
        let mut at = Vec::new();
        let res = send_stream(&Request::get("https://httpbin.org/drip?duration=3&numbytes=6&delay=0"), &mut |chunk| {
            at.push((start.elapsed().as_millis(), chunk.len()));
            true
        })
        .expect("drip");
        assert!(res.ok() && res.body.is_empty());
        assert_eq!(at.iter().map(|c| c.1).sum::<usize>(), 6);
        assert!(at.len() >= 3 && at[at.len() - 1].0 - at[0].0 >= 1000, "pieces as they come: {at:?}");
        // stopping early
        let mut pieces = 0;
        send_stream(&Request::get("https://httpbin.org/drip?duration=3&numbytes=6&delay=0"), &mut |_| {
            pieces += 1;
            false
        })
        .expect("drip");
        assert_eq!(pieces, 1);
    }

    #[test]
    #[ignore]
    fn live_download() {
        let dir = crate::test_dir("http-download");
        let dest = dir.join("sub").join("bytes.bin");
        let mut seen = (0u64, None);
        download("https://httpbin.org/bytes/70000", &dest, &mut |done, total| {
            seen = (done, total);
            true
        })
        .expect("download");
        assert_eq!((fs::metadata(&dest).map(|m| m.len()).ok(), seen), (Some(70000), (70000, Some(70000))));
        assert!(!crate::store::with_suffix(&dest, ".part").exists());

        let gone = dir.join("gone.bin");
        assert_eq!(download("https://httpbin.org/status/404", &gone, &mut |_, _| true), Err("HTTP 404".to_string()));
        assert_eq!(download("https://httpbin.org/bytes/70000", &gone, &mut |_, _| false), Err("cancelled".to_string()));
        assert!(!gone.exists() && !crate::store::with_suffix(&gone, ".part").exists());
    }
}
