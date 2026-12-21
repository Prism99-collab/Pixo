//! The link to the optional browser extension ("Pixo Media", browser-extension/): a browser tells Windows about one
//! playing tab at most, so with the extension every tab that plays shows in the notch, with its own buttons, and
//! the AI can read the page in front when asked. The notch listens on 127.0.0.1 only (nothing from the network can
//! reach it, and Windows' firewall doesn't ask), and only a browser extension may connect: a web page can't, its
//! origin gives it away. Without the extension nothing happens here but one idle socket.
//!
//! A tiny WebSocket server written out by hand (handshake and frames over `std::net`): one thread waits for
//! browsers, one more per connected browser waits for its messages. None of them ever spins.

use crate::tidy::starts_ci;
use crate::util::{base64, sha1};
use pixo_core::Wake;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{self, Cursor, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const PORT: u16 = 47853;
const MAX_MESSAGE: usize = 512 * 1024;
const BROWSERS: [&str; 6] = ["Chrome", "MSEdge", "Brave", "Opera", "Vivaldi", "Firefox"];

/// The page in front in a browser, as the extension reads it when the AI asks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WebPage {
    pub url: String,
    pub title: String,
    pub text: String,
    pub selected: String,
}

/// One browser tab that plays (or is paused, still open), as the extension reports it.
#[derive(Clone, Debug, PartialEq)]
pub struct WebTab {
    /// Unique among all tabs of all connected browsers.
    pub key: String,
    /// The connection it came through, and the browser's own id for the tab.
    pub link: u32,
    pub tab_id: i64,
    /// "Chrome", "MSEdge", "Brave", "Opera", "Vivaldi" or "Firefox".
    pub browser: String,
    pub title: String,
    pub artist: String,
    /// "youtube.com"
    pub site: String,
    /// The page's cover and the site's icon (http/https addresses only).
    pub art: Option<String>,
    pub icon: Option<String>,
    pub playing: bool,
    /// Seconds into it at the moment `at`, and its length (0: a live stream, or unknown).
    pub pos: f64,
    pub dur: f64,
    pub can_next: bool,
    pub can_prev: bool,
    /// When the page measured `pos`.
    pub at: Instant,
}

struct Link {
    id: u32,
    out: TcpStream,
    browser: String,
    version: i64,
    tabs: Vec<WebTab>,
}

#[derive(Default)]
struct Shown {
    tabs: Vec<WebTab>,
    connected: Vec<String>,
}

struct Inner {
    wake: Wake,
    /// The connected browsers. Held while writing to one, so frames stay whole and commands go out in click order.
    links: Mutex<Vec<Link>>,
    /// What `tabs()` and `connected()` hand out: never held for longer than a copy.
    shown: Mutex<Shown>,
    hook: Mutex<Option<Wake>>,
    reads: Mutex<HashMap<u32, (u32, mpsc::Sender<Option<WebPage>>)>>,
    next_id: AtomicU32,
    serving: AtomicU32,
    listening: AtomicBool,
}

/// The server. Cheap to clone; every method is safe on the UI thread unless it says it blocks.
#[derive(Clone)]
pub struct WebLink(Arc<Inner>);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl WebLink {
    /// Starts listening (on its own thread). `wake` is called when the tabs or the connected browsers change.
    /// When the port is taken (another Pixo is running), it quietly tries again every half minute. Instant.
    pub fn start(wake: Wake) -> WebLink {
        let link = WebLink::new(wake);
        let me = link.clone();
        if let Err(e) = std::thread::Builder::new().name("pixo-weblink".into()).spawn(move || me.listen()) {
            pixo_core::log!("browser link: no thread ({e})");
        }
        link
    }

    fn new(wake: Wake) -> WebLink {
        WebLink(Arc::new(Inner {
            wake,
            links: Mutex::default(),
            shown: Mutex::default(),
            hook: Mutex::default(),
            reads: Mutex::default(),
            next_id: AtomicU32::new(0),
            serving: AtomicU32::new(0),
            listening: AtomicBool::new(false),
        }))
    }

    /// Every playing (or paused, still open) tab of every connected browser. Instant.
    pub fn tabs(&self) -> Vec<WebTab> {
        lock(&self.0.shown).tabs.clone()
    }

    /// The browsers connected right now ("Brave", "Chrome"…). Instant.
    pub fn connected(&self) -> Vec<String> {
        lock(&self.0.shown).connected.clone()
    }

    /// False while the port belongs to someone else (Pixo 2 still running): no browser can connect yet. Instant.
    pub fn listening(&self) -> bool {
        self.0.listening.load(Ordering::Relaxed)
    }

    /// Called on every report from a browser, even one that only moves a position (the media service listens here).
    pub(crate) fn hook(&self, f: Wake) {
        *lock(&self.0.hook) = Some(f);
    }

    /// A button on the notch for one tab: "toggle", "play", "pause", "next", "prev", "seek" (`pos` in seconds),
    /// "focus". False: that browser is gone. One small write to a local socket: instant in practice (2 s at the
    /// very worst, when a browser has stopped reading).
    pub fn send(&self, tab: &WebTab, cmd: &str, pos: f64) -> bool {
        self.write(tab.link, &json!({ "t": "cmd", "tab": tab.tab_id, "cmd": cmd, "pos": pos }))
    }

    /// The page in front in a browser (the one named, else the only one connected): its address, title, text and
    /// selection; `selection_only` skips gathering the text. `None` when no extension answers in time (not
    /// installed, an older version, a page it can't run in). BLOCKS for up to `wait`: a worker thread's job.
    pub fn read_page(&self, browser: Option<&str>, wait: Duration, selection_only: bool) -> Option<WebPage> {
        let link = {
            let links = lock(&self.0.links);
            // Never read a different browser's selection, or guess between profiles.
            let mut candidates = links.iter().filter(|l| browser.is_none_or(|b| l.browser.eq_ignore_ascii_case(b)));
            let l = candidates.next()?;
            if candidates.next().is_some() { return None; }
            if l.version < 2 {
                return None; // version 1 can't read pages: not waited for
            }
            l.id
        };
        let id = self.0.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        let (tx, rx) = mpsc::channel();
        lock(&self.0.reads).insert(id, (link, tx));
        let page = if self.write(link, &json!({ "t": "read", "id": id, "only": if selection_only { "sel" } else { "" } })) { rx.recv_timeout(wait).ok().flatten() } else { None };
        lock(&self.0.reads).remove(&id);
        page
    }

    /// "Brave Browser" → "Brave": the link's name for a browser app (its window's name or its app id). Instant.
    pub fn link_name_of(app: &str) -> Option<&'static str> {
        let a = app.to_lowercase();
        let has = |s: &str| a.contains(s);
        Some(if has("brave") {
            "Brave"
        } else if has("edge") {
            "MSEdge"
        } else if has("firefox") || crate::tidy::app_exe(app) == "firefox" {
            "Firefox"
        } else if has("opera") {
            "Opera"
        } else if has("vivaldi") {
            "Vivaldi"
        } else if has("chrome") {
            "Chrome"
        } else {
            return None;
        })
    }

    fn write(&self, link: u32, msg: &Value) -> bool {
        let links = lock(&self.0.links);
        let Some(l) = links.iter().find(|l| l.id == link) else { return false };
        let sent = (&l.out).write_all(&frame(OP_TEXT, msg.to_string().as_bytes())).is_ok();
        if !sent {
            let _ = l.out.shutdown(Shutdown::Both); // half a frame may have gone out: that connection is over
        }
        sent
    }

    fn listen(&self) {
        let mut told = false;
        loop {
            match TcpListener::bind((Ipv4Addr::LOCALHOST, PORT)) {
                Ok(listener) => {
                    self.0.listening.store(true, Ordering::Relaxed);
                    pixo_core::log!("browser link: listening on {PORT}");
                    told = false;
                    let mut failures = 0;
                    for stream in listener.incoming() {
                        match stream {
                            Ok(s) => {
                                failures = 0;
                                self.accept(s);
                            }
                            Err(_) => {
                                failures += 1;
                                if failures > 20 {
                                    break; // the socket itself is broken: open it again
                                }
                                std::thread::sleep(Duration::from_millis(100));
                            }
                        }
                    }
                    self.0.listening.store(false, Ordering::Relaxed);
                }
                Err(e) if !told => {
                    pixo_core::log!("browser link: can't listen on {PORT} yet ({e})");
                    told = true;
                }
                Err(_) => {}
            }
            std::thread::sleep(Duration::from_secs(30));
        }
    }

    fn accept(&self, stream: TcpStream) {
        // a browser or two connect; dozens is something else
        if self.0.serving.load(Ordering::Relaxed) >= 12 {
            return;
        }
        self.0.serving.fetch_add(1, Ordering::Relaxed);
        let me = self.clone();
        let spawned = std::thread::Builder::new().name("pixo-weblink-browser".into()).spawn(move || {
            me.serve(stream);
            me.0.serving.fetch_sub(1, Ordering::Relaxed);
        });
        if spawned.is_err() {
            self.0.serving.fetch_sub(1, Ordering::Relaxed);
        }
    }

    fn serve(&self, mut stream: TcpStream) {
        // another Windows user's program on this PC (fast user switching) is never a browser of ours
        if !matches!((stream.peer_addr(), stream.local_addr()), (Ok(peer), Ok(me)) if same_user(peer.port(), me.port())) {
            return;
        }
        let _ = stream.set_nodelay(true);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
        let Some(early) = shake(&mut stream) else { return };
        let _ = stream.set_read_timeout(None);
        let Ok(out) = stream.try_clone() else { return };
        let id = self.0.next_id.fetch_add(1, Ordering::Relaxed) + 1;
        {
            let mut links = lock(&self.0.links);
            if links.len() >= 8 {
                return;
            }
            links.push(Link { id, out, browser: "Chrome".into(), version: 1, tabs: Vec::new() });
        }
        let mut input = Cursor::new(early).chain(stream);
        let _ = self.receive(id, &mut input);
        let mut links = lock(&self.0.links);
        if let Some(i) = links.iter().position(|l| l.id == id) {
            let gone = links.remove(i);
            let _ = gone.out.shutdown(Shutdown::Both);
            pixo_core::log!("browser link: {} disconnected", gone.browser);
        }
        lock(&self.0.reads).retain(|_, (link, _)| *link != id); // whoever waits for its page stops waiting
        self.publish(&links);
    }

    fn receive(&self, id: u32, input: &mut impl Read) -> io::Result<()> {
        let mut msg = Vec::new();
        let mut kind = 0;
        loop {
            let (fin, op, payload) = read_frame(input, MAX_MESSAGE)?;
            match op {
                OP_CLOSE => {
                    self.control(id, OP_CLOSE, &payload[..payload.len().min(2)]);
                    return Ok(());
                }
                OP_PING => self.control(id, OP_PONG, &payload),
                OP_PONG => {}
                OP_MORE | OP_TEXT | OP_BINARY => {
                    if op != OP_MORE {
                        kind = op;
                        msg.clear();
                    }
                    msg.extend_from_slice(&payload);
                    if msg.len() > MAX_MESSAGE {
                        return Ok(()); // not what the extension sends
                    }
                    if fin {
                        if kind == OP_TEXT {
                            if let Ok(v) = serde_json::from_slice::<Value>(&msg) {
                                self.on_message(id, &v);
                            }
                        }
                        msg.clear();
                    }
                }
                _ => return Ok(()),
            }
        }
    }

    fn control(&self, id: u32, op: u8, payload: &[u8]) {
        let links = lock(&self.0.links);
        if let Some(l) = links.iter().find(|l| l.id == id) {
            let _ = (&l.out).write_all(&frame(op, payload));
        }
    }

    fn on_message(&self, id: u32, root: &Value) {
        match text(root, "t", 16).as_str() {
            "hello" => {
                let mut links = lock(&self.0.links);
                let Some(l) = links.iter_mut().find(|l| l.id == id) else { return };
                l.browser = browser_name(&text(root, "browser", 16)).to_string();
                l.version = root["v"].as_i64().unwrap_or(1);
                pixo_core::log!("browser link: {} connected", l.browser);
                self.publish(&links);
            }
            "page" => {
                // only the browser that was asked may answer (another extension can't slip text into what the AI reads)
                let Some(rid) = root["id"].as_u64().and_then(|n| u32::try_from(n).ok()) else { return };
                let mut reads = lock(&self.0.reads);
                if reads.get(&rid).is_some_and(|(link, _)| *link == id) {
                    if let Some((_, tx)) = reads.remove(&rid) {
                        let page = text(root, "err", 40).is_empty().then(|| WebPage {
                            url: text(root, "url", 2048),
                            title: text(root, "title", 300),
                            text: text(root, "text", 60_000),
                            selected: text(root, "sel", 20_000),
                        });
                        let _ = tx.send(page);
                    }
                }
            }
            "tabs" => {
                let Some(list) = root["tabs"].as_array() else { return };
                let mut links = lock(&self.0.links);
                let Some(l) = links.iter_mut().find(|l| l.id == id) else { return };
                l.tabs = list.iter().take(40).filter_map(|e| tab_from(e, id, &l.browser)).collect();
                self.publish(&links);
            }
            _ => {} // "ping": only there to keep the link awake
        }
    }

    /// Hands the new list out. Called with the links still locked: two browsers reporting at once (one closing,
    /// one sending its tabs) can't land in the wrong order.
    fn publish(&self, links: &[Link]) {
        let tabs: Vec<WebTab> = links.iter().flat_map(|l| l.tabs.iter().cloned()).collect();
        let mut connected: Vec<String> = Vec::new();
        for l in links {
            if !connected.contains(&l.browser) {
                connected.push(l.browser.clone());
            }
        }
        // a report that only moves a position isn't news for the screen (the notch counts the seconds itself)
        let still = |t: &WebTab| (t.key.clone(), t.title.clone(), t.artist.clone(), t.playing, t.art.clone(), t.can_next);
        let changed = {
            let mut shown = lock(&self.0.shown);
            let changed = shown.connected != connected || !shown.tabs.iter().map(still).eq(tabs.iter().map(still));
            *shown = Shown { tabs, connected };
            changed
        };
        let hook = lock(&self.0.hook).clone();
        if let Some(hook) = hook {
            hook();
        }
        if changed {
            (self.0.wake)();
        }
    }
}

fn browser_name(said: &str) -> &'static str {
    BROWSERS.iter().find(|b| b.eq_ignore_ascii_case(said)).copied().unwrap_or("Chrome")
}

/// A string field: trimmed, cut at `max` characters; "" when it isn't one.
fn text(e: &Value, name: &str, max: usize) -> String {
    e[name].as_str().unwrap_or("").trim().chars().take(max).collect()
}

/// A number field that makes sense as seconds: 0 when missing, negative or not finite.
fn num(e: &Value, name: &str) -> f64 {
    e[name].as_f64().filter(|d| d.is_finite() && *d >= 0.0).map_or(0.0, |d| d.min(1e7))
}

/// Pictures from the web only (a page's own cover or icon), never a file on this PC; and from this PC's own network
/// only for a page that lives there itself (a home media server's covers), so no page can make the notch call
/// addresses the page couldn't reach.
fn picture_url(s: &str, site: &str) -> Option<String> {
    let rest = if starts_ci(s, "https://") {
        &s[8..]
    } else if starts_ci(s, "http://") {
        &s[7..]
    } else {
        return None;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit('@').next().unwrap_or("");
    let host = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => host.split(':').next().unwrap_or(""),
    }
    .to_lowercase();
    let local = match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_unspecified(),
        Ok(IpAddr::V6(ip)) => ip.is_loopback() || ip.is_unspecified() || ip.is_unique_local() || ip.is_unicast_link_local(),
        Err(_) => host.is_empty() || host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local") || !host.contains('.'),
    };
    let own = host == site || host.strip_prefix("www.") == Some(site);
    (!local || own).then(|| s.to_string())
}

fn tab_from(e: &Value, link: u32, browser: &str) -> Option<WebTab> {
    let tab_id = e["id"].as_i64()?;
    let title = text(e, "title", 300);
    if title.is_empty() {
        return None;
    }
    let site = text(e, "site", 120);
    // the page measured the position at "at" (this PC's clock, in ms): an old report of a tab that only came along
    // with another tab's news still counts from then, not from now
    let now_ms = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_millis() as f64);
    let age = match num_raw(e, "at") {
        Some(at) => (now_ms - at).clamp(0.0, 6.0 * 3600.0 * 1000.0),
        None => 0.0,
    };
    let now = Instant::now();
    Some(WebTab {
        key: format!("w{link}:{tab_id}"),
        link,
        tab_id,
        browser: browser.to_string(),
        title,
        artist: text(e, "artist", 200),
        art: picture_url(&text(e, "art", 2048), &site),
        icon: picture_url(&text(e, "icon", 2048), &site),
        site,
        playing: e["playing"].as_bool().unwrap_or(false),
        pos: num(e, "pos"),
        dur: num(e, "dur"),
        can_next: e["next"].as_bool().unwrap_or(false),
        can_prev: e["prev"].as_bool().unwrap_or(false),
        at: now.checked_sub(Duration::from_millis(age as u64)).unwrap_or(now),
    })
}

fn num_raw(e: &Value, name: &str) -> Option<f64> {
    e[name].as_f64().filter(|d| d.is_finite() && *d > 0.0)
}

// ───────────────────────────── the WebSocket itself ─────────────────────────────

const OP_MORE: u8 = 0x0;
const OP_TEXT: u8 = 0x1;
const OP_BINARY: u8 = 0x2;
const OP_CLOSE: u8 = 0x8;
const OP_PING: u8 = 0x9;
const OP_PONG: u8 = 0xA;

/// What to answer a browser's opening request with.
#[derive(Debug, PartialEq)]
enum Opening {
    /// The "101 Switching Protocols" answer: it's a browser extension asking for our WebSocket.
    Accept(String),
    /// A "403": a web page (its origin gives it away), or no key.
    Refuse,
    /// Not for us at all: closed without a word.
    Ignore,
}

/// Reads the opening request and answers it. `Some`: the link is open; the bytes are what the browser already sent
/// after its request (the start of its first frame, if it was quick).
/// Whether the program on the other end of a connection from 127.0.0.1:`port` to our `server` port runs as this
/// Windows user, in this session. Unknown counts as no.
fn same_user(port: u16, server: u16) -> bool {
    use windows::Win32::{
        Foundation::{CloseHandle, HANDLE},
        NetworkManagement::IpHelper::{GetExtendedTcpTable, MIB_TCPTABLE_OWNER_PID, TCP_TABLE_OWNER_PID_CONNECTIONS},
        Networking::WinSock::AF_INET,
        Security::{EqualSid, GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER},
        System::{
            RemoteDesktop::ProcessIdToSessionId,
            Threading::{GetCurrentProcess, GetCurrentProcessId, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION},
        },
    };
    // the connection's own row: its local port is the client's, its remote port is ours
    let pid = unsafe {
        let mut size = 0u32;
        let _ = GetExtendedTcpTable(None, &mut size, false, AF_INET.0 as u32, TCP_TABLE_OWNER_PID_CONNECTIONS, 0);
        let mut buf = vec![0u64; (size as usize).div_ceil(8) + 64];
        size = (buf.len() * 8) as u32;
        if GetExtendedTcpTable(Some(buf.as_mut_ptr().cast()), &mut size, false, AF_INET.0 as u32, TCP_TABLE_OWNER_PID_CONNECTIONS, 0) != 0 {
            return false;
        }
        let table = &*(buf.as_ptr() as *const MIB_TCPTABLE_OWNER_PID);
        let rows = std::slice::from_raw_parts(table.table.as_ptr(), table.dwNumEntries as usize);
        let net = |p: u32| u16::from_be(p as u16);
        match rows.iter().find(|r| net(r.dwLocalPort) == port && net(r.dwRemotePort) == server) {
            Some(r) => r.dwOwningPid,
            None => return false,
        }
    };
    unsafe {
        let (mut theirs, mut mine) = (0u32, 0u32);
        if ProcessIdToSessionId(pid, &mut theirs).is_err() || ProcessIdToSessionId(GetCurrentProcessId(), &mut mine).is_err() || theirs != mine {
            return false;
        }
        let user = |process: HANDLE| -> Option<Vec<u64>> {
            let mut token = HANDLE::default();
            OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
            let mut record = vec![0u64; 64];
            let mut len = 0u32;
            let got = GetTokenInformation(token, TokenUser, Some(record.as_mut_ptr().cast()), 512, &mut len);
            let _ = CloseHandle(token);
            got.ok().map(|()| record)
        };
        let Some(me) = user(GetCurrentProcess()) else { return false };
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return true; // a browser's sandboxed network process in this very session may refuse to be opened
        };
        let them = user(process);
        let _ = CloseHandle(process);
        let sid = |r: &Vec<u64>| (*(r.as_ptr() as *const TOKEN_USER)).User.Sid;
        them.is_none_or(|t| EqualSid(sid(&t), sid(&me)).is_ok())
    }
}

fn shake(stream: &mut TcpStream) -> Option<Vec<u8>> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 1024];
    // the whole opening within 10 s: a client trickling a byte at a time can't hold a place for ever
    let deadline = Instant::now() + Duration::from_secs(10);
    let end = loop {
        if Instant::now() > deadline {
            return None;
        }
        let n = stream.read(&mut chunk).ok().filter(|n| *n > 0)?;
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
        if buf.len() >= 8192 {
            return None;
        }
    };
    match opening(&String::from_utf8_lossy(&buf[..end])) {
        Opening::Accept(answer) => stream.write_all(answer.as_bytes()).ok().map(|_| buf[end..].to_vec()),
        Opening::Refuse => {
            let _ = stream.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            None
        }
        Opening::Ignore => None,
    }
}

/// The WebSocket opening: a GET from a browser extension (chrome-extension://, moz-extension://) only.
fn opening(request: &str) -> Opening {
    let mut lines = request.split("\r\n");
    if !lines.next().is_some_and(|l| l.starts_with("GET /dynamic-notch ")) {
        return Opening::Ignore;
    }
    let header = |name: &str| lines.clone().filter_map(|l| l.split_once(':')).find(|(k, _)| k.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim());
    let origin = header("Origin").unwrap_or("");
    let extension = ["chrome-extension://", "moz-extension://", "extension://"].iter().any(|p| starts_ci(origin, p));
    let upgrade = header("Upgrade").is_some_and(|u| u.eq_ignore_ascii_case("websocket"));
    match header("Sec-WebSocket-Key").filter(|k| !k.is_empty()) {
        Some(key) if extension && upgrade => {
            let accept = base64(&sha1(format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes()));
            Opening::Accept(format!("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"))
        }
        _ => Opening::Refuse,
    }
}

/// One frame from the server (never masked), ready to write in one go.
fn frame(op: u8, payload: &[u8]) -> Vec<u8> {
    let n = payload.len();
    let mut f = Vec::with_capacity(n + 10);
    f.push(0x80 | op);
    match n {
        0..=125 => f.push(n as u8),
        126..=0xFFFF => {
            f.push(126);
            f.extend_from_slice(&(n as u16).to_be_bytes());
        }
        _ => {
            f.push(127);
            f.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    f.extend_from_slice(payload);
    f
}

/// One frame from a browser: (final piece?, opcode, payload unmasked). An error for anything a browser wouldn't
/// send: no mask, reserved bits, a payload over `max`, a control frame in pieces.
fn read_frame(r: &mut impl Read, max: usize) -> io::Result<(bool, u8, Vec<u8>)> {
    let bad = |why: &'static str| io::Error::new(io::ErrorKind::InvalidData, why);
    let mut head = [0u8; 2];
    r.read_exact(&mut head)?;
    let (fin, op) = (head[0] & 0x80 != 0, head[0] & 0x0F);
    if head[0] & 0x70 != 0 {
        return Err(bad("reserved bits"));
    }
    if head[1] & 0x80 == 0 {
        return Err(bad("not masked"));
    }
    let len = match head[1] & 0x7F {
        126 => {
            let mut b = [0u8; 2];
            r.read_exact(&mut b)?;
            u16::from_be_bytes(b) as u64
        }
        127 => {
            let mut b = [0u8; 8];
            r.read_exact(&mut b)?;
            u64::from_be_bytes(b)
        }
        n => n as u64,
    };
    if op >= 0x8 && (!fin || len > 125) {
        return Err(bad("control frame"));
    }
    if len > max as u64 {
        return Err(bad("too long"));
    }
    let mut mask = [0u8; 4];
    r.read_exact(&mut mask)?;
    let mut payload = vec![0u8; len as usize];
    r.read_exact(&mut payload)?;
    for (i, b) in payload.iter_mut().enumerate() {
        *b ^= mask[i & 3];
    }
    Ok((fin, op, payload))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame the way a browser sends it (masked).
    fn masked(fin: bool, op: u8, payload: &[u8]) -> Vec<u8> {
        let mask = [0x37, 0xFA, 0x21, 0x3D];
        let mut f = frame(op, payload);
        if !fin {
            f[0] &= 0x7F;
        }
        f[1] |= 0x80;
        let head = f.len() - payload.len();
        let mut out = f[..head].to_vec();
        out.extend_from_slice(&mask);
        out.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i & 3]));
        out
    }

    #[test]
    fn frames_go_out_in_the_three_sizes() {
        assert_eq!(frame(OP_TEXT, b"Hello"), [0x81, 0x05, b'H', b'e', b'l', b'l', b'o']); // (RFC 6455, 5.7)
        let mid = frame(OP_TEXT, &[7; 300]);
        assert_eq!(mid[..4], [0x81, 126, 0x01, 0x2C]);
        assert_eq!(mid.len(), 304);
        let big = frame(OP_BINARY, &vec![1; 70_000]);
        assert_eq!(big[..10], [0x82, 127, 0, 0, 0, 0, 0, 1, 0x11, 0x70]);
        assert_eq!(frame(OP_PONG, b""), [0x8A, 0]);
    }

    #[test]
    fn a_browsers_frames_are_read_back() {
        // the RFC's own masked "Hello"
        let rfc = [0x81, 0x85, 0x37, 0xfa, 0x21, 0x3d, 0x7f, 0x9f, 0x4d, 0x51, 0x58];
        assert_eq!(read_frame(&mut &rfc[..], 100).unwrap(), (true, OP_TEXT, b"Hello".to_vec()));
        for n in [0, 125, 126, 300, 65_535, 65_536, 70_000] {
            let body: Vec<u8> = (0..n).map(|i| (i % 251) as u8).collect();
            let wire = masked(true, OP_BINARY, &body);
            assert_eq!(read_frame(&mut &wire[..], MAX_MESSAGE).unwrap(), (true, OP_BINARY, body), "{n} bytes");
        }
        let piece = masked(false, OP_TEXT, b"half");
        assert_eq!(read_frame(&mut &piece[..], 100).unwrap(), (false, OP_TEXT, b"half".to_vec()));
    }

    #[test]
    fn frames_no_browser_sends_are_refused() {
        assert!(read_frame(&mut &frame(OP_TEXT, b"plain")[..], 100).is_err()); // not masked
        assert!(read_frame(&mut &masked(true, OP_TEXT, &[0; 200])[..], 100).is_err()); // over the limit
        assert!(read_frame(&mut &masked(false, OP_PING, b"x")[..], 100).is_err()); // a control frame in pieces
        let mut reserved = masked(true, OP_TEXT, b"x");
        reserved[0] |= 0x40;
        assert!(read_frame(&mut &reserved[..], 100).is_err());
        assert!(read_frame(&mut &masked(true, OP_TEXT, b"cut short")[..5], 100).is_err());
    }

    fn request(origin: &str, extra: &str) -> String {
        format!("GET /dynamic-notch HTTP/1.1\r\nHost: 127.0.0.1:47853\r\nConnection: Upgrade\r\nUpgrade: websocket\r\norigin: {origin}\r\nSec-WebSocket-Version: 13\r\n{extra}\r\n")
    }

    #[test]
    fn only_a_browser_extension_gets_in() {
        let key = "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n";
        match opening(&request("chrome-extension://abcdefghijklmnop", key)) {
            Opening::Accept(a) => assert!(a.starts_with("HTTP/1.1 101 ") && a.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n") && a.ends_with("\r\n\r\n")),
            other => panic!("{other:?}"),
        }
        assert!(matches!(opening(&request("moz-extension://1234", key)), Opening::Accept(_)));
        assert_eq!(opening(&request("https://evil.example", key)), Opening::Refuse); // a web page
        assert_eq!(opening(&request("null", key)), Opening::Refuse);
        assert_eq!(opening(&request("chrome-extension://abc", "")), Opening::Refuse); // no key
        assert_eq!(opening("GET / HTTP/1.1\r\nOrigin: chrome-extension://abc\r\n\r\n"), Opening::Ignore);
        assert_eq!(opening("GET /dynamic-notch HTTP/1.1\r\nOrigin: chrome-extension://abc\r\nSec-WebSocket-Key: x\r\n\r\n"), Opening::Refuse); // no upgrade
    }

    #[test]
    fn a_tab_is_read_the_way_the_extension_writes_it() {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64;
        let msg: Value = serde_json::from_str(&format!(
            r#"{{"t":"tabs","browser":"Brave","tabs":[
                {{"id":412,"frame":0,"playing":true,"title":"  Song — Artist  ","artist":"Artist","art":"https://i.ytimg.com/vi/x/hq.jpg","icon":"file:///C:/secret.png","site":"youtube.com","pos":61.5,"dur":240,"next":true,"prev":false,"at":{}}},
                {{"id":7,"playing":false,"title":"","site":"x.com"}},
                {{"id":"nine","title":"no id"}},
                {{"id":9,"title":"Live","pos":-4,"dur":null}}]}}"#,
            now - 20_000
        ))
        .unwrap();
        let tabs: Vec<WebTab> = msg["tabs"].as_array().unwrap().iter().filter_map(|e| tab_from(e, 3, "Brave")).collect();
        assert_eq!(tabs.len(), 2);
        let t = &tabs[0];
        assert_eq!((t.key.as_str(), t.link, t.tab_id, t.browser.as_str()), ("w3:412", 3, 412, "Brave"));
        assert_eq!((t.title.as_str(), t.site.as_str(), t.playing, t.can_next, t.can_prev), ("Song — Artist", "youtube.com", true, true, false));
        assert_eq!((t.pos, t.dur), (61.5, 240.0));
        assert_eq!(t.art.as_deref(), Some("https://i.ytimg.com/vi/x/hq.jpg"));
        assert_eq!(t.icon, None); // never a file on this PC
        let age = t.at.elapsed().as_secs_f64();
        assert!((19.5..21.5).contains(&age), "measured 20 s ago, not now: {age}");
        assert_eq!((tabs[1].pos, tabs[1].dur, tabs[1].playing), (0.0, 0.0, false));
        assert!(tabs[1].at.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn pictures_come_from_the_web_or_from_the_pages_own_home() {
        assert!(picture_url("https://cdn.example.com/a.jpg", "example.com").is_some());
        assert!(picture_url("HTTP://Example.com/a.jpg", "example.com").is_some());
        for bad in ["file:///c:/x.png", "data:image/png;base64,AAAA", "http://localhost:8080/x", "http://127.0.0.1/x", "https://192.168.1.1/admin", "http://[::1]/x", "http://user@10.0.0.5/x", "http://router/x", ""] {
            assert_eq!(picture_url(bad, "example.com"), None, "{bad}");
        }
        // a home media server's own covers
        assert!(picture_url("http://192.168.1.20:8096/Items/1/Images/Primary", "192.168.1.20").is_some());
        assert!(picture_url("http://localhost:4533/cover.jpg", "localhost").is_some());
    }

    #[test]
    fn browser_apps_get_their_link_name() {
        assert_eq!(WebLink::link_name_of("Brave Browser"), Some("Brave"));
        assert_eq!(WebLink::link_name_of("Microsoft Edge"), Some("MSEdge"));
        assert_eq!(WebLink::link_name_of("308046B0AF4A39CB"), Some("Firefox"));
        assert_eq!(WebLink::link_name_of("Google Chrome"), Some("Chrome"));
        assert_eq!(WebLink::link_name_of("Spotify.exe"), None);
        assert_eq!(browser_name("msedge"), "MSEdge");
        assert_eq!(browser_name("Netscape"), "Chrome");
    }

    #[test]
    fn a_browser_connects_reports_and_takes_orders() {
        // the whole server, on a port of its own: handshake, hello, tabs, a command back, a page read, goodbye
        let link = WebLink::new(pixo_core::no_wake());
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = link.clone();
        std::thread::spawn(move || {
            for s in listener.incoming().flatten() {
                server.accept(s);
            }
        });
        let mut browser = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        browser.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        browser.write_all(request("chrome-extension://abcdef", "Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n").as_bytes()).unwrap();
        let mut answer = [0u8; 129];
        browser.read_exact(&mut answer).unwrap();
        assert!(answer.starts_with(b"HTTP/1.1 101 ") && answer.ends_with(b"\r\n\r\n"));

        let say = |b: &mut TcpStream, text: &str| b.write_all(&masked(true, OP_TEXT, text.as_bytes())).unwrap();
        // the server never masks, so its frames are read here by hand
        let hear = |b: &mut TcpStream| -> Value {
            let mut head = [0u8; 2];
            b.read_exact(&mut head).unwrap();
            assert_eq!(head[0], 0x81);
            let mut body = vec![0u8; head[1] as usize];
            b.read_exact(&mut body).unwrap();
            serde_json::from_slice(&body).unwrap()
        };
        let until = |what: &dyn Fn() -> bool| {
            let end = Instant::now() + Duration::from_secs(5);
            while !what() {
                assert!(Instant::now() < end, "timed out");
                std::thread::sleep(Duration::from_millis(5));
            }
        };

        say(&mut browser, r#"{"t":"hello","app":"dynamic-notch-media","v":2,"browser":"Brave"}"#);
        // a message in two pieces, with a ping in between
        browser.write_all(&masked(false, OP_TEXT, br#"{"t":"tabs","tabs":[{"id":5,"title":"A song","#)).unwrap();
        browser.write_all(&masked(true, OP_PING, b"hi")).unwrap();
        browser.write_all(&masked(true, OP_MORE, br#""playing":true,"site":"example.com"}]}"#)).unwrap();
        let mut pong = [0u8; 4];
        browser.read_exact(&mut pong).unwrap();
        assert_eq!(pong, [0x8A, 2, b'h', b'i']);
        until(&|| link.tabs().len() == 1);
        assert_eq!(link.connected(), ["Brave"]);
        let tab = link.tabs().remove(0);
        assert_eq!((tab.title.as_str(), tab.browser.as_str(), tab.tab_id, tab.playing), ("A song", "Brave", 5, true));

        assert!(link.send(&tab, "seek", 42.5));
        assert_eq!(hear(&mut browser), json!({ "t": "cmd", "tab": 5, "cmd": "seek", "pos": 42.5 }));

        let asker = link.clone();
        let asked = std::thread::spawn(move || asker.read_page(Some("brave"), Duration::from_secs(5), true));
        let ask = hear(&mut browser);
        assert_eq!((ask["t"].as_str(), ask["only"].as_str()), (Some("read"), Some("sel")));
        say(&mut browser, &format!(r#"{{"t":"page","id":{},"title":"T","url":"https://example.com/","text":"","sel":"chosen words"}}"#, ask["id"]));
        let page = asked.join().unwrap().expect("a page");
        assert_eq!((page.url.as_str(), page.selected.as_str()), ("https://example.com/", "chosen words"));
        assert_eq!(link.read_page(Some("Firefox"), Duration::from_millis(50), false), None); // not connected

        browser.write_all(&masked(true, OP_CLOSE, &[0x03, 0xE8])).unwrap();
        until(&|| link.connected().is_empty() && link.tabs().is_empty());
        assert!(!link.send(&tab, "pause", 0.0));
    }
}
