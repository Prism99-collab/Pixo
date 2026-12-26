//! The Phone page's link: a tiny web server on this PC, reachable only from the same network, at an address with a
//! secret code in it (the QR code). The phone's browser opens it and sends photos, files, text or a link; it also
//! lists what the PC shares back. Nothing leaves the local network, no account, nothing to install on the phone.
//!  • only private addresses (192.168.x, 10.x, 172.16–31.x, link-local) are answered, and only with the code;
//!  • files stream straight to disk (any size that fits), under a safe name that never overwrites another file;
//!  • it stops when it's turned off, or after a quiet while if that was chosen.
//!
//! Threads: one that waits for connections and one parked until the quiet time is over, both only while the link is
//! ON; each connection has a short-lived thread of its own (16 at most). Nothing polls.
//! Never logged: the code, file names, texts.

use crate::lock;
use crate::qr::{self, Ecc, Qr};
use pixo_core::settings::Settings;
use pixo_core::{log, log_err, Wake};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};
use windows::core::HSTRING;
use windows::Win32::Foundation::ERROR_BUFFER_OVERFLOW;
use windows::Win32::NetworkManagement::IpHelper::{GetAdaptersAddresses, GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN, SOCKET_ADDRESS};
use windows::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, MoveFileW};

pub const DEFAULT_PORT: u16 = 48654;
/// The most a text from the phone may weigh.
pub const MAX_TEXT_BYTES: usize = 1_000_000;
const MAX_HEAD: usize = 16 * 1024;
const MAX_CONNECTIONS: usize = 16;
const MAX_PER_PEER: usize = 6;
const MAX_ITEMS: usize = 200;
const IO_TIMEOUT: Duration = Duration::from_secs(30);
const HEAD_DEADLINE: Duration = Duration::from_secs(10);
/// Wrong codes one address may try in a minute before it's shut out for a minute.
const STRIKES: u32 = 10;
const STRIKE_WINDOW: Duration = Duration::from_secs(60);
/// Room always left on the disk a file arrives on.
const DISK_MARGIN: u64 = 64 * 1024 * 1024;

/// What the link needs from Settings → Phone.
#[derive(Clone, Debug, Default)]
pub struct PhoneOptions {
    /// Where files from the phone are saved (empty: Downloads).
    pub folder: PathBuf,
    /// The port tried first (0: any free one).
    pub port: u16,
    /// Keep the same code (and so the same address) from one time to the next.
    pub keep_code: bool,
    /// The kept code, when there is one.
    pub token: String,
    /// Minutes of quiet after which the link stops by itself (0: never).
    pub stop_after_min: u32,
}

impl PhoneOptions {
    /// Instant.
    pub fn from_settings(s: &Settings) -> PhoneOptions {
        PhoneOptions {
            folder: PathBuf::from(s.phone_folder.trim()),
            port: u16::try_from(s.phone_port).ok().filter(|&p| p != 0).unwrap_or(DEFAULT_PORT),
            keep_code: s.phone_keep_code,
            token: s.phone_token.clone(),
            stop_after_min: s.phone_stop_after.max(0) as u32,
        }
    }
}

/// What `start` settled on. The app saves `port` as `phone_port`, and `token` as `phone_token` when the code is kept
/// (and "" when it isn't).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Started {
    pub port: u16,
    pub token: String,
}

/// One row of the Phone page: something that came from the phone (`incoming`), or something shared with it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PhoneItem {
    pub id: String,
    pub name: String,
    pub path: Option<PathBuf>,
    pub text: Option<String>,
    pub size: u64,
    /// How much has arrived (incoming) or been sent (shared) so far.
    pub bytes: u64,
    pub incoming: bool,
    /// Incoming: wholly here.
    pub done: bool,
    pub failed: bool,
    /// Shared: on its way to the phone right now.
    pub sending: bool,
    /// Shared: the phone has downloaded it in full.
    pub delivered: bool,
    /// When it arrived, was shared or was delivered (unix seconds).
    pub at: i64,
}

#[derive(Clone, Debug, Default)]
pub struct PhoneSnapshot {
    pub running: bool,
    pub port: u16,
    /// This PC's address on the local network (`None`: no network).
    pub ip: Option<String>,
    /// `http://<ip>:<port>/<code>`: what the QR code says and "copy the address" copies. Secret: never log it.
    pub address: Option<String>,
    pub qr: Option<Qr>,
    /// The phone that opened the page since the link went on: "iPhone", "iPad", "Android" or "" (some other).
    pub phone: Option<String>,
    /// Newest first.
    pub items: Vec<PhoneItem>,
    pub queued: usize,
    pub skipped: usize,
    /// A file is arriving or leaving right now.
    pub busy: bool,
}

/// Things that happened, for the app to act on once (a sound, a notice, copying a text): see `PhoneLink::take_events`.
#[derive(Clone, Debug, PartialEq)]
pub enum PhoneEvent {
    /// A phone opened the page (`first`: the first time since the link went on).
    PhoneSeen { first: bool },
    /// A file from the phone is saved. `auto_open_ok` false: a kind of file that must not be opened by itself
    /// (a program, a script, a document that can carry one), whatever "open what arrives" says.
    FileArrived { id: String, path: PathBuf, auto_open_ok: bool },
    FileFailed { id: String },
    /// A text from the phone. `link`: set when the text is exactly one web address (the only thing safe to open).
    TextArrived { id: String, text: String, link: Option<String> },
    /// A shared file was downloaded by the phone in full.
    Delivered { id: String },
    /// The link went off (`idle`: by itself, after the quiet time).
    Stopped { idle: bool },
}

struct Strikes {
    count: u32,
    since: Instant,
    blocked_until: Option<Instant>,
}

/// One time the link is on.
struct Run {
    stop: AtomicBool,
    port: u16,
    token: String,
}

#[derive(PartialEq, Eq)]
struct MediaStamp {
    date: (i32, u32, u32),
    modified: std::time::SystemTime,
    size: u64,
}

struct State {
    run: Option<Arc<Run>>,
    accept: Option<std::thread::JoinHandle<()>>,
    folder: PathBuf,
    stop_after_min: u32,
    watching: bool,
    ip: Option<String>,
    address: Option<String>,
    qr: Option<Qr>,
    phone: Option<String>,
    items: Vec<PhoneItem>,
    queue: std::collections::VecDeque<PathBuf>,
    preparing: bool,
    epoch: u64,
    skipped: usize,
    /// The dated-now copies of shared photos and videos: id → (file, the day it was made for).
    fresh: HashMap<String, (PathBuf, MediaStamp)>,
    events: Vec<PhoneEvent>,
    last_activity: Instant,
    strikes: HashMap<IpAddr, Strikes>,
    conns: HashMap<u64, (IpAddr, TcpStream)>,
    next_conn: u64,
}

struct Inner {
    wake: Wake,
    logo: Option<Vec<u8>>,
    state: Mutex<State>,
    idle: Condvar,
    fresh_gate: Mutex<()>,
    active: AtomicUsize,
}

/// The phone link. Make one for the app's life; it does nothing (no thread, no socket) until `start`.
pub struct PhoneLink {
    inner: Arc<Inner>,
}

impl Drop for PhoneLink {
    fn drop(&mut self) {
        self.inner.stop(lock(&self.inner.state), false);
    }
}

impl PhoneLink {
    /// `logo_png`: Pixo's logo for the phone's page (and its home-screen icon). Instant.
    pub fn new(wake: Wake, logo_png: Option<Vec<u8>>) -> PhoneLink {
        let state = State {
            run: None,
            accept: None,
            folder: PathBuf::new(),
            stop_after_min: 0,
            watching: false,
            ip: None,
            address: None,
            qr: None,
            phone: None,
            items: Vec::new(),
            queue: Default::default(),
            preparing: false,
            epoch: 0,
            skipped: 0,
            fresh: HashMap::new(),
            events: Vec::new(),
            last_activity: Instant::now(),
            strikes: HashMap::new(),
            conns: HashMap::new(),
            next_conn: 0,
        };
        PhoneLink { inner: Arc::new(Inner { wake, logo: logo_png, state: Mutex::new(state), idle: Condvar::new(), fresh_gate: Mutex::new(()), active: AtomicUsize::new(0) }) }
    }

    /// Turns the link on: takes a port (the chosen one, else 48654, 48655, 48656, 51870, else any) and starts
    /// listening. Returns within a few milliseconds; the address and its QR code appear in the snapshot a moment
    /// later (a wake says when). Already on: says what it's on with. `Err`: no port could be taken, or Windows gave
    /// no random numbers for the code.
    pub fn start(&self, opts: &PhoneOptions) -> Result<Started, String> {
        let inner = &self.inner;
        let mut st = lock(&inner.state);
        if let Some(run) = &st.run {
            return Ok(Started { port: run.port, token: run.token.clone() });
        }
        let token = if opts.keep_code && token_is_sound(&opts.token) { opts.token.clone() } else { new_token().ok_or("no random numbers")? };
        let listener = [opts.port, DEFAULT_PORT, 48655, 48656, 51870, 0].iter().find_map(|&p| TcpListener::bind((Ipv4Addr::UNSPECIFIED, p)).ok()).ok_or("no free port")?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let run = Arc::new(Run { stop: AtomicBool::new(false), port, token: token.clone() });
        st.folder = opts.folder.clone();
        st.stop_after_min = opts.stop_after_min;
        st.last_activity = Instant::now();
        st.phone = None;
        st.strikes.clear();
        st.run = Some(run.clone());
        let _ = fs::remove_dir_all(fresh_dir()); // (copies left by a crash)
        let (a, b) = (inner.clone(), run.clone());
        match std::thread::Builder::new().name("pixo-phone".into()).spawn(move || accept_loop(&a, listener, &b)) {
            Ok(handle) => st.accept = Some(handle),
            Err(e) => {
                st.run = None;
                return Err(e.to_string());
            }
        }
        let (a, b) = (inner.clone(), run);
        let _ = std::thread::Builder::new().name("pixo-phone-idle".into()).spawn(move || idle_loop(&a, &b));
        drop(st);
        log!("phone link: on, port {port}");
        (inner.wake)();
        Ok(Started { port, token })
    }

    /// Turns the link off: the port is closed and every transfer under way is cut. Blocks until the threads are
    /// gone (a few milliseconds; two seconds at the very most). What's shared stays listed for the next time.
    pub fn stop(&self) {
        self.inner.stop(lock(&self.inner.state), false);
    }

    /// Settings changed while it's on: the folder and the quiet time take effect at once (the port and the code at
    /// the next start). Instant.
    pub fn apply(&self, opts: &PhoneOptions) {
        let mut st = lock(&self.inner.state);
        st.folder = opts.folder.clone();
        st.stop_after_min = opts.stop_after_min;
        self.inner.idle.notify_all();
    }

    /// The Phone page is on screen (the link never stops by itself while it's looked at). Instant.
    pub fn set_watching(&self, watching: bool) {
        lock(&self.inner.state).watching = watching;
    }

    /// Instant.
    pub fn is_running(&self) -> bool {
        lock(&self.inner.state).run.is_some()
    }

    /// Instant (copies the rows and the QR code: a few kilobytes).
    pub fn snapshot(&self) -> PhoneSnapshot {
        let st = lock(&self.inner.state);
        PhoneSnapshot {
            running: st.run.is_some(),
            port: st.run.as_ref().map_or(0, |r| r.port),
            ip: st.ip.clone(),
            address: st.address.clone(),
            qr: st.qr.clone(),
            phone: st.phone.clone(),
            busy: st.busy() || !st.queue.is_empty(),
            items: st.items.clone(),
            queued: st.queue.len(),
            skipped: st.skipped,
        }
    }

    /// What happened since the last call, oldest first. Instant.
    pub fn take_events(&self) -> Vec<PhoneEvent> {
        std::mem::take(&mut lock(&self.inner.state).events)
    }

    /// Looks again for this PC's address on the network (Wi-Fi changed, a cable plugged in) and redraws the QR code
    /// when it changed. BLOCKS a few milliseconds (asks Windows for its network adapters): call it from a worker,
    /// when the Phone page is shown and now and then while it stays shown.
    pub fn refresh_address(&self) {
        self.inner.refresh_address();
    }

    /// Queue metadata work off the window thread. Media is prepared on demand
    /// by send_file using the current session's cancellation token.
    pub fn queue_files(&self, files: Vec<PathBuf>) -> bool {
        let mut st = lock(&self.inner.state);
        if st.run.is_none() { return false; }
        if st.queue.is_empty() { st.skipped = 0; }
        st.queue.extend(files);
        drop(st);
        self.inner.pump()
    }

    pub fn share_file(&self, path: &Path) -> Option<PhoneItem> {
        let item = file_item(path)?;
        self.inner.add_item(item.clone());
        Some(item)
    }

    /// Shares a text with the phone's page. Instant.
    pub fn share_text(&self, text: &str) -> Option<PhoneItem> {
        let name = if text.chars().count() > 60 { text.chars().take(60).chain(Some('…')).collect() } else { text.to_string() };
        let item = PhoneItem { id: new_id()?, name, text: Some(text.to_string()), size: text.len() as u64, done: true, at: pixo_core::time::now_unix(), ..Default::default() };
        self.inner.add_item(item.clone());
        Some(item)
    }

    /// Takes a row away; a shared one is no longer offered to the phone. Files are never deleted. Instant.
    pub fn remove_item(&self, id: &str) {
        let mut st = lock(&self.inner.state);
        st.items.retain(|i| i.id != id);
        st.forget(id);
        drop(st);
        self.inner.pump();
        (self.inner.wake)();
    }

    /// Takes every row away (nothing is shared any more). Instant.
    pub fn clear_items(&self) {
        let mut st = lock(&self.inner.state);
        st.cancel_queue();
        st.items.clear();
        st.forget_all();
        drop(st);
        (self.inner.wake)();
    }
}

impl State {
    fn busy(&self) -> bool {
        self.items.iter().any(|i| (i.incoming && !i.done && !i.failed) || i.sending)
    }

    fn item(&mut self, id: &str) -> Option<&mut PhoneItem> {
        self.items.iter_mut().find(|i| i.id == id)
    }

    fn event(&mut self, e: PhoneEvent) {
        if self.events.len() >= 256 {
            self.events.remove(0);
        }
        self.events.push(e);
    }

    fn forget(&mut self, id: &str) {
        if let Some((path, _)) = self.fresh.remove(id) {
            let _ = fs::remove_file(path);
        }
    }

    fn forget_all(&mut self) {
        for (_, (path, _)) in self.fresh.drain() {
            let _ = fs::remove_file(path);
        }
    }

    /// True when this address is shut out for now.
    fn blocked(&self, peer: IpAddr, now: Instant) -> bool {
        self.strikes.get(&peer).and_then(|s| s.blocked_until).is_some_and(|until| now < until)
    }

    /// One more wrong code from this address.
    fn strike(&mut self, peer: IpAddr, now: Instant) {
        if self.strikes.len() >= 256 {
            self.strikes.retain(|_, s| s.blocked_until.is_some_and(|u| now < u) || now.duration_since(s.since) < STRIKE_WINDOW);
            if self.strikes.len() >= 256 {
                self.strikes.clear(); // shortcut: a flood from 256 addresses forgets the counts; the 64-bit code still holds
            }
        }
        let s = self.strikes.entry(peer).or_insert(Strikes { count: 0, since: now, blocked_until: None });
        if now.duration_since(s.since) >= STRIKE_WINDOW {
            (s.count, s.since) = (0, now);
        }
        s.count += 1;
        if s.count >= STRIKES {
            (s.count, s.since, s.blocked_until) = (0, now, Some(now + STRIKE_WINDOW));
        }
    }
}

fn file_item(path: &Path) -> Option<PhoneItem> {
    let meta = fs::metadata(path).ok().filter(|m| m.is_file())?;
    Some(PhoneItem {
        id: new_id()?, name: path.file_name()?.to_string_lossy().into_owned(),
        path: Some(path.to_owned()), size: meta.len(), done: true,
        at: pixo_core::time::now_unix(), ..Default::default()
    })
}

impl State {
    fn cancel_queue(&mut self) {
        self.queue.clear();
        self.skipped = 0;
        self.epoch = self.epoch.wrapping_add(1);
    }

    fn recyclable(&self) -> Option<usize> {
        self.items.iter().rposition(|i| !i.sending &&
            (i.delivered || (i.incoming && (i.done || i.failed))))
    }

    fn room(&self) -> bool {
        self.items.len() < MAX_ITEMS || self.recyclable().is_some()
    }

    fn insert_item(&mut self, item: PhoneItem) {
        self.items.insert(0, item);
        while self.items.len() > MAX_ITEMS {
            let Some(at) = self.recyclable().filter(|&at| at != 0) else { break };
            let id = self.items.remove(at).id;
            self.forget(&id);
        }
    }
}

impl Inner {
    fn add_item(&self, item: PhoneItem) {
        lock(&self.state).insert_item(item);
        (self.wake)();
    }

    fn pump(self: &Arc<Self>) -> bool {
        let mut st = lock(&self.state);
        if st.preparing || st.queue.is_empty() || !st.room() { return true; }
        st.preparing = true;
        let inner = self.clone();
        if std::thread::Builder::new().name("pixo-phone-queue".into()).spawn(move || {
            let mut batch = 0;
            loop {
                let (path, epoch) = {
                    let mut st = lock(&inner.state);
                    if st.queue.is_empty() || !st.room() || st.run.is_none() {
                        st.preparing = false;
                        drop(st);
                        (inner.wake)();
                        return;
                    }
                    (st.queue[0].clone(), st.epoch)
                };
                let item = file_item(&path);
                let mut st = lock(&inner.state);
                if epoch != st.epoch || !st.room() { continue; }
                st.queue.pop_front();
                if let Some(item) = item { st.insert_item(item); } else { st.skipped += 1; }
                drop(st);
                batch += 1;
                if batch % 16 == 0 { (inner.wake)(); }
            }
        }).is_err() {
            st.preparing = false;
            st.skipped += st.queue.len();
            st.queue.clear();
            return false;
        }
        true
    }

    fn touch(&self) {
        lock(&self.state).last_activity = Instant::now();
    }

    fn refresh_address(&self) {
        let Some(run) = lock(&self.state).run.clone() else { return };
        let ip = lan_address().map(|a| a.to_string());
        let address = ip.as_ref().map(|ip| format!("http://{ip}:{}/{}", run.port, run.token));
        let mut st = lock(&self.state);
        if !st.run.as_ref().is_some_and(|r| Arc::ptr_eq(r, &run)) || (st.address == address && st.ip == ip) {
            return;
        }
        st.qr = address.as_ref().and_then(|a| qr::encode(a.as_bytes(), Ecc::Medium));
        st.ip = ip;
        st.address = address;
        drop(st);
        (self.wake)();
    }

    // Consume the same lock that checked the idle deadline. A timer from an
    // old session must never close a new one or interrupt a fresh transfer.
    fn stop(&self, mut st: std::sync::MutexGuard<'_, State>, idle: bool) {
        let Some(run) = st.run.take() else { return };
        run.stop.store(true, Ordering::SeqCst);
        (st.ip, st.address, st.qr, st.phone) = (None, None, None, None);
        st.forget_all();
        st.cancel_queue();
        st.event(PhoneEvent::Stopped { idle });
        let (accept, conns) = (st.accept.take(), std::mem::take(&mut st.conns));
        drop(st);
        self.idle.notify_all();
        for (_, (_, stream)) in conns {
            let _ = stream.shutdown(Shutdown::Both);
        }
        // (the thread waiting for connections wakes on this one, sees the flag and closes the port)
        let _ = TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, run.port)), Duration::from_secs(1));
        if let Some(handle) = accept {
            let _ = handle.join();
        }
        let waited = Instant::now();
        while self.active.load(Ordering::SeqCst) > 0 && waited.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(5));
        }
        log!("phone link: off");
        (self.wake)();
    }

    /// What to send for a shared file: a photo or a video as a copy whose own stored date is now (the phone's
    /// Photos files it by that date, so it lands with what's new, not back in the day it was made). Nothing is
    /// re-encoded and the original isn't touched; anything else goes as it is. `None`: no longer shared.
    fn fresh(&self, id: &str, stop: &AtomicBool) -> Option<PathBuf> {
        let src = lock(&self.state).item(id).filter(|i| !i.incoming).and_then(|i| i.path.clone())?;
        if !(is_video(&src) || is_photo(&src)) {
            return Some(src);
        }
        let _one_at_a_time = lock(&self.fresh_gate);
        let now = pixo_core::time::local_now();
        if stop.load(Ordering::Relaxed) { return None; }
        // A phone may request the same row after the user edits or replaces
        // the original. A matching calendar date alone cannot validate a copy.
        let meta = fs::metadata(&src).ok()?;
        let stamp = MediaStamp {
            date: (now.year, now.month, now.day),
            modified: meta.modified().ok()?,
            size: meta.len(),
        };
        let cached = lock(&self.state).fresh.get(id)
            .filter(|(_, prior)| prior == &stamp).map(|(path, _)| path.clone());
        if let Some(made) = cached.filter(|p| p.is_file()) { return Some(made); }
        let ext = src.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let dst = fresh_dir().join(format!("{id}.{ext}"));
        let made = fs::create_dir_all(fresh_dir()).is_ok() && if is_video(&src) { fresh_video(&src, &dst, stop) } else { fresh_photo(&src, &dst, &exif_stamp(&now)) };
        let mut st = lock(&self.state);
        if stop.load(Ordering::Relaxed) || st.item(id).is_none() || !made {
            let fallback = !made && !stop.load(Ordering::Relaxed) && st.item(id).is_some();
            st.fresh.remove(id);
            drop(st);
            let _ = fs::remove_file(&dst);
            return fallback.then_some(src);
        }
        st.fresh.insert(id.to_string(), (dst.clone(), stamp));
        Some(dst)
    }
}

fn fresh_dir() -> PathBuf {
    pixo_core::paths::data("phone-tmp")
}

fn ext_is(path: &Path, any: &[&str]) -> bool {
    path.extension().is_some_and(|e| any.iter().any(|a| e.eq_ignore_ascii_case(a)))
}

fn is_video(path: &Path) -> bool {
    ext_is(path, &["mp4", "mov", "m4v"])
}

fn is_photo(path: &Path) -> bool {
    ext_is(path, &["jpg", "jpeg", "heic", "heif", "tif", "tiff"])
}

fn exif_stamp(t: &pixo_core::time::LocalTime) -> [u8; 19] {
    let text = format!("{:04}:{:02}:{:02} {:02}:{:02}:{:02}", t.year.clamp(0, 9999), t.month, t.day, t.hour, t.minute, t.second);
    let mut stamp = [b'0'; 19];
    stamp.copy_from_slice(&text.as_bytes()[..19]);
    stamp
}

/// A photo's stored dates ("2024:05:01 10:20:30" then a NUL: how EXIF writes the capture time and its kin)
/// rewritten to `stamp`, in place: the same length, nothing else moved, the picture untouched. Give it the file's
/// first megabyte (where they live). Returns how many were rewritten. Instant.
pub fn fresh_exif(data: &mut [u8], stamp: &[u8; 19]) -> usize {
    let (mut i, mut found) = (0, 0);
    while i + 20 <= data.len() {
        let d = &data[i..i + 20];
        let shaped = d[19] == 0 && d[4] == b':' && d[7] == b':' && d[10] == b' ' && d[13] == b':' && d[16] == b':';
        if shaped && [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18].iter().all(|&k| d[k].is_ascii_digit()) {
            data[i..i + 19].copy_from_slice(stamp);
            found += 1;
            i += 19;
        }
        i += 1;
    }
    found
}

fn fresh_photo(src: &Path, dst: &Path, stamp: &[u8; 19]) -> bool {
    (|| -> std::io::Result<()> {
        fs::copy(src, dst)?;
        let mut file = OpenOptions::new().read(true).write(true).open(dst)?;
        let mut head = Vec::new();
        (&mut file).take(1 << 20).read_to_end(&mut head)?;
        if fresh_exif(&mut head, stamp) > 0 {
            file.seek(SeekFrom::Start(0))?;
            file.write_all(&head)?;
        }
        file.set_modified(std::time::SystemTime::now())
    })()
    .is_ok()
}

/// The video, stream for stream (no quality lost, a second or two), its stored dates all set to now. Only when
/// ffmpeg is already there (it's never fetched for this): else the video goes as it is.
fn fresh_video(src: &Path, dst: &Path, stop: &AtomicBool) -> bool {
    let ffmpeg = crate::heavy::tool_path(crate::heavy::Tool::Ffmpeg);
    if !ffmpeg.is_file() {
        return false;
    }
    let when = pixo_core::time::iso_utc(pixo_core::time::now_unix()).replace('Z', ".000000Z");
    let mut cmd = std::process::Command::new(ffmpeg);
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-i"]).arg(src);
    cmd.args(["-map", "0:v", "-map", "0:a?", "-c", "copy", "-map_metadata", "-1", "-metadata"]).arg(format!("creation_time={when}"));
    cmd.arg("-metadata:s").arg(format!("creation_time={when}")).args(["-movflags", "+faststart"]).arg(dst);
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    cmd.creation_flags(0x0800_0000); // no console window
    let Ok(mut child) = cmd.spawn() else { return false };
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let ok = status.success() && fs::metadata(dst).is_ok_and(|m| m.len() > 0);
                if !ok {
                    log!("phone link: video date: ffmpeg said {:?}", status.code());
                }
                return ok;
            }
            Ok(None) if started.elapsed() < Duration::from_secs(180) && !stop.load(Ordering::Relaxed) => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

// ───────────────────────────── the rules ─────────────────────────────

fn random_hex(bytes: usize) -> Option<String> {
    let mut buf = vec![0u8; bytes];
    // (Windows' own cryptographic generator; without it there's no code and the link doesn't start)
    unsafe { BCryptGenRandom(None, &mut buf, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.ok().ok()?;
    Some(crate::hash::hex(&buf))
}

/// A fresh secret for the address: 64 random bits as 16 hex digits (short, so the QR code's squares are big and
/// quick to scan). `None`: Windows gave no random numbers. Instant.
pub fn new_token() -> Option<String> {
    random_hex(8)
}

fn new_id() -> Option<String> {
    random_hex(5)
}

/// A kept code is used again only when it has the shape of one Pixo made (16 to 64 hex digits).
fn token_is_sound(token: &str) -> bool {
    (16..=64).contains(&token.len()) && token.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Compared without stopping at the first difference (how long it takes says nothing about the code).
fn same_secret(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// The same network only: private and link-local addresses, and this PC itself. Instant.
pub fn is_lan(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let b = v4.octets();
            v4.is_loopback() || b[0] == 10 || (b[0] == 172 && (16..=31).contains(&b[1])) || (b[0] == 192 && b[1] == 168) || (b[0] == 169 && b[1] == 254)
        }
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => is_lan(IpAddr::V4(v4)),
            None => {
                let first = v6.segments()[0];
                v6.is_loopback() || first & 0xFFC0 == 0xFE80 || first & 0xFE00 == 0xFC00 || first & 0xFFC0 == 0xFEC0
            }
        },
    }
}

/// Text from the phone that is one web address (http or https, nothing around it), safe to open; else `None`.
/// What the phone sends is opened by the shell: never a file, a program or another kind of link. Instant.
pub fn web_link(text: &str) -> Option<String> {
    let t = text.trim();
    if t.is_empty() || t.len() > 2048 || t.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '"' | '<' | '>' | '\\' | '^' | '`' | '{' | '|' | '}')) {
        return None;
    }
    let lower = t.to_ascii_lowercase();
    let rest = lower.strip_prefix("https://").or_else(|| lower.strip_prefix("http://"))?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?;
    let host = if host.starts_with('[') { host.split(']').next()?.trim_start_matches('[') } else { host.split(':').next()? };
    (!host.is_empty()).then(|| t.to_string())
}

const RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$", "COM0", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "COM¹", "COM²", "COM³", "LPT0", "LPT1", "LPT2",
    "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9", "LPT¹", "LPT²", "LPT³",
];

/// A name that's safe to save under: no folders, no forbidden characters, no device name, no dots or spaces at the
/// end, no characters that show a name backwards, never empty, not too long. Instant.
pub fn safe_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\', ':']).next().unwrap_or("");
    let mut n: String = last
        .chars()
        .map(|c| if c < ' ' || c == '\u{7F}' || matches!(c, '"' | '<' | '>' | '|' | '*' | '?' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}') { '_' } else { c })
        .collect();
    n = n.trim().trim_start_matches('.').trim_end_matches(['.', ' ']).trim().to_string();
    if n.is_empty() {
        n = "From phone".into();
    }
    let (stem, ext) = match n.rfind('.') {
        Some(dot) if dot > 0 => (&n[..dot], &n[dot..]),
        _ => (n.as_str(), ""),
    };
    let ext = if ext.chars().count() > 12 { "" } else { ext };
    let mut stem: String = stem.chars().take(120).collect::<String>().trim_end_matches(['.', ' ']).to_string();
    if stem.is_empty() {
        stem = "From phone".into();
    }
    // (Windows takes "NUL.txt" and "nul.tar.gz" for the device too: what's before the first dot counts)
    let device = stem.split('.').next().unwrap_or("").trim_end().to_uppercase();
    if RESERVED.contains(&device.as_str()) {
        stem.insert(0, '_');
    }
    format!("{stem}{ext}")
}

/// A phone's made-up name ("47920045-540E-….jpg", "image.jpg": what an iPhone gives a photo from its library)
/// becomes "Photo 2026-12-01 20.49.12.jpg", from `when`; a real name stays as it is. Instant.
pub fn nice_name(safe: &str, when: &pixo_core::time::LocalTime) -> String {
    let (stem, ext) = match safe.rfind('.') {
        Some(dot) => (&safe[..dot], &safe[dot..]),
        None => (safe, ""),
    };
    let hex = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_hexdigit());
    let parts: Vec<&str> = stem.split('-').collect();
    let guid = parts.len() == 5 && hex(parts[0], 8) && hex(parts[1], 4) && hex(parts[2], 4) && hex(parts[3], 4) && hex(parts[4], 12);
    if !guid && !["image", "img", "photo", "video", "file"].iter().any(|w| stem.eq_ignore_ascii_case(w)) {
        return safe.to_string();
    }
    let ext = ext.to_lowercase();
    let kind = if matches!(ext.as_str(), ".mov" | ".mp4" | ".m4v" | ".3gp" | ".webm") { "Video" } else { "Photo" };
    format!("{kind} {:04}-{:02}-{:02} {:02}.{:02}.{:02}{ext}", when.year, when.month, when.day, when.hour, when.minute, when.second)
}

fn with_part(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_os_string();
    s.push(".part");
    PathBuf::from(s)
}

/// A free path for a name in a folder: "Photo.jpg", else "Photo (2).jpg"… BLOCKS for a look at the disk.
pub fn free_path(dir: &Path, name: &str) -> PathBuf {
    let (stem, ext) = match name.rfind('.') {
        Some(dot) if dot > 0 => (&name[..dot], &name[dot..]),
        _ => (name, ""),
    };
    let mut path = dir.join(name);
    let mut n = 2;
    while path.exists() || with_part(&path).exists() {
        path = dir.join(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    path
}

/// What a file is, by its name (so the phone offers "Save Video", "Save Image"…). Instant.
pub fn mime_of(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "bmp" => "image/bmp",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "wav" => "audio/wav",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "txt" => "text/plain",
        _ => "application/octet-stream",
    }
}

/// True for the kinds of file that are safe to open the moment they arrive (pictures, sound, video, PDF, plain
/// text); false for programs, scripts, shortcuts, documents that can carry macros, and anything unknown. Instant.
pub fn auto_open_ok(path: &Path) -> bool {
    ext_is(path, &["jpg", "jpeg", "png", "gif", "webp", "heic", "heif", "bmp", "tif", "tiff", "mp4", "m4v", "mov", "webm", "mkv", "mp3", "m4a", "wav", "flac", "ogg", "pdf", "txt"])
}

/// This PC's address on the local network (the adapter that has a way out, Wi-Fi first), or `None` when it has
/// none. BLOCKS a few milliseconds (asks Windows for its network adapters).
pub fn lan_address() -> Option<Ipv4Addr> {
    let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size = 16 * 1024u32;
    let mut buf: Vec<u64> = Vec::new(); // (u64s: the records must sit on an 8-byte boundary)
    let mut ok = false;
    for _ in 0..3 {
        buf = vec![0u64; (size as usize).div_ceil(8)];
        let r = unsafe { GetAdaptersAddresses(u32::from(AF_INET.0), flags, None, Some(buf.as_mut_ptr().cast()), &mut size) };
        if r == 0 {
            ok = true;
            break;
        }
        if r != ERROR_BUFFER_OVERFLOW.0 {
            return None;
        }
    }
    if !ok {
        return None;
    }
    let v4 = |a: &SOCKET_ADDRESS| -> Option<Ipv4Addr> {
        if a.lpSockaddr.is_null() || (a.iSockaddrLength as usize) < std::mem::size_of::<SOCKADDR_IN>() {
            return None;
        }
        // SAFETY: Windows filled this record; its length was just checked.
        let sin = unsafe { &*(a.lpSockaddr as *const SOCKADDR_IN) };
        (sin.sin_family == AF_INET).then(|| Ipv4Addr::from(unsafe { sin.sin_addr.S_un.S_addr }.to_ne_bytes()))
    };
    let mut best: Option<Ipv4Addr> = None;
    let mut at = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
    while !at.is_null() {
        // SAFETY: a list Windows built inside `buf`, walked by its own Next pointers while `buf` lives.
        let a = unsafe { &*at };
        at = a.Next;
        let description = if a.Description.is_null() { String::new() } else { unsafe { a.Description.to_string() }.unwrap_or_default().to_lowercase() };
        // (24: loopback, 131: tunnel)
        if a.OperStatus != IfOperStatusUp || a.IfType == 24 || a.IfType == 131 || ["virtual", "hyper-v", "vpn"].iter().any(|w| description.contains(w)) {
            continue;
        }
        let mut has_gateway = false;
        let mut g = a.FirstGatewayAddress;
        while !g.is_null() {
            let gw = unsafe { &*g };
            has_gateway |= v4(&gw.Address).is_some_and(|ip| !ip.is_unspecified());
            g = gw.Next;
        }
        if !has_gateway {
            continue;
        }
        let mut u = a.FirstUnicastAddress;
        while !u.is_null() {
            let ua = unsafe { &*u };
            u = ua.Next;
            if let Some(ip) = v4(&ua.Address).filter(|ip| is_lan(IpAddr::V4(*ip)) && !ip.is_loopback()) {
                if a.IfType == 71 {
                    return Some(ip); // Wi-Fi: the one the phone is on
                }
                best = best.or(Some(ip));
                break;
            }
        }
    }
    best
}

// ───────────────────────────── one request, read strictly ─────────────────────────────

#[derive(Debug, Default, PartialEq)]
struct Request {
    post: bool,
    path: String,
    query: String,
    headers: Vec<(String, String)>,
    content_length: Option<u64>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// The request line and headers (without the empty line that ends them). `Err`: the status to answer with.
/// Anything unusual is refused rather than guessed at.
fn parse_head(head: &[u8]) -> Result<Request, u16> {
    let text = std::str::from_utf8(head).map_err(|_| 400u16)?;
    let mut lines = text.split("\r\n");
    let first = lines.next().ok_or(400u16)?;
    let mut words = first.split(' ');
    let (method, target, version) = (words.next().ok_or(400u16)?, words.next().ok_or(400u16)?, words.next().ok_or(400u16)?);
    if words.next().is_some() || !matches!(version, "HTTP/1.1" | "HTTP/1.0") {
        return Err(400);
    }
    let post = match method {
        "GET" => false,
        "POST" => true,
        _ => return Err(405),
    };
    if !target.starts_with('/') || target.len() > 2048 || !target.bytes().all(|b| (0x21..=0x7E).contains(&b)) || target.contains('#') {
        return Err(400);
    }
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut req = Request { post, path: path.to_string(), query: query.to_string(), ..Default::default() };
    for line in lines {
        let (name, value) = line.split_once(':').ok_or(400u16)?;
        let token = |b: u8| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b);
        if name.is_empty() || !name.bytes().all(token) || value.bytes().any(|b| b < 0x20 && b != b'\t' || b == 0x7F) || req.headers.len() >= 64 {
            return Err(400);
        }
        let value = value.trim_matches([' ', '\t']);
        if name.eq_ignore_ascii_case("transfer-encoding") {
            return Err(501); // (bodies come with their length, never in chunks)
        }
        if name.eq_ignore_ascii_case("content-length") {
            if req.content_length.is_some() || value.is_empty() || value.len() > 18 || !value.bytes().all(|b| b.is_ascii_digit()) {
                return Err(400);
            }
            req.content_length = value.parse().ok();
        }
        if name.eq_ignore_ascii_case("host") && req.header("host").is_some() {
            return Err(400);
        }
        req.headers.push((name.to_string(), value.to_string()));
    }
    Ok(req)
}

#[derive(Debug, PartialEq)]
enum Route {
    Page,
    Logo,
    Shared,
    File(String),
    Up,
    Text,
}

#[derive(Debug, PartialEq)]
enum Miss {
    /// Not the code. `guess`: it has the shape of one (a browser asking for /favicon.ico isn't guessing).
    WrongCode { guess: bool },
    NotFound,
}

/// Where a request goes: `/<code>`, `/<code>/logo.png`, `/<code>/shared`, `/<code>/f/<id>`, and the two POSTs.
/// Nothing in the path is ever a file name: what's shared is asked for by its id.
fn route(post: bool, path: &str, token: &str) -> Result<Route, Miss> {
    let mut parts: Vec<&str> = path.split('/').skip(1).collect();
    if parts.len() > 1 && parts.last() == Some(&"") {
        parts.pop(); // ("/code/" is "/code")
    }
    let code = parts.first().copied().unwrap_or("");
    if !same_secret(code.as_bytes(), token.as_bytes()) {
        return Err(Miss::WrongCode { guess: code.len() >= 8 && code.bytes().all(|b| b.is_ascii_hexdigit()) });
    }
    match (post, &parts[1..]) {
        (false, []) => Ok(Route::Page),
        (false, ["logo.png"]) => Ok(Route::Logo),
        (false, ["shared"]) => Ok(Route::Shared),
        (false, ["f", id]) if !id.is_empty() && id.len() <= 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) => Ok(Route::File(id.to_string())),
        (true, ["up"]) => Ok(Route::Up),
        (true, ["text"]) => Ok(Route::Text),
        _ => Err(Miss::NotFound),
    }
}

/// The address the browser says it's talking to must be this PC by number, on our port: a page elsewhere that
/// points its own name at this PC (DNS rebinding) is turned away.
fn host_ok(host: Option<&str>, port: u16) -> bool {
    let Some(host) = host else { return false };
    let (name, given_port) = match host.strip_prefix('[') {
        Some(rest) => match rest.split_once(']') {
            Some((ip, after)) => (ip, after.strip_prefix(':')),
            None => return false,
        },
        None => match host.rsplit_once(':') {
            Some((name, p)) => (name, Some(p)),
            None => (host, None),
        },
    };
    let port_ok = match given_port {
        Some(p) => p.parse::<u16>().is_ok_and(|p| p == port) && p.bytes().all(|b| b.is_ascii_digit()),
        None => port == 80,
    };
    port_ok && name.parse::<IpAddr>().is_ok_and(is_lan)
}

/// A POST that says where it comes from must come from the phone's page itself.
fn origin_ok(req: &Request) -> bool {
    match (req.header("origin"), req.header("host")) {
        (None, _) => true,
        (Some(origin), Some(host)) => origin.strip_prefix("http://").is_some_and(|o| o.eq_ignore_ascii_case(host)),
        _ => false,
    }
}

/// `a=b&c=d`, with `+` and `%xx` undone.
fn query_value(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        (percent_decode(k) == key).then(|| percent_decode(v))
    })
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
        match (b[i], b.get(i + 1).copied().and_then(hex), b.get(i + 2).copied().and_then(hex)) {
            (b'%', Some(h), Some(l)) => {
                out.push(h << 4 | l);
                i += 2;
            }
            (b'+', _, _) => out.push(b' '),
            (c, _, _) => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `attachment; filename="plain"; filename*=UTF-8''exact`: nothing in a name can start another header.
fn content_disposition(name: &str) -> String {
    let plain: String = name.chars().map(|c| if c.is_ascii() && !c.is_ascii_control() && c != '"' && c != '\\' { c } else { '_' }).collect();
    format!("attachment; filename=\"{plain}\"; filename*=UTF-8''{}", pixo_core::http::url_encode(name))
}

const COMMON_HEADERS: &str = "Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nX-Frame-Options: DENY\r\nCross-Origin-Resource-Policy: same-origin\r\nConnection: close\r\n";

fn head_of(code: u16, ctype: &str, length: u64, extra: &str) -> String {
    let reason = match code {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        411 => "Length Required",
        413 => "Content Too Large",
        429 => "Too Many Requests",
        501 => "Not Implemented",
        507 => "Insufficient Storage",
        _ => "Error",
    };
    format!("HTTP/1.1 {code} {reason}\r\nContent-Type: {ctype}\r\nContent-Length: {length}\r\n{COMMON_HEADERS}{extra}\r\n")
}

fn respond(stream: &mut TcpStream, code: u16, ctype: &str, body: &[u8], extra: &str) {
    let _ = stream.write_all(head_of(code, ctype, body.len() as u64, extra).as_bytes()).and_then(|()| stream.write_all(body)).and_then(|()| stream.flush());
}

fn refuse(stream: &mut TcpStream, code: u16) {
    let words: &[u8] = match code {
        404 => b"Not here",
        411 => b"Length needed",
        413 => b"Text too long",
        429 => b"Too many tries",
        _ => b"Refused",
    };
    respond(stream, code, "text/plain", words, "");
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

// ───────────────────────────── the server ─────────────────────────────

fn accept_loop(inner: &Arc<Inner>, listener: TcpListener, run: &Arc<Run>) {
    inner.refresh_address();
    for conn in listener.incoming() {
        if run.stop.load(Ordering::SeqCst) {
            break;
        }
        let Ok(stream) = conn else {
            std::thread::sleep(Duration::from_millis(50)); // (never a hot loop on a socket that keeps failing)
            continue;
        };
        // not from the same network, or not to one of this PC's local addresses: no answer at all
        let (Ok(peer), Ok(local)) = (stream.peer_addr(), stream.local_addr()) else { continue };
        if !is_lan(peer.ip()) || !is_lan(local.ip()) {
            continue;
        }
        let id = {
            let mut st = lock(&inner.state);
            if st.conns.len() >= MAX_CONNECTIONS || st.conns.values().filter(|(ip, _)| *ip == peer.ip()).count() >= MAX_PER_PEER {
                continue;
            }
            let Ok(twin) = stream.try_clone() else { continue };
            st.next_conn += 1;
            let id = st.next_conn;
            st.conns.insert(id, (peer.ip(), twin));
            id
        };
        inner.active.fetch_add(1, Ordering::SeqCst);
        let (a, b) = (inner.clone(), run.clone());
        let spawned = std::thread::Builder::new().name("pixo-phone-conn".into()).spawn(move || {
            serve(&a, stream, peer.ip(), &b);
            lock(&a.state).conns.remove(&id);
            a.active.fetch_sub(1, Ordering::SeqCst);
        });
        if spawned.is_err() {
            lock(&inner.state).conns.remove(&id);
            inner.active.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// Parked until the quiet time is over; looks again only when it could be (or when something changed).
fn idle_loop(inner: &Arc<Inner>, run: &Arc<Run>) {
    let mut st = lock(&inner.state);
    loop {
        if run.stop.load(Ordering::SeqCst) || !st.run.as_ref().is_some_and(|r| Arc::ptr_eq(r, run)) {
            return;
        }
        let wait = if st.stop_after_min == 0 {
            Duration::from_secs(24 * 3600)
        } else {
            let (limit, quiet) = (Duration::from_secs(u64::from(st.stop_after_min) * 60), st.last_activity.elapsed());
            if quiet >= limit && !st.watching && !st.busy() {
                break;
            }
            // (looked at, or a file on its way: asked again in half a minute)
            limit.checked_sub(quiet).filter(|d| !d.is_zero()).unwrap_or(Duration::from_secs(30))
        };
        st = inner.idle.wait_timeout(st, wait).unwrap_or_else(PoisonError::into_inner).0;
    }
    inner.stop(st, true);
}

fn serve(inner: &Arc<Inner>, mut stream: TcpStream, peer: IpAddr, run: &Run) {
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    // the request line and headers: 16 KB and ten seconds at most
    let deadline = Instant::now() + HEAD_DEADLINE;
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 4096];
    let end = loop {
        if let Some(end) = find(&buf, b"\r\n\r\n") {
            break end;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if buf.len() > MAX_HEAD || left.is_zero() || stream.set_read_timeout(Some(left)).is_err() {
            return;
        }
        match stream.read(&mut chunk) {
            Ok(n) if n > 0 => buf.extend_from_slice(&chunk[..n]),
            _ => return,
        }
    };
    if end > MAX_HEAD {
        return;
    }
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let already = &buf[end + 4..];

    if lock(&inner.state).blocked(peer, Instant::now()) {
        return refuse(&mut stream, 429);
    }
    let req = match parse_head(&buf[..end]) {
        Ok(req) => req,
        Err(code) => return refuse(&mut stream, code),
    };
    if !host_ok(req.header("host"), run.port) {
        return refuse(&mut stream, 400);
    }
    let route = match route(req.post, &req.path, &run.token) {
        Ok(route) => route,
        Err(miss) => {
            if miss == (Miss::WrongCode { guess: true }) {
                lock(&inner.state).strike(peer, Instant::now());
            }
            return refuse(&mut stream, 404);
        }
    };
    if req.post && !origin_ok(&req) {
        return refuse(&mut stream, 403);
    }
    inner.touch();
    match route {
        Route::Page => {
            let agent = req.header("user-agent").unwrap_or("");
            let kind = ["iPhone", "iPad", "Android"].iter().find(|k| agent.contains(*k)).copied().unwrap_or("");
            {
                let mut st = lock(&inner.state);
                let first = st.phone.is_none();
                st.phone = Some(kind.to_string());
                st.event(PhoneEvent::PhoneSeen { first });
            }
            (inner.wake)();
            let Some(nonce) = random_hex(16) else { return refuse(&mut stream, 500) };
            let pc = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".into());
            let page = crate::phone_page::html(&pc, &run.token, &nonce);
            // only the page's own script (marked with this one-time number) runs; nothing is loaded from elsewhere
            let policy = format!(
                "Content-Security-Policy: default-src 'none'; script-src 'nonce-{nonce}'; style-src 'unsafe-inline'; img-src 'self' blob:; media-src blob:; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n"
            );
            respond(&mut stream, 200, "text/html; charset=utf-8", page.as_bytes(), &policy);
        }
        Route::Logo => match &inner.logo {
            Some(logo) => respond(&mut stream, 200, "image/png", logo, ""),
            None => refuse(&mut stream, 404),
        },
        Route::Shared => {
            let list: Vec<serde_json::Value> = lock(&inner.state)
                .items
                .iter()
                .filter(|i| !i.incoming)
                .map(|i| serde_json::json!({ "id": i.id, "name": i.name, "size": i.size, "text": i.text, "file": i.path.is_some() }))
                .collect();
            respond(&mut stream, 200, "application/json", serde_json::Value::Array(list).to_string().as_bytes(), "");
        }
        Route::File(id) => send_file(inner, &mut stream, &id, run),
        Route::Up => {
            let Some(length) = req.content_length else { return refuse(&mut stream, 411) };
            // (named and dated by when it arrives)
            let name = nice_name(&safe_name(&query_value(&req.query, "n").unwrap_or_default()), &pixo_core::time::local_now());
            match receive_file(inner, &mut stream, already, &name, length, run) {
                // (the file is committed before the answer: a lost answer can't turn it into a failed transfer)
                Ok(()) => respond(&mut stream, 200, "application/json", b"{\"ok\":true}", ""),
                Err(code) => refuse(&mut stream, code),
            }
        }
        Route::Text => {
            let Some(length) = req.content_length else { return refuse(&mut stream, 411) };
            if length > MAX_TEXT_BYTES as u64 {
                refuse(&mut stream, 413);
                // Closing with unread input can reset the connection on Windows
                // before the sender sees the rejection. Bound both time and bytes.
                let _ = stream.shutdown(std::net::Shutdown::Write);
                let deadline = std::time::Instant::now() + Duration::from_millis(400);
                let mut remaining = length.saturating_sub(already.len() as u64).min(2_000_000) as usize;
                let mut discard = [0u8; 8192];
                while remaining > 0 {
                    let left = deadline.saturating_duration_since(std::time::Instant::now());
                    if left.is_zero() || stream.set_read_timeout(Some(left)).is_err() {
                        break;
                    }
                    let size = remaining.min(discard.len());
                    match stream.read(&mut discard[..size]) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => remaining -= n,
                    }
                }
                return;
            }
            let mut body = vec![0u8; length as usize];
            let copied = already.len().min(body.len());
            body[..copied].copy_from_slice(&already[..copied]);
            if stream.read_exact(&mut body[copied..]).is_err() {
                return;
            }
            let Ok(text) = String::from_utf8(body) else { return refuse(&mut stream, 400) };
            let text = text.trim().to_string();
            if !text.is_empty() {
                if let Some(id) = new_id() {
                    let name: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(120).collect();
                    let item = PhoneItem { id: id.clone(), name, text: Some(text.clone()), size: text.len() as u64, incoming: true, done: true, at: pixo_core::time::now_unix(), ..Default::default() };
                    lock(&inner.state).event(PhoneEvent::TextArrived { id, link: web_link(&text), text });
                    inner.add_item(item);
                }
            }
            respond(&mut stream, 200, "application/json", b"{\"ok\":true}", "");
        }
    }
}

pub(crate) fn free_space(dir: &Path) -> Option<u64> {
    let mut free = 0u64;
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(dir), Some(&mut free), None, None) }.ok().map(|()| free)
}

/// A file from the phone, straight to the disk. `Err`: the status to answer with (the row then says "failed").
fn receive_file(inner: &Arc<Inner>, stream: &mut TcpStream, already: &[u8], name: &str, length: u64, run: &Run) -> Result<(), u16> {
    let id = new_id().ok_or(500u16)?;
    inner.add_item(PhoneItem { id: id.clone(), name: name.to_string(), size: length, incoming: true, at: pixo_core::time::now_unix(), ..Default::default() });
    let mut owned: Option<PathBuf> = None;
    let result = (|| -> Result<PathBuf, u16> {
        let dir = {
            let st = lock(&inner.state);
            if st.folder.as_os_str().is_empty() { pixo_core::paths::downloads_dir() } else { st.folder.clone() }
        };
        fs::create_dir_all(&dir).map_err(|_| 500u16)?;
        if free_space(&dir).is_some_and(|free| length.saturating_add(DISK_MARGIN) > free) {
            return Err(507);
        }
        // Two phones can send the same name together: each owns a private staging file, and claims the final
        // name in one step only after the whole body has arrived.
        let part = dir.join(format!(".pixo-{}.part", random_hex(16).ok_or(500u16)?));
        let mut file = OpenOptions::new().write(true).create_new(true).open(&part).map_err(|_| 500u16)?;
        owned = Some(part.clone());
        let mut written = (already.len() as u64).min(length);
        file.write_all(&already[..written as usize]).map_err(|_| 500u16)?;
        let mut chunk = vec![0u8; 64 * 1024];
        let mut told = 0u64;
        while written < length {
            let want = (length - written).min(chunk.len() as u64) as usize;
            let got = match stream.read(&mut chunk[..want]) {
                Ok(n) if n > 0 && !run.stop.load(Ordering::Relaxed) => n,
                _ => return Err(400), // the phone stopped sending
            };
            file.write_all(&chunk[..got]).map_err(|_| 507u16)?;
            written += got as u64;
            if written - told > (length / 100).max(256 * 1024) {
                told = written;
                let mut st = lock(&inner.state);
                st.last_activity = Instant::now();
                if let Some(item) = st.item(&id) {
                    item.bytes = written;
                }
                drop(st);
                (inner.wake)();
            }
        }
        drop(file);
        loop {
            let target = free_path(&dir, name);
            if run.stop.load(Ordering::Relaxed) { return Err(400); }
            // (a move that never replaces a file that's there)
            match unsafe { MoveFileW(&HSTRING::from(part.as_path()), &HSTRING::from(target.as_path())) } {
                Ok(()) => break Ok(target),
                Err(_) if target.exists() && !run.stop.load(Ordering::Relaxed) => {}
                Err(_) => break Err(500),
            }
        }
    })();
    // Slow storage should never hold up the UI's snapshot lock.
    if let Ok(path) = &result {
        let mut mark = path.as_os_str().to_os_string();
        mark.push(":Zone.Identifier");
        let _ = fs::write(mark, b"[ZoneTransfer]\r\nZoneId=3\r\n");
    } else if let Some(part) = owned {
        let _ = fs::remove_file(part);
    }
    let mut st = lock(&inner.state);
    st.last_activity = Instant::now();
    let outcome = match result {
        Ok(path) => {
            if let Some(item) = st.item(&id) {
                item.name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                (item.path, item.done, item.bytes) = (Some(path.clone()), true, length);
            }
            st.event(PhoneEvent::FileArrived { id, auto_open_ok: auto_open_ok(&path), path });
            Ok(())
        }
        Err(code) => {
            if let Some(item) = st.item(&id) {
                item.failed = true;
            }
            st.event(PhoneEvent::FileFailed { id });
            log_err!("phone link: a file didn't arrive ({code})");
            Err(code)
        }
    };
    drop(st);
    // An incoming row that just finished (or failed) is now recyclable.
    inner.pump();
    (inner.wake)();
    outcome
}

/// A shared file to the phone, telling how far it's got (and keeping the link awake while it goes).
fn send_file(inner: &Arc<Inner>, stream: &mut TcpStream, id: &str, run: &Run) {
    let Some(name) = lock(&inner.state).item(id).filter(|i| !i.incoming && i.path.is_some()).map(|i| i.name.clone()) else { return refuse(stream, 404) };
    // (a photo or video: its copy dated now)
    let Some((mut file, size)) = inner.fresh(id, &run.stop).and_then(|path| File::open(path).ok()).and_then(|f| f.metadata().ok().filter(|m| m.is_file()).map(|m| (f, m.len()))) else { return refuse(stream, 404) };
    // (a shared web page or picture with script in it is only ever saved, never run as part of the phone's page)
    let extra = format!("Content-Disposition: {}\r\nContent-Security-Policy: sandbox; default-src 'none'\r\n", content_disposition(&name));
    if stream.write_all(head_of(200, mime_of(&name), size, &extra).as_bytes()).is_err() {
        return;
    }
    let progress = |sent: u64, sending: bool, delivered: bool| {
        let mut st = lock(&inner.state);
        st.last_activity = Instant::now();
        if let Some(item) = st.item(id) {
            (item.size, item.sending) = (size, sending);
            item.failed = !sending && !delivered;
            if delivered {
                (item.delivered, item.bytes, item.at) = (true, size, pixo_core::time::now_unix());
                st.event(PhoneEvent::Delivered { id: id.to_string() });
            } else if sending || !item.delivered {
                item.bytes = sent; // (cut short: back to nothing, unless an earlier download got through)
            }
        }
        drop(st);
        if delivered { inner.pump(); }
        (inner.wake)();
    };
    progress(0, true, false);
    let mut chunk = vec![0u8; 64 * 1024];
    let (mut sent, mut told) = (0u64, 0u64);
    while sent < size {
        let want = (size - sent).min(chunk.len() as u64) as usize;
        let got = if run.stop.load(Ordering::Relaxed) { 0 } else { file.read(&mut chunk[..want]).unwrap_or(0) };
        if got == 0 || stream.write_all(&chunk[..got]).is_err() {
            return progress(0, false, false);
        }
        sent += got as u64;
        if sent - told > (size / 100).max(256 * 1024) {
            told = sent;
            progress(sent, true, false);
        }
    }
    if stream.flush().is_err() {
        return progress(0, false, false);
    }
    progress(size, false, true);
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "0123456789abcdef";

    fn head(text: &str) -> Result<Request, u16> {
        parse_head(text.as_bytes())
    }

    #[test]
    fn reads_a_plain_request() {
        let r = head("POST /0123456789abcdef/up?n=a%20b.jpg&t=5 HTTP/1.1\r\nHost: 192.168.1.20:48654\r\nContent-Length: 12\r\nUser-Agent:  iPhone \r\nX-Empty:").unwrap();
        assert_eq!((r.post, r.path.as_str(), r.query.as_str(), r.content_length), (true, "/0123456789abcdef/up", "n=a%20b.jpg&t=5", Some(12)));
        assert_eq!((r.header("HOST"), r.header("user-agent"), r.header("x-empty"), r.header("nope")), (Some("192.168.1.20:48654"), Some("iPhone"), Some(""), None));
        assert_eq!(query_value(&r.query, "n").as_deref(), Some("a b.jpg"));
        assert_eq!(query_value("n=%E2%82%AC+x%2Fy%00%zz&n=2", "n").as_deref(), Some("€ x/y\0%zz"));
        assert_eq!(query_value("a=1", "n"), None);
        assert_eq!(head("GET / HTTP/1.0").map(|r| r.post), Ok(false));
    }

    #[test]
    fn refuses_what_is_malformed() {
        for (bad, code) in [
            ("", 400),
            ("GET", 400),
            ("GET /", 400),
            ("GET / HTTP/2", 400),
            ("GET  / HTTP/1.1", 400),
            ("GET / HTTP/1.1 extra", 400),
            ("get / HTTP/1.1", 405),
            ("PUT / HTTP/1.1", 405),
            ("DELETE /x HTTP/1.1", 405),
            ("GET http://evil.example/ HTTP/1.1", 400),
            ("GET x HTTP/1.1", 400),
            ("GET /a\tb HTTP/1.1", 400),
            ("GET /a\0b HTTP/1.1", 400),
            ("GET /é HTTP/1.1", 400),
            ("GET /a#b HTTP/1.1", 400),
            ("GET / HTTP/1.1\r\nNoColon", 400),
            ("GET / HTTP/1.1\r\n: empty", 400),
            ("GET / HTTP/1.1\r\nBad Name: x", 400),
            ("GET / HTTP/1.1\r\nName : x", 400),
            ("GET / HTTP/1.1\r\nA: 1\r\n folded", 400),
            ("GET / HTTP/1.1\r\nA: x\ny", 400),
            ("GET / HTTP/1.1\r\nA: x\0y", 400),
            ("GET / HTTP/1.1\nHost: x", 400),
            ("POST / HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 1", 400),
            ("POST / HTTP/1.1\r\nContent-Length: 1, 1", 400),
            ("POST / HTTP/1.1\r\nContent-Length: -1", 400),
            ("POST / HTTP/1.1\r\nContent-Length: +1", 400),
            ("POST / HTTP/1.1\r\nContent-Length: 0x10", 400),
            ("POST / HTTP/1.1\r\nContent-Length:", 400),
            ("POST / HTTP/1.1\r\nContent-Length: 9999999999999999999", 400),
            ("POST / HTTP/1.1\r\nTransfer-Encoding: chunked", 501),
            ("POST / HTTP/1.1\r\nContent-Length: 1\r\ntransfer-encoding: identity", 501),
            ("GET / HTTP/1.1\r\nHost: a\r\nhost: b", 400),
        ] {
            assert_eq!(head(bad).err(), Some(code), "{bad:?}");
        }
        assert_eq!(parse_head(b"GET /\xFF HTTP/1.1").err(), Some(400));
        assert_eq!(head(&format!("GET /{} HTTP/1.1", "a".repeat(2048))).err(), Some(400));
        let many: String = (0..65).map(|i| format!("\r\nX-{i}: 1")).collect();
        assert_eq!(head(&format!("GET / HTTP/1.1{many}")).err(), Some(400));
    }

    #[test]
    fn routes_only_what_exists_and_only_with_the_code() {
        let ok = |post, path: &str| route(post, path, TOKEN);
        assert_eq!(ok(false, "/0123456789abcdef"), Ok(Route::Page));
        assert_eq!(ok(false, "/0123456789abcdef/"), Ok(Route::Page));
        assert_eq!(ok(false, "/0123456789abcdef/logo.png"), Ok(Route::Logo));
        assert_eq!(ok(false, "/0123456789abcdef/shared"), Ok(Route::Shared));
        assert_eq!(ok(false, "/0123456789abcdef/f/00ff00ff00"), Ok(Route::File("00ff00ff00".into())));
        assert_eq!(ok(true, "/0123456789abcdef/up"), Ok(Route::Up));
        assert_eq!(ok(true, "/0123456789abcdef/text"), Ok(Route::Text));
        // the code is right but there's nothing there: never a file by its path
        for path in [
            "/0123456789abcdef/f/",
            "/0123456789abcdef/f",
            "/0123456789abcdef/f/..",
            "/0123456789abcdef/f/../../windows/win.ini",
            "/0123456789abcdef/f/%2e%2e%2f%2e%2e%2fsecret",
            "/0123456789abcdef/f/..%5c..%5csecret",
            "/0123456789abcdef/f/C:%5CWindows%5Cwin.ini",
            "/0123456789abcdef/f/00ff/extra",
            "/0123456789abcdef/f/00ff00ff00%00",
            "/0123456789abcdef/../0123456789abcdef",
            "/0123456789abcdef//shared",
            "/0123456789abcdef/shared/x",
            "/0123456789abcdef/up",
            "/0123456789abcdef/text",
            "/0123456789abcdef/\\..\\x",
            "/0123456789abcdef/f/zzzz",
            &format!("/0123456789abcdef/f/{}", "a".repeat(33)),
        ] {
            assert_eq!(ok(false, path), Err(Miss::NotFound), "{path}");
        }
        assert_eq!(ok(true, "/0123456789abcdef"), Err(Miss::NotFound));
        assert_eq!(ok(true, "/0123456789abcdef/shared"), Err(Miss::NotFound));
        // not the code: a guess counts against the address, a browser's own asking doesn't
        for (path, guess) in [
            ("/", false),
            ("", false),
            ("/favicon.ico", false),
            ("/apple-touch-icon.png", false),
            ("/0123456789abcdee", true),
            ("/0123456789ABCDEF", true),
            ("/0123456789abcde", true),
            ("/0123456789abcdef0", true),
            ("/%30123456789abcdef", false),
            ("//0123456789abcdef", false),
            ("/../0123456789abcdef", false),
            ("/x/0123456789abcdef", false),
            ("/deadbeef/shared", true),
        ] {
            assert_eq!(ok(false, path), Err(Miss::WrongCode { guess }), "{path}");
        }
    }

    #[test]
    fn the_code_is_compared_whole() {
        assert!(same_secret(b"abc", b"abc") && same_secret(b"", b""));
        assert!(!same_secret(b"abc", b"abd") && !same_secret(b"abc", b"ab") && !same_secret(b"ab", b"abc") && !same_secret(b"", b"a"));
        let (a, b) = (new_token().unwrap(), new_token().unwrap());
        assert!(a != b && token_is_sound(&a) && a.len() == 16);
        assert_eq!(new_id().map(|i| i.len()), Some(10));
        for weak in ["", "short", "0123456789abcde", "0123456789ABCDEF", "0123456789abcdeg", "../../../../etc/x", &"a".repeat(65)] {
            assert!(!token_is_sound(weak), "{weak}");
        }
    }

    #[test]
    fn only_this_pc_by_number_is_a_host() {
        for good in ["192.168.1.20:48654", "10.0.0.5:48654", "127.0.0.1:48654", "169.254.3.4:48654", "[fe80::1]:48654", "[::1]:48654"] {
            assert!(host_ok(Some(good), 48654), "{good}");
        }
        for bad in ["evil.example:48654", "localhost:48654", "192.168.1.20", "192.168.1.20:80", "192.168.1.20:48655", "8.8.8.8:48654", "192.168.1.20:48654x", "192.168.1.20:+48654", "[fe80::1]", "[fe80::1", "", ":48654", "192.168.1.20.evil.example:48654"] {
            assert!(!host_ok(Some(bad), 48654), "{bad}");
        }
        assert!(!host_ok(None, 48654) && host_ok(Some("192.168.1.20"), 80));
        let post = |extra: &str| head(&format!("POST /x HTTP/1.1\r\nHost: 192.168.1.20:48654{extra}")).unwrap();
        assert!(origin_ok(&post("")) && origin_ok(&post("\r\nOrigin: http://192.168.1.20:48654")));
        for bad in ["http://evil.example", "https://192.168.1.20:48654", "null", "http://192.168.1.20:48654.evil.example", ""] {
            assert!(!origin_ok(&post(&format!("\r\nOrigin: {bad}"))), "{bad}");
        }
    }

    #[test]
    fn only_the_local_network_is_answered() {
        for lan in ["127.0.0.1", "10.1.2.3", "172.16.0.1", "172.31.255.255", "192.168.0.1", "169.254.1.1", "::1", "fe80::1", "fd00::1", "fec0::1", "::ffff:192.168.1.1"] {
            assert!(is_lan(lan.parse().unwrap()), "{lan}");
        }
        for wan in ["8.8.8.8", "172.15.0.1", "172.32.0.1", "192.169.0.1", "100.64.0.1", "0.0.0.0", "2001:db8::1", "::ffff:8.8.8.8", "::"] {
            assert!(!is_lan(wan.parse().unwrap()), "{wan}");
        }
    }

    #[test]
    fn wrong_codes_shut_an_address_out_for_a_while() {
        let link = PhoneLink::new(pixo_core::no_wake(), None);
        let mut st = lock(&link.inner.state);
        let (a, b): (IpAddr, IpAddr) = ("192.168.1.9".parse().unwrap(), "192.168.1.10".parse().unwrap());
        let t0 = Instant::now();
        for i in 0..STRIKES - 1 {
            st.strike(a, t0 + Duration::from_secs(u64::from(i)));
            assert!(!st.blocked(a, t0 + Duration::from_secs(u64::from(i))));
        }
        st.strike(a, t0 + Duration::from_secs(20));
        assert!(st.blocked(a, t0 + Duration::from_secs(21)) && !st.blocked(b, t0 + Duration::from_secs(21)));
        assert!(st.blocked(a, t0 + Duration::from_secs(79)) && !st.blocked(a, t0 + Duration::from_secs(81)));
        // slow tries never add up
        for i in 0..50 {
            st.strike(b, t0 + Duration::from_secs(i * 61));
            assert!(!st.blocked(b, t0 + Duration::from_secs(i * 61)));
        }
        // the list of addresses stays small
        for i in 0..2000u32 {
            st.strike(IpAddr::V4(Ipv4Addr::from(0x0A00_0000 + i)), t0);
        }
        assert!(st.strikes.len() <= 256);
    }

    #[test]
    fn names_are_made_safe() {
        for (given, want) in [
            ("photo.jpg", "photo.jpg"),
            ("../../etc/passwd", "passwd"),
            ("..\\..\\Windows\\System32\\evil.dll", "evil.dll"),
            ("C:\\Users\\x\\a.txt", "a.txt"),
            ("C:a.txt", "a.txt"),
            ("/abs/olute", "olute"),
            ("a.txt:hidden", "hidden"),
            ("a.txt::$DATA", "$DATA"),
            ("..", "From phone"),
            ("...", "From phone"),
            (". . .", "From phone"),
            ("", "From phone"),
            ("   ", "From phone"),
            ("\0", "_"),
            ("a\0b\r\nc.txt", "a_b__c.txt"),
            ("a<b>c|d?e*f\".txt", "a_b_c_d_e_f_.txt"),
            (".htaccess", "htaccess"),
            ("name. . .", "name"),
            ("name.txt. ", "name.txt"),
            ("name .txt", "name.txt"),
            ("CON", "_CON"),
            ("con.txt", "_con.txt"),
            ("nul.tar.gz", "_nul.tar.gz"),
            ("COM7.log", "_COM7.log"),
            ("lpt0", "_lpt0"),
            ("AUX .txt", "_AUX.txt"),
            ("CONSOLE.txt", "CONSOLE.txt"),
            ("photo\u{202E}gpj.exe", "photo_gpj.exe"),
            ("été à Paris.jpeg", "été à Paris.jpeg"),
            ("file.averyveryverylongextension", "file"),
        ] {
            assert_eq!(safe_name(given), want, "{given:?}");
        }
        let long = safe_name(&format!("{}.jpg", "x".repeat(500)));
        assert_eq!((long.chars().count(), long.ends_with(".jpg")), (124, true));
        // whatever comes in, what goes out is one plain name
        for wild in ["a/b\\c:d", "\\\\server\\share\\f", "....//....//x", "x/", "x\\", "%2e%2e%2f", "a\u{0}/../b"] {
            let n = safe_name(wild);
            assert!(!n.is_empty() && !n.contains(['/', '\\', ':', '\0']) && n != "." && n != ".." && !n.ends_with(['.', ' ']), "{wild:?} → {n:?}");
        }
    }

    #[test]
    fn made_up_names_become_dated_ones() {
        let when = pixo_core::time::LocalTime { year: 2026, month: 12, day: 1, hour: 20, minute: 49, second: 12, ..Default::default() };
        assert_eq!(nice_name("47920045-540E-4B6A-9C1D-0123456789AB.JPG", &when), "Photo 2026-12-01 20.49.12.jpg");
        assert_eq!(nice_name("image.jpg", &when), "Photo 2026-12-01 20.49.12.jpg");
        assert_eq!(nice_name("IMG.MOV", &when), "Video 2026-12-01 20.49.12.mov");
        assert_eq!(nice_name("file", &when), "Photo 2026-12-01 20.49.12");
        for real in ["Holiday.jpg", "image2.jpg", "IMG_1234.HEIC", "47920045-540E-4B6A-9C1D.jpg", "report.final.pdf"] {
            assert_eq!(nice_name(real, &when), real);
        }
    }

    #[test]
    fn a_name_is_never_taken_twice() {
        let dir = crate::test_dir("phone-free");
        assert_eq!(free_path(&dir, "a.jpg"), dir.join("a.jpg"));
        fs::write(dir.join("a.jpg"), b"1").unwrap();
        assert_eq!(free_path(&dir, "a.jpg"), dir.join("a (2).jpg"));
        fs::write(dir.join("a (2).jpg.part"), b"1").unwrap();
        fs::create_dir(dir.join("a (3).jpg")).unwrap();
        assert_eq!(free_path(&dir, "a.jpg"), dir.join("a (4).jpg"));
        fs::write(dir.join("noext"), b"1").unwrap();
        assert_eq!(free_path(&dir, "noext"), dir.join("noext (2)"));
        // the move that claims a name never replaces a file
        fs::write(dir.join("new.part"), b"new").unwrap();
        assert!(unsafe { MoveFileW(&HSTRING::from(dir.join("new.part").as_path()), &HSTRING::from(dir.join("a.jpg").as_path())) }.is_err());
        assert_eq!(fs::read(dir.join("a.jpg")).unwrap(), b"1");
    }

    #[test]
    fn links_kinds_and_headers() {
        assert_eq!(web_link("  https://example.com/a?b=c#d \n").as_deref(), Some("https://example.com/a?b=c#d"));
        assert_eq!(web_link("HTTP://Example.com").as_deref(), Some("HTTP://Example.com"));
        assert_eq!(web_link("http://[fe80::1]:8080/x").as_deref(), Some("http://[fe80::1]:8080/x"));
        for bad in ["", "example.com", "ftp://example.com", "file:///C:/Windows/System32/calc.exe", "C:\\Windows\\System32\\calc.exe", "javascript:alert(1)", "ms-settings:", "https://", "http:///x", "https://a.com and more", "https://a.com\nhttps://b.com", "https://a.com/\"&calc", "\\\\server\\share", "https://:80/", &format!("https://a.com/{}", "x".repeat(2048))] {
            assert_eq!(web_link(bad), None, "{bad:?}");
        }
        assert_eq!((mime_of("a.JPG"), mime_of("b.mov"), mime_of("c.html"), mime_of("noext")), ("image/jpeg", "video/quicktime", "application/octet-stream", "application/octet-stream"));
        assert!(auto_open_ok(Path::new("a.JPG")) && auto_open_ok(Path::new("b.pdf")));
        for risky in ["a.exe", "a.lnk", "a.bat", "a.js", "a.html", "a.svg", "a.docm", "a.docx", "a.jpg.exe", "noext", "a.url", "a.msi", "a.ps1"] {
            assert!(!auto_open_ok(Path::new(risky)), "{risky}");
        }
        assert_eq!(content_disposition("é \"x\"\r\nSet-Cookie: a.txt"), "attachment; filename=\"_ _x___Set-Cookie: a.txt\"; filename*=UTF-8''%C3%A9%20%22x%22%0D%0ASet-Cookie%3A%20a.txt");
        let head = head_of(200, "text/plain", 3, "");
        assert!(head.starts_with("HTTP/1.1 200 OK\r\n") && head.ends_with("\r\n\r\n") && head.contains("nosniff") && head.contains("no-store") && head.contains("no-referrer") && !head.contains("Access-Control"));
    }

    #[test]
    fn a_photo_is_dated_now_and_nothing_else_moves() {
        let mut data = b"Exif..2024:05:01 10:20:30\0....2023:01:02 03:04:05\0 not:a:date 2024:05:01 10:20:30X 2024-05-01 10:20:30\0".to_vec();
        let before = data.clone();
        assert_eq!(fresh_exif(&mut data, b"2026:12:20 08:09:10"), 2);
        assert_eq!(data.len(), before.len());
        assert_eq!(&data[6..25], b"2026:12:20 08:09:10");
        assert_eq!(&data[30..49], b"2026:12:20 08:09:10");
        assert_eq!(&data[49..], &before[49..], "a date without its NUL, or shaped otherwise, stays");
        assert_eq!(fresh_exif(&mut [], b"2026:12:20 08:09:10"), 0);
        assert_eq!(fresh_exif(&mut b"2024:05:01 10:20:30".to_vec(), b"2026:12:20 08:09:10"), 0);

        let dir = crate::test_dir("phone-fresh");
        let (src, dst) = (dir.join("p.jpg"), dir.join("copy.jpg"));
        let mut photo = vec![0xFFu8, 0xD8];
        photo.extend_from_slice(b"2020:01:01 00:00:00\0");
        photo.extend(std::iter::repeat_n(7u8, 2 << 20));
        photo.extend_from_slice(b"2020:01:01 00:00:00\0"); // (past the first megabyte: left alone)
        fs::write(&src, &photo).unwrap();
        assert!(fresh_photo(&src, &dst, b"2026:12:20 08:09:10"));
        let made = fs::read(&dst).unwrap();
        assert_eq!(made.len(), photo.len());
        assert_eq!((&made[2..21], &made[21..], fs::read(&src).unwrap() == photo), (&b"2026:12:20 08:09:10"[..], &photo[21..], true));
        assert_eq!(exif_stamp(&pixo_core::time::LocalTime { year: 2026, month: 1, day: 2, hour: 3, minute: 4, second: 5, ..Default::default() }), *b"2026:01:02 03:04:05");
    }

    #[test]
    fn queued_drop_preserves_pending_shares_and_cancels_on_stop() {
        let dir = crate::test_dir("phone-queue");
        let file = dir.join("sample.jpg");
        fs::write(&file, b"sample").unwrap();
        let link = PhoneLink::new(pixo_core::no_wake(), None);
        // Local state only. No listener, no transfer and no real phone.
        lock(&link.inner.state).run = Some(Arc::new(Run {
            stop: AtomicBool::new(false), port: 0, token: String::new(),
        }));
        let wait = || {
            let until = Instant::now() + Duration::from_secs(5);
            while lock(&link.inner.state).preparing {
                assert!(Instant::now() < until);
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        assert!(link.queue_files(vec![dir.join("missing")]));
        assert!(link.queue_files(vec![file.clone(); 250]));
        wait();
        let before = link.snapshot();
        assert_eq!((before.items.len(), before.queued), (200, 50));
        let oldest = before.items.last().unwrap().id.clone();
        link.remove_item(&before.items[0].id);
        wait();
        assert_eq!(link.snapshot().queued, 49);
        assert_eq!(link.snapshot().items.last().unwrap().id, oldest);
        lock(&link.inner.state).items[2].delivered = true;
        assert!(link.inner.pump());
        wait();
        assert_eq!(link.snapshot().queued, 48);
        link.stop();
        assert_eq!(link.snapshot().queued, 0);
        assert!(file.exists());
    }

    #[test]
    fn phone_preview_tracks_edits_and_removal_of_the_original() {
        let dir = crate::test_dir("phone-cache");
        let link = PhoneLink::new(pixo_core::no_wake(), None);
        let path = dir.join("photo.jpg");
        fs::write(&path, b"first").unwrap();
        let id = link.share_file(&path).unwrap().id;
        let stop = AtomicBool::new(false);
        let first = link.inner.fresh(&id, &stop).unwrap();
        assert_ne!(first, path);
        fs::write(&path, b"edited").unwrap();
        assert_eq!(fs::read(link.inner.fresh(&id, &stop).unwrap()).unwrap(), b"edited");
        fs::remove_file(&path).unwrap();
        assert_eq!(link.inner.fresh(&id, &stop), None);
        link.remove_item(&id);
        assert!(!first.exists());
    }

    #[test]
    fn sharing_lists_and_forgets() {
        let dir = crate::test_dir("phone-share");
        let link = PhoneLink::new(pixo_core::no_wake(), None);
        let file = dir.join("ü doc.pdf");
        fs::write(&file, b"12345").unwrap();
        let a = link.share_file(&file).unwrap();
        assert_eq!((a.name.as_str(), a.size, a.incoming, a.id.len()), ("ü doc.pdf", 5, false, 10));
        assert!(link.share_file(&dir).is_none() && link.share_file(&dir.join("missing")).is_none());
        let b = link.share_text(&"x".repeat(100)).unwrap();
        assert_eq!((b.name.chars().count(), b.size, b.text.as_deref().map(str::len)), (61, 100, Some(100)));
        let snap = link.snapshot();
        assert_eq!((snap.running, snap.items.len(), snap.items[0].id == b.id, snap.busy, snap.address), (false, 2, true, false, None));
        link.remove_item(&a.id);
        assert!(file.exists(), "the user's file is never deleted");
        link.clear_items();
        assert!(link.snapshot().items.is_empty() && link.take_events().is_empty());
        let o = PhoneOptions::from_settings(&Settings::default());
        assert!(o.port != 0 && token_is_sound(&o.token) == (o.token.len() >= 16));
    }

    // ── below: a real server on this PC's own loopback, a real socket (`-- --include-ignored`) ──

    fn ask(port: u16, request: &[u8]) -> (u16, String, Vec<u8>) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        s.write_all(request).unwrap();
        let mut all = Vec::new();
        let _ = s.read_to_end(&mut all);
        let Some(end) = find(&all, b"\r\n\r\n") else { return (0, String::new(), Vec::new()) };
        let head = String::from_utf8_lossy(&all[..end]).into_owned();
        (head.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0), head, all[end + 4..].to_vec())
    }

    fn get(port: u16, path: &str) -> (u16, String, Vec<u8>) {
        ask(port, format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUser-Agent: test (iPhone)\r\n\r\n").as_bytes())
    }

    fn post(port: u16, path: &str, body: &[u8]) -> (u16, String, Vec<u8>) {
        let mut req = format!("POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes();
        req.extend_from_slice(body);
        ask(port, &req)
    }

    #[test]
    #[ignore]
    fn live_link_on_loopback() {
        let dir = crate::test_dir("phone-live");
        let inbox = dir.join("inbox ü");
        let link = PhoneLink::new(pixo_core::no_wake(), Some(b"\x89PNG-logo".to_vec()));
        let started = Instant::now();
        let on = link.start(&PhoneOptions { folder: inbox.clone(), port: 0, ..Default::default() }).unwrap();
        println!("start: {} ms", started.elapsed().as_millis());
        let (port, t) = (on.port, on.token.clone());
        assert!(link.is_running() && port != 0 && token_is_sound(&t));
        assert_eq!(link.start(&PhoneOptions::default()).unwrap(), on, "already on: the same link");

        // the page, with the code only
        let started = Instant::now();
        let (code, head, body) = get(port, &format!("/{t}"));
        println!("page: {} ms, {} bytes", started.elapsed().as_millis(), body.len());
        let page = String::from_utf8(body).unwrap();
        assert_eq!(code, 200);
        assert!(page.contains("<h1>") && page.contains(&format!("/{t}/logo.png")));
        let nonce = head.split("'nonce-").nth(1).and_then(|s| s.split('\'').next()).unwrap().to_string();
        assert!(nonce.len() == 32 && page.contains(&format!("<script nonce=\"{nonce}\">")) && head.contains("default-src 'none'") && head.contains("frame-ancestors 'none'"));
        assert!(head.contains("nosniff") && head.contains("no-referrer") && head.contains("no-store") && !head.to_lowercase().contains("access-control"));
        assert_eq!(get(port, &format!("/{t}/logo.png")).2, b"\x89PNG-logo");
        assert_eq!(link.take_events(), [PhoneEvent::PhoneSeen { first: true }]);
        assert_eq!(link.snapshot().phone.as_deref(), Some("iPhone"));

        // without it, or as another host, or malformed: nothing
        assert_eq!(get(port, "/").0, 404);
        assert_eq!(get(port, "/favicon.ico").0, 404);
        assert_eq!(get(port, &format!("/{t}/f/../../secret")).0, 404);
        assert_eq!(ask(port, format!("GET /{t} HTTP/1.1\r\nHost: evil.example:{port}\r\n\r\n").as_bytes()).0, 400);
        assert_eq!(ask(port, format!("GET /{t} HTTP/1.1\r\n\r\n").as_bytes()).0, 400);
        assert_eq!(ask(port, format!("POST /{t}/text HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://evil.example\r\nContent-Length: 2\r\n\r\nhi").as_bytes()).0, 403);
        assert_eq!(ask(port, format!("POST /{t}/up?n=a HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n").as_bytes()).0, 411);
        assert_eq!(ask(port, format!("POST /{t}/up?n=a HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nTransfer-Encoding: chunked\r\n\r\n").as_bytes()).0, 501);
        assert_eq!(ask(port, &vec![b'A'; MAX_HEAD + 4096]).0, 0, "an endless header is dropped");
        assert_eq!(post(port, &format!("/{t}/text"), &vec![b'x'; MAX_TEXT_BYTES + 1]).0, 413);
        assert_eq!(post(port, &format!("/{t}/text"), b"\xFF\xFE").0, 400);

        // a file from the phone: a hostile name lands as a plain one, inside the folder, never over another
        let payload: Vec<u8> = (0..700_000u32).map(|i| (i % 251) as u8).collect();
        let started = Instant::now();
        assert_eq!(post(port, &format!("/{t}/up?n=..%2F..%2F..%5Cevil%3Astream.bin&t=1"), &payload).0, 200);
        println!("upload 700 KB: {} ms", started.elapsed().as_millis());
        assert_eq!(fs::read(inbox.join("stream.bin")).unwrap(), payload);
        assert_eq!(post(port, &format!("/{t}/up?n=stream.bin"), b"second").0, 200);
        assert_eq!((fs::read(inbox.join("stream (2).bin")).unwrap(), fs::read(inbox.join("stream.bin")).unwrap().len()), (b"second".to_vec(), 700_000));
        assert_eq!(fs::read_dir(&inbox).unwrap().count(), 2, "no staging file left, nothing outside");
        assert!(!dir.join("evil").exists() && fs::read_dir(&dir).unwrap().count() == 1);
        assert!(fs::read_to_string(format!("{}:Zone.Identifier", inbox.join("stream.bin").display())).is_ok_and(|z| z.contains("ZoneId=3")));
        let events = link.take_events();
        assert!(matches!(&events[..], [PhoneEvent::FileArrived { path, auto_open_ok: false, .. }, PhoneEvent::FileArrived { .. }] if path == &inbox.join("stream.bin")), "{events:?}");
        // cut short: nothing kept
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(format!("POST /{t}/up?n=cut.bin HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 1000\r\n\r\nonly this").as_bytes()).unwrap();
        drop(s);
        let waited = Instant::now();
        while !link.take_events().iter().any(|e| matches!(e, PhoneEvent::FileFailed { .. })) {
            assert!(waited.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(fs::read_dir(&inbox).unwrap().count(), 2);

        // text and a link
        assert_eq!(post(port, &format!("/{t}/text"), "  https://example.com/é  ".as_bytes()).0, 200);
        assert_eq!(post(port, &format!("/{t}/text"), b"   ").0, 200);
        let events = link.take_events();
        assert!(matches!(&events[..], [PhoneEvent::TextArrived { text, link: Some(l), .. }] if text == "https://example.com/é" && l == text), "{events:?}");

        // shared with the phone: listed, fetched by its id only
        let doc = dir.join("shared é.txt");
        fs::write(&doc, &payload).unwrap();
        let item = link.share_file(&doc).unwrap();
        link.share_text("hello phone").unwrap();
        let (code, _, body) = get(port, &format!("/{t}/shared"));
        let list: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!((code, list.as_array().map(Vec::len), &list[0]["text"], &list[1]["id"], &list[1]["file"]), (200, Some(2), &"hello phone".into(), &item.id.clone().into(), &true.into()));
        assert!(!String::from_utf8_lossy(&body).contains("phone-live"), "never a path");
        let started = Instant::now();
        let (code, head, body) = get(port, &format!("/{t}/f/{}", item.id));
        println!("download 700 KB: {} ms", started.elapsed().as_millis());
        assert_eq!((code, body == payload), (200, true));
        assert!(head.contains("attachment; filename=\"shared _.txt\"; filename*=UTF-8''shared%20%C3%A9.txt") && head.contains("Content-Security-Policy: sandbox"));
        assert_eq!(link.take_events(), [PhoneEvent::Delivered { id: item.id.clone() }]);
        assert!(link.snapshot().items.iter().any(|i| i.id == item.id && i.delivered && !i.sending && i.bytes == 700_000));
        assert_eq!(get(port, &format!("/{t}/f/0000000000")).0, 404);
        link.remove_item(&item.id);
        assert_eq!(get(port, &format!("/{t}/f/{}", item.id)).0, 404);

        // guessing the code: shut out after ten tries, even with the right one
        for i in 0..STRIKES {
            assert_eq!(get(port, &format!("/{i:016x}")).0, 404);
        }
        assert_eq!(get(port, &format!("/{t}")).0, 429);

        // off: the port is closed, the threads gone
        let started = Instant::now();
        link.stop();
        println!("stop: {} ms", started.elapsed().as_millis());
        assert!(!link.is_running() && link.snapshot().address.is_none() && link.inner.active.load(Ordering::SeqCst) == 0);
        assert!(TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, port)), Duration::from_millis(500)).is_err());
        assert!(link.take_events().contains(&PhoneEvent::Stopped { idle: false }));
        link.stop();
    }

    #[test]
    #[ignore]
    fn live_stops_by_itself_and_cuts_slow_clients() {
        let dir = crate::test_dir("phone-idle");
        let link = PhoneLink::new(pixo_core::no_wake(), None);
        let on = link.start(&PhoneOptions { folder: dir, port: 0, stop_after_min: 1, ..Default::default() }).unwrap();
        // a client that connects and says nothing is dropped after ten seconds, and never holds the link's stop
        let mut quiet = TcpStream::connect(("127.0.0.1", on.port)).unwrap();
        let started = Instant::now();
        let mut buf = [0u8; 8];
        assert_eq!(quiet.read(&mut buf).unwrap_or(0), 0);
        println!("silent client dropped after {} ms", started.elapsed().as_millis());
        assert!(started.elapsed() >= Duration::from_secs(9) && started.elapsed() < Duration::from_secs(15));
        // more connections than allowed from one address: the extra ones are closed at once
        let held: Vec<TcpStream> = (0..MAX_PER_PEER + 3).map(|_| TcpStream::connect(("127.0.0.1", on.port)).unwrap()).collect();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(lock(&link.inner.state).conns.len(), MAX_PER_PEER);
        drop(held);
        // quiet for a minute (made to look so): off by itself
        lock(&link.inner.state).last_activity = Instant::now() - Duration::from_secs(61);
        link.inner.idle.notify_all();
        let waited = Instant::now();
        while link.is_running() {
            assert!(waited.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(link.take_events().contains(&PhoneEvent::Stopped { idle: true }));
    }

    #[test]
    #[ignore]
    fn live_this_pc_has_an_address_or_none() {
        let started = Instant::now();
        let ip = lan_address();
        println!("lan address: {} ({} ms)", if ip.is_some() { "found" } else { "none" }, started.elapsed().as_millis());
        assert!(ip.is_none_or(|ip| is_lan(IpAddr::V4(ip)) && !ip.is_loopback()));
    }
}
