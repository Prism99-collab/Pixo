//! The Downloads page's engine: any link in, a file out.
//!  • a link straight to a file (a zip, a PDF, an installer, a picture, a video file…): Pixo downloads it itself;
//!  • a page with videos or music on it (YouTube, TikTok, Instagram, X, Reddit, SoundCloud and ~1,800 more): yt-dlp,
//!    with ffmpeg joining the best picture with its sound (or making the MP3) and QuickJS for YouTube's full list;
//!  • any other page: the picture or video it shares (what a link preview shows).
//!
//! The three tools are not shipped with Pixo 3: `crate::heavy` fetches them the first time a download needs them
//! (the job says so while it waits). `Grab` is the page's list without its screen: jobs, the "at once" limit,
//! progress, pictures, and `downloads.json`.

pub mod music;
pub mod spotify;

use crate::heavy::{self, Tool, ToolError};
use crate::{is_cancelled, lock, new_cancel, Cancel};
use pixo_core::http::{self, Request, Response};
use pixo_core::settings::Settings;
use pixo_core::{log, log_err, Wake};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Seek, SeekFrom, Write};
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};

const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

// ───────────────────────────── plain data ─────────────────────────────

/// How a link is taken.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// Pixo picks.
    #[default]
    Auto,
    Video,
    Audio,
    /// Every picture on a page.
    Images,
    /// The page itself (PDF or HTML).
    Page,
    /// The link as it is.
    File,
}

impl Mode {
    pub const ALL: [Mode; 6] = [Mode::Auto, Mode::Video, Mode::Audio, Mode::Images, Mode::Page, Mode::File];

    /// The word settings.json and downloads.json use. Instant.
    pub fn key(self) -> &'static str {
        match self {
            Mode::Auto => "auto",
            Mode::Video => "video",
            Mode::Audio => "audio",
            Mode::Images => "images",
            Mode::Page => "page",
            Mode::File => "file",
        }
    }

    /// Anything unknown is `Auto`. Instant.
    pub fn from_key(key: &str) -> Mode {
        Mode::ALL.into_iter().find(|m| m.key() == key).unwrap_or_default()
    }
}

/// What a download is (the page colours each kind).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    Video,
    Audio,
    Images,
    Page,
    #[default]
    File,
}

impl Kind {
    pub fn key(self) -> &'static str {
        match self {
            Kind::Video => "video",
            Kind::Audio => "audio",
            Kind::Images => "images",
            Kind::Page => "page",
            Kind::File => "file",
        }
    }

    fn from_key(key: &str) -> Kind {
        match key {
            "video" => Kind::Video,
            "audio" => Kind::Audio,
            "images" | "image" => Kind::Images,
            "page" => Kind::Page,
            _ => Kind::File,
        }
    }
}

/// What a saved file or folder is, by its name. Instant (one look at the disk).
pub fn kind_of(path: &Path, mode: Mode) -> Kind {
    if path.is_dir() {
        return if mode == Mode::Audio { Kind::Audio } else { Kind::Images };
    }
    if mode == Mode::Page {
        return Kind::Page;
    }
    match path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default().as_str() {
        "mp3" | "m4a" | "opus" | "ogg" | "wav" | "flac" | "aac" => Kind::Audio,
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "avif" | "bmp" | "svg" | "heic" => Kind::Images,
        "mp4" | "webm" | "mkv" | "mov" | "avi" | "m4v" => Kind::Video,
        "html" | "htm" | "mhtml" => Kind::Page,
        _ => Kind::File,
    }
}

/// What a running download is busy with, when it isn't simply downloading.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    None,
    /// Fetching yt-dlp / ffmpeg for the first time ("Getting the download tools…"); `done`/`total` are that fetch's.
    Tools(Tool, heavy::Step),
    /// "Reading the page…"
    Read,
    FindSong,
    TagSong,
    /// "Drawing the page…"
    Page,
    /// "Joining picture and sound…"
    Join,
    /// "Making the MP3…"
    Audio,
}

/// How a download is going. Unknown numbers are -1, unknown texts empty.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub title: String,
    pub stage: Stage,
    pub file: String,
    /// Bytes (pictures of a page: how many were tried, of how many).
    pub done: i64,
    pub total: i64,
    /// Bytes a second.
    pub speed: f64,
    /// Seconds left.
    pub eta: f64,
    pub files: u32,
    /// What the site says about it: its picture's address, how long it lasts (s), its height (px).
    pub thumb_url: String,
    pub duration: f64,
    pub height: i32,
}

impl Default for State {
    fn default() -> Self {
        State { title: String::new(), stage: Stage::None, file: String::new(), done: -1, total: -1, speed: -1.0, eta: -1.0, files: 0, thumb_url: String::new(), duration: -1.0, height: -1 }
    }
}

impl State {
    /// 0 to 1, `None` while the size isn't known. Instant.
    pub fn fraction(&self) -> Option<f64> {
        (self.total > 0 && self.done >= 0).then(|| (self.done as f64 / self.total as f64).clamp(0.0, 1.0))
    }
}

/// The choices a download is made with (Settings → Downloads and the page's chips).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub folder: PathBuf,
    pub mode: Mode,
    /// "best", or a height: "2160", "1440", "1080", "720", "480".
    pub quality: String,
    /// "mp3" or "m4a".
    pub audio_format: String,
    /// A page saved as "pdf" or "html".
    pub page_format: String,
    /// Pictures: leave out icons and other small ones.
    pub large_images_only: bool,
    /// A playlist link takes every video in it.
    pub playlist: bool,
    /// Once done: "open", "folder" (shown selected) or anything else for nothing.
    pub then: String,
}

impl Options {
    /// The user's choices, for a link taken as `mode`. Instant.
    pub fn from_settings(s: &Settings, mode: Mode) -> Options {
        Options {
            folder: if s.dl_folder.trim().is_empty() { pixo_core::paths::downloads_dir() } else { PathBuf::from(&s.dl_folder) },
            mode,
            quality: s.dl_quality.clone(),
            audio_format: s.dl_audio.clone(),
            page_format: s.dl_page.clone(),
            large_images_only: s.dl_large_images,
            playlist: s.dl_playlist,
            then: s.dl_then.clone(),
        }
    }
}

/// Why a download didn't happen, in plain English words (shown as they are, through `loc::tr`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GrabError {
    pub message: String,
    /// yt-dlp found no video or music at the link.
    pub no_media: bool,
    pub cancelled: bool,
    /// No connection (or the tools couldn't be fetched for that reason).
    pub offline: bool,
}

fn fail(message: impl Into<String>) -> GrabError {
    GrabError { message: message.into(), ..Default::default() }
}

fn stopped() -> GrabError {
    GrabError { message: "Stopped".into(), cancelled: true, ..Default::default() }
}

/// pixo_core::http's error, as the page says it.
fn net(e: String) -> GrabError {
    if ["server not found", "couldn't connect", "timed out", "connection lost"].iter().any(|w| e.contains(w)) {
        GrabError { message: "No connection · try again".into(), offline: true, ..Default::default() }
    } else {
        fail(format!("The download failed ({e})"))
    }
}

type Report<'a> = &'a mut (dyn FnMut(&State) + Send);

// ───────────────────────────── links ─────────────────────────────

/// A web address taken apart: http or https only, no sign-in part, no spaces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    scheme: String,
    /// host[:port], lowercase.
    authority: String,
    /// Starts with `/`.
    path: String,
    /// With its `?`, or empty.
    query: String,
}

impl Link {
    /// `None` for anything that isn't a plain http(s) address. Instant.
    pub fn parse(text: &str) -> Option<Link> {
        let text = text.trim();
        if text.len() > 8000 || text.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return None;
        }
        let (scheme, rest) = text.split_once("://")?;
        let scheme = scheme.to_ascii_lowercase();
        if scheme != "http" && scheme != "https" {
            return None;
        }
        let rest = rest.split('#').next().unwrap_or("");
        let end = rest.find(['/', '?', '\\']).unwrap_or(rest.len());
        let authority = rest[..end].to_ascii_lowercase();
        // (name:password@host is refused: it's how a link pretends to be another site, and it would end up in logs)
        if authority.is_empty() || authority.contains('@') || authority.starts_with(':') || authority.starts_with('.') {
            return None;
        }
        let tail = &rest[end..];
        let (path, query) = match tail.find('?') {
            Some(q) => (&tail[..q], &tail[q..]),
            None => (tail, ""),
        };
        let path = if path.is_empty() { "/".to_string() } else { path.replace('\\', "/") };
        Some(Link { scheme, authority, path, query: query.to_string() })
    }

    /// The host without its port. Instant.
    pub fn host(&self) -> &str {
        if self.authority.starts_with('[') {
            return self.authority.find(']').map_or(&self.authority, |e| &self.authority[..=e]);
        }
        match self.authority.rsplit_once(':') {
            Some((h, port)) if port.bytes().all(|b| b.is_ascii_digit()) => h,
            _ => &self.authority,
        }
    }

    /// The host as shown ("www." left out). Instant.
    pub fn site(&self) -> &str {
        self.host().strip_prefix("www.").unwrap_or(self.host())
    }

    pub fn as_string(&self) -> String {
        format!("{}://{}{}{}", self.scheme, self.authority, self.path, self.query)
    }

    /// An address written inside this page (`/a.png`, `../b`, `//cdn/x`, a full one), as a full address.
    fn join(&self, raw: &str) -> Option<Link> {
        let raw = raw.trim();
        if let Some(rest) = raw.strip_prefix("//") {
            return Link::parse(&format!("{}://{rest}", self.scheme));
        }
        // another scheme (mailto:, javascript:, data:) is not a web address
        let head = &raw[..raw.find(['/', '?', '#']).unwrap_or(raw.len())];
        if let Some((scheme, _)) = head.split_once(':') {
            return (!scheme.is_empty() && scheme.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))).then(|| Link::parse(raw)).flatten();
        }
        let raw = raw.split('#').next().unwrap_or("");
        let (p, q) = match raw.find('?') {
            Some(i) => (&raw[..i], &raw[i..]),
            None => (raw, ""),
        };
        let (path, query) = if p.is_empty() {
            (self.path.clone(), if q.is_empty() { self.query.clone() } else { q.to_string() })
        } else if p.starts_with(['/', '\\']) {
            (p.replace('\\', "/"), q.to_string())
        } else {
            let dir = &self.path[..=self.path.rfind('/').unwrap_or(0)];
            (format!("{dir}{}", p.replace('\\', "/")), q.to_string())
        };
        // "." and ".." taken out
        let mut parts: Vec<&str> = Vec::new();
        let ends_open = path.ends_with('/') || path.ends_with("/.") || path.ends_with("/..");
        for part in path.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                other => parts.push(other),
            }
        }
        let mut path = format!("/{}", parts.join("/"));
        if ends_open && path.len() > 1 {
            path.push('/');
        }
        let link = Link { scheme: self.scheme.clone(), authority: self.authority.clone(), path, query };
        Link::parse(&link.as_string())
    }
}

/// Accept app share sheets (title, URL and trailing credit), Markdown and plain links.
/// Keep the original query and fragment intact for signed URLs and media extractors.
pub fn url_from_text(text: &str) -> Option<String> {
    let text = text.trim();
    let mut bare = None;
    for (i, word) in text.split_whitespace().enumerate() {
        let token = word.split_once("](").map_or(word, |(_, dest)| dest);
        let mut raw = token.trim_start_matches(['<', '(', '[', '"', '“', '‘', '\'']);
        if raw.len() > 8000 {
            continue;
        }
        if raw != text {
            raw = raw.trim_end_matches(['>', '"', '”', '’', '\'', '.', ',', '!', '。', '，']);
            for (open, close) in [('(', ')'), ('[', ']')] {
                if raw.ends_with(close) && raw.matches(close).count() > raw.matches(open).count() {
                    raw = &raw[..raw.len() - 1];
                }
            }
        }
        if raw.contains("://") {
            if Link::parse(raw).is_some() {
                return Some(raw.to_owned());
            }
        } else if bare.is_none() && raw.contains('.') && !raw.contains('\\') {
            let url = format!("https://{raw}");
            if let Some(link) = Link::parse(&url) {
                let host = link.host();
                if host.contains('.') && host.split('.').all(|part| !part.is_empty() && part.chars().all(|c| c.is_alphanumeric() || c == '-'))
                    && (i == 0 || raw.contains('/') || is_media_host(host))
                {
                    bare = Some(url);
                }
            }
        }
    }
    bare
}

/// "spotify:album:4aawyAB9vmqN3uQ7FjRGTy" as the web address it stands for.
fn spotify_address(text: &str) -> Option<String> {
    let mut parts = text.trim().strip_prefix("spotify:")?.split(':');
    let mut kind = parts.next()?;
    if kind == "user" {
        parts.next().filter(|name| !name.is_empty())?;
        kind = parts.next().filter(|kind| *kind == "playlist")?;
    }
    let id = parts.next()?;
    (matches!(kind, "track" | "album" | "playlist" | "artist") && id.len() == 22 && id.bytes().all(|c| c.is_ascii_alphanumeric()) && parts.next().is_none())
        .then(|| format!("https://open.spotify.com/{kind}/{id}"))
}

pub fn link_from_text(text: &str) -> Option<Link> {
    Link::parse(&url_from_text(text)?)
}

/// Sites known to be pages of videos or music: straight to yt-dlp, no need to look first.
const MEDIA_HOSTS: &[&str] = &[
    "youtube.com", "youtu.be", "tiktok.com", "instagram.com", "x.com", "twitter.com", "facebook.com", "fb.watch", "reddit.com", "redd.it", "twitch.tv", "vimeo.com",
    "dailymotion.com", "bilibili.com", "pinterest.", "tumblr.com", "streamable.com", "kick.com", "rumble.com",
    "threads.net", "threads.com", "snapchat.com", "linkedin.com", "9gag.com", "imgur.com", "vk.com", "ok.ru",
    "fb.com", "fb.me", "dai.ly", "pin.it", "b23.tv", "youtube-nocookie.com", "t.co", "medal.tv",
];

const MUSIC_HOSTS: &[&str] = &["soundcloud.com", "snd.sc", "bandcamp.com", "mixcloud.com", "music.youtube.com", "audiomack.com", "hearthis.at"];

fn on_domain(host: &str, domain: &str) -> bool {
    host == domain || host.strip_suffix(domain).is_some_and(|front| front.ends_with('.'))
}

fn is_media_host(host: &str) -> bool {
    MEDIA_HOSTS.iter().chain(MUSIC_HOSTS).any(|h| match h.strip_suffix('.') {
        // "pinterest." has many endings (pinterest.com, pinterest.co.uk…)
        Some(stem) => host.split('.').any(|label| label == stem),
        // the site itself or a part of it (m.youtube.com), not a name that merely ends alike (netflix.com isn't x.com)
        None => on_domain(host, h),
    })
}

/// Fast hint for the queue and page. Auto still probes unknown hosts for direct attachments.
pub fn suggested_mode(link: &Link) -> Mode {
    let host = link.host();
    let ext = extension(&link.path).to_ascii_lowercase();
    if matches!(ext.as_str(), ".m3u8" | ".mpd") {
        Mode::Video
    } else if matches!(host, "i.redd.it" | "preview.redd.it" | "external-preview.redd.it" | "i.imgur.com")
        || matches!(ext.as_str(), ".jpg" | ".jpeg" | ".png" | ".webp" | ".gif" | ".mp4" | ".webm" | ".mov" | ".mp3" | ".m4a" | ".wav" | ".flac" | ".ogg")
    {
        Mode::File
    } else if MUSIC_HOSTS.iter().any(|domain| on_domain(host, domain)) || music::recognizes(link) {
        Mode::Audio
    } else if is_media_host(host) {
        Mode::Video
    } else {
        Mode::Auto
    }
}

/// SoundCloud shares open a track or set, even when the last download was
/// a video. Leave actual file links and page/image capture untouched.
pub fn soundcloud_audio(link: &Link) -> bool {
    (on_domain(link.host(), "soundcloud.com") || link.host() == "snd.sc")
        && suggested_mode(link) == Mode::Audio
}

// ───────────────────────────── names ─────────────────────────────

/// A name's extension with its dot ("" when it has none). Instant.
fn extension(name: &str) -> &str {
    match name.rfind('.') {
        Some(i) if i + 1 < name.len() => &name[i..],
        _ => "",
    }
}

/// A name Windows can hold and that stays in its folder: no path separators or other forbidden characters, no
/// trailing dots or spaces, not a device name (CON, NUL, COM1…), 150 characters at most. Instant.
pub fn safe_name(name: &str) -> String {
    let cleaned: String = name.chars().map(|c| if c < ' ' || matches!(c, '"' | '<' | '>' | '|' | ':' | '*' | '?' | '\\' | '/') { '_' } else { c }).collect();
    let mut s = cleaned.trim().trim_end_matches(['.', ' ']).to_string();
    if s.chars().count() > 150 {
        let ext: String = extension(&s).to_string();
        let ext_len = ext.chars().count();
        s = if ext_len < 20 { s.chars().take(150 - ext_len).collect::<String>() + &ext } else { s.chars().take(150).collect() };
        s = s.trim_end_matches(['.', ' ']).to_string();
    }
    let stem = s.split('.').next().unwrap_or("").trim().to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit());
    if device {
        s.insert(0, '_');
    }
    if s.is_empty() {
        "download".into()
    } else {
        s
    }
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut s = OsString::from(path.as_os_str());
    s.push(suffix);
    PathBuf::from(s)
}

/// A name not taken yet in the folder ("file (2).zip").
fn free(folder: &Path, name: &str) -> PathBuf {
    let ext = extension(name);
    let stem = &name[..name.len() - ext.len()];
    let mut path = folder.join(name);
    let mut i = 2;
    while path.exists() || with_suffix(&path, ".part").exists() {
        path = folder.join(format!("{stem} ({i}){ext}"));
        i += 1;
    }
    path
}

// Checking a name then opening it with create() lets simultaneous downloads
// truncate each other. Reserve the staging file and publish without replacing
// anything that arrived in the destination while the transfer was running.
struct PendingFile {
    target: PathBuf,
    part: PathBuf,
}

impl PendingFile {
    fn reserve(folder: &Path, name: &str) -> Result<Self, GrabError> {
        // Advance after a collision even when a dangling symlink or stale
        // network listing makes exists() return false.
        let ext = extension(name);
        let stem = &name[..name.len() - ext.len()];
        let mut target = folder.join(name);
        for i in 2..=10001 {
            let part = with_suffix(&target, ".part");
            if target.exists() {
                target = folder.join(format!("{stem} ({i}){ext}"));
                continue;
            }
            match File::create_new(&part) {
                Ok(_) => return Ok(Self { target, part }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    target = folder.join(format!("{stem} ({i}){ext}"));
                }
                Err(e) => return Err(fail(format!("The file couldn't be written ({e})"))),
            }
        }
        Err(fail("No free file name"))
    }

    fn publish(mut self, folder: &Path, name: &str, cancel: &Cancel) -> Result<PathBuf, GrabError> {
        loop {
            if is_cancelled(cancel) { return Err(stopped()); }
            match move_new(&self.part, &self.target) {
                Ok(()) => {
                    self.part.clear(); // another job may immediately claim this staging name
                    return Ok(std::mem::take(&mut self.target));
                }
                Err(_) if self.target.exists() => self.target = free(folder, name),
                Err(e) => return Err(fail(format!("The file couldn't be saved ({e})"))),
            }
        }
    }
}

impl Drop for PendingFile {
    fn drop(&mut self) {
        if !self.part.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.part);
        }
    }
}

fn move_new(source: &Path, target: &Path) -> std::io::Result<()> {
    use windows_core::HSTRING;
    unsafe {
        windows::Win32::Storage::FileSystem::MoveFileW(
            &HSTRING::from(source.as_os_str()), &HSTRING::from(target.as_os_str()),
        )
    }.map_err(Into::into)
}

fn percent_decode(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
        match (b[i], b.get(i + 1).copied().and_then(hex), b.get(i + 2).copied().and_then(hex)) {
            (b'%', Some(h), Some(l)) => {
                out.push(h << 4 | l);
                i += 3;
            }
            (c, _, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// A `Content-Disposition` header: (it says "attachment", the file name it gives).
fn disposition(value: &str) -> (bool, Option<String>) {
    // cut at the `;` outside quotes
    let mut parts = Vec::new();
    let (mut quoted, mut start) = (false, 0);
    for (i, c) in value.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ';' if !quoted => {
                parts.push(&value[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&value[start..]);
    let attachment = parts[0].trim().eq_ignore_ascii_case("attachment");
    let (mut plain, mut star) = (None, None);
    for part in &parts[1..] {
        let Some((key, v)) = part.split_once('=') else { continue };
        let (key, v) = (key.trim().to_ascii_lowercase(), v.trim());
        if key == "filename*" {
            // charset'language'percent-encoded
            let mut bits = v.splitn(3, '\'');
            if let (Some(charset), Some(_), Some(encoded)) = (bits.next(), bits.next(), bits.next()) {
                let bytes = percent_decode(encoded);
                star = Some(if charset.eq_ignore_ascii_case("iso-8859-1") { bytes.iter().map(|&b| b as char).collect() } else { String::from_utf8_lossy(&bytes).into_owned() });
            }
        } else if key == "filename" {
            let v = v.strip_prefix('"').and_then(|x| x.strip_suffix('"')).map_or_else(|| v.to_string(), |x| x.replace("\\\"", "\""));
            plain = Some(v);
        }
    }
    (attachment, star.or(plain))
}

fn media_type(head: &Response) -> String {
    head.header("content-type").unwrap_or("").split(';').next().unwrap_or("").trim().to_ascii_lowercase()
}

/// A file's name: the one the server gives, else the link's last part, with an extension from its type.
fn name_of(head: &Response, link: &Link) -> String {
    let mut name = head.header("content-disposition").and_then(|v| disposition(v).1).map(|n| n.trim_matches(['"', ' ']).to_string()).unwrap_or_default();
    if name.trim().is_empty() {
        let last = link.path.split('/').rfind(|p| !p.is_empty()).unwrap_or("");
        name = String::from_utf8_lossy(&percent_decode(last)).into_owned();
    }
    if name.trim().is_empty() {
        name = "download".into();
    }
    if !(2..=6).contains(&extension(&name).chars().count()) {
        name += match media_type(head).as_str() {
            "image/jpeg" => ".jpg",
            "image/png" => ".png",
            "image/gif" => ".gif",
            "image/webp" => ".webp",
            "image/avif" => ".avif",
            "image/svg+xml" => ".svg",
            "video/mp4" => ".mp4",
            "video/webm" => ".webm",
            "audio/mpeg" => ".mp3",
            "audio/mp4" => ".m4a",
            "audio/ogg" => ".ogg",
            "audio/wav" => ".wav",
            "application/pdf" => ".pdf",
            "application/zip" => ".zip",
            "application/x-7z-compressed" => ".7z",
            "application/x-rar-compressed" => ".rar",
            "application/x-msdownload" | "application/vnd.microsoft.portable-executable" => ".exe",
            "application/x-msi" => ".msi",
            "text/plain" => ".txt",
            _ => "",
        };
    }
    safe_name(&name)
}

/// Files that run when opened: "open when done" shows these in their folder instead.
pub fn runs_when_opened(path: &Path) -> bool {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    ["exe", "msi", "msix", "appx", "bat", "cmd", "com", "scr", "pif", "ps1", "vbs", "vbe", "js", "jse", "wsf", "wsh", "hta", "jar", "lnk", "reg", "cpl", "msc", "url", "iso", "img", "vhd"].contains(&ext.as_str())
}

/// Marks a file as come from the internet (what browsers do), so Windows checks it before it runs.
pub(crate) fn mark_from_web(path: &Path) {
    let _ = fs::write(with_suffix(path, ":Zone.Identifier"), "[ZoneTransfer]\r\nZoneId=3\r\n");
}

// ───────────────────────────── HTTP ─────────────────────────────

fn request(url: &str) -> Request {
    Request::get(url).header("User-Agent", USER_AGENT)
}

/// The answer's status and headers; the body is left unread.
fn head_of(link: &Link) -> Result<Response, String> {
    http::send_stream(&request(&link.as_string()), &mut |_| false)
}

/// The whole body, up to `cap` bytes (`cut`: what's past it is dropped; else the answer is refused).
fn fetch(link: &Link, cap: usize, cut: bool, cancel: &Cancel) -> Result<(Response, Vec<u8>), GrabError> {
    fetch_request(&request(&link.as_string()), cap, cut, cancel)
}

fn fetch_request(req: &Request, cap: usize, cut: bool, cancel: &Cancel) -> Result<(Response, Vec<u8>), GrabError> {
    let mut body = Vec::new();
    let mut over = false;
    let res = http::send_stream(req, &mut |chunk| {
        let room = cap - body.len();
        body.extend_from_slice(&chunk[..chunk.len().min(room)]);
        over |= chunk.len() > room;
        body.len() < cap && !is_cancelled(cancel)
    });
    if is_cancelled(cancel) {
        return Err(stopped());
    }
    let res = res.map_err(net)?;
    if over && !cut {
        return Err(fail("Too big"));
    }
    Ok((res, body))
}

fn reason(status: u16) -> &'static str {
    match status {
        400 => " (Bad Request)",
        401 => " (Unauthorized)",
        403 => " (Forbidden)",
        404 => " (Not Found)",
        410 => " (Gone)",
        429 => " (Too Many Requests)",
        500 => " (Internal Server Error)",
        502 => " (Bad Gateway)",
        503 => " (Service Unavailable)",
        504 => " (Gateway Timeout)",
        _ => "",
    }
}

/// A file straight from its link, written as .part and named when it's whole.
fn file(link: &Link, folder: &Path, probe: Option<Response>, st: &mut State, report: Report, cancel: &Cancel) -> Result<PathBuf, GrabError> {
    let head = match probe {
        Some(head) => head,
        None => head_of(link).map_err(net)?,
    };
    if is_cancelled(cancel) {
        return Err(stopped());
    }
    if !head.ok() {
        return Err(fail(format!("The site answered {}{}", head.status, reason(head.status))));
    }
    let name = name_of(&head, link);
    let pending = PendingFile::reserve(folder, &name)?;
    let part = &pending.part;
    st.title = pending.target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    // (a body Windows unpacks on the way isn't as long as the server says)
    st.total = if head.header("content-encoding").is_some() { -1 } else { head.header("content-length").and_then(|v| v.trim().parse().ok()).unwrap_or(-1) };
    st.done = 0;
    st.stage = Stage::None;
    report(st);

    let ranges = head.header("accept-ranges").is_some_and(|v| v.to_ascii_lowercase().contains("bytes"));
    let mut whole = true;
    let outcome = if st.total >= 8 << 20 && ranges {
        match parts(link, part, st.total as u64, st, report, cancel) {
            Ok(()) => {
                whole = false;
                Ok(())
            }
            Err(None) => {
                st.done = 0; // (it answered a part with the whole file: one stream it is)
                Ok(())
            }
            Err(Some(e)) => Err(e),
        }
    } else {
        Ok(())
    };
    outcome?;
    if whole { one_stream(link, part, st, report, cancel)?; }
    mark_from_web(part);
    let path = pending.publish(folder, &name, cancel)?;
    st.file = path.to_string_lossy().into_owned();
    st.files = 1;
    st.total = st.done;
    report(st);
    Ok(path)
}

fn one_stream(link: &Link, part: &Path, st: &mut State, report: Report, cancel: &Cancel) -> Result<(), GrabError> {
    let mut out = File::create(part).map_err(|e| fail(format!("The file couldn't be written ({e})")))?;
    let clock = Instant::now();
    let (mut last_bytes, mut last_t) = (0i64, 0f64);
    let mut write_error = None;
    let res = http::send_stream(&request(&link.as_string()), &mut |chunk| {
        if let Err(e) = out.write_all(chunk) {
            write_error = Some(e.to_string());
            return false;
        }
        st.done += chunk.len() as i64;
        let t = clock.elapsed().as_secs_f64();
        if t - last_t >= 0.4 {
            st.speed = (st.done - last_bytes) as f64 / (t - last_t);
            st.eta = if st.total > 0 && st.speed > 0.0 { (st.total - st.done) as f64 / st.speed } else { -1.0 };
            (last_bytes, last_t) = (st.done, t);
            report(st);
        }
        !is_cancelled(cancel)
    });
    if is_cancelled(cancel) {
        return Err(stopped());
    }
    if let Some(e) = write_error {
        return Err(fail(format!("The file couldn't be written ({e})")));
    }
    let res = res.map_err(net)?;
    if !res.ok() {
        return Err(fail(format!("The site answered {}{}", res.status, reason(res.status))));
    }
    if st.total > 0 && st.done != st.total {
        return Err(fail("The download stopped before the end"));
    }
    out.sync_all().map_err(|e| fail(format!("The file couldn't be written ({e})")))
}

/// A file in 2 to 8 parts fetched side by side (a part each 4 MB or more), each written in its place: as fast as the
/// line allows, where one connection is held back by the server. A part cut off goes on from where it was.
/// `Err(None)`: the server doesn't give parts after all.
fn parts(link: &Link, part: &Path, total: u64, st: &mut State, report: Report, cancel: &Cancel) -> Result<(), Option<GrabError>> {
    File::create(part).and_then(|f| f.set_len(total)).map_err(|e| Some(fail(format!("The file couldn't be written ({e})"))))?;
    let count = (total / (4 << 20)).clamp(2, 8);
    let size = total / count;
    let url = link.as_string();
    let done = AtomicU64::new(0);
    let (no_parts, halt) = (AtomicBool::new(false), AtomicBool::new(false));
    let failure: Mutex<Option<GrabError>> = Mutex::new(None);
    let clock = Instant::now();
    // (state, report, bytes and time at the last report)
    let shared = Mutex::new((st, report, 0u64, 0f64));
    let over = || halt.load(Ordering::Relaxed) || is_cancelled(cancel);
    let give_up = |e: GrabError| {
        lock(&failure).get_or_insert(e);
        halt.store(true, Ordering::Relaxed);
    };
    let tick = |force: bool| {
        let Ok(mut g) = shared.try_lock() else { return };
        let t = clock.elapsed().as_secs_f64();
        if force || t - g.3 >= 0.35 {
            let d = done.load(Ordering::Relaxed);
            let (st, report, last_bytes, last_t) = &mut *g;
            st.done = d as i64;
            if t - *last_t > 0.2 {
                st.speed = (d - *last_bytes) as f64 / (t - *last_t);
                (*last_bytes, *last_t) = (d, t);
            }
            st.eta = if st.speed > 0.0 { (total - d.min(total)) as f64 / st.speed } else { -1.0 };
            report(st);
        }
    };
    std::thread::scope(|scope| {
        for i in 0..count {
            let (url, done, no_parts, halt, over, give_up, tick) = (&url, &done, &no_parts, &halt, &over, &give_up, &tick);
            scope.spawn(move || {
                let (mut pos, to) = (i * size, if i == count - 1 { total - 1 } else { (i + 1) * size - 1 });
                let mut tries = 0u64;
                while pos <= to && !over() {
                    let mut out = match OpenOptions::new().write(true).open(part).and_then(|mut f| f.seek(SeekFrom::Start(pos)).map(|_| f)) {
                        Ok(f) => f,
                        Err(e) => return give_up(fail(format!("The file couldn't be written ({e})"))),
                    };
                    let mut write_error = None;
                    let res = http::send_stream(&request(url).header("Range", &format!("bytes={pos}-{to}")), &mut |chunk| {
                        let n = chunk.len().min((to - pos + 1) as usize);
                        if let Err(e) = out.write_all(&chunk[..n]) {
                            write_error = Some(e.to_string());
                            return false;
                        }
                        pos += n as u64;
                        done.fetch_add(n as u64, Ordering::Relaxed);
                        tick(false);
                        pos <= to && !over()
                    });
                    if let Some(e) = write_error {
                        return give_up(fail(format!("The file couldn't be written ({e})")));
                    }
                    match res {
                        Ok(r) if r.status != 206 => {
                            no_parts.store(true, Ordering::Relaxed);
                            halt.store(true, Ordering::Relaxed);
                            return;
                        }
                        Ok(_) if pos > to => {}
                        other => {
                            tries += 1;
                            if tries > 5 {
                                return give_up(other.err().map_or_else(|| fail("The connection kept dropping"), net));
                            }
                            let until = Instant::now() + Duration::from_millis(400 * tries);
                            while Instant::now() < until && !over() {
                                std::thread::sleep(Duration::from_millis(50));
                            }
                        }
                    }
                }
            });
        }
    });
    tick(true);
    if is_cancelled(cancel) {
        return Err(Some(stopped()));
    }
    if no_parts.load(Ordering::Relaxed) {
        return Err(None);
    }
    let failed = lock(&failure).take();
    failed.map_or(Ok(()), |e| Err(Some(e)))
}

// ───────────────────────────── reading pages ─────────────────────────────

fn find_ci(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    (from..hay.len().saturating_sub(needle.len()).wrapping_add(1).min(hay.len() + 1)).find(|&i| hay.get(i..i + needle.len()).is_some_and(|w| w.eq_ignore_ascii_case(needle)))
}

/// Each `<name …>` tag of `html` whose name is one of `names` (any case), as written, with where it starts.
fn tags<'a>(html: &'a str, names: &'a [&'a str]) -> impl Iterator<Item = (usize, &'a str)> + 'a {
    let b = html.as_bytes();
    html.match_indices('<').filter_map(move |(i, _)| {
        let name = names.iter().find(|n| b.get(i + 1..i + 1 + n.len()).is_some_and(|w| w.eq_ignore_ascii_case(n.as_bytes())))?;
        let after = *b.get(i + 1 + name.len())?;
        if after.is_ascii_alphanumeric() || after == b'_' {
            return None;
        }
        let end = html[i..].find('>')?;
        Some((i, &html[i..=i + end]))
    })
}

/// An attribute's quoted value, as written.
fn attr<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let b = tag.as_bytes();
    let mut from = 0;
    while let Some(i) = find_ci(b, name.as_bytes(), from) {
        from = i + 1;
        if i == 0 || !b[i - 1].is_ascii_whitespace() {
            continue;
        }
        let mut at = i + name.len();
        while b.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        if b.get(at) != Some(&b'=') {
            continue;
        }
        at += 1;
        while b.get(at).is_some_and(u8::is_ascii_whitespace) {
            at += 1;
        }
        let quote = match b.get(at) {
            Some(&q @ (b'"' | b'\'')) => q as char,
            _ => continue,
        };
        let rest = &tag[at + 1..];
        return rest.find(quote).map(|e| &rest[..e]);
    }
    None
}

// shortcut: the handful of entities addresses and titles use, plus numeric ones; add a full table if titles show "&eacute;"
fn html_decode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let end = rest.as_bytes().iter().take(12).position(|&b| b == b';');
        let decoded = end.and_then(|e| {
            let name = &rest[1..e];
            match name {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some('\u{A0}'),
                _ => {
                    let n = name.strip_prefix('#')?;
                    let code = match n.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => n.parse().ok()?,
                    };
                    char::from_u32(code)
                }
            }
        });
        match (decoded, end) {
            (Some(c), Some(e)) => {
                out.push(c);
                rest = &rest[e + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn html_encode(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

/// A page's HTML (up to `cap` bytes), or `None` when it can't be read.
fn html_of(page: &Link, cap: usize, cancel: &Cancel) -> Result<Option<String>, GrabError> {
    match fetch(page, cap, true, cancel) {
        Ok((res, body)) if res.ok() => Ok(Some(String::from_utf8_lossy(&body).into_owned())),
        Ok(_) => Ok(None),
        Err(e) if e.cancelled => Err(e),
        Err(_) => {
            log!("grab: page not read ({})", page.site());
            Ok(None)
        }
    }
}

fn title_of(html: Option<&str>, page: &Link) -> String {
    let found = html.and_then(|h| {
        let (i, tag) = tags(h, &["title"]).next()?;
        let rest = &h[i + tag.len()..];
        let text = &rest[..rest.find('<')?];
        let closed = rest[text.len()..].get(..8).is_some_and(|c| c.eq_ignore_ascii_case("</title>"));
        (closed && (1..=300).contains(&text.chars().count())).then(|| html_decode(text).trim().to_string())
    });
    found.filter(|t| !t.is_empty()).unwrap_or_else(|| page.site().to_string())
}

/// The picture or video a page shares (its link preview), for pages no tool knows.
fn shared_media(html: &str, page: &Link) -> Option<Link> {
    // A failed video extraction must not report success by saving the poster.
    let video_only = matches!(page.site(), "fb.watch" | "v.redd.it" | "youtu.be")
        || on_domain(page.host(), "youtube.com")
        || page.path.split('/').any(|p| matches!(p, "reel" | "reels" | "watch" | "video" | "videos"))
        || page.path.starts_with("/share/v/") || page.path.starts_with("/share/r/");
    let metas: Vec<&str> = tags(html, &["meta"]).map(|(_, t)| t).collect();
    ["og:video:secure_url", "og:video:url", "og:video", "twitter:player:stream", "og:image:secure_url", "og:image", "twitter:image"].iter().find_map(|prop| {
        if video_only && prop.contains("image") {
            return None;
        }
        metas.iter().find_map(|tag| {
            let named = attr(tag, "property").or_else(|| attr(tag, "name"))?;
            let content = attr(tag, "content").filter(|c| !c.is_empty())?;
            named.eq_ignore_ascii_case(prop).then(|| page.join(&html_decode(content))).flatten()
        })
    })
}

/// Every picture a page holds: its img and source tags (the largest of each srcset), lazy ones too, the pictures it
/// links to, and the one it shares; each once. Instant (a scan of the text).
pub fn pictures_in(html: &str, page: &Link) -> Vec<Link> {
    let mut found: Vec<Link> = Vec::new();
    let mut add = |raw: &str| {
        let raw = html_decode(raw.trim());
        if raw.is_empty() || raw.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:")) {
            return;
        }
        if let Some(u) = page.join(&raw).filter(|u| !found.contains(u)) {
            found.push(u);
        }
    };
    let largest = |srcset: &str| -> Option<String> {
        let (mut best, mut best_w) = (None, -1.0f64);
        for part in srcset.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let mut bits = part.split(' ').filter(|b| !b.is_empty());
            let Some(src) = bits.next() else { continue };
            let w = bits.next().and_then(|d| d.trim_end_matches(['w', 'x']).parse::<f64>().ok()).unwrap_or(0.0);
            if w >= best_w {
                (best, best_w) = (Some(src.to_string()), w);
            }
        }
        best
    };
    for (_, tag) in tags(html, &["img", "source"]) {
        if let Some(big) = attr(tag, "srcset").or_else(|| attr(tag, "data-srcset")).and_then(largest) {
            add(&big);
        }
        if let Some(v) = ["data-src", "data-original", "data-lazy-src", "data-full", "src"].iter().find_map(|a| attr(tag, a)) {
            add(v);
        }
    }
    for (_, tag) in tags(html, &["a"]) {
        if let Some(href) = attr(tag, "href") {
            let lower = href.split('?').next().unwrap_or("").to_ascii_lowercase();
            if [".jpg", ".jpeg", ".png", ".gif", ".webp", ".avif", ".bmp"].iter().any(|e| lower.len() > e.len() && lower.ends_with(e)) {
                add(href);
            }
        }
    }
    for (_, tag) in tags(html, &["meta"]) {
        let lower = tag.to_ascii_lowercase();
        if lower.contains("og:image") || lower.contains("twitter:image") {
            if let Some(v) = attr(tag, "content") {
                add(v);
            }
        }
    }
    found
}

/// A saved page keeps its pictures and links: a `<base>` pointing at where it came from.
fn with_base(html: &str, page: &Link) -> String {
    if tags(html, &["base"]).next().is_some() {
        return html.to_string();
    }
    let tag = format!("<base href=\"{}\">", html_encode(&page.as_string()));
    match tags(html, &["head"]).next() {
        Some((i, head)) => format!("{}{tag}{}", &html[..i + head.len()], &html[i + head.len()..]),
        None => tag + html,
    }
}

// Claim the directory atomically, even for pages with identical titles.
fn new_gallery(folder: &Path, title: &str) -> Result<PathBuf, GrabError> {
    let mut dir = folder.join(title);
    let mut i = 2;
    loop {
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                dir = folder.join(format!("{title} ({i})"));
                i += 1;
            }
            Err(e) => return Err(fail(format!("The folder couldn't be made ({e})"))),
        }
    }
}

fn save_picture(dir: &Path, name: &str, data: &[u8], cancel: &Cancel) -> Option<PathBuf> {
    if is_cancelled(cancel) || runs_when_opened(Path::new(name)) { return None; }
    let pending = PendingFile::reserve(dir, name).ok()?;
    fs::write(&pending.part, data).ok()?;
    mark_from_web(&pending.part);
    pending.publish(dir, name, cancel).ok()
}

/// Every picture on a page, into a folder named after it (small ones left out when asked).
fn images(page: &Link, o: &Options, st: &mut State, report: Report, cancel: &Cancel) -> Result<PathBuf, GrabError> {
    st.stage = Stage::Read;
    report(st);
    let html = html_of(page, 4_000_000, cancel)?.ok_or_else(|| fail("This page couldn't be read"))?;
    let urls = pictures_in(&html, page);
    if urls.is_empty() {
        return Err(fail("No pictures found on this page"));
    }
    let title = safe_name(&title_of(Some(&html), page));
    let dir = new_gallery(&o.folder, &title)?;
    st.title = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    st.stage = Stage::None;
    st.total = urls.len() as i64;
    st.done = 0;
    report(st);

    let (saved, bytes, next) = (AtomicUsize::new(0), AtomicU64::new(0), AtomicUsize::new(0));
    let clock = Instant::now();
    let shared = Mutex::new((st, report));
    std::thread::scope(|scope| {
        for _ in 0..4.min(urls.len()) {
            scope.spawn(|| {
              while let Some(u) = urls.get(next.fetch_add(1, Ordering::Relaxed)) {
                if is_cancelled(cancel) {
                    break;
                }
                // (a picture past 100 MB isn't one)
                if let Ok((res, data)) = fetch(u, 100 << 20, false, cancel) {
                    let kind = media_type(&res);
                    let wanted = res.ok() && (kind.is_empty() || kind.starts_with("image/")) && !data.is_empty() && !(o.large_images_only && data.len() < 15_000);
                    if wanted && save_picture(&dir, &name_of(&res, u), &data, cancel).is_some() {
                        saved.fetch_add(1, Ordering::Relaxed);
                        bytes.fetch_add(data.len() as u64, Ordering::Relaxed);
                    }
                }
                let mut g = lock(&shared);
                let (st, report) = &mut *g;
                st.done += 1;
                st.speed = bytes.load(Ordering::Relaxed) as f64 / clock.elapsed().as_secs_f64().max(0.5);
                report(st);
              }
            });
        }
    });
    let (st, report) = shared.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner);
    let saved = saved.load(Ordering::Relaxed);
    if is_cancelled(cancel) || saved == 0 {
        // Preserve completed downloads and any files the user put here.
        let _ = fs::remove_dir(&dir);
        return Err(if is_cancelled(cancel) {
            stopped()
        } else {
            fail(if o.large_images_only { "No pictures big enough on this page" } else { "None of its pictures could be downloaded" })
        });
    }
    st.file = dir.to_string_lossy().into_owned();
    st.files = saved as u32;
    report(st);
    Ok(dir)
}

// ───────────────────────────── helper programs ─────────────────────────────

/// A Windows job: every program started inside it (and what those start) ends with it — on Stop, and if Pixo itself
/// goes away.
struct Tree(HANDLE);

impl Tree {
    fn around(child: &std::process::Child) -> Option<Tree> {
        unsafe {
            let job = CreateJobObjectW(None, windows::core::PCWSTR::null()).ok()?;
            let tree = Tree(job);
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let _ = SetInformationJobObject(job, JobObjectExtendedLimitInformation, &info as *const _ as *const core::ffi::c_void, std::mem::size_of_val(&info) as u32);
            AssignProcessToJobObject(job, HANDLE(child.as_raw_handle())).ok()?;
            Some(tree)
        }
    }

    fn kill(&self) {
        unsafe {
            let _ = TerminateJobObject(self.0, 1);
        }
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// How a helper program ended.
enum Ended {
    Exit(bool),
    TimedOut,
    Cancelled,
}

/// Runs a program out of sight and hands each line it prints (both of its outputs) to `on_line`. Its whole process
/// tree is ended on Stop or once `limit` is over. Blocks until it's gone: the thread sleeps on the program's output
/// and wakes five times a second only to notice a Stop.
fn run_program(cmd: &mut Command, limit: Option<Duration>, cancel: &Cancel, on_line: &mut dyn FnMut(&str)) -> std::io::Result<Ended> {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).creation_flags(CREATE_NO_WINDOW).spawn()?;
    let tree = Tree::around(&child);
    let (tx, rx) = mpsc::channel::<String>();
    let mut readers = Vec::new();
    let pipes: [Option<Box<dyn std::io::Read + Send>>; 2] = [child.stdout.take().map(|p| Box::new(p) as _), child.stderr.take().map(|p| Box::new(p) as _)];
    for pipe in pipes.into_iter().flatten() {
        let tx = tx.clone();
        readers.push(std::thread::spawn(move || {
            for line in BufReader::new(pipe).split(b'\n').map_while(Result::ok) {
                if tx.send(String::from_utf8_lossy(&line).trim_end_matches('\r').to_string()).is_err() {
                    break;
                }
            }
        }));
    }
    drop(tx);
    let deadline = limit.map(|l| Instant::now() + l);
    let mut ended = None;
    loop {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(line) => on_line(&line),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        let why = if is_cancelled(cancel) {
            Some(Ended::Cancelled)
        } else if deadline.is_some_and(|d| Instant::now() >= d) {
            Some(Ended::TimedOut)
        } else {
            None
        };
        if let Some(why) = why {
            match &tree {
                Some(t) => t.kill(),
                None => {
                    let _ = child.kill();
                }
            }
            ended = Some(why);
            break;
        }
    }
    let status = child.wait();
    drop(tree);
    drop(rx);
    for r in readers {
        let _ = r.join();
    }
    Ok(ended.unwrap_or(Ended::Exit(status.is_ok_and(|s| s.success()))))
}

fn temp_path(what: &str) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    std::env::temp_dir().join(format!("pixo-{what}-{}-{}-{}", std::process::id(), pixo_core::time::tick_ms(), N.fetch_add(1, Ordering::Relaxed)))
}

// ───────────────────────────── a page itself ─────────────────────────────

/// Microsoft Edge (every Windows 10 and 11 has it) or Chrome: they draw a page as it looks.
fn browser() -> Option<PathBuf> {
    ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"].iter().filter_map(std::env::var_os).filter(|r| !r.is_empty()).find_map(|root| {
        ["Microsoft\\Edge\\Application\\msedge.exe", "Google\\Chrome\\Application\\chrome.exe"].iter().map(|rel| PathBuf::from(&root).join(rel)).find(|p| p.is_file())
    })
}

/// The page itself: drawn by the browser out of sight (scripts run, as you'd see it), saved as a PDF or an HTML file.
fn page(link: &Link, o: &Options, st: &mut State, report: Report, cancel: &Cancel) -> Result<PathBuf, GrabError> {
    st.stage = Stage::Page;
    report(st);
    let html = html_of(link, 4_000_000, cancel)?;
    let pdf = o.page_format != "html";
    let name = safe_name(&title_of(html.as_deref(), link)) + if pdf { ".pdf" } else { ".html" };
    let pending = PendingFile::reserve(&o.folder, &name)?;
    let path = &pending.part;
    st.title = pending.target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    report(st);
    let save = |text: &str| fs::write(path, with_base(text, link)).map_err(|e| fail(format!("The page couldn't be saved ({e})")));
    match browser() {
        None if pdf => return Err(fail("Saving a page as PDF needs Microsoft Edge or Chrome")),
        None => save(&html.ok_or_else(|| fail("This page couldn't be read"))?)?,
        Some(exe) => {
            let profile = temp_path("page");
            fs::create_dir(&profile).map_err(|e| fail(format!("The folder couldn't be made ({e})")))?;
            // Chromium gets a new .pdf path, never an existing .part file.
            let printed = profile.join("page.pdf");
            let mut cmd = Command::new(exe);
            cmd.args(["--headless=new", "--disable-gpu", "--no-first-run", "--no-default-browser-check", "--disable-extensions", "--hide-scrollbars", "--virtual-time-budget=8000"]);
            cmd.arg(with_suffix(Path::new("--user-data-dir="), &profile.to_string_lossy()));
            if pdf {
                cmd.arg("--no-pdf-header-footer").arg(with_suffix(Path::new("--print-to-pdf="), &printed.to_string_lossy()));
            } else {
                cmd.arg("--dump-dom");
            }
            cmd.arg(link.as_string());
            let mut dom = String::new();
            let ended = run_program(&mut cmd, Some(Duration::from_secs(90)), cancel, &mut |line| {
                // (only the page's text is kept; a PDF run prints nothing worth keeping)
                if !pdf && dom.len() < 64 << 20 {
                    dom.push_str(line);
                    dom.push('\n');
                }
            });
            let pdf_saved = !pdf || (matches!(ended, Ok(Ended::Exit(true)))
                && !is_cancelled(cancel) && fs::copy(&printed, path).is_ok_and(|n| n > 0));
            let _ = fs::remove_dir_all(&profile);
            match ended {
                Err(e) => return Err(fail(format!("The browser didn't start ({e})"))),
                Ok(Ended::Cancelled) => return Err(stopped()),
                Ok(Ended::TimedOut) => return Err(fail("The page took too long to draw")),
                Ok(Ended::Exit(_)) if !pdf_saved => return Err(fail("The page couldn't be saved")),
                Ok(Ended::Exit(_)) => {}
            }
            if !pdf {
                // (the browser's own messages come first on its other output: the page starts at its first tag)
                let drawn = dom.find('<').map(|i| &dom[i..]).unwrap_or("").trim();
                match (drawn.is_empty(), &html) {
                    (false, _) => save(drawn)?,
                    (true, Some(h)) => save(h)?,
                    (true, None) => return Err(fail("This page couldn't be read")),
                }
            }
        }
    }
    if fs::metadata(path).map_or(0, |m| m.len()) == 0 {
        return Err(fail("The page couldn't be saved"));
    }
    mark_from_web(path);
    let path = pending.publish(&o.folder, &name, cancel)?;
    st.stage = Stage::None;
    st.file = path.to_string_lossy().into_owned();
    st.files = 1;
    st.done = fs::metadata(&path).map_or(0, |m| m.len() as i64);
    st.total = st.done;
    report(st);
    Ok(path)
}

// ───────────────────────────── videos and music: yt-dlp ─────────────────────────────

/// True when yt-dlp and ffmpeg are there (else the first video or music download fetches them). Instant.
pub fn tools_ready() -> bool {
    heavy::is_ready(Tool::YtDlp) && heavy::is_ready(Tool::Ffmpeg)
}

/// yt-dlp and ffmpeg, fetched when missing (the job shows "Getting the download tools…"); QuickJS too, but a
/// download goes on without it.
fn ensure_tools(st: &mut State, report: Report, cancel: &Cancel) -> Result<(), GrabError> {
    prepare_tools(&[Tool::YtDlp, Tool::Ffmpeg, Tool::QuickJs], st, report, cancel)
}

fn prepare_tools(tools: &[Tool], st: &mut State, report: Report, cancel: &Cancel) -> Result<(), GrabError> {
    for &tool in tools {
        if is_cancelled(cancel) { return Err(stopped()); }
        if heavy::is_ready(tool) && (tool != Tool::Ffmpeg || heavy::checked_ffmpeg(cancel).is_some()) {
            continue;
        }
        st.stage = Stage::Tools(tool, heavy::Step::Checking);
        (st.done, st.total, st.speed, st.eta) = (-1, -1, -1.0, -1.0);
        report(st);
        let mut sample = None::<(Instant, u64)>;
        let got = heavy::ensure_tool(
            tool,
            &mut |p| {
                st.stage = Stage::Tools(tool, p.step);
                if p.step == heavy::Step::Downloading {
                    (st.done, st.total) = (p.done as i64, p.total.map_or(-1, |t| t as i64));
                    if let Some((since, bytes)) = sample {
                        let dt = since.elapsed().as_secs_f64();
                        if dt >= 0.5 {
                            st.speed = p.done.saturating_sub(bytes) as f64 / dt;
                            sample = None;
                        }
                    }
                    sample.get_or_insert_with(|| (Instant::now(), p.done));
                } else {
                    st.speed = -1.;
                }
                report(st);
            },
            cancel,
        );
        match got {
            Ok(_) => {}
            Err(ToolError::Cancelled) => return Err(stopped()),
            Err(e) if tool == Tool::QuickJs => log!("grab: going on without QuickJS ({e})"),
            Err(ToolError::Offline(_)) => {
                return Err(GrabError { message: "No connection: videos and music need a one-time download of their tools".into(), offline: true, ..Default::default() });
            }
            Err(ToolError::Failed(why)) => return Err(fail(why)),
        }
    }
    st.stage = Stage::None;
    (st.done, st.total, st.speed) = (-1, -1, -1.);
    Ok(())
}

fn youtube(link: &Link) -> bool {
    ["youtube.com", "youtube-nocookie.com", "youtu.be"].iter().any(|d| on_domain(link.host(), d))
}

// A watch URL identifies a video, even when copied from a mix or playlist.
fn youtube_playlist(url: &str) -> Option<String> {
    let link = Link::parse(url)?;
    if !youtube(&link) || on_domain(link.host(), "youtu.be")
        || !matches!(link.path.trim_end_matches('/'), "/playlist" | "/embed/videoseries") {
        return None;
    }
    let raw = link.query.strip_prefix('?')?.split('&').find_map(|v| v.strip_prefix("list="))?;
    let id = String::from_utf8(percent_decode(raw)).ok()?;
    (!id.is_empty() && id.len() <= 128 && id.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c,b'-'|b'_'))).then_some(id)
}

fn collection_folder(url: &str, o: &Options) -> Option<PathBuf> {
    if let Some(id) = youtube_playlist(url) {
        return Some(o.folder.join(format!("YouTube - {id}")));
    }
    let link = Link::parse(url)?;
    if !o.playlist || !soundcloud_audio(&link) { return None; }
    let mut parts = link.path.trim_matches('/').split('/');
    let (Some(artist), Some("sets"), Some(name)) = (parts.next(), parts.next(), parts.next()) else { return None };
    // Never include private link tokens or query strings in folder names.
    Some(o.folder.join(safe_name(&format!("SoundCloud - {artist} - {name}"))))
}

// Keep the original URL in history. Strip only playback context for the extractor,
// preserving timestamps, private share tokens and unrelated sites' query strings.
fn media_target(url: &str, other_lists: bool) -> (String, bool) {
    let Some(mut link) = Link::parse(url) else { return (url.into(), other_lists) };
    let remove: &[&str] = if youtube(&link) {
        if youtube_playlist(url).is_some() { return (url.into(), true); }
        &["list", "index", "start_radio", "playnext"]
    } else if soundcloud_audio(&link) {
        if matches!(link.path.trim_matches('/').split('/').collect::<Vec<_>>().as_slice(), [_, "sets", _, ..]) {
            return (url.into(), other_lists);
        }
        &["in", "in_system_playlist"]
    } else {
        return (url.into(), other_lists);
    };
    let query = link.query.trim_start_matches('?').split('&')
        .filter(|part| !remove.contains(&part.split('=').next().unwrap_or("")))
        .collect::<Vec<_>>().join("&");
    link.query = if query.is_empty() { query } else { format!("?{query}") };
    (link.as_string(), false)
}

/// What yt-dlp is started with (the link last, after `--`: nothing in it is ever read as an option).
fn media_args(url: &str, o: &Options, audio: bool, ffmpeg_dir: &Path, quickjs: Option<&Path>) -> Vec<OsString> {
    let mut args: Vec<OsString> = ["--ignore-config", "--no-colors", "--newline", "--encoding", "utf-8", "--no-mtime", "--windows-filenames"].map(OsString::from).to_vec();
    let mut add = |more: &[&str]| args.extend(more.iter().map(OsString::from));
    add(&["--retries", "5", "--fragment-retries", "5", "--concurrent-fragments", "8", "--http-chunk-size", "10M", "--throttled-rate", "100K"]);
    let list = collection_folder(url, o);
    if list.is_some() {
        // One cancellable process, ordered filenames, resumable on retry.
        add(&["--playlist-start", "1", "--no-overwrites", "-o", "%(playlist_index)05d - %(title).90B [%(id)s].%(ext)s"]);
        add(&["--print", "before_dl:PIXOLIST|%(playlist_index)s|%(playlist_count,n_entries)s|%(playlist_title)s"]);
    } else {
        add(&["-o", "%(title).120B [%(id)s].%(ext)s"]);
    }
    add(&["--progress-template", "download:PIXO|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s|%(progress.eta)s"]);
    add(&["--print", "before_dl:PIXOTITLE|%(title)s", "--print", "before_dl:PIXOINFO|%(thumbnail)s|%(duration)s|%(height)s|%(width)s", "--print", "after_move:PIXOFILE|%(filepath)s"]);
    add(&["--no-simulate", "--progress", "--no-quiet", "--embed-metadata"]);
    // One unavailable item must not stop later entries.
    let (target, multiple) = media_target(url, o.playlist);
    if multiple {
        add(&["--yes-playlist", "--ignore-errors"]);
    } else {
        add(&["--no-playlist"]);
        // Some extractors return a collection even under --no-playlist.
        if Link::parse(url).is_some_and(|l| youtube(&l) || soundcloud_audio(&l)) {
            add(&["--playlist-items", "1"]);
        }
    }
    if audio {
        add(&["-f", "ba/b", "-x", "--audio-format", if o.audio_format == "m4a" { "m4a" } else { "mp3" }, "--audio-quality", "0", "--embed-thumbnail"]);
    } else {
        // the sharpest picture asked for, in H.264 with AAC sound when there's a choice (it plays everywhere), in an MP4
        let digits = !o.quality.is_empty() && o.quality.len() <= 5 && o.quality.bytes().all(|b| b.is_ascii_digit());
        let res = if digits { format!("res:{}", o.quality) } else { "res".to_string() };
        add(&["-S", &format!("{res},fps,vcodec:h264,acodec:aac"), "--merge-output-format", "mp4"]);
    }
    args.push("--ffmpeg-location".into());
    args.push(ffmpeg_dir.into());
    args.push("-P".into());
    args.push(match list {
        Some(dir) => dir.into_os_string(),
        None => o.folder.as_os_str().into(),
    });
    if let Some(q) = quickjs {
        args.push("--js-runtimes".into());
        args.push(with_suffix(Path::new("quickjs:"), &q.to_string_lossy()).into());
    }
    args.push("--".into());
    args.push(target.into());
    args
}

#[derive(Default)]
struct MediaOut {
    position: String,
    playlist_title: String,
    expected: u32,
    saved_bytes: u64,
    last_error: String,
    last_file: String,
}

/// One line yt-dlp printed. True: the state changed (report it).
fn media_line(l: &str, st: &mut State, out: &mut MediaOut) -> bool {
    let whole = |s: &str| s.parse::<i64>().ok().or_else(|| s.parse::<f64>().ok().filter(|d| d.is_finite()).map(|d| d as i64)).unwrap_or(-1);
    let real = |s: &str| s.parse::<f64>().ok().filter(|d| d.is_finite()).unwrap_or(-1.0);
    if let Some(rest) = l.strip_prefix("PIXO|") {
        let p: Vec<&str> = rest.split('|').collect();
        if p.len() < 5 {
            return false;
        }
        st.done = whole(p[0]);
        st.total = if whole(p[1]) > 0 { whole(p[1]) } else { whole(p[2]) };
        st.speed = real(p[3]);
        st.eta = real(p[4]);
        true
    } else if let Some(rest) = l.strip_prefix("PIXOLIST|") {
        let mut fields = rest.splitn(3, '|');
        let Some(index) = fields.next().and_then(|s| s.parse::<u32>().ok()) else { return false };
        out.expected = fields.next().and_then(|s| s.parse().ok()).unwrap_or(0);
        out.position = if out.expected >= index { format!("{index}/{} · ", out.expected) } else { format!("{index} · ") };
        out.playlist_title = fields.next().filter(|s| *s != "NA").unwrap_or("Playlist").trim().to_string();
        *st = State { files: st.files, title: format!("{}{}", out.position, out.playlist_title), ..Default::default() };
        true
    } else if let Some(title) = l.strip_prefix("PIXOTITLE|") {
        st.title = format!("{}{}", out.position, clean_title(title));
        true
    } else if let Some(rest) = l.strip_prefix("PIXOINFO|") {
        // (from the right: a picture's address may hold a `|` of its own)
        let p: Vec<&str> = rest.rsplitn(4, '|').collect();
        if p.len() < 4 {
            return false;
        }
        let (width, height, duration, thumb) = (p[0], p[1], p[2], p[3]);
        if Link::parse(thumb).is_some() {
            st.thumb_url = thumb.to_string();
        }
        if let Some(d) = duration.parse::<f64>().ok().filter(|d| d.is_finite()) {
            st.duration = d;
        }
        // (a video's sharpness is its shorter side: a phone's 1080 × 1920 is "1080p")
        if let Ok(h) = height.parse::<i32>() {
            st.height = width.parse::<i32>().ok().filter(|&w| w > 0).map_or(h, |w| h.min(w));
        }
        true
    } else if let Some(path) = l.strip_prefix("PIXOFILE|") {
        out.last_file = path.trim().to_string();
        st.file = out.last_file.clone();
        st.files += 1;
        true
    } else if l.starts_with("[Merger]") || l.starts_with("[VideoConvertor]") || l.starts_with("[FixupM3u8]") {
        st.stage = Stage::Join;
        st.done = st.total;
        true
    } else if l.starts_with("[ExtractAudio]") {
        st.stage = Stage::Audio;
        st.done = st.total;
        true
    } else {
        if let Some(e) = l.strip_prefix("ERROR:") {
            out.last_error = e.trim().to_string();
        }
        false
    }
}

/// Whether yt-dlp's run counts as done (a list with some saved does).
fn media_result(exit_ok: bool, playlist: bool, out: &MediaOut) -> Result<(), GrabError> {
    let some_saved = !out.last_file.is_empty();
    if !some_saved || !(exit_ok || playlist) {
        let e = out.last_error.to_lowercase();
        let no_media = ["unsupported url", "no video", "no media", "there's no video"].iter().any(|w| e.contains(w));
        return Err(GrabError { message: friendly(&out.last_error), no_media, ..Default::default() });
    }
    Ok(())
}

fn media(url: &str, o: &Options, audio: bool, st: &mut State, report: Report, cancel: &Cancel) -> Result<PathBuf, GrabError> {
    ensure_tools(st, report, cancel)?;
    media_prepared(url, o, audio, st, report, cancel)
}

fn media_prepared(url: &str, o: &Options, audio: bool, st: &mut State, report: Report, cancel: &Cancel) -> Result<PathBuf, GrabError> {
    if is_cancelled(cancel) { return Err(stopped()); }
    let _runtime = heavy::checked_ffmpeg(cancel).ok_or_else(|| if is_cancelled(cancel) { stopped() } else { fail("Could not verify FFmpeg") })?;
    report(st);
    let quickjs = heavy::is_ready(Tool::QuickJs).then(|| heavy::tool_path(Tool::QuickJs));
    let mut cmd = Command::new(heavy::tool_path(Tool::YtDlp));
    cmd.args(media_args(url, o, audio, &heavy::ffmpeg_dir(), quickjs.as_deref())).env("PYTHONIOENCODING", "utf-8");
    finish_media(&mut cmd, collection_folder(url, o), o, st, report, cancel)
}

fn finish_media(cmd: &mut Command, folder: Option<PathBuf>, o: &Options, st: &mut State, report: Report, cancel: &Cancel) -> Result<PathBuf, GrabError> {
    let mut out = MediaOut::default();
    let ended = run_program(cmd, None, cancel, &mut |line| {
        if let (Some(dir), Some(path)) = (&folder, line.strip_prefix("PIXOFILE|")) {
            let path = Path::new(path.trim());
            if path.parent() != Some(dir.as_path()) { return; }
            let Ok(meta) = path.metadata() else { return };
            if !meta.is_file() { return; }
            out.saved_bytes = out.saved_bytes.saturating_add(meta.len());
        }
        if media_line(line, st, &mut out) {
            report(st);
        }
    })
    .map_err(|e| fail(format!("yt-dlp didn't start ({e})")))?;
    let exit_ok = match ended {
        Ended::Exit(ok) => ok,
        _ => return Err(stopped()),
    };
    if is_cancelled(cancel) { return Err(stopped()); }
    media_result(exit_ok, folder.is_some(), &out)?;
    if let Some(dir) = folder {
        st.file = dir.to_string_lossy().into_owned();
        st.title = if out.playlist_title.is_empty() { "Playlist".into() } else { out.playlist_title };
        if out.expected > st.files {
            st.title = format!("{} / {} · {}", st.files, out.expected, st.title);
        }
        st.done = out.saved_bytes.min(i64::MAX as u64) as i64;
        st.total = st.done;
        st.stage = Stage::None;
        st.duration = -1.;
        st.height = -1;
        report(st);
        if !exit_ok || out.expected > st.files || !out.last_error.is_empty() {
            return Err(fail(format!("Saved {} items. Retry to finish the playlist.", st.files)));
        }
        return Ok(dir);
    }
    Ok(tidy(Path::new(&out.last_file), &o.folder, st, report))
}

/// A title as a person would write it: without a social site's counts in front ("262K views · 1.1K reactions | "),
/// the hashtags trailing at its end, or runs of spaces. Instant.
pub fn clean_title(title: &str) -> String {
    let mut t = title.trim().to_string();
    if let Some((front, rest)) = t.split_once('|') {
        let lower = front.to_lowercase();
        let counted = ["view", "reaction", "like", "comment", "share"].iter().any(|word| {
            lower.match_indices(word).any(|(i, _)| {
                let before = lower[..i].chars().next_back().is_none_or(|c| !c.is_alphanumeric() && c != '_');
                let after = lower[i + word.len()..].strip_prefix('s').unwrap_or(&lower[i + word.len()..]);
                before && after.chars().next().is_none_or(|c| !c.is_alphanumeric() && c != '_')
            })
        });
        if counted && !rest.trim().is_empty() {
            t = rest.trim().to_string();
        }
    }
    loop {
        let trimmed = t.trim_end();
        let Some(i) = trimmed.rfind(char::is_whitespace) else { break };
        let tag = &trimmed[i..].trim_start();
        match tag.strip_prefix('#') {
            Some(word) if !word.is_empty() && word.chars().all(|c| c.is_alphanumeric() || c == '_') => t = trimmed[..i].to_string(),
            _ => break,
        }
    }
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() {
        title.trim().to_string()
    } else {
        t
    }
}

/// The downloaded file under its clean title (a number added if that name is taken); the path it ends up at.
fn tidy(path: &Path, folder: &Path, st: &mut State, report: Report) -> PathBuf {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name().map(|n| n.to_string_lossy().into_owned())) else { return path.to_path_buf() };
    // (only a file yt-dlp put in the chosen folder is ever renamed)
    if !path.is_file() || st.title.is_empty() || !dir.starts_with(folder) {
        return path.to_path_buf();
    }
    let want = safe_name(&clean_title(&st.title)) + extension(&name);
    if want.to_lowercase() == name.to_lowercase() {
        return path.to_path_buf();
    }
    let to = free(dir, &want);
    match move_new(path, &to) {
        Ok(()) => {
            st.file = to.to_string_lossy().into_owned();
            report(st);
            to
        }
        Err(e) => {
            log!("grab: rename: {}", e.kind());
            path.to_path_buf()
        }
    }
}

/// yt-dlp's error, in a few plain words (without its "[site] id:" prefix).
fn friendly(e: &str) -> String {
    if e.is_empty() {
        return "The download didn't finish".into();
    }
    let l = e.to_lowercase();
    let mut e = e;
    if let Some(close) = e.strip_prefix('[').and_then(|r| r.find(']').filter(|&c| c > 0)) {
        let rest = e[close + 2..].trim_start();
        if let Some(colon) = rest.find(':').filter(|&c| rest[..c].chars().count() <= 40) {
            e = rest[colon + 1..].trim_start();
        }
    }
    // (the whole line is looked at: Pixo 2 looked after cutting the prefix, and missed "Unable to download webpage")
    let has = |w: &str| l.contains(w);
    if has("sign in to confirm") || has("login required") || has("log in") {
        "This one needs you to be signed in on the site".into()
    } else if has("private") {
        "This one is private".into()
    } else if has("available in your country") || has("geo") {
        "This one isn't available in your country".into()
    } else if has("drm") {
        "This one is protected (DRM) and can't be saved".into()
    } else if has("unable to download") && has("http error") {
        "The site refused the download · try again later".into()
    } else if e.chars().count() > 140 {
        e.chars().take(140).collect::<String>() + "…"
    } else {
        e.to_string()
    }
}

// ───────────────────────────── running one ─────────────────────────────

/// Downloads whatever the link holds into `o.folder`; the path of what was saved comes back. BLOCKS until it's done
/// (seconds to hours): call it from a worker thread. `report` is called from this thread or its helpers, one at a
/// time, with how it's going; setting `cancel` stops it within a moment and removes what was half-made.
pub fn run(url: &str, o: &Options, report: &mut (dyn FnMut(&State) + Send), cancel: &Cancel) -> Result<PathBuf, GrabError> {
    let link = Link::parse(url).ok_or_else(|| fail("That isn't a link"))?;
    fs::create_dir_all(&o.folder).map_err(|e| fail(format!("The folder can't be written ({e})")))?;
    let mut st = State::default();
    let st = &mut st;
    if matches!(o.mode, Mode::Auto | Mode::Audio | Mode::Video) && youtube_playlist(url).is_some() {
        let audio = o.mode == Mode::Audio || (o.mode == Mode::Auto && suggested_mode(&link) == Mode::Audio);
        return media(url, o, audio, st, report, cancel);
    }
    // Spotify, Apple Music, Deezer and songs typed in words: found on YouTube Music, saved as tagged audio
    if music::recognizes(&link) && !matches!(o.mode, Mode::Page | Mode::Images) {
        return music::download(&link, o, st, report, cancel);
    }
    if !matches!(o.mode, Mode::Page | Mode::Images) && soundcloud_audio(&link) {
        // SoundCloud doesn't need YouTube's JavaScript runtime. Avoid an
        // unrelated third download (and its setup timeout) on first use.
        prepare_tools(&[Tool::YtDlp, Tool::Ffmpeg], st, report, cancel)?;
        return media_prepared(url, o, true, st, report, cancel);
    }
    match o.mode {
        Mode::File => return file(&link, &o.folder, None, st, report, cancel),
        Mode::Images => return images(&link, o, st, report, cancel),
        Mode::Page => return page(&link, o, st, report, cancel),
        Mode::Video => return media(url, o, false, st, report, cancel),
        Mode::Audio => return media(url, o, true, st, report, cancel),
        Mode::Auto => {}
    }
    let suggested = suggested_mode(&link);
    if suggested == Mode::Audio {
        return media(url, o, true, st, report, cancel);
    }
    if matches!(suggested, Mode::Auto | Mode::File) {
        // a file, or a page? the headers say (a page goes to yt-dlp, then to its shared picture or video)
        match head_of(&link) {
            Ok(head) => {
                let attachment = head.header("content-disposition").is_some_and(|v| disposition(v).0);
                let mime = media_type(&head);
                let manifest = mime.contains("mpegurl") || mime == "application/dash+xml";
                let direct = if head.ok() { !manifest && (attachment || !mime.contains("html")) } else { suggested == Mode::File };
                if direct {
                    return file(&link, &o.folder, Some(head), st, report, cancel);
                }
            }
            Err(e) if suggested == Mode::File && !is_cancelled(cancel) => return Err(net(e)),
            Err(_) => {}
        }
        if is_cancelled(cancel) {
            return Err(stopped());
        }
    }
    match media(url, o, false, st, report, cancel) {
        Err(e) if e.no_media => {
            let shared = html_of(&link, 2_000_000, cancel)?.and_then(|html| shared_media(&html, &link)).ok_or_else(|| fail("There's nothing to download at this link"))?;
            st.stage = Stage::None;
            file(&shared, &o.folder, None, st, report, cancel)
        }
        other => other,
    }
}

// ───────────────────────────── pictures of what was downloaded ─────────────────────────────

fn thumb_dir() -> PathBuf {
    pixo_core::paths::data("download-thumbs")
}

/// A small picture for a download (160 px wide, cached in `<data>\download-thumbs`): the site's own when it gave one
/// (`thumb_url`), else a frame of the video, the song's cover, the picture itself or a folder's first picture; ffmpeg
/// reads them all. `None` when there's none, or while ffmpeg isn't there (it's never fetched for a picture).
/// BLOCKS (up to 20 s).
pub fn thumb(result: &str, thumb_url: &str, cancel: &Cancel) -> Option<PathBuf> {
    let ffmpeg = heavy::tool_path(Tool::Ffmpeg);
    if !heavy::is_ready(Tool::Ffmpeg) {
        return None;
    }
    let from_site = Link::parse(thumb_url);
    // (the site's picture: the same one during and after)
    let key = &crate::hash::hex(&crate::hash::sha256(if from_site.is_some() { thumb_url } else { result }.as_bytes()))[..16];
    let out = thumb_dir().join(format!("{key}.jpg"));
    if out.is_file() {
        return Some(out);
    }
    let _runtime = heavy::checked_ffmpeg(cancel)?;
    fs::create_dir_all(thumb_dir()).ok()?;
    let mut temp = None;
    let result_path = Path::new(result);
    let src = if let Some(link) = from_site {
        let (res, data) = fetch(&link, 20 << 20, false, cancel).ok()?;
        if !res.ok() {
            return None;
        }
        let t = temp_path("thumb");
        fs::write(&t, data).ok()?;
        temp = Some(t.clone());
        t
    } else if result_path.is_dir() {
        fs::read_dir(result_path).ok()?.flatten().map(|e| e.path()).find(|p| p.is_file())?
    } else if result_path.is_file() && !matches!(kind_of(result_path, Mode::Auto), Kind::Page) && !result.to_lowercase().ends_with(".pdf") {
        result_path.to_path_buf()
    } else {
        return None;
    };
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-hide_banner", "-loglevel", "error", "-y", "-nostdin", "-protocol_whitelist", "file"]);
    if kind_of(&src, Mode::Auto) == Kind::Video {
        cmd.args(["-ss", "1"]);
    }
    cmd.arg("-i").arg(&src).args(["-frames:v", "1", "-an", "-vf", "scale=160:-2", "-q:v", "4"]).arg(&out);
    let ended = run_program(&mut cmd, Some(Duration::from_secs(20)), cancel, &mut |_| {});
    if let Some(t) = temp {
        let _ = fs::remove_file(t);
    }
    match ended {
        Ok(Ended::Exit(_)) if fs::metadata(&out).is_ok_and(|m| m.len() > 0) => Some(out),
        Ok(_) => {
            let _ = fs::remove_file(&out);
            None
        }
        Err(e) => {
            log!("grab: thumb: {}", e.kind());
            None
        }
    }
}

/// (length in seconds, sharpness in px) from what ffprobe printed; -1 when unknown.
fn media_info_from(text: &str) -> (f64, i32) {
    let (mut d, mut h, mut w) = (-1.0, -1, -1);
    for line in text.lines() {
        match line.trim().split_once('=') {
            Some(("duration", v)) => d = v.parse::<f64>().ok().filter(|x| x.is_finite()).unwrap_or(-1.0),
            Some(("height", v)) => h = v.parse().unwrap_or(h),
            Some(("width", v)) => w = v.parse().unwrap_or(w),
            _ => {}
        }
    }
    (d, if w > 0 && h > 0 { w.min(h) } else { h })
}

/// A video's or a song's length (s) and a video's height (px), read by ffprobe; -1 when unknown (or while ffmpeg
/// isn't there). BLOCKS (a moment; 20 s at most).
pub fn media_info(file: &Path, cancel: &Cancel) -> (f64, i32) {
    let probe = heavy::ffmpeg_dir().join("ffprobe.exe");
    if !probe.is_file() || !file.is_file() {
        return (-1.0, -1);
    }
    let Some(_runtime) = heavy::checked_ffmpeg(cancel) else { return (-1.0, -1) };
    let mut cmd = Command::new(probe);
    cmd.args(["-v", "error", "-protocol_whitelist", "file", "-select_streams", "v:0", "-show_entries", "format=duration:stream=height,width", "-of", "default=noprint_wrappers=1"]).arg("-i").arg(file);
    let mut text = String::new();
    match run_program(&mut cmd, Some(Duration::from_secs(20)), cancel, &mut |l| {
        text.push_str(l);
        text.push('\n');
    }) {
        Ok(Ended::Exit(_)) => media_info_from(&text),
        _ => (-1.0, -1),
    }
}

// An unavailable drive can block even a metadata check. Keep that work off the
// UI thread, with a second lane so a slow volume need not block a local open.
// The workers retire as soon as the queue drains.
#[derive(Default)]
struct ExplorerQueue {
    waiting: std::collections::VecDeque<(PathBuf, bool)>,
    running: usize,
}

impl ExplorerQueue {
    fn enqueue(&mut self, path: &Path, select: bool) -> bool {
        self.waiting.push_back((path.to_owned(), select));
        if self.running == 2 { return false; }
        self.running += 1;
        true
    }

    fn next(&mut self) -> Option<(PathBuf, bool)> {
        let job = self.waiting.pop_front();
        if job.is_none() { self.running -= 1; }
        job
    }
}

/// Open a file or reveal it in Explorer. Executable downloads are only selected.
pub fn open_result(path: &Path, select: bool) {
    static QUEUE: Mutex<ExplorerQueue> = Mutex::new(ExplorerQueue {
        waiting: std::collections::VecDeque::new(), running: 0,
    });
    let mut queue = lock(&QUEUE);
    if !queue.enqueue(path, select) { return; }
    if let Err(e) = std::thread::Builder::new().name("pixo-explorer".into()).spawn(|| loop {
        let Some((path, select)) = lock(&QUEUE).next() else { break };
        open_in_explorer(&path, select);
    }) {
        queue.running -= 1;
        if queue.running == 0 {
            queue.waiting.clear();
        }
        drop(queue);
        log_err!("downloads: could not start Explorer worker: {}", e.kind());
    }
}

#[test]
fn explorer_queue_bounds_concurrency_and_retires_without_losing_requests() {
    let mut queue = ExplorerQueue::default();
    for n in 0..64 {
        assert_eq!(queue.enqueue(Path::new(&n.to_string()), n % 2 == 0), n < 2);
    }
    for n in 0..64 {
        assert_eq!(queue.next(), Some((PathBuf::from(n.to_string()), n % 2 == 0)));
    }
    assert!(queue.next().is_none());
    assert!(queue.next().is_none());
    assert_eq!(queue.running, 0);
    assert!(queue.enqueue(Path::new("next"), true));
}

fn open_in_explorer(path: &Path, select: bool) {
    let mut cmd = Command::new("explorer.exe");
    if !path.exists() {
        match path.parent() {
            Some(dir) if dir.is_dir() => cmd.arg(dir),
            _ => return,
        };
    } else if select || (path.is_file() && runs_when_opened(path)) {
        cmd.raw_arg(format!("/select,\"{}\"", path.display()));
    } else {
        cmd.arg(path);
    }
    if let Err(e) = cmd.spawn() {
        log_err!("downloads: open: {}", e.kind());
    }
}

// ───────────────────────────── the words the page shows ─────────────────────────────

fn rounded(v: f64, decimals: i32) -> String {
    let k = 10f64.powi(decimals);
    let r = (v * k).round() / k;
    let s = format!("{r:.*}", decimals as usize);
    if decimals > 0 {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

/// "812 KB", "3.4 MB", "1.25 GB". Instant.
pub fn size_text(bytes: f64) -> String {
    if bytes < 1024.0 {
        format!("{} B", rounded(bytes, 0))
    } else if bytes < 1_048_576.0 {
        format!("{} KB", rounded(bytes / 1024.0, 0))
    } else if bytes < 1_073_741_824.0 {
        format!("{} MB", rounded(bytes / 1_048_576.0, 1))
    } else {
        format!("{} GB", rounded(bytes / 1_073_741_824.0, 2))
    }
}

/// Time left: "42 s", "3:07", "1 h 05". Instant.
pub fn time_left_text(s: f64) -> String {
    if s < 60.0 {
        format!("{} s", rounded(s, 0))
    } else if s < 3600.0 {
        format!("{}:{:02}", (s / 60.0) as i64, (s % 60.0) as i64)
    } else {
        format!("{} h {:02}", (s / 3600.0) as i64, (s % 3600.0 / 60.0) as i64)
    }
}

/// A video's or a song's length: "3:07", "1:02:45". Instant.
pub fn length_text(s: f64) -> String {
    if s >= 3600.0 {
        format!("{}:{:02}:{:02}", (s / 3600.0) as i64, (s % 3600.0 / 60.0) as i64, (s % 60.0) as i64)
    } else {
        format!("{}:{:02}", (s / 60.0) as i64, (s % 60.0) as i64)
    }
}

// ───────────────────────────── the list ─────────────────────────────

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Waiting,
    Running,
    Done,
    Failed,
    Stopped,
}

impl Status {
    fn key(self) -> &'static str {
        match self {
            Status::Waiting => "waiting",
            Status::Running => "running",
            Status::Done => "done",
            Status::Failed => "failed",
            Status::Stopped => "stopped",
        }
    }
}

/// One download of the list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Job {
    pub id: u64,
    pub url: String,
    pub title: String,
    /// What was saved (a file, a picture folder or a music collection).
    pub file: String,
    /// Why it failed, in the user's language.
    pub error: String,
    pub kind: Kind,
    pub mode: Mode,
    pub status: Status,
    pub size: u64,
    /// Pictures or songs saved by this job (0 for a single file).
    pub count: u32,
    /// A small picture of it (a file path), or empty.
    pub thumb: String,
    pub duration: f64,
    pub height: i32,
    /// When it ended (or was added), unix seconds.
    pub at: i64,
    /// While it runs: how it's going.
    pub state: State,
}

/// downloads.json, as Pixo 2 wrote it.
#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct Saved {
    url: String,
    title: String,
    file: String,
    error: String,
    kind: String,
    mode: String,
    audio: bool,
    status: String,
    size: u64,
    count: u32,
    thumb: String,
    duration: f64,
    height: i32,
    at: String,
}

impl Saved {
    fn of(j: &Job) -> Saved {
        Saved {
            url: j.url.clone(),
            title: j.title.clone(),
            file: j.file.clone(),
            error: j.error.clone(),
            kind: j.kind.key().into(),
            mode: j.mode.key().into(),
            audio: j.mode == Mode::Audio,
            status: j.status.key().into(),
            size: j.size,
            count: j.count,
            thumb: j.thumb.clone(),
            duration: j.duration,
            height: j.height,
            at: pixo_core::time::iso_utc(j.at),
        }
    }

    /// Only what had ended, with a link.
    fn into_job(self) -> Option<Job> {
        let status = match self.status.as_str() {
            "done" => Status::Done,
            "failed" => Status::Failed,
            "stopped" => Status::Stopped,
            _ => return None,
        };
        if self.url.trim().is_empty() {
            return None;
        }
        // (a picture kept by Pixo 2 is used where it is; one that's gone is made again)
        let thumb = Some(crate::remap_legacy(&self.thumb)).filter(|t| !self.thumb.is_empty() && t.is_file()).map(|t| t.to_string_lossy().into_owned()).unwrap_or_default();
        // Older versions wrote every folder as Images, even music albums.
        let mode = Mode::from_key(&self.mode);
        let album = self.count > 0 && mode == Mode::Audio && Kind::from_key(&self.kind) == Kind::Images;
        Some(Job {
            id: 0,
            url: self.url,
            title: self.title,
            file: self.file,
            error: self.error,
            kind: if album { Kind::Audio } else { Kind::from_key(&self.kind) },
            mode,
            status,
            size: self.size,
            count: self.count,
            thumb,
            duration: if album { -1. } else { self.duration },
            height: if album { -1 } else { self.height },
            at: pixo_core::time::parse_iso(&self.at).unwrap_or(0),
            state: State::default(),
        })
    }
}

/// The list as the page draws it, newest first, and what the closed notch shows of it.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub jobs: Vec<Job>,
    /// False until downloads.json has been read (a moment after `Grab::new`).
    pub loaded: bool,
    pub running: usize,
    /// How far the first running one with a known size is.
    pub share: Option<f64>,
    /// All running ones together: bytes a second, bytes so far.
    pub speed: f64,
    pub bytes: f64,
}

struct Entry {
    job: Job,
    options: Options,
    cancel: Option<Cancel>,
    thumb_asked: bool,
}

#[derive(Default)]
struct Queue {
    save_pending: bool,
    save_worker: bool,
    clear_before_load: bool,
    jobs: Vec<Entry>,
    // Dismiss hides the row immediately, but the worker may still be closing
    // its connection or helper. Keep its slot until that worker returns.
    retiring: Vec<u64>,
    next_id: u64,
    at_once: usize,
    loaded: bool,
    finished: Vec<Job>,
}

impl Queue {
    fn dismiss(&mut self, id: u64) {
        if let Some(index) = self.jobs.iter().position(|e| e.job.id == id) {
            let entry = self.jobs.remove(index);
            if let Some(cancel) = entry.cancel {
                cancel.store(true, Ordering::Relaxed);
                self.retiring.push(id);
            }
        }
        self.finished.retain(|job| job.id != id);
    }

    fn reserve(&mut self) -> Option<(u64, String, Options, Cancel)> {
        let running = self.jobs.iter().filter(|e| e.job.status == Status::Running).count();
        if running + self.retiring.len() >= self.at_once { return None; }
        let e = self.jobs.iter_mut().rev().find(|e| e.job.status == Status::Waiting)?;
        let cancel = new_cancel();
        e.job.status = Status::Running;
        e.job.error.clear();
        e.job.state = State { title: e.job.title.clone(), ..Default::default() };
        e.cancel = Some(cancel.clone());
        Some((e.job.id, e.job.url.clone(), e.options.clone(), cancel))
    }

    fn worker_failed(&mut self, id: u64, cancel: &Cancel) -> bool {
        self.retiring.retain(|&retired| retired != id);
        let Some(e) = self.jobs.iter_mut().find(|e| e.job.id == id
            && e.cancel.as_ref().is_some_and(|active| Arc::ptr_eq(active, cancel))) else { return false };
        e.cancel = None;
        if is_cancelled(cancel) {
            e.job.status = Status::Stopped;
        } else {
            cancel.store(true, Ordering::Relaxed);
            e.job.status = Status::Failed;
            e.job.error = pixo_core::loc::t("The download didn't finish");
            self.finished.push(e.job.clone());
        }
        true
    }

    fn finish_load(&mut self, old: Vec<Job>) -> bool {
        if !self.clear_before_load {
            self.jobs.reserve(old.len());
            for mut job in old {
                job.id = self.next_id;
                self.next_id += 1;
                let options = Options { mode: job.mode, ..Default::default() };
                self.jobs.push(Entry { job, options, cancel: None, thumb_asked: false });
            }
        }
        self.loaded = true;
        self.save_pending
    }

    /// Repeated clicks on Remove or Clear share one writer. If a write is
    /// already in flight it will check again before giving up ownership.
    fn request_save(&mut self) -> bool {
        self.save_pending = true;
        if !self.loaded || self.save_worker {
            return false;
        }
        self.save_worker = true;
        true
    }

    fn next_save(&mut self) -> bool {
        if std::mem::take(&mut self.save_pending) {
            return true;
        }
        self.save_worker = false;
        false
    }
}

struct Inner {
    wake: Wake,
    queue: Mutex<Queue>,
    saving: Mutex<()>,
}

const KEPT: usize = 200;
const STORE: &str = "downloads.json";

/// The Downloads page's list. Cheap to clone (one shared list behind it).
#[derive(Clone)]
pub struct Grab(Arc<Inner>);

impl Grab {
    /// Returns at once; downloads.json is read on a short-lived thread, then `wake` is called.
    pub fn new(wake: Wake) -> Grab {
        let inner = Arc::new(Inner { wake, queue: Mutex::new(Queue { next_id: 1, at_once: 2, ..Queue::default() }), saving: Mutex::new(()) });
        let loader = inner.clone();
        let spawned = std::thread::Builder::new().name("pixo-grab-load".into()).spawn(move || {
            let kept: Vec<Saved> = pixo_core::store::load(STORE).unwrap_or_default();
            // Thumb remapping touches the filesystem. Do it before taking
            // the mutex shared with the UI and running downloads.
            let old = kept.into_iter().filter_map(Saved::into_job).take(KEPT).collect();
            let pending = lock(&loader.queue).finish_load(old);
            if pending {
                save_soon(&loader);
            }
            (loader.wake)();
        });
        if spawned.is_err() {
            lock(&inner.queue).loaded = true;
        }
        Grab(inner)
    }

    /// Instant: a copy of the list.
    pub fn snapshot(&self) -> Snapshot {
        let mut out = Snapshot::default();
        self.refresh(&mut out);
        out
    }

    /// Reuse owned strings for unchanged rows while progress moves on other jobs.
    pub fn refresh(&self, out: &mut Snapshot) {
        let q = lock(&self.0.queue);
        out.loaded = q.loaded;
        out.running = 0;
        out.share = None;
        out.speed = 0.;
        out.bytes = 0.;
        if q.jobs.len() != out.jobs.len() || q.jobs.iter().zip(&out.jobs).any(|(e, j)| e.job.id != j.id) {
            let mut previous: std::collections::HashMap<_, _> = out.jobs.drain(..).map(|j| (j.id, j)).collect();
            out.jobs.extend(q.jobs.iter().map(|e| previous.remove(&e.job.id).unwrap_or_default()));
        }
        for (entry, row) in q.jobs.iter().zip(&mut out.jobs) {
            let j = &entry.job;
            if row != j {
                *row = j.clone();
            }
            if j.status == Status::Running {
                out.running += 1;
                out.share = out.share.or_else(|| j.state.fraction());
                out.speed += j.state.speed.max(0.);
                if j.mode != Mode::Images {
                    out.bytes += j.state.done.max(0) as f64;
                }
            }
        }
    }

    /// Adds the URL from a typed link or shared message to the top of the list, taken the way
    /// Settings says (`dl_kind` and its choices), and starts it when a place is free. Instant. `None`: that isn't a
    /// link (nothing added).
    pub fn start(&self, text: &str, settings: &Settings) -> Option<u64> {
        // a link; a Spotify address ("spotify:album:…"); else words, looked for as a song
        let parsed = url_from_text(text);
        let typed = parsed.is_none().then(|| text.trim().to_string());
        let url = parsed.or_else(|| spotify_address(text)).or_else(|| music::search_link(text))?;
        let link = Link::parse(&url)?;
        let mut mode = Mode::from_key(&settings.dl_kind);
        if (music::recognizes(&link) || soundcloud_audio(&link)) && !matches!(mode, Mode::Page | Mode::Images) {
            mode = Mode::Audio;
        }
        let hint = if mode == Mode::Auto { suggested_mode(&link) } else { mode };
        let kind = Kind::from_key(hint.key());
        let mut q = lock(&self.0.queue);
        let options = Options::from_settings(settings, mode);
        let target = media_target(&url, options.playlist);
        if let Some(existing) = q.jobs.iter().find(|e| {
            matches!(e.job.status, Status::Waiting | Status::Running) && e.options == options
                && !e.cancel.as_ref().is_some_and(is_cancelled)
                && media_target(&e.job.url, options.playlist) == target
        }) {
            return Some(existing.job.id);
        }
        let id = q.next_id;
        q.next_id += 1;
        q.at_once = settings.dl_at_once.clamp(1, 4) as usize;
        let title = typed.filter(|_| link.host() == "music.youtube.com").unwrap_or_else(|| link.site().to_string());
        let job = Job { id, url, title, kind, mode, at: pixo_core::time::now_unix(), duration: -1.0, height: -1, ..Default::default() };
        q.jobs.insert(0, Entry { job, options, cancel: None, thumb_asked: false });
        drop(q);
        pump(&self.0);
        (self.0.wake)();
        Some(id)
    }

    /// Stops a running download (what was half-made is removed) or takes a waiting one out of the line. Instant.
    pub fn stop(&self, id: u64) {
        let mut q = lock(&self.0.queue);
        let Some(e) = q.jobs.iter_mut().find(|e| e.job.id == id) else { return };
        match (&e.cancel, e.job.status) {
            (Some(c), _) => c.store(true, Ordering::Relaxed),
            (None, Status::Waiting) => {
                e.job.status = Status::Stopped;
                drop(q);
                save_soon(&self.0);
                (self.0.wake)();
            }
            _ => {}
        }
    }

    /// A failed or stopped one goes back in line, with today's settings. Instant.
    pub fn retry(&self, id: u64, settings: &Settings) {
        let mut q = lock(&self.0.queue);
        q.at_once = settings.dl_at_once.clamp(1, 4) as usize;
        let Some(e) = q.jobs.iter_mut().find(|e| e.job.id == id && matches!(e.job.status, Status::Failed | Status::Stopped)) else { return };
        e.options = Options::from_settings(settings, e.job.mode);
        e.job.status = Status::Waiting;
        // A retry may wait behind other jobs. Don't show stale error text,
        // transfer totals or a delayed failure notice from the last attempt.
        e.job.error.clear();
        e.job.state = State::default();
        e.thumb_asked = false;
        q.finished.retain(|job| job.id != id);
        drop(q);
        pump(&self.0);
        (self.0.wake)();
    }

    /// An entry leaves the list (stopped first if it runs; a saved file stays). Instant.
    pub fn dismiss(&self, id: u64) {
        let mut q = lock(&self.0.queue);
        q.dismiss(id);
        drop(q);
        save_soon(&self.0);
        (self.0.wake)();
    }

    /// Empties the list of everything that has ended (the files stay where they are). Instant.
    pub fn clear(&self) {
        let mut q = lock(&self.0.queue);
        q.clear_before_load = !q.loaded;
        q.finished.clear();
        q.jobs.retain(|e| matches!(e.job.status, Status::Waiting | Status::Running));
        drop(q);
        save_soon(&self.0);
        (self.0.wake)();
    }

    /// How many may run side by side (Settings → Downloads, 1 to 4); ones waiting start if there's room. Instant.
    pub fn set_at_once(&self, count: i32) {
        lock(&self.0.queue).at_once = count.clamp(1, 4) as usize;
        pump(&self.0);
    }

    /// The downloads that ended (done or failed, not the stopped or dismissed ones) since the last call, for the
    /// notch's notice. Instant.
    pub fn take_finished(&self) -> Vec<Job> {
        std::mem::take(&mut lock(&self.0.queue).finished)
    }

    /// The site of a copied link the page may offer to download: `None` when the text isn't a link, is longer than
    /// 2,000 characters, or is in the list already. Instant.
    pub fn offer_for(&self, clipboard_text: &str) -> Option<String> {
        let clip = clipboard_text.trim();
        let link = Link::parse(clip).filter(|_| clip.len() <= 2000)?;
        if spotify::recognizes(&link) || on_domain(link.host(), "spotify.com") || on_domain(link.host(), "spotify.link") {
            return None;
        }
        (!lock(&self.0.queue).jobs.iter().any(|e| e.job.url == clip)).then(|| link.site().to_string())
    }

    /// Blocking. Called by the page's single backfill worker. Never hold the
    /// shared queue while checking a path (it may be on a disconnected drive).
    pub fn backfill(&self, id: u64, cancel: &Cancel) {
        if is_cancelled(cancel) || !heavy::is_ready(Tool::Ffmpeg) { return; }
        let (file, need_info, need_thumb) = {
            let q = lock(&self.0.queue);
            let Some(e) = q.jobs.iter().find(|e| e.job.id == id && e.job.status == Status::Done && !e.thumb_asked) else { return };
            let media = e.job.count == 0 && matches!(e.job.kind, Kind::Video | Kind::Audio);
            let missing = e.job.duration <= 0.0 || (e.job.kind == Kind::Video && e.job.height <= 0);
            (e.job.file.clone(), media && missing, e.job.thumb.is_empty())
        };
        if !(need_info || need_thumb) || !Path::new(&file).exists() || is_cancelled(cancel) { return; }
        let info = need_info.then(|| media_info(Path::new(&file), cancel));
        let pic = (need_thumb && !is_cancelled(cancel)).then(|| thumb(&file, "", cancel)).flatten();
        if is_cancelled(cancel) { return; }
        let mut q = lock(&self.0.queue);
        let Some(e) = q.jobs.iter_mut().find(|e| e.job.id == id) else { return };
        e.thumb_asked = true;
        if let Some((d, h)) = info {
            if e.job.duration <= 0. && d > 0. { e.job.duration = d; }
            if e.job.height <= 0 && h > 0 { e.job.height = h; }
        }
        if let Some(p) = pic {
            e.job.thumb = p.to_string_lossy().into_owned();
        } else if info.is_none() {
            return;
        }
        drop(q);
        save_now(&self.0);
        (self.0.wake)();
    }

    /// Writes downloads.json now (Pixo is closing). BLOCKS for the write.
    pub fn save_now(&self) {
        save_now(&self.0);
    }

    /// Stops every running download (Pixo is closing). Instant; helper programs end with Pixo in any case.
    pub fn stop_all(&self) {
        // A finishing worker pumps the queue even during shutdown. Stop the
        // waiting rows under the same lock so none can start on the way out.
        for e in &mut lock(&self.0.queue).jobs {
            if e.job.status == Status::Waiting {
                e.job.status = Status::Stopped;
            }
            if let Some(c) = &e.cancel {
                c.store(true, Ordering::Relaxed);
            }
        }
    }
}

fn save_now(inner: &Inner) {
    let _one = lock(&inner.saving);
    let mut q = lock(&inner.queue);
    if !q.loaded {
        q.save_pending = true;
        return; // The loader will merge old history with any early completions.
    }
    let kept: Vec<Saved> = q.jobs.iter().map(|e| &e.job).filter(|j| matches!(j.status, Status::Done | Status::Failed | Status::Stopped)).take(KEPT).map(Saved::of).collect();
    drop(q);
    if !pixo_core::store::save(STORE, &kept) {
        log_err!("downloads: list not saved");
    }
}

fn save_soon(inner: &Arc<Inner>) {
    if !lock(&inner.queue).request_save() {
        return;
    }
    let worker = inner.clone();
    let result = std::thread::Builder::new().name("pixo-grab-save".into()).spawn(move || {
        loop {
            if !lock(&worker.queue).next_save() {
                break;
            }
            save_now(&worker);
        }
    });
    if result.is_err() {
        lock(&inner.queue).save_worker = false;
        log_err!("downloads: could not start list writer");
    }
}

/// Reserve one slot under the mutex, then start the thread outside it so the
/// UI never queues behind OS thread creation. Drain waiting rows oldest first.
fn pump(inner: &Arc<Inner>) {
    loop {
        let slot = lock(&inner.queue).reserve();
        let Some((id, url, options, cancel)) = slot else { break };
        let worker = inner.clone();
        let stop = cancel.clone();
        let started = std::thread::Builder::new().name("pixo-grab".into()).spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run_job(&worker, id, &url, &options, &stop)
            }));
            if result.is_err() {
                failed_worker(&worker, id, &stop);
                pump(&worker);
            }
        });
        if started.is_err() {
            failed_worker(inner, id, &cancel);
        }
    }
}

fn failed_worker(inner: &Arc<Inner>, id: u64, cancel: &Cancel) {
    log_err!("downloads: worker unavailable");
    let changed = lock(&inner.queue).worker_failed(id, cancel);
    if changed {
        save_soon(inner);
        (inner.wake)();
    }
}

// Optional remote previews can outlive a fast download. Above this cap
// the visible row will request local artwork through the backfill worker.
static REMOTE_PREVIEWS: AtomicUsize = AtomicUsize::new(0);
struct PreviewPermit;
impl PreviewPermit {
    fn acquire() -> Option<Self> {
        REMOTE_PREVIEWS.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| (n < 2).then_some(n + 1)).ok().map(|_| Self)
    }
}
impl Drop for PreviewPermit {
    fn drop(&mut self) { REMOTE_PREVIEWS.fetch_sub(1, Ordering::Relaxed); }
}

fn run_job(inner: &Arc<Inner>, id: u64, url: &str, options: &Options, cancel: &Cancel) {
    (inner.wake)();
    let mut last_wake = Instant::now();
    let mut report = |st: &State| {
        let mut q = lock(&inner.queue);
        let Some(e) = q.jobs.iter_mut().find(|e| e.job.id == id) else { return };
        let old = &e.job.state;
        let big = old.stage != st.stage || old.title != st.title || old.file != st.file || old.files != st.files;
        e.job.state = st.clone();
        // the site's picture while it downloads (fetched once, on its own short-lived thread)
        if let Some(permit) = (!st.thumb_url.is_empty() && e.job.thumb.is_empty() && !e.thumb_asked).then(PreviewPermit::acquire).flatten() {
            e.thumb_asked = true;
            let (inner, page, pic, stop) = (inner.clone(), e.job.url.clone(), st.thumb_url.clone(), cancel.clone());
            let _ = std::thread::Builder::new().name("pixo-grab-thumb".into()).spawn(move || {
                let _permit = permit;
                if let Some(p) = thumb(&page, &pic, &stop) {
                    let mut q = lock(&inner.queue);
                    let Some(e) = q.jobs.iter_mut().find(|e| e.job.id == id && e.job.thumb.is_empty()) else { return };
                    if is_cancelled(&stop) || e.cancel.as_ref().is_some_and(|c| !Arc::ptr_eq(c, &stop)) {
                        return;
                    }
                    let completed = e.job.status == Status::Done;
                    e.job.thumb = p.to_string_lossy().into_owned();
                    drop(q);
                    if completed { save_soon(&inner); }
                    (inner.wake)();
                }
            });
        }
        drop(q);
        // (progress lines come many a second: the page hears of them ten times a second at most)
        if big || last_wake.elapsed() >= Duration::from_millis(100) {
            last_wake = Instant::now();
            (inner.wake)();
        }
    };
    let result = run(url, options, &mut report, cancel);

    // what it became, read before the list is touched (a folder of pictures can be big, or on a network drive)
    let facts = result.as_ref().ok().map(|path| {
        let (files, done, duration, height) = lock(&inner.queue).jobs.iter()
            .find(|e| e.job.id == id)
            .map(|e| {
                let st = &e.job.state;
                (st.files, st.done, st.duration, st.height)
            }).unwrap_or((0, 0, -1., -1));
        let playlist = files > 0 && matches!(options.mode, Mode::Auto | Mode::Video | Mode::Audio)
            && path.is_dir() && collection_folder(url, options).is_some();
        let kind = if playlist {
            if options.mode == Mode::Audio || (options.mode == Mode::Auto && Link::parse(url).is_some_and(|l| suggested_mode(&l) == Mode::Audio)) {
                Kind::Audio
            } else { Kind::Video }
        } else { kind_of(path, options.mode) };
        // Music folders can already contain files from an earlier download.
        // Use this job's totals and avoid probing a folder as an audio file.
        let album = kind == Kind::Audio && files > 0 && path.is_dir();
        let (count, size) = if album || playlist {
            (files, done.max(0) as u64)
        } else if path.is_dir() {
            fs::read_dir(path).map(|d| d.flatten().filter_map(|f| f.metadata().ok()).filter(|m| m.is_file()).fold((0u32, 0u64), |(n, s), m| (n + 1, s + m.len()))).unwrap_or_default()
        } else {
            (0, fs::metadata(path).map_or(0, |m| m.len()))
        };
        // The transfer has finished. A visible row can fill missing metadata
        // or artwork later, without holding the download slot or blocking
        // completion on an external probe or a second remote cover request.
        (kind, count, size, duration, height)
    });

    let mut q = lock(&inner.queue);
    q.retiring.retain(|&retired| retired != id);
    let cancelled = is_cancelled(cancel);
    let mut then_open = None;
    let in_list = if let Some(e) = q.jobs.iter_mut().find(|e| e.job.id == id) {
        let job = &mut e.job;
        match (&result, facts) {
            (Ok(path), Some((kind, count, size, duration, height))) => {
                job.status = Status::Done;
                job.file = path.to_string_lossy().into_owned();
                job.title = if matches!(kind, Kind::Audio | Kind::Video) && count > 0 && !job.state.title.is_empty() {
                    job.state.title.clone()
                } else {
                    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
                };
                (job.kind, job.count, job.size, job.duration, job.height) = (kind, count, size, duration, height);
                if !cancelled && matches!(options.then.as_str(), "open" | "folder") {
                    then_open = Some((path.clone(), options.then == "folder"));
                }
            }
            (Err(e), _) if e.cancelled => job.status = Status::Stopped,
            (Err(e), _) => {
                job.status = Status::Failed;
                job.error = pixo_core::loc::t(&e.message);
                log!("downloads ({}): failed{}", Link::parse(url).map(|l| l.site().to_string()).unwrap_or_default(), if e.offline { " (no connection)" } else { "" });
            }
            _ => job.status = Status::Failed,
        }
        if job.status != Status::Done && !job.state.title.is_empty() {
            job.title = job.state.title.clone();
        }
        job.at = pixo_core::time::now_unix();
        e.cancel = None;
        // A remote cover request can fail. Allow local metadata/artwork
        // backfill for the completed file, independent of that attempt.
        e.thumb_asked = false;
        let ended = e.job.clone();
        if !cancelled && matches!(ended.status, Status::Done | Status::Failed) {
            q.finished.push(ended);
        }
        true
    } else {
        false
    };
    drop(q);
    pump(inner);
    if in_list {
        save_soon(inner);
    }
    (inner.wake)();
    // your choice in Settings → Downloads: it opens, or its folder with it selected
    if let Some((path, select)) = then_open.filter(|_| in_list) {
        open_result(&path, select);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::net::TcpListener;

    #[test]
    fn history_load_merges_early_changes_and_uses_one_writer() {
        let mut q = Queue { next_id: 2, ..Queue::default() };
        assert!(!q.request_save());
        assert!(q.finish_load(vec![Job::default()]));
        assert_eq!(q.jobs[0].job.id, 2);
        assert!(q.request_save());
        assert!(q.next_save());
        assert!(!q.request_save());
        assert!(!q.request_save());
        assert!(q.next_save());
        assert!(!q.next_save());
        assert!(q.request_save());

        let mut cleared = Queue { clear_before_load: true, ..Queue::default() };
        assert!(!cleared.request_save());
        assert!(cleared.finish_load(vec![Job::default()]));
        assert!(cleared.jobs.is_empty());
    }

    #[test]
    fn repeated_submit_reuses_pending_download() {
        let mut q = Queue { loaded: true, next_id: 1, ..Default::default() };
        q.finish_load(vec![Job { status: Status::Running, ..Default::default() }]);
        let grab = Grab(Arc::new(Inner {
            wake: pixo_core::no_wake(), queue: Mutex::new(q), saving: Mutex::new(()),
        }));
        let mut s = Settings { dl_at_once: 1, dl_kind:"audio".into(), dl_folder:"test".into(), ..Settings::default() };
        let url = "https://youtube.com/watch?v=video";
        let id = grab.start(url, &s).unwrap();
        assert_eq!(grab.start(&format!("{url}&list=RDvideo"), &s), Some(id));
        s.dl_kind = "video".into();
        assert_ne!(grab.start(url, &s), Some(id));
    }

    #[test]
    fn queued_retry_clears_previous_progress_error_and_pending_notice() {
        let failed = Job {
            id: 2, status: Status::Failed, error: "Lost connection".into(),
            state: State { done: 700, total: 1000, ..Default::default() },
            ..Default::default()
        };
        let mut q = Queue { loaded: true, next_id: 1, ..Default::default() };
        q.finish_load(vec![Job { status: Status::Running, ..Default::default() }, failed.clone()]);
        q.jobs[1].thumb_asked = true;
        q.finished.push(failed);
        let grab = Grab(Arc::new(Inner {
            wake: pixo_core::no_wake(), queue: Mutex::new(q), saving: Mutex::new(()),
        }));
        grab.retry(2, &Settings { dl_at_once: 1, dl_folder: "test".into(), ..Settings::default() });
        assert!(grab.take_finished().is_empty());
        let q = lock(&grab.0.queue);
        let row = &q.jobs[1];
        assert_eq!(row.job.status, Status::Waiting);
        assert!(row.job.error.is_empty() && !row.thumb_asked);
        assert_eq!(row.job.state.fraction(), None);
    }

    fn link(s: &str) -> Link {
        Link::parse(s).unwrap_or_else(|| panic!("{s}"))
    }

    fn head(headers: &[(&str, &str)]) -> Response {
        Response { status: 200, headers: headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), body: Vec::new() }
    }

    #[test]
    fn links() {
        let l = link("HTTPS://WWW.Example.com:8443/a/b.zip?x=1#frag");
        assert_eq!((l.host(), l.site(), l.as_string().as_str()), ("www.example.com", "example.com", "https://www.example.com:8443/a/b.zip?x=1"));
        assert_eq!(link("http://[::1]:8080/x").host(), "[::1]");
        assert_eq!(link("https://example.com").as_string(), "https://example.com/");
        assert_eq!(link("https://example.com?q=1").as_string(), "https://example.com/?q=1");
        for bad in ["", "example.com", "ftp://example.com/x", "file:///c:/x", "javascript:alert(1)", "https://", "https://user:pw@example.com/", "https://a b.com/", "https://x.com/\u{0}", "-o://x", "https://:80/"] {
            assert_eq!(Link::parse(bad), None, "{bad}");
        }
        assert_eq!(link("https://good.com\\@evil.com/").host(), "good.com", "a backslash ends the host, as browsers read it");
        assert_eq!(link_from_text("  youtu.be/abc  and more ").map(|l| l.as_string()).as_deref(), Some("https://youtu.be/abc"));
        assert_eq!(link_from_text("http://a.test/x\nsecond"), Link::parse("http://a.test/x"));
        assert_eq!(link_from_text("ftp://a.test/x"), None);
        assert_eq!(link_from_text("   "), None);
    }

    #[test]
    fn shared_app_links_keep_their_signatures() {
        for (message, url) in [
            ("Listen to this song\nhttps://on.soundcloud.com/a?sig=az%2F+bc==#t=42 via SoundCloud", "https://on.soundcloud.com/a?sig=az%2F+bc==#t=42"),
            ("[Watch](https://www.facebook.com/share/r/123/?a=1&b=2)", "https://www.facebook.com/share/r/123/?a=1&b=2"),
            ("Look at <https://www.reddit.com/r/rust/s/XyZ>.", "https://www.reddit.com/r/rust/s/XyZ"),
            ("A clip (https://example.test/movie_(1).mp4).", "https://example.test/movie_(1).mp4"),
            ("song.mp3 on https://snd.sc/XyZ", "https://snd.sc/XyZ"),
        ] {
            assert_eq!(url_from_text(message).as_deref(), Some(url));
        }
        for message in ["not a link", "user@example.test", "https://u:p@site.test", "file:///x.mp3", "javascript:alert(1)"] {
            assert_eq!(url_from_text(message), None);
        }
    }

    #[test]
    fn soundcloud_shares_distinguish_tracks_from_direct_files() {
        for url in ["https://soundcloud.com/forss/flickermood", "https://on.soundcloud.com/Short", "https://snd.sc/Short"] {
            assert!(soundcloud_audio(&link(url)));
        }
        for url in ["https://soundcloud.com.other.test/song", "https://soundcloud.com/image.jpg", "https://soundcloud.com/file.mp3"] {
            assert!(!soundcloud_audio(&link(url)));
        }
    }

    #[test]
    fn auto_routes_music_video_and_direct_files() {
        for (path, mode) in [
            ("on.soundcloud.com/q", Mode::Audio), ("soundcloud.com/artist/track", Mode::Audio),
            ("artist.bandcamp.com/track/t", Mode::Audio), ("music.youtube.com/watch?v=1", Mode::Audio),
            ("m.facebook.com/reel/1", Mode::Video), ("fb.watch/a", Mode::Video), ("www.reddit.com/r/a/s/id", Mode::Video),
            ("v.redd.it/123", Mode::Video), ("video.test/manifest.m3u8?sig=a", Mode::Video),
            ("i.redd.it/abc.jpg", Mode::File), ("cdn.test/song.mp3?sig=x", Mode::File),
            ("soundcloud.com.other.test/a", Mode::Auto), ("notsoundcloud.com/track", Mode::Auto),
        ] {
            assert_eq!(suggested_mode(&link_from_text(path).unwrap()), mode, "{path}");
        }
        let poster = "<meta property='og:image' content='/poster.jpg'>";
        assert_eq!(shared_media(poster, &link("https://www.facebook.com/share/r/id")), None);
        assert!(shared_media(poster, &link("https://www.facebook.com/photo/id")).is_some());
    }

    #[test]
    fn joins_addresses_written_in_a_page() {
        let page = link("https://site.test/a/b/page.html?x=1");
        let j = |raw: &str| page.join(raw).map(|l| l.as_string());
        assert_eq!(j("pic.png").as_deref(), Some("https://site.test/a/b/pic.png"));
        assert_eq!(j("../up.png?v=2").as_deref(), Some("https://site.test/a/up.png?v=2"));
        assert_eq!(j("../../../../top.png").as_deref(), Some("https://site.test/top.png"));
        assert_eq!(j("/root/x.jpg#frag").as_deref(), Some("https://site.test/root/x.jpg"));
        assert_eq!(j("//cdn.test/y.webp").as_deref(), Some("https://cdn.test/y.webp"));
        assert_eq!(j("http://other.test/z.gif").as_deref(), Some("http://other.test/z.gif"));
        assert_eq!(j("?only=query").as_deref(), Some("https://site.test/a/b/page.html?only=query"));
        assert_eq!(j("./sub/").as_deref(), Some("https://site.test/a/b/sub/"));
        for not_web in ["javascript:void(0)", "mailto:a@b.c", "data:image/png;base64,AAAA", "ftp://x/y", "file:///c:/x"] {
            assert_eq!(j(not_web), None, "{not_web}");
        }
    }

    #[test]
    fn media_hosts_are_the_sites_themselves() {
        for yes in ["youtube.com", "www.youtube.com", "m.youtube.com", "youtu.be", "x.com", "old.reddit.com", "pinterest.com", "www.pinterest.co.uk", "fr.pinterest.com"] {
            assert!(is_media_host(yes), "{yes}");
        }
        // (Pixo 2 took any name ending in "x.com" for X: a file on these never downloaded in Auto)
        for no in ["netflix.com", "dropbox.com", "www.box.com", "notyoutube.com", "example.com", "youtube.com.evil.test", "mypinterest.com"] {
            assert!(!is_media_host(no), "{no}");
        }
    }

    #[test]
    fn names_are_safe() {
        assert_eq!(safe_name("a/b\\c:d*e?f\"g<h>i|j.txt"), "a_b_c_d_e_f_g_h_i_j.txt");
        assert_eq!(safe_name("..\\..\\Windows\\evil.exe"), ".._.._Windows_evil.exe");
        assert_eq!(safe_name("  name. . "), "name");
        assert_eq!((safe_name(".."), safe_name(""), safe_name(" . "), safe_name("\u{1}\n")), ("download".into(), "download".into(), "download".into(), "__".into()));
        assert_eq!((safe_name("CON"), safe_name("nul.txt"), safe_name("COM1.zip"), safe_name("LPT9"), safe_name("console.txt"), safe_name("COM10")), ("_CON".into(), "_nul.txt".into(), "_COM1.zip".into(), "_LPT9".into(), "console.txt".into(), "COM10".into()));
        let long = safe_name(&format!("{}.mp4", "é".repeat(300)));
        assert_eq!((long.chars().count(), long.ends_with(".mp4")), (150, true));
        assert_eq!(safe_name(&format!("a.{}", "x".repeat(300))).chars().count(), 150, "an endless extension doesn't break it (it did in Pixo 2)");
        assert_eq!((extension("a.tar.gz"), extension("noext"), extension("dot."), extension(".gitignore")), (".gz", "", "", ".gitignore"));
    }

    #[test]
    fn names_from_the_server() {
        let l = link("https://x.test/files/My%20File%20%C3%A9.zip?token=1");
        assert_eq!(name_of(&head(&[]), &l), "My File é.zip");
        assert_eq!(name_of(&head(&[("Content-Disposition", "attachment; filename=\"report 2026.pdf\"")]), &l), "report 2026.pdf");
        assert_eq!(name_of(&head(&[("content-disposition", "attachment; filename=\"plain.txt\"; filename*=UTF-8''%E2%82%AC%20rates.txt")]), &l), "€ rates.txt");
        assert_eq!(name_of(&head(&[("Content-Disposition", "inline; filename*=iso-8859-1'en'caf%E9.txt")]), &l), "café.txt");
        assert_eq!(name_of(&head(&[("Content-Disposition", "attachment; filename=\"..\\..\\evil;x.exe\"")]), &l), ".._.._evil;x.exe");
        assert_eq!(name_of(&head(&[("Content-Disposition", "attachment; filename=unquoted.bin")]), &l), "unquoted.bin");
        assert_eq!(name_of(&head(&[("Content-Type", "image/jpeg; charset=binary")]), &link("https://x.test/photo/12345")), "12345.jpg");
        assert_eq!(name_of(&head(&[("Content-Type", "application/pdf")]), &link("https://x.test/")), "download.pdf");
        assert_eq!(name_of(&head(&[("Content-Type", "application/octet-stream")]), &link("https://x.test/get.php")), "get.php");
        assert_eq!(name_of(&head(&[("Content-Type", "video/mp4")]), &link("https://x.test/v1.2/clip.toolongext")), "clip.toolongext.mp4");
        assert_eq!(disposition("attachment"), (true, None));
        assert_eq!(disposition("INLINE; filename=a.txt"), (false, Some("a.txt".into())));
    }

    #[test]
    fn pending_downloads_are_exclusive_and_do_not_replace_late_arrivals() {
        let dir = crate::test_dir("grab-staging");
        let name = "report.zip";
        let a = PendingFile::reserve(&dir, name).unwrap();
        let b = PendingFile::reserve(&dir, name).unwrap();
        assert_ne!(a.part, b.part);
        fs::write(&a.part, b"first").unwrap();
        fs::write(&b.part, b"second").unwrap();
        fs::write(dir.join(name), b"outside").unwrap();
        let saved = a.publish(&dir, name, &new_cancel()).unwrap();
        assert_eq!(fs::read(saved).unwrap(), b"first");
        assert_eq!(fs::read(dir.join(name)).unwrap(), b"outside");
        let temp = b.part.clone();
        let cancel = new_cancel();
        cancel.store(true, Ordering::Relaxed);
        assert!(b.publish(&dir, name, &cancel).unwrap_err().cancelled);
        assert!(!temp.exists());
        assert_ne!(new_gallery(&dir, "images").unwrap(), new_gallery(&dir, "images").unwrap());
    }

    #[test]
    fn shutdown_cancels_running_and_waiting_jobs_before_workers_finish() {
        let mut q = Queue { loaded: true, next_id: 1, at_once: 1, ..Default::default() };
        q.finish_load(vec![Job { status: Status::Running, ..Default::default() },
            Job { status: Status::Waiting, ..Default::default() }]);
        let active = new_cancel();
        q.jobs[0].cancel = Some(active.clone());
        let grab = Grab(Arc::new(Inner {
            wake: pixo_core::no_wake(), queue: Mutex::new(q), saving: Mutex::new(()),
        }));
        grab.stop_all();
        assert!(is_cancelled(&active));
        assert_eq!(grab.snapshot().jobs[1].status, Status::Stopped);
    }

    #[test]
    fn free_names_never_overwrite() {
        let dir = crate::test_dir("grab-free");
        assert_eq!(free(&dir, "a.zip"), dir.join("a.zip"));
        fs::write(dir.join("a.zip"), b"x").unwrap();
        assert_eq!(free(&dir, "a.zip"), dir.join("a (2).zip"));
        fs::write(dir.join("a (2).zip.part"), b"x").unwrap();
        assert_eq!(free(&dir, "a.zip"), dir.join("a (3).zip"));
        fs::create_dir(dir.join("noext")).unwrap();
        assert_eq!(free(&dir, "noext"), dir.join("noext (2)"));
    }

    const PAGE: &str = r#"<!DOCTYPE html><HTML><Head lang="en"><meta charset="utf-8">
        <title>Caf&eacute; &amp; Photos &#8211; Gallery</title>
        <meta property="og:image" content="https://cdn.test/share.jpg?a=1&amp;b=2">
        <META content='/video/clip.mp4' NAME='og:video'>
        <meta name="description" content="nothing">
        </head><body>
        <img src="/one.png" alt="x">
        <IMG data-src='lazy.webp' src="placeholder.gif">
        <img srcset="small.jpg 320w, big.jpg 1280w, mid.jpg 640w" src="small.jpg">
        <picture><source srcset="a1.avif 1x, a2.avif 2x"><img src="data:image/gif;base64,R0lGOD"></picture>
        <a href="full/photo.JPEG?size=orig">open</a> <a href="doc.pdf">pdf</a> <a href="mailto:a@b.c">mail</a>
        <img src="/one.png"><imgx src="no.png"><img nosrc="x">
        </body></HTML>"#;

    #[test]
    fn reads_pages() {
        let page = link("https://site.test/gallery/index.html");
        let pics: Vec<String> = pictures_in(PAGE, &page).iter().map(Link::as_string).collect();
        assert_eq!(
            pics,
            [
                "https://site.test/one.png",
                "https://site.test/gallery/lazy.webp",
                "https://site.test/gallery/big.jpg",
                "https://site.test/gallery/small.jpg",
                "https://site.test/gallery/a2.avif",
                "https://site.test/gallery/full/photo.JPEG?size=orig",
                "https://cdn.test/share.jpg?a=1&b=2",
            ]
        );
        assert_eq!(title_of(Some(PAGE), &page), "Caf&eacute; & Photos \u{2013} Gallery");
        assert_eq!(title_of(Some("<title></title>"), &page), "site.test");
        assert_eq!(title_of(Some("<title>a<b>c</title>"), &page), "site.test");
        assert_eq!(title_of(None, &link("https://www.site.test/")), "site.test");
        // a video comes before a picture, whichever is written first
        assert_eq!(shared_media(PAGE, &page).map(|l| l.as_string()).as_deref(), Some("https://site.test/video/clip.mp4"));
        assert_eq!(shared_media("<meta property='og:image' content='javascript:x'>", &page), None);
        assert_eq!(shared_media("<p>nothing</p>", &page), None);
        assert_eq!(html_decode("a &lt;b&gt; &quot;c&quot; &#39;d&#x27; &amp;amp; &nope; & end &"), "a <b> \"c\" 'd' &amp; &nope; & end &");
        assert_eq!((attr("<a  HREF = 'x y' >", "href"), attr("<img data-src=\"a\" src=\"b\">", "src"), attr("<img src=unquoted>", "src")), (Some("x y"), Some("b"), None));
    }

    #[test]
    fn saved_pages_point_home() {
        let page = link("https://site.test/a?b=\"1\"&c");
        let based = with_base(PAGE, &page);
        assert!(based.contains("<Head lang=\"en\"><base href=\"https://site.test/a?b=&quot;1&quot;&amp;c\"><meta charset"));
        assert_eq!(with_base("<head><BASE href='/x'></head>", &page), "<head><BASE href='/x'></head>");
        assert!(with_base("<p>bare</p>", &page).starts_with("<base href="));
    }

    #[test]
    fn titles_as_a_person_writes_them() {
        assert_eq!(clean_title("262K views · 1.1K reactions | The real title #fun #viral"), "The real title");
        assert_eq!(clean_title("  3 Likes, 1 comment | Hello   world  "), "Hello world");
        assert_eq!(clean_title("Overview | Docs"), "Overview | Docs", "'views' inside a word doesn't count");
        assert_eq!(clean_title("1 view |   "), "1 view |");
        assert_eq!(clean_title("#onlytag"), "#onlytag");
        assert_eq!(clean_title("Song #1 hit"), "Song #1 hit");
        assert_eq!(clean_title("Tune #été_2026 #x1"), "Tune");
        assert_eq!(clean_title("Tune #a-b"), "Tune #a-b");
        assert_eq!(clean_title(""), "");
    }

    #[test]
    fn errors_in_plain_words() {
        assert_eq!(friendly(""), "The download didn't finish");
        assert_eq!(friendly("[youtube] dQw4w9WgXcQ: Sign in to confirm you're not a bot"), "This one needs you to be signed in on the site");
        assert_eq!(friendly("[youtube] abc: Private video. Sign up"), "This one is private");
        assert_eq!(friendly("[x] 1: The uploader has not made this video available in your country"), "This one isn't available in your country");
        assert_eq!(friendly("[site] id: This video is DRM protected"), "This one is protected (DRM) and can't be saved");
        assert_eq!(friendly("[generic] Unable to download webpage: HTTP Error 403: Forbidden"), "The site refused the download · try again later");
        assert_eq!(friendly("[generic] abc: Unsupported URL: https://e.test/"), "Unsupported URL: https://e.test/");
        assert_eq!(friendly("plain words"), "plain words");
        let long = friendly(&"é".repeat(200));
        assert_eq!((long.chars().count(), long.ends_with('…')), (141, true));
    }

    fn args_of(o: &Options, audio: bool, qjs: bool) -> Vec<String> {
        media_args("https://youtu.be/x?t=1", o, audio, Path::new("C:\\Tools é\\ffmpeg"), qjs.then_some(Path::new("C:\\Tools é\\qjs.exe"))).iter().map(|a| a.to_string_lossy().into_owned()).collect()
    }

    fn pair(args: &[String], key: &str) -> Option<String> {
        args.iter().position(|a| a == key).and_then(|i| args.get(i + 1)).cloned()
    }

    #[test]
    fn individual_links_stay_single_in_audio_and_video() {
        assert_eq!(html_decode("A &amp; 日本語の曲"), "A & 日本語の曲");
        for (url, target) in [
            ("https://m.youtube.com/watch?v=abc&list=PL_test&index=5", "https://m.youtube.com/watch?v=abc"),
            ("https://youtu.be/abc?list=RDabc&t=12", "https://youtu.be/abc?t=12"),
            ("https://music.youtube.com/watch?list=RDabc&v=abc&start_radio=1", "https://music.youtube.com/watch?v=abc"),
            ("https://youtube.com/shorts/abc?list=PLabc", "https://youtube.com/shorts/abc"),
            ("https://soundcloud.com/a/b?in=a/sets/c&secret_token=x", "https://soundcloud.com/a/b?secret_token=x"),
        ] {
            assert!(youtube_playlist(url).is_none());
            for playlist in [false, true] {
                for audio in [false, true] {
                    let args = media_args(url, &Options { playlist, ..Default::default() }, audio, Path::new("ffmpeg"), None);
                    assert_eq!(args.last().unwrap(), target);
                    assert!(args.iter().any(|x| x == "--no-playlist"));
                    assert!(!args.iter().any(|x| x == "--yes-playlist" || x == "--ignore-errors"));
                }
            }
        }
        let set = "https://soundcloud.com/artist/sets/album";
        assert_eq!(media_target(set, true), (set.into(), true));
        assert_eq!(collection_folder(set, &Options::default()), None);
        assert_eq!(collection_folder(&format!("{set}/private?secret_token=x"), &Options { playlist:true, ..Default::default() }),
            Some(PathBuf::from("SoundCloud - artist - album")));
    }

    #[test]
    fn youtube_lists_override_single_video_preference() {
        for url in [
            "https://www.youtube.com/playlist?list=PL_test-1",
            "https://www.youtube-nocookie.com/embed/videoseries?list=PL_test-1",
            "https://music.youtube.com/playlist?list=PL%5Ftest-1",
        ] {
            assert_eq!(youtube_playlist(url).as_deref(), Some("PL_test-1"));
            let args = media_args(url, &Options::default(), false, Path::new("ffmpeg"), None);
            assert!(args.iter().any(|x| x == "--yes-playlist"));
            assert!(!args.iter().any(|x| x == "--no-playlist"));
        }
        for url in ["https://youtu.be/abc", "https://youtube.com/watch?v=x&list=",
            "https://youtube.com.evil.test/?list=abc", "https://youtube.com/playlist?list=..%2Fabc"] {
            assert!(youtube_playlist(url).is_none());
        }
    }

    #[test]
    #[ignore = "requires PIXO_TEST_TOOLS containing yt-dlp.exe and ffmpeg, loopback only"]
    fn offline_playlist_download_and_cancel() {
        let tools = PathBuf::from(std::env::var_os("PIXO_TEST_TOOLS").unwrap());
        let folder = crate::test_dir("playlist-fixture");
        let ff = tools.join("ffmpeg");
        let clip = Command::new(ff.join("ffmpeg.exe")).args(["-v","error","-f","lavfi","-i","color=blue:s=64x64:d=0.3",
            "-f","lavfi","-i","anullsrc=d=0.3","-c:a","aac","-c:v","mpeg4","-movflags","frag_keyframe+empty_moov","-f","mp4","pipe:1"]).output().unwrap();
        assert!(clip.status.success());
        let feed = Arc::new(std::sync::OnceLock::<String>::new());
        let response = feed.clone();
        let host = serve(move |path,_| {
            if path == "/rss" {
                return (200, vec![("Content-Type","application/rss+xml".into())], response.get().unwrap().as_bytes().to_vec());
            }
            if path.contains("2.mp4") { std::thread::sleep(Duration::from_millis(450)); }
            (200, vec![("Content-Type", "video/mp4".into())], clip.stdout.clone())
        });
        let items = (1..=3).map(|n| format!("<item><title>Clip {n}</title><link>{host}/{n}.mp4</link></item>")).collect::<String>();
        feed.set(format!(r#"<rss version="2.0"><channel><title>Example</title>{items}</channel></rss>"#)).unwrap();
        // Even if the extractor returns three entries, a watch URL saves only one.
        let single = Options { folder:folder.join("one"), playlist:true, ..Default::default() };
        let mut args = media_args("https://youtube.com/watch?v=x&list=RDx",&single,true,&ff,None);
        *args.last_mut().unwrap() = format!("{host}/rss").into();
        let mut cmd = Command::new(tools.join("yt-dlp.exe"));
        cmd.args(args);
        let mut state = State::default();
        let saved = finish_media(&mut cmd,None,&single,&mut state,&mut |_| {},&new_cancel()).unwrap();
        assert_eq!(state.files, 1);
        assert_eq!(saved.extension().unwrap(), "mp3");
        assert_eq!(fs::read_dir(&single.folder).unwrap().count(), 1);
        for stop in [true,false] {
            let o = Options { folder:folder.clone(), ..Options::default() };
            let url = "https://youtube.com/playlist?list=PLtest";
            let mut args = media_args(url,&o,false,&ff,None);
            *args.last_mut().unwrap() = format!("{host}/rss").into();
            let mut cmd = Command::new(tools.join("yt-dlp.exe"));
            cmd.args(args);
            let mut st = State::default();
            let flag = new_cancel();
            let mut positions = Vec::new();
            let result = finish_media(&mut cmd,collection_folder(url, &o),&o,&mut st,&mut |s| {
                if stop && s.files == 1 { flag.store(true, Ordering::Release); }
                if s.title.contains("/3 · ") { positions.push(s.title.clone()); }
            },&flag);
            if stop {
                assert!(result.unwrap_err().cancelled, "{st:?}");
                assert_eq!(st.files,1);
            } else {
                let dir = result.unwrap();
                assert_eq!(st.files,3);
                assert_eq!(st.title,"Example");
                assert!(positions.iter().any(|s| s.starts_with("3/3")));
                assert_eq!(fs::read_dir(dir).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|e|e=="mp4")).count(),3);
            }
        }
    }

    #[test]
    fn builds_yt_dlp_arguments() {
        let o = Options { folder: "D:\\Vidéos".into(), quality: "best".into(), audio_format: "mp3".into(), ..Default::default() };
        let a = args_of(&o, false, true);
        assert_eq!(&a[..7], ["--ignore-config", "--no-colors", "--newline", "--encoding", "utf-8", "--no-mtime", "--windows-filenames"]);
        assert_eq!(&a[a.len() - 2..], ["--", "https://youtu.be/x?t=1"], "the link is last, after --");
        assert_eq!(pair(&a, "-P").as_deref(), Some("D:\\Vidéos"));
        assert_eq!(pair(&a, "-o").as_deref(), Some("%(title).120B [%(id)s].%(ext)s"));
        assert_eq!(pair(&a, "--ffmpeg-location").as_deref(), Some("C:\\Tools é\\ffmpeg"));
        assert_eq!(pair(&a, "--js-runtimes").as_deref(), Some("quickjs:C:\\Tools é\\qjs.exe"));
        assert_eq!(pair(&a, "--progress-template").as_deref(), Some("download:PIXO|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s|%(progress.eta)s"));
        assert_eq!(a.iter().filter(|x| *x == "--print").count(), 3);
        for must in ["before_dl:PIXOTITLE|%(title)s", "before_dl:PIXOINFO|%(thumbnail)s|%(duration)s|%(height)s|%(width)s", "after_move:PIXOFILE|%(filepath)s", "--no-simulate", "--progress", "--no-quiet", "--embed-metadata", "--no-playlist"] {
            assert!(a.iter().any(|x| x == must), "{must}");
        }
        assert_eq!((pair(&a, "-S").as_deref(), pair(&a, "--merge-output-format").as_deref()), (Some("res,fps,vcodec:h264,acodec:aac"), Some("mp4")));
        assert!(!a.iter().any(|x| x == "-x" || x == "--yes-playlist"));
        assert_eq!(pair(&args_of(&o, false, false), "--js-runtimes"), None);

        for (quality, want) in [("2160", "res:2160"), ("1440", "res:1440"), ("1080", "res:1080"), ("720", "res:720"), ("480", "res:480"), ("", "res"), ("best", "res"), ("1080,ext:exe", "res"), ("--exec", "res")] {
            let a = args_of(&Options { quality: quality.into(), ..o.clone() }, false, false);
            assert_eq!(pair(&a, "-S"), Some(format!("{want},fps,vcodec:h264,acodec:aac")), "{quality}");
        }
        for (format, want) in [("mp3", "mp3"), ("m4a", "m4a"), ("", "mp3"), ("flac; rm", "mp3")] {
            let a = args_of(&Options { audio_format: format.into(), ..o.clone() }, true, false);
            assert_eq!((pair(&a, "-f").as_deref(), pair(&a, "--audio-format").as_deref(), pair(&a, "--audio-quality").as_deref()), (Some("ba/b"), Some(want), Some("0")), "{format}");
            assert!(a.iter().any(|x| x == "-x") && a.iter().any(|x| x == "--embed-thumbnail") && pair(&a, "-S").is_none());
        }
        let list = media_args("https://example.org/list", &Options { playlist: true, ..o.clone() }, false, Path::new("ffmpeg"), None);
        assert!(list.iter().any(|x| x == "--yes-playlist") && list.iter().any(|x| x == "--ignore-errors") && !list.iter().any(|x| x == "--no-playlist"));
    }

    #[test]
    fn reads_what_yt_dlp_prints() {
        let (mut st, mut out) = (State::default(), MediaOut::default());
        assert!(media_line("PIXOTITLE|262K views | My clip #tag", &mut st, &mut out));
        assert_eq!(st.title, "My clip");
        assert!(media_line("PIXOINFO|https://i.ytimg.com/vi/x/max|res.jpg|213.5|1920|1080", &mut st, &mut out));
        assert_eq!((st.thumb_url.as_str(), st.duration, st.height), ("https://i.ytimg.com/vi/x/max|res.jpg", 213.5, 1080), "a phone's 1080 × 1920 is 1080p");
        assert!(media_line("PIXOINFO|NA|NA|NA|NA", &mut st, &mut out));
        assert_eq!((st.thumb_url.as_str(), st.duration, st.height), ("https://i.ytimg.com/vi/x/max|res.jpg", 213.5, 1080), "unknowns leave what's known");
        assert!(media_line("PIXOINFO|NA|12|720|NA", &mut st, &mut out));
        assert_eq!((st.duration, st.height), (12.0, 720));

        assert!(media_line("PIXO|1048576|10485760|NA|524288.5|18", &mut st, &mut out));
        assert_eq!((st.done, st.total, st.speed, st.eta, st.fraction()), (1_048_576, 10_485_760, 524_288.5, 18.0, Some(0.1)));
        assert!(media_line("PIXO|2097152.0|NA|8388608.7|NA|NA", &mut st, &mut out));
        assert_eq!((st.done, st.total, st.speed, st.eta), (2_097_152, 8_388_608, -1.0, -1.0), "the estimate when the size isn't known");
        assert!(media_line("PIXO|NA|NA|NA|NA|NA", &mut st, &mut out));
        assert_eq!((st.done, st.total, st.fraction()), (-1, -1, None));
        assert!(!media_line("PIXO|1|2", &mut st, &mut out));

        st.total = 500;
        assert!(media_line("[Merger] Merging formats into \"x.mp4\"", &mut st, &mut out));
        assert_eq!((st.stage, st.done), (Stage::Join, 500));
        assert!(media_line("[ExtractAudio] Destination: x.mp3", &mut st, &mut out));
        assert_eq!(st.stage, Stage::Audio);
        assert!(!media_line("[download] Destination: x.f137.mp4", &mut st, &mut out));
        assert!(!media_line("WARNING: something", &mut st, &mut out));

        assert!(!media_line("ERROR: Unsupported URL: https://e.test/", &mut st, &mut out));
        assert_eq!(media_result(false, false, &out), Err(GrabError { message: "Unsupported URL: https://e.test/".into(), no_media: true, ..Default::default() }));
        assert!(media_line("PIXOFILE|D:\\Vidéos\\My clip [x].mp4 ", &mut st, &mut out));
        assert_eq!((st.file.as_str(), st.files, out.last_file.as_str()), ("D:\\Vidéos\\My clip [x].mp4", 1, "D:\\Vidéos\\My clip [x].mp4"));
        assert_eq!(media_result(true, false, &out), Ok(()));
        assert!(media_result(false, false, &out).is_err(), "one video that failed after all");
        assert_eq!(media_result(false, true, &out), Ok(()), "a list with some saved: done");
        assert_eq!(media_result(true, false, &MediaOut::default()), Err(fail("The download didn't finish")));
        let private = MediaOut { last_error: "[youtube] x: Private video".into(), ..Default::default() };
        assert_eq!(media_result(false, true, &private), Err(fail("This one is private")));
    }

    #[test]
    fn tidies_the_file_name_inside_its_folder_only() {
        let dir = crate::test_dir("grab-tidy");
        let got = dir.join("1K views _ Clip #x [id1].mp4");
        fs::write(&got, b"v").unwrap();
        let mut st = State { title: "Clip: part 1".into(), ..Default::default() };
        let to = tidy(&got, &dir, &mut st, &mut |_| {});
        assert_eq!((to.clone(), to.is_file(), got.exists(), st.file == to.to_string_lossy()), (dir.join("Clip_ part 1.mp4"), true, false, true));
        // taken: a number is added; no title: left alone; outside the folder: left alone
        fs::write(&got, b"v").unwrap();
        assert_eq!(tidy(&got, &dir, &mut st, &mut |_| {}), dir.join("Clip_ part 1 (2).mp4"));
        fs::write(&got, b"v").unwrap();
        assert_eq!(tidy(&got, &dir, &mut State::default(), &mut |_| {}), got);
        assert_eq!(tidy(&got, &dir.join("elsewhere"), &mut st, &mut |_| {}), got);
        assert_eq!(tidy(&dir.join("missing.mp4"), &dir, &mut st, &mut |_| {}), dir.join("missing.mp4"));
    }

    #[test]
    fn kinds_words_and_numbers() {
        let dir = crate::test_dir("grab-kinds");
        assert_eq!(kind_of(&dir, Mode::Auto), Kind::Images);
        for (name, mode, want) in [("a.MP3", Mode::Auto, Kind::Audio), ("a.webm", Mode::Auto, Kind::Video), ("a.heic", Mode::Auto, Kind::Images), ("a.pdf", Mode::Page, Kind::Page), ("a.htm", Mode::Auto, Kind::Page), ("a.pdf", Mode::Auto, Kind::File), ("noext", Mode::File, Kind::File)] {
            assert_eq!(kind_of(Path::new(name), mode), want, "{name}");
        }
        assert_eq!(Mode::ALL.map(|m| Mode::from_key(m.key())), Mode::ALL);
        assert_eq!((Mode::from_key("nonsense"), Kind::from_key("image"), Kind::from_key("auto")), (Mode::Auto, Kind::Images, Kind::File));
        assert_eq!((size_text(0.0), size_text(1023.0), size_text(1536.0), size_text(3_565_158.0), size_text(5.0 * 1_048_576.0), size_text(1_342_177_280.0)), ("0 B".into(), "1023 B".into(), "2 KB".into(), "3.4 MB".into(), "5 MB".into(), "1.25 GB".into()));
        assert_eq!((time_left_text(42.4), time_left_text(187.0), time_left_text(3900.0)), ("42 s".into(), "3:07".into(), "1 h 05".into()));
        assert_eq!((length_text(187.9), length_text(3765.0), length_text(5.0)), ("3:07".into(), "1:02:45".into(), "0:05".into()));
        assert_eq!(media_info_from("width=1080\r\nheight=1920\r\nduration=12.500000\r\n"), (12.5, 1080));
        assert_eq!(media_info_from("duration=N/A\n"), (-1.0, -1));
        assert_eq!(media_info_from("duration=200.1\n"), (200.1, -1), "a song has no picture");
        assert_eq!((State::default().fraction(), State { done: 5, total: 4, ..Default::default() }.fraction()), (None, Some(1.0)));
        assert!(runs_when_opened(Path::new("Setup.EXE")) && runs_when_opened(Path::new("a.ps1")) && !runs_when_opened(Path::new("a.mp4")) && !runs_when_opened(Path::new("exe")));
    }

    #[test]
    fn options_from_settings() {
        let mut s = Settings::default();
        let o = Options::from_settings(&s, Mode::Auto);
        assert_eq!((o.folder.clone(), o.quality.as_str(), o.audio_format.as_str(), o.page_format.as_str(), o.large_images_only, o.playlist, o.then.as_str()), (pixo_core::paths::downloads_dir(), "best", "mp3", "pdf", true, false, "nothing"));
        s.dl_folder = "D:\\Téléchargements".into();
        s.dl_quality = "720".into();
        s.dl_audio = "m4a".into();
        s.dl_page = "html".into();
        s.dl_large_images = false;
        s.dl_playlist = true;
        s.dl_then = "folder".into();
        let o = Options::from_settings(&s, Mode::Audio);
        assert_eq!(o, Options { folder: "D:\\Téléchargements".into(), mode: Mode::Audio, quality: "720".into(), audio_format: "m4a".into(), page_format: "html".into(), large_images_only: false, playlist: true, then: "folder".into() });
    }

    #[test]
    fn the_line_starts_the_oldest_waiting_first() {
        use Status::*;
        let mut q = Queue { next_id: 1, at_once: 1, ..Default::default() };
        q.finish_load([Waiting, Running, Waiting, Done, Waiting].into_iter()
            .map(|status| Job { status, ..Default::default() }).collect());
        assert!(q.reserve().is_none());
        q.at_once = 2;
        assert_eq!(q.reserve().unwrap().0, 5);
        assert!(q.reserve().is_none());
        q.at_once = 4;
        assert_eq!(q.reserve().unwrap().0, 3);
        assert_eq!(q.reserve().unwrap().0, 1);
        assert!(q.reserve().is_none());
    }

    #[test]
    fn removed_workers_still_occupy_slots_and_failures_release_them() {
        let mut q = Queue { next_id: 1, at_once: 1, ..Default::default() };
        q.finish_load(vec![Job { status: Status::Waiting, ..Default::default() }; 3]);
        let (id, _, _, cancel) = q.reserve().unwrap();
        q.dismiss(id);
        q.dismiss(id);
        assert!(is_cancelled(&cancel));
        assert!(q.reserve().is_none());
        assert!(!q.worker_failed(id, &cancel));
        assert!(q.finished.is_empty());
        let (id, _, _, cancel) = q.reserve().unwrap();
        assert!(!q.worker_failed(id, &new_cancel()));
        assert!(q.reserve().is_none());
        assert!(q.worker_failed(id, &cancel));
        assert_eq!(q.finished.len(), 1);
        assert_eq!(q.finished[0].status, Status::Failed);
        assert!(q.reserve().is_some());
    }

    #[test]
    fn the_list_is_kept_as_pixo_2_wrote_it() {
        // (a line of Pixo 2's downloads.json, and one still running that mustn't come back)
        let json = r#"[{"Url":"https://youtu.be/x","Title":"Clip.mp4","File":"D:\\V\\Clip.mp4","Error":"","Kind":"video","Mode":"auto","Audio":false,"Status":"done","Size":1234,"Count":0,"Thumb":"","Duration":213.5,"Height":1080,"At":"2026-11-22T18:47:00.1234567+01:00"},
            {"Url":"https://a.test/","Status":"running"},{"Url":" ","Status":"done"},{"Url":"https://b.test/z","Status":"failed","Error":"The site answered 404 (Not Found)","Mode":"file","Kind":"file"}]"#;
        let jobs: Vec<Job> = serde_json::from_str::<Vec<Saved>>(json).unwrap().into_iter().filter_map(Saved::into_job).collect();
        assert_eq!(jobs.len(), 2);
        assert_eq!((jobs[0].kind, jobs[0].mode, jobs[0].status, jobs[0].size, jobs[0].duration, jobs[0].height, jobs[0].at), (Kind::Video, Mode::Auto, Status::Done, 1234, 213.5, 1080, 1_795_369_620));
        assert_eq!((jobs[1].status, jobs[1].mode, jobs[1].error.as_str()), (Status::Failed, Mode::File, "The site answered 404 (Not Found)"));
        let again = serde_json::to_string(&jobs.iter().map(Saved::of).collect::<Vec<_>>()).unwrap();
        assert!(again.starts_with(r#"[{"Url":"https://youtu.be/x","Title":"Clip.mp4","File":"D:\\V\\Clip.mp4","Error":"","Kind":"video","Mode":"auto","Audio":false,"Status":"done","Size":1234"#), "{again}");
        assert_eq!(serde_json::from_str::<Vec<Saved>>(&again).unwrap().into_iter().filter_map(Saved::into_job).collect::<Vec<_>>(), jobs);
    }

    // ───────────── a small web server on this PC: downloads tested end to end without the internet ─────────────

    type Answer = (u16, Vec<(&'static str, String)>, Vec<u8>);

    /// Serves `route(path, range)` on 127.0.0.1; the address to reach it comes back.
    pub(super) fn serve(route: impl Fn(&str, Option<(usize, usize)>) -> Answer + Send + Sync + 'static) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let route = Arc::new(route);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let route = route.clone();
                std::thread::spawn(move || {
                    let mut stream = stream;
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    loop {
                        let mut head = String::new();
                        while !head.ends_with("\r\n\r\n") {
                            let mut line = String::new();
                            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                                return;
                            }
                            head += &line;
                        }
                        let path = head.split(' ').nth(1).unwrap_or("/").to_string();
                        let range = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("range: bytes=").map(str::to_string)).and_then(|r| {
                            let (a, b) = r.trim().split_once('-')?;
                            Some((a.parse().ok()?, b.parse().ok()?))
                        });
                        let (status, headers, body) = route(&path, range);
                        let mut out = format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\n", body.len());
                        for (k, v) in headers {
                            out += &format!("{k}: {v}\r\n");
                        }
                        if stream.write_all((out + "\r\n").as_bytes()).is_err() || stream.write_all(&body).is_err() {
                            return;
                        }
                    }
                });
            }
        });
        base
    }

    fn pattern(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 31 % 251) as u8 ^ (i >> 12) as u8).collect()
    }

    fn collect(url: &str, o: &Options) -> (Result<PathBuf, GrabError>, Vec<State>) {
        let mut seen = Vec::new();
        let r = run(url, o, &mut |st| seen.push(st.clone()), &new_cancel());
        (r, seen)
    }

    #[test]
    fn downloads_files_from_a_local_server() {
        let dir = crate::test_dir("grab-local-files");
        let big = pattern(9 << 20);
        let served = big.clone();
        let base = serve(move |path, range| match (path.split('?').next().unwrap_or(""), range) {
            ("/files/r%C3%A9sum%C3%A9.bin", _) => (200, vec![("Content-Type", "application/octet-stream".into())], pattern(70_000)),
            ("/get", _) => (200, vec![("Content-Disposition", "attachment; filename=\"..\\\\named: by server.txt\"".into()), ("Content-Type", "text/html".into())], b"hello".to_vec()),
            ("/big.bin", Some((a, b))) => (206, vec![("Accept-Ranges", "bytes".into()), ("Content-Range", format!("bytes {a}-{b}/{}", served.len()))], served[a..=b.min(served.len() - 1)].to_vec()),
            ("/big.bin", None) => (200, vec![("Accept-Ranges", "bytes".into())], served.clone()),
            // says it gives parts, then answers each part with the whole file
            ("/liar.bin", _) => (200, vec![("Accept-Ranges", "bytes".into())], served.clone()),
            ("/short.bin", _) => (200, vec![("Content-Type", "application/zip".into())], Vec::new()),
            _ => (404, vec![("Content-Type", "text/html".into())], b"<html>no</html>".to_vec()),
        });
        let o = |mode| Options { folder: dir.clone(), mode, ..Default::default() };

        // Auto: not a page, so the file itself; its name from the link, percent-decoded
        let (r, seen) = collect(&format!("{base}/files/r%C3%A9sum%C3%A9.bin?token=secret"), &o(Mode::Auto));
        let path = r.unwrap();
        assert_eq!((path.clone(), fs::read(&path).unwrap() == pattern(70_000)), (dir.join("résumé.bin"), true));
        let last = seen.last().unwrap();
        assert_eq!((last.done, last.total, last.files, last.file.as_str(), last.title.as_str()), (70_000, 70_000, 1, &*path.to_string_lossy(), "résumé.bin"));
        assert_eq!(fs::read_to_string(with_suffix(&path, ":Zone.Identifier")).unwrap(), "[ZoneTransfer]\r\nZoneId=3\r\n", "marked as come from the internet");
        // again: a free name, never over the first
        assert_eq!(collect(&format!("{base}/files/r%C3%A9sum%C3%A9.bin"), &o(Mode::File)).0.unwrap(), dir.join("résumé (2).bin"));

        // an attachment is a file even when it says html; the server's name can't leave the folder
        let (r, _) = collect(&format!("{base}/get"), &o(Mode::Auto));
        assert_eq!(r.unwrap(), dir.join("..__named_ by server.txt"));

        // 9 MB with ranges: in parts, put together right
        let started = Instant::now();
        let (r, seen) = collect(&format!("{base}/big.bin"), &o(Mode::File));
        let path = r.unwrap();
        assert!(fs::read(&path).unwrap() == big, "the parts are each in their place");
        assert_eq!(seen.last().map(|s| (s.done, s.total, s.files)), Some((9 << 20, 9 << 20, 1)));
        println!("9 MB in parts from this PC: {} ms, {} reports", started.elapsed().as_millis(), seen.len());
        // a server that answers a part with the whole file: one stream instead, still right
        let (r, _) = collect(&format!("{base}/liar.bin"), &o(Mode::File));
        assert!(fs::read(r.unwrap()).unwrap() == big);

        // an empty file is a file; a 404 says so and leaves nothing behind
        assert_eq!(fs::metadata(collect(&format!("{base}/short.bin"), &o(Mode::File)).0.unwrap()).unwrap().len(), 0);
        assert_eq!(collect(&format!("{base}/nope.zip"), &o(Mode::File)).0, Err(fail("The site answered 404 (Not Found)")));
        assert!(!fs::read_dir(&dir).unwrap().flatten().any(|e| e.file_name().to_string_lossy().ends_with(".part")));
        assert_eq!(collect("ftp://example.com/x", &o(Mode::File)).0, Err(fail("That isn't a link")));

        // stopped: an error that says so, nothing half-made left
        let cancel = new_cancel();
        let c = cancel.clone();
        let r = run(&format!("{base}/big.bin?again"), &o(Mode::File), &mut move |st| c.store(st.done > 0, Ordering::Relaxed), &cancel);
        assert!(r.is_err_and(|e| e.cancelled));
        assert!(!fs::read_dir(&dir).unwrap().flatten().any(|e| e.file_name().to_string_lossy().ends_with(".part")));
        // nobody listening: no connection
        let dead = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let r = collect(&format!("http://127.0.0.1:{dead}/x.zip"), &o(Mode::File)).0;
        assert!(r.as_ref().is_err_and(|e| e.offline && e.message == "No connection · try again"), "{r:?}");
    }

    #[test]
    fn saves_the_pictures_of_a_local_page() {
        let dir = crate::test_dir("grab-local-images");
        let base = serve(|path, _| match path {
            "/gallery" => (200, vec![("Content-Type", "text/html; charset=utf-8".into())], "<html><head><title>My: Gallery</title></head><body><img src='/p/big.jpg'><img src='/p/small.png'><img src='/p/page.jpg'><img src='/p/gone.jpg'><img src='/p/big.jpg?2'></body></html>".into()),
            "/p/big.jpg" | "/p/big.jpg?2" => (200, vec![("Content-Type", "image/jpeg".into())], pattern(20_000)),
            "/p/small.png" => (200, vec![("Content-Type", "image/png".into())], pattern(900)),
            "/p/page.jpg" => (200, vec![("Content-Type", "text/html".into())], pattern(30_000)),
            "/empty" => (200, vec![("Content-Type", "text/html".into())], b"<html><title>None</title></html>".to_vec()),
            _ => (404, vec![], Vec::new()),
        });
        let o = |large| Options { folder: dir.clone(), mode: Mode::Images, large_images_only: large, ..Default::default() };
        let (r, seen) = collect(&format!("{base}/gallery"), &o(true));
        let folder = r.unwrap();
        let mut names: Vec<String> = fs::read_dir(&folder).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!((folder.clone(), names), (dir.join("My_ Gallery"), vec!["big (2).jpg".to_string(), "big.jpg".to_string()]));
        assert_eq!((seen[0].stage, seen.last().map(|s| (s.done, s.total, s.files))), (Stage::Read, Some((5, 5, 2))));
        // every size: the small one too, in a folder of its own
        let folder = collect(&format!("{base}/gallery"), &o(false)).0.unwrap();
        assert_eq!((folder.clone(), fs::read_dir(&folder).unwrap().count()), (dir.join("My_ Gallery (2)"), 3));
        assert_eq!(collect(&format!("{base}/empty"), &o(true)).0, Err(fail("No pictures found on this page")));
        assert_eq!(collect(&format!("{base}/missing"), &o(true)).0, Err(fail("This page couldn't be read")));
        assert_eq!(kind_of(&folder, Mode::Images), Kind::Images);
    }

    #[test]
    fn the_list_runs_keeps_and_forgets() {
        let dir = crate::test_dir("grab-queue");
        let base = serve(|path, _| match path {
            "/a.bin" => (200, vec![], pattern(5000)),
            _ => (404, vec![], Vec::new()),
        });
        let woken = Arc::new(AtomicUsize::new(0));
        let w = woken.clone();
        let grab = Grab::new(Arc::new(move || {
            w.fetch_add(1, Ordering::Relaxed);
        }));
        let wait = |what: &dyn Fn(&Snapshot) -> bool| {
            let until = Instant::now() + Duration::from_secs(20);
            while !what(&grab.snapshot()) {
                assert!(Instant::now() < until, "{:?}", grab.snapshot().jobs);
                std::thread::sleep(Duration::from_millis(20));
            }
            grab.snapshot()
        };
        wait(&|s| s.loaded);
        let mut s = Settings { dl_folder: dir.to_string_lossy().into_owned(), dl_kind: "file".into(), dl_at_once: 1, ..Default::default() };
        assert_eq!(grab.start("   ", &s), None);
        assert_eq!(grab.start("ftp://x.test/a", &s), None);
        let good = grab.start(&format!("  {base}/a.bin and words"), &s).unwrap();
        let bad = grab.start(&format!("{base}/b.bin"), &s).unwrap();
        let snap = wait(&|s| s.jobs.iter().all(|j| matches!(j.status, Status::Done | Status::Failed)));
        assert_eq!(snap.jobs.iter().map(|j| j.id).collect::<Vec<_>>(), [bad, good], "newest first");
        let (b, g) = (&snap.jobs[0], &snap.jobs[1]);
        assert_eq!((g.status, g.title.as_str(), g.size, g.kind, g.file.as_str()), (Status::Done, "a.bin", 5000, Kind::File, &*dir.join("a.bin").to_string_lossy()));
        assert_eq!((b.status, b.error.as_str(), b.title.as_str()), (Status::Failed, "The site answered 404 (Not Found)", "127.0.0.1"));
        assert_eq!(snap.running, 0);
        assert!(woken.load(Ordering::Relaxed) >= 3);
        let finished = grab.take_finished();
        assert_eq!((finished.len(), grab.take_finished().len()), (2, 0));
        assert_eq!(grab.offer_for(&format!("{base}/a.bin")), None, "in the list already");
        assert_eq!(grab.offer_for(" https://www.new.test/x "), Some("new.test".into()));
        assert_eq!(grab.offer_for("just words"), None);
        assert_eq!(grab.offer_for("https://open.spotify.com/track/abc"), None);
        assert_eq!(grab.offer_for("https://spotify.link/abc"), None);
        assert_eq!(grab.offer_for("https://spotify.app.link/abc"), None);
        assert!(grab.offer_for("https://otherspotify.com/abc").is_some());

        // kept: what had ended, as Pixo 2's file was written
        grab.save_now();
        let kept: Vec<Saved> = pixo_core::store::load(STORE).unwrap();
        assert_eq!(kept.iter().map(|k| k.status.as_str()).collect::<Vec<_>>(), ["failed", "done"]);
        let reopened = Grab::new(pixo_core::no_wake());
        let until = Instant::now() + Duration::from_secs(10);
        while !reopened.snapshot().loaded && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(reopened.snapshot().jobs.iter().map(|j| (j.status, j.url.clone())).collect::<Vec<_>>(), snap.jobs.iter().map(|j| (j.status, j.url.clone())).collect::<Vec<_>>());

        // try again (the file is there now: a second copy), a waiting one stopped, one dismissed, then all cleared
        s.dl_kind = "auto".into();
        grab.retry(bad, &s);
        grab.retry(good, &s); // (done: not something to try again)
        wait(&|s| s.jobs.iter().all(|j| j.status != Status::Running && j.status != Status::Waiting));
        let mut current = grab.snapshot();
        let original = current.jobs.iter().find(|j| j.id == good).unwrap().url.as_ptr();
        grab.refresh(&mut current);
        assert_eq!(current.jobs.iter().find(|j| j.id == good).unwrap().url.as_ptr(), original);
        grab.dismiss(bad);
        grab.refresh(&mut current);
        assert_eq!(current.jobs[0].url.as_ptr(), original);
        assert_eq!(grab.snapshot().jobs.iter().map(|j| j.id).collect::<Vec<_>>(), [good]);
        grab.stop(good);
        grab.stop(9999);
        grab.clear();
        assert!(grab.snapshot().jobs.is_empty());
        grab.save_now();
        assert_eq!(pixo_core::store::load::<Vec<Saved>>(STORE).map(|k| k.len()), Some(0));
        assert!(dir.join("a.bin").is_file(), "the files stay");
        grab.set_at_once(99);
        grab.backfill(good, &new_cancel());
        grab.stop_all();
    }

    #[test]
    fn helper_programs_are_run_out_of_sight_and_stopped() {
        // (Windows' own cmd stands in for yt-dlp and ffmpeg: nothing is fetched)
        let mut lines = Vec::new();
        let mut cmd = Command::new("cmd.exe");
        cmd.args(["/d", "/c", "echo PIXOTITLE^|one& echo two 1>&2& exit /b 3"]);
        let ended = run_program(&mut cmd, None, &new_cancel(), &mut |l| lines.push(l.trim().to_string())).unwrap();
        lines.sort();
        assert!(matches!(ended, Ended::Exit(false)));
        assert_eq!(lines, ["PIXOTITLE|one", "two"]);

        // one that would run for a minute, with a child of its own: over its time, the whole tree goes
        let started = Instant::now();
        let mut cmd = Command::new("cmd.exe");
        cmd.args(["/d", "/c", "ping -n 60 127.0.0.1"]);
        assert!(matches!(run_program(&mut cmd, Some(Duration::from_millis(600)), &new_cancel(), &mut |_| {}).unwrap(), Ended::TimedOut));
        assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
        // and on Stop
        let (cancel, started) = (new_cancel(), Instant::now());
        let c = cancel.clone();
        let mut cmd = Command::new("cmd.exe");
        cmd.args(["/d", "/c", "ping -n 60 127.0.0.1"]);
        assert!(matches!(run_program(&mut cmd, None, &cancel, &mut move |_| c.store(true, Ordering::Relaxed)).unwrap(), Ended::Cancelled));
        assert!(started.elapsed() < Duration::from_secs(10));
        assert!(run_program(&mut Command::new("C:\\no\\such\\program.exe"), None, &new_cancel(), &mut |_| {}).is_err());
        // without ffmpeg (never fetched for this): no picture, no length, no error
        if !heavy::is_ready(Tool::Ffmpeg) {
            assert_eq!((thumb("C:\\x.mp4", "", &new_cancel()), media_info(Path::new("C:\\x.mp4"), &new_cancel())), (None, (-1.0, -1)));
        }
        assert!(!tools_ready() || heavy::is_ready(Tool::YtDlp));
    }

    // The ones below use the internet or start Edge: `cargo test -p pixo-tools --features m-grab -- --include-ignored`.
    // Nothing is fetched but two small public files; yt-dlp and ffmpeg are never downloaded.

    #[test]
    #[ignore = "downloads real music with yt-dlp"]
    fn live_music_links() {
        assert!(pixo_core::paths::is_test_copy());
        assert!([Tool::YtDlp, Tool::Ffmpeg].into_iter().all(heavy::is_ready));
        let dir = pixo_core::paths::data(&format!("grab-music-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let url = "https://soundcloud.com/forss/flickermood";
        for mode in [Mode::Auto, Mode::Video] {
            let o = Options { folder: dir.clone(), mode, ..Default::default() };
            let (r, seen) = collect(url, &o);
            println!("{url} {mode:?}: {:?} ({} reports, last {:?})", r.as_ref().map_err(|e| &e.message), seen.len(), seen.last().map(|s| (&s.stage, &s.title)));
            let saved = r.expect("public SoundCloud recording");
            assert_eq!(saved.parent(), Some(dir.as_path()));
            assert_eq!(saved.extension().unwrap(), "mp3");
            assert!(saved.metadata().unwrap().len() > 0);
            fs::remove_file(saved).unwrap();
        }
        fs::remove_dir(&dir).unwrap();
    }

    #[test]
    #[ignore]
    fn live_file_and_shared_picture() {
        let dir = crate::test_dir("grab-live");
        let o = Options { folder: dir.clone(), mode: Mode::File, ..Default::default() };
        let started = Instant::now();
        let (r, seen) = collect("https://httpbin.org/image/png", &o);
        let path = r.expect("a small picture");
        println!("live file: {} bytes in {} ms, {} reports", fs::metadata(&path).unwrap().len(), started.elapsed().as_millis(), seen.len());
        assert_eq!(path, dir.join("png.png"));
        assert_eq!(&fs::read(&path).unwrap()[..4], b"\x89PNG");
        // a page's headers say "page"; its shared picture is found in its text
        let page = link("https://github.com/yt-dlp/yt-dlp");
        let head = head_of(&page).expect("headers");
        assert!(head.ok() && media_type(&head).contains("html"));
        let html = html_of(&page, 2_000_000, &new_cancel()).unwrap().expect("html");
        assert!(shared_media(&html, &page).is_some());
        assert_eq!(collect("https://no-such-host.invalid/x.zip", &o).0.map_err(|e| e.offline), Err(true));
    }

    #[test]
    #[ignore]
    fn live_page_as_pdf_and_html() {
        if browser().is_none() {
            println!("no Edge or Chrome here: skipped");
            return;
        }
        let dir = crate::test_dir("grab-live-page");
        for (format, magic) in [("pdf", &b"%PDF"[..]), ("html", &b"<"[..])] {
            let started = Instant::now();
            let (r, seen) = collect("https://example.com/", &Options { folder: dir.clone(), mode: Mode::Page, page_format: format.into(), ..Default::default() });
            let path = r.expect(format);
            let data = fs::read(&path).unwrap();
            println!("live page as {format}: {} bytes in {} ms", data.len(), started.elapsed().as_millis());
            assert!(data.starts_with(magic) && path.extension().is_some_and(|e| e == format) && path.starts_with(&dir));
            assert_eq!((seen[0].stage, seen.last().map(|s| s.stage)), (Stage::Page, Some(Stage::None)));
            if format == "html" {
                assert!(String::from_utf8_lossy(&data).contains("<base href=\"https://example.com/\">"));
            }
        }
    }

    #[test]
    fn reads_only_what_it_is_given() {
        // (the test server's own reader, so `Read` is used and the capped fetch is checked against it)
        let base = serve(|_, _| (200, vec![], pattern(50_000)));
        let l = link(&format!("{base}/x"));
        assert_eq!(fetch(&l, 1000, true, &new_cancel()).map(|(_, b)| b.len()), Ok(1000));
        assert_eq!(fetch(&l, 1000, false, &new_cancel()).map(|(_, b)| b.len()), Err(fail("Too big")));
        assert_eq!(fetch(&l, 1 << 20, false, &new_cancel()).map(|(_, b)| b.len()), Ok(50_000));
        let mut probe = std::net::TcpStream::connect(base.trim_start_matches("http://")).unwrap();
        probe.write_all(b"GET /x HTTP/1.1\r\n\r\n").unwrap();
        let mut first = [0u8; 12];
        probe.read_exact(&mut first).unwrap();
        assert_eq!(&first, b"HTTP/1.1 200");
    }
}
