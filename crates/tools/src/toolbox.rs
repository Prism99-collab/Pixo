//! The Toolbox page's work: what a file (or some copied text) can become, and making it. Everything happens on this
//! PC: pictures through Windows' own image engine, unsupported codecs and media through FFmpeg (downloaded
//! only after confirmation), PDFs through a small reader of our own and Windows' PDF renderer, QR codes through `qr`.
//! The original is never changed: each result is a new file beside it (or in Downloads when that folder can't be
//! written), under a name that's free.
//!
//! No state is kept here: the page passes its choices (`ToolboxOptions`) with each job.

mod image;
mod outputs;
mod pdf;

use crate::heavy::{self, Tool, ToolProgress};
use crate::{is_cancelled, Cancel};
use image::{Format, Pixels, Turn};
use pixo_core::settings::Settings;
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    Image,
    Video,
    Audio,
    Pdf,
    Text,
    Zip,
    #[default]
    Other,
}

/// One thing the page offers: its key, its words (English: the page translates them), its icon (Segoe Fluent), and
/// for some a choice to make first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Act {
    pub key: &'static str,
    pub label: &'static str,
    pub glyph: &'static str,
    pub options: &'static [&'static str],
}

/// What came out: the new files (or folder), one line about it, and text for the clipboard.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Done {
    pub files: Vec<PathBuf>,
    pub note: String,
    pub copy: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolboxError {
    /// Stopped by the user: nothing to show.
    Cancelled,
    /// Retry only after the user approves the optional media tools for this job.
    NeedsFfmpeg,
    /// A job that can't be done, said plainly in English (shown as is, translated by the page).
    Refused(String),
}

impl std::fmt::Display for ToolboxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ToolboxError::Cancelled => f.write_str("Cancelled"),
            ToolboxError::NeedsFfmpeg => f.write_str("This action needs FFmpeg"),
            ToolboxError::Refused(why) => f.write_str(why),
        }
    }
}

type R<T> = Result<T, ToolboxError>;

fn refuse<T>(why: &str) -> R<T> {
    Err(ToolboxError::Refused(why.to_string()))
}

const IN_USE: &str = "The file is in use or can't be written";
const WENT_WRONG: &str = "Something went wrong with this file";
/// (inside only: ffmpeg found no sound, or no picture, to work on)
const NO_STREAM: &str = "does not contain any stream";

fn io<T>(r: std::io::Result<T>) -> R<T> {
    r.or_else(|_| refuse(IN_USE))
}

fn win<T>(r: windows::core::Result<T>) -> R<T> {
    r.or_else(|_| refuse(WENT_WRONG))
}

/// The choices from Settings → Toolbox, passed with each job.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolboxOptions {
    /// Transient, never loaded from preferences or inherited by the next job.
    pub allow_ffmpeg_download: bool,
    /// "beside" the original, "downloads", or "folder" (then `folder`).
    pub save_to: String,
    pub folder: String,
    /// 0 lighter files, 1 balanced, 2 closest to the original.
    pub picture_level: i32,
    pub video_level: i32,
    pub gif_seconds: i32,
    pub gif_fps: i32,
    pub gif_width: i32,
}

impl Default for ToolboxOptions {
    fn default() -> Self {
        ToolboxOptions { allow_ffmpeg_download: false, save_to: "beside".into(), folder: String::new(), picture_level: 1, video_level: 1, gif_seconds: 10, gif_fps: 15, gif_width: 480 }
    }
}

/// "small" → 0, "best" → 2, anything else → 1. Instant.
pub fn level_of(quality: &str) -> i32 {
    match quality {
        "small" => 0,
        "best" => 2,
        _ => 1,
    }
}

impl ToolboxOptions {
    /// The user's choices, kept within what works (a GIF of 3 to 30 s, 5 to 30 pictures a second, 160 to 1280 wide). Instant.
    pub fn from_settings(s: &Settings) -> ToolboxOptions {
        ToolboxOptions {
            allow_ffmpeg_download: false,
            save_to: s.toolbox_save_to.clone(),
            folder: s.toolbox_folder.clone(),
            picture_level: level_of(&s.toolbox_picture_quality),
            video_level: level_of(&s.toolbox_video_quality),
            gif_seconds: s.toolbox_gif_seconds.clamp(3, 30),
            gif_fps: s.toolbox_gif_fps.clamp(5, 30),
            gif_width: s.toolbox_gif_width.clamp(160, 1280),
        }
    }
}

/// How far a job is: `fraction` 0 to 1 when it's known; `fetching` while the media tools are being downloaded first.
#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub fraction: Option<f64>,
    pub fetching: Option<ToolProgress>,
}

/// Reads a PDF's text (the app wires this to its document reader). The error is shown as is.
pub type PdfText = dyn Fn(&Path) -> Result<String, String> + Send + Sync;

/// One job: the action's key, the choice made (when the action has options), what to work on, and the settings.
#[derive(Clone, Copy)]
pub struct Job<'a> {
    pub key: &'a str,
    pub option: Option<&'a str>,
    pub files: &'a [PathBuf],
    /// Copied text, when there are no files.
    pub text: Option<&'a str>,
    pub options: &'a ToolboxOptions,
    pub pdf_text: Option<&'a PdfText>,
}

const IMAGE_EXT: [&str; 13] = [".png", ".jpg", ".jpeg", ".jfif", ".bmp", ".gif", ".tif", ".tiff", ".webp", ".heic", ".heif", ".avif", ".ico"];
const VIDEO_EXT: [&str; 11] = [".mp4", ".mkv", ".mov", ".avi", ".webm", ".wmv", ".m4v", ".flv", ".3gp", ".ts", ".mts"];
const AUDIO_EXT: [&str; 10] = [".mp3", ".wav", ".m4a", ".aac", ".flac", ".ogg", ".opus", ".wma", ".aiff", ".aif"];
const TEXT_EXT: [&str; 16] = [".txt", ".json", ".md", ".csv", ".xml", ".log", ".yml", ".yaml", ".ini", ".html", ".htm", ".css", ".js", ".ts", ".cs", ".py"];
const TEXT_MAX: u64 = 4 * 1024 * 1024;
const TEXT_KEYS: [&str; 5] = ["json", "case", "count", "b64", "qr"];
const TURNS: &[&str] = &["Right", "Left", "Upside down"];
const JPEG_EXT: [&str; 3] = [".jpg", ".jpeg", ".jfif"];

/// ".jpg" (lowercase, with its dot), or "" when the name has none.
fn ext_of(path: &Path) -> String {
    path.extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default()
}

fn stem_of(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn name_of(path: &Path) -> String {
    path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// What a file is, by its name (a folder is `Other`). Instant (one look at the disk).
pub fn kind_of(path: &Path) -> Kind {
    if path.is_dir() {
        return Kind::Other;
    }
    let e = ext_of(path);
    let e = e.as_str();
    if IMAGE_EXT.contains(&e) {
        Kind::Image
    } else if VIDEO_EXT.contains(&e) {
        Kind::Video
    } else if AUDIO_EXT.contains(&e) {
        Kind::Audio
    } else if e == ".pdf" {
        Kind::Pdf
    } else if e == ".zip" {
        Kind::Zip
    } else if TEXT_EXT.contains(&e) {
        Kind::Text
    } else {
        Kind::Other
    }
}

/// The picker and the conversion engine use the same file types.
pub fn file_patterns(kind: Kind) -> String {
    let extensions: &[&str] = match kind {
        Kind::Image => &IMAGE_EXT,
        Kind::Audio => &AUDIO_EXT,
        Kind::Video => &VIDEO_EXT,
        Kind::Pdf => &[".pdf"],
        _ => return "*.*".into(),
    };
    extensions.iter().map(|ext| format!("*{ext}")).collect::<Vec<_>>().join(";")
}

/// What these files have in common (`Other` when they differ). Instant (one look at the disk per file).
pub fn kind_of_all(files: &[PathBuf]) -> Kind {
    let Some((first, rest)) = files.split_first() else { return Kind::Other };
    let kind = kind_of(first);
    if rest.iter().all(|f| kind_of(f) == kind) { kind } else { Kind::Other }
}

fn act(key: &'static str, label: &'static str, glyph: &'static str) -> Act {
    Act { key, label, glyph, options: &[] }
}

/// True for input files that would be pointlessly re-encoded by a batch.
fn already_in_format(key: &str, ext: &str) -> bool {
    match key {
        "jpg" => JPEG_EXT.contains(&ext),
        "tiff" => matches!(ext, ".tif" | ".tiff"),
        "png" | "webp" | "ico" | "mp4" | "mp3" | "wav" | "flac" => ext.strip_prefix('.') == Some(key),
        _ => false,
    }
}

/// The actions that fit: for these files, or (no files) for this text. `can_read_pdf_text`: the app has a PDF text
/// reader to pass to `run` ("Copy its text" is offered). Quick, but it looks at the disk and may read a text file
/// (4 MB at most) to see if it's JSON: off the UI thread when the file may be on a slow drive.
pub fn acts_for(files: &[PathBuf], text: Option<&str>, can_read_pdf_text: bool) -> Vec<Act> {
    let mut acts = Vec::new();
    let Some(first) = files.first() else {
        if let Some(text) = text.filter(|t| !t.is_empty()) {
            add_text_acts(&mut acts, looks_json(text));
        }
        return acts;
    };
    let kind = kind_of_all(files);
    let one = files.len() == 1;
    let ext = ext_of(first);
    let ext = ext.as_str();
    let extensions: Vec<_> = files.iter().map(|p| ext_of(p)).collect();
    let needs = |key: &str| extensions.iter().any(|e| !already_in_format(key, e));
    match kind {
        Kind::Image => {
            acts.push(act("small", "Make smaller", "\u{E740}"));
            acts.push(Act { key: "resize", label: "Resize", glyph: "\u{E799}", options: &["75%", "50%", "25%", "1920 px", "1280 px", "512 px"] });
            if needs("png") {
                acts.push(act("png", "To PNG", "\u{E8AB}"));
            }
            if needs("jpg") {
                acts.push(act("jpg", "To JPG", "\u{E8AB}"));
            }
            if needs("webp") {
                acts.push(act("webp", "To WebP", "\u{E8AB}"));
            }
            if needs("tiff") {
                acts.push(act("tiff", "To TIFF", "\u{E8AB}"));
            }
            if needs("ico") {
                acts.push(act("ico", "To icon", "\u{E8B9}"));
            }
            acts.push(Act { key: "rotate", label: "Rotate", glyph: "\u{E7AD}", options: TURNS });
            if extensions.iter().all(|e| JPEG_EXT.contains(&e.as_str()) || matches!(e.as_str(), ".png" | ".tif" | ".tiff")) {
                acts.push(act("clean", "Remove photo info", "\u{E75C}"));
            }
            acts.push(act("pdf", if one { "To PDF" } else { "Into one PDF" }, "\u{EA90}"));
        }
        Kind::Video => {
            if needs("mp4") {
                acts.push(act("mp4", "To MP4", "\u{E8AB}"));
            }
            acts.push(act("vsmall", "Make smaller", "\u{E740}"));
            acts.push(act("mp3", "Sound as MP3", "\u{E8D6}"));
            acts.push(act("wav", "Sound as WAV", "\u{E8D6}"));
            acts.push(act("gif", "To GIF", "\u{E786}"));
        }
        Kind::Audio => {
            if needs("mp3") {
                acts.push(act("mp3", "To MP3", "\u{E8D6}"));
            }
            if needs("wav") {
                acts.push(act("wav", "To WAV", "\u{E8D6}"));
            }
            if needs("flac") {
                acts.push(act("flac", "To FLAC", "\u{E8D6}"));
            }
            acts.push(act("even", "Even volume", "\u{E767}"));
        }
        Kind::Pdf => {
            if !one {
                acts.push(act("merge", "Join into one", "\u{EA90}"));
            }
            acts.push(act("split", "Page by page", "\u{E8A9}"));
            acts.push(act("pages", "Pages as pictures", "\u{EB9F}"));
            acts.push(Act { key: "protate", label: "Rotate", glyph: "\u{E7AD}", options: TURNS });
            if one && can_read_pdf_text {
                acts.push(act("ptext", "Copy its text", "\u{E8C8}"));
            }
        }
        Kind::Text if one => {
            if fs::metadata(first).is_ok_and(|m| m.len() <= TEXT_MAX) {
                add_text_acts(&mut acts, ext == ".json" || looks_json(&read_text(first).unwrap_or_default()));
            }
        }
        Kind::Zip if one && files[0].is_file() => acts.push(act("unzip", "Unzip", "\u{E8B7}")),
        _ => {}
    }
    if !(one && kind == Kind::Zip) {
        acts.push(act("zip", "Zip", "\u{E7B8}"));
    }
    if one && first.is_file() {
        acts.push(act("hash", "SHA-256", "\u{E928}"));
    }
    acts
}

fn add_text_acts(acts: &mut Vec<Act>, json: bool) {
    if json {
        acts.push(act("json", "Tidy JSON", "\u{E943}"));
    }
    acts.push(Act { key: "case", label: "Change case", glyph: "\u{E8D2}", options: &["UPPER", "lower", "Title Case", "Sentence case"] });
    acts.push(act("count", "Count", "\u{E8EF}"));
    acts.push(Act { key: "b64", label: "Base64", glyph: "\u{E943}", options: &["Encode", "Decode"] });
    acts.push(act("qr", "QR code", "\u{ED14}"));
}

fn looks_json(text: &str) -> bool {
    let t = text.trim();
    (t.starts_with('{') || t.starts_with('[')) && serde_json::from_str::<serde::de::IgnoredAny>(t).is_ok()
}

/// A text file as text: UTF-8 (with or without its mark) or UTF-16 with its mark; bytes that aren't text become "?" marks.
fn read_text(path: &Path) -> std::io::Result<String> {
    let bytes = fs::read(path)?;
    let utf16 = |big: bool| String::from_utf16_lossy(&bytes[2..].chunks_exact(2).map(|p| if big { u16::from_be_bytes([p[0], p[1]]) } else { u16::from_le_bytes([p[0], p[1]]) }).collect::<Vec<_>>());
    Ok(match bytes.as_slice() {
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        [0xFF, 0xFE, ..] => utf16(false),
        [0xFE, 0xFF, ..] => utf16(true),
        _ => String::from_utf8_lossy(&bytes).into_owned(),
    })
}

/// Known requirements only. Some image inputs also need FFmpeg depending on the
/// codecs Windows has installed. The actual permission check is at point of use.
pub fn will_fetch_ffmpeg(key: &str, files: &[PathBuf]) -> bool {
    let webp_in = files.iter().any(|f| ext_of(f) == ".webp");
    (matches!(key, "mp4" | "vsmall" | "mp3" | "gif" | "wav" | "flac" | "even" | "webp") || (webp_in && matches!(key, "resize" | "rotate" | "clean")))
        && !heavy::is_ready(Tool::Ffmpeg)
}

// ───────────────────────────── running ─────────────────────────────

struct Ctx<'a> {
    outputs: std::cell::RefCell<outputs::Outputs>,
    o: &'a ToolboxOptions,
    progress: &'a mut dyn FnMut(&Progress),
    cancel: &'a Cancel,
}

impl Ctx<'_> {
    fn folder(&self, source: Option<&Path>) -> R<PathBuf> {
        self.outputs.borrow_mut().in_folder(&out_folder(source, self.o))
    }

    fn check(&self) -> R<()> {
        if is_cancelled(self.cancel) {
            Err(ToolboxError::Cancelled)
        } else {
            Ok(())
        }
    }

    fn fraction(&mut self, v: f64) {
        (self.progress)(&Progress { fraction: Some(v.clamp(0.0, 1.0)), fetching: None });
    }
}

/// Makes it. BLOCKS until it's made. Missing FFmpeg returns NeedsFfmpeg unless this
/// job explicitly allows downloading it. `progress` is called on the worker thread; setting
/// `cancel` stops the job within a moment and removes what was half made. Never panics.
pub fn run(job: &Job, progress: &mut dyn FnMut(&Progress), cancel: &Cancel) -> Result<Done, ToolboxError> {
    let (key, option, files) = (job.key, job.option, job.files);
    let text_key = TEXT_KEYS.contains(&key);
    if files.is_empty() && (job.text.is_none() || !text_key) {
        return refuse("Pick a file first");
    }
    // A destination offered for a mixed batch only converts non-matching files.
    // Keep matching originals byte-for-byte and out of the result list.
    let pending;
    let total = files.len();
    let files = if total > 1 && matches!(key, "jpg" | "png" | "webp" | "ico" | "tiff" | "mp4" | "mp3" | "wav" | "flac") {
        pending = files.iter().filter(|p| !already_in_format(key, &ext_of(p))).cloned().collect::<Vec<_>>();
        if pending.is_empty() { return refuse("Already in this format"); }
        pending.as_slice()
    } else { files };
    let mut body = if files.is_empty() { job.text.map(str::to_string) } else { None };
    if body.is_none() && text_key {
        if io(fs::metadata(&files[0]))?.len() > TEXT_MAX {
            return refuse("This file is too big to read as text");
        }
        body = Some(io(read_text(&files[0]))?);
    }
    let body = body.unwrap_or_default();
    let ctx = &mut Ctx { o: job.options, progress, cancel, outputs: Default::default() };
    ctx.check()?;
    let source = files.first().map(PathBuf::as_path);
    let mut result = match key {
        "small" | "resize" | "png" | "jpg" | "tiff" | "webp" | "ico" | "rotate" | "clean" => each(files, ctx, true, &mut |f, ctx| picture(key, option, f, ctx)),
        "pdf" => images_to_pdf(files, ctx),
        "mp4" | "vsmall" | "mp3" | "gif" | "wav" | "flac" | "even" => each(files, ctx, files.len() > 1, &mut |f, ctx| media(key, f, files.len() == 1, ctx)),
        "merge" => merge_pdfs(files, ctx),
        "split" => each(files, ctx, true, &mut |f, ctx| split_pdf(f, ctx)),
        "pages" => each(files, ctx, true, &mut |f, ctx| pdf_pictures(f, ctx)),
        "protate" => each(files, ctx, true, &mut |f, ctx| rotate_pdf(f, option, ctx)),
        "ptext" => pdf_text(&files[0], job.pdf_text),
        "json" => tidy(&body),
        "case" => change_case(&body, option),
        "count" => Ok(Done { note: count_line(&body), ..Default::default() }),
        "b64" => base64(&body, option),
        "qr" => qr(&body, source, ctx),
        "zip" => zip(files, ctx),
        "unzip" => unzip(&files[0], ctx),
        "hash" => hash(&files[0], ctx),
        _ => refuse("Unknown action"),
    }?;
    ctx.check()?;
    if total > files.len() {
        result.note.push_str(&format!(" · {} already in format", total - files.len()));
    }
    let published = ctx.outputs.borrow().publish(result);
    published
}

/// One job per file, one after the other; the notes become one ("4 files made").
fn each(files: &[PathBuf], ctx: &mut Ctx, report: bool, one: &mut dyn FnMut(&Path, &mut Ctx) -> R<Done>) -> R<Done> {
    if let [only] = files {
        return one(only, ctx);
    }
    let mut made = Vec::new();
    for (i, f) in files.iter().enumerate() {
        ctx.check()?;
        made.extend(one(f, ctx)?.files);
        if report {
            ctx.fraction((i + 1) as f64 / files.len() as f64);
        }
    }
    Ok(Done { note: format!("{} files made", made.len()), files: made, copy: None })
}

// ───────────────────────────── where results go ─────────────────────────────

/// One of three by the chosen quality: lighter files, balanced, closest to the original.
fn q<T>(level: i32, small: T, balanced: T, best: T) -> T {
    if level <= 0 {
        small
    } else if level >= 2 {
        best
    } else {
        balanced
    }
}

/// A name nobody else has (for temporary files).
fn unique() -> String {
    static N: AtomicU32 = AtomicU32::new(0);
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
    format!("{:08x}{nanos:08x}{:04x}", std::process::id(), N.fetch_add(1, Ordering::Relaxed))
}

fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".pixo-{}.tmp", unique()));
    let made = fs::File::create_new(&probe).is_ok();
    if made { let _ = fs::remove_file(&probe); }
    made
}

fn downloads() -> PathBuf {
    let dir = pixo_core::paths::downloads_dir();
    let _ = fs::create_dir_all(&dir);
    dir
}

/// Where a result goes: the folder chosen in Settings, else the source's folder when it can be written in (and
/// isn't a temporary folder nobody looks in), else Downloads. Quick (makes the folder, tries a write).
pub fn out_folder(source: Option<&Path>, o: &ToolboxOptions) -> PathBuf {
    if o.save_to == "downloads" {
        return downloads();
    }
    if o.save_to == "folder" && !o.folder.is_empty() {
        let folder = PathBuf::from(&o.folder);
        // (a folder on a drive that's gone: beside the original instead)
        if fs::create_dir_all(&folder).is_ok() && writable(&folder) {
            return folder;
        }
    }
    let dir = source.and_then(|s| std::path::absolute(s).ok()).and_then(|s| s.parent().map(Path::to_path_buf));
    if let Some(dir) = dir {
        // (a pasted picture, or a file opened from inside a zip, lives in a temporary folder)
        let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
        let temp = lower(&dir).starts_with(lower(&std::env::temp_dir()));
        if !temp && writable(&dir) {
            return dir;
        }
    }
    downloads()
}

/// "photo-small.jpg", or "photo-small (2).jpg" when that's taken: never over a file that's there. `ext` with its
/// dot, or "" for a folder. Instant (looks at the disk).
pub fn free_name(folder: &Path, stem: &str, ext: &str) -> PathBuf {
    let clean: String = stem.chars().filter(|&c| c >= ' ' && !matches!(c, '"' | '<' | '>' | '|' | ':' | '*' | '?' | '\\' | '/')).collect();
    let stem = match clean.trim() {
        "" => "Result",
        s => s,
    };
    let mut path = folder.join(format!("{stem}{ext}"));
    let mut n = 2;
    while path.exists() {
        path = folder.join(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    path
}

fn out(source: &Path, suffix: &str, ext: &str, ctx: &Ctx) -> R<PathBuf> {
    Ok(free_name(&ctx.folder(Some(source))?, &format!("{}{suffix}", stem_of(source)), ext))
}

/// (decimal mark, thousands mark) of the user's Windows region.
fn separators() -> &'static (String, String) {
    static S: std::sync::OnceLock<(String, String)> = std::sync::OnceLock::new();
    S.get_or_init(|| {
        let read = |what: u32, fallback: &str| {
            let mut buf = [0u16; 16];
            let n = unsafe { windows::Win32::Globalization::GetLocaleInfoEx(windows::core::PCWSTR::null(), what, Some(&mut buf)) };
            let s = String::from_utf16_lossy(&buf[..(n.max(1) - 1) as usize]);
            if s.is_empty() {
                fallback.to_string()
            } else {
                s
            }
        };
        (read(windows::Win32::Globalization::LOCALE_SDECIMAL, "."), read(windows::Win32::Globalization::LOCALE_STHOUSAND, ","))
    })
}

/// `v` with up to `places` decimals, zeros at the end dropped ("1.5", "2").
fn decimals(v: f64, places: usize, mark: &str) -> String {
    let s = format!("{v:.places$}");
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.') } else { &s };
    s.replace('.', mark)
}

/// shortcut: digits are grouped by three everywhere (India groups 3 then 2); read LOCALE_SGROUPING if that matters.
fn grouped(n: usize, mark: &str) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push_str(mark);
        }
        out.push(c);
    }
    out
}

fn size_with(bytes: u64, mark: &str) -> String {
    const KB: f64 = 1024.0;
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{} KB", decimals(bytes as f64 / KB, 1, mark)),
        1_048_576..1_073_741_824 => format!("{} MB", decimals(bytes as f64 / (KB * KB), 1, mark)),
        _ => format!("{} GB", decimals(bytes as f64 / (KB * KB * KB), 2, mark)),
    }
}

/// "240 KB", "1.5 MB" (the decimal mark of the user's region). Instant.
pub fn size_text(bytes: u64) -> String {
    size_with(bytes, &separators().0)
}

fn note_with(name: &str, after: u64, before: Option<u64>, mark: &str) -> String {
    let mut note = format!("{name} · {}", size_with(after, mark));
    if let Some(b) = before.filter(|&b| b > 0) {
        let change = 1.0 - after as f64 / b as f64;
        if change >= 0.01 {
            note += &format!(" · {:.0}% smaller", change * 100.0);
        } else if change <= -0.01 {
            note += &format!(" · {:.0}% bigger", -change * 100.0);
        }
    }
    note
}

/// "photo-small.jpg · 240 KB · 68% smaller" (the change only when it means something).
fn note(made: &Path, before: Option<u64>) -> String {
    note_with(&name_of(made), fs::metadata(made).map_or(0, |m| m.len()), before, &separators().0)
}

fn done(made: PathBuf, before: Option<u64>) -> R<Done> {
    Ok(Done { note: note(&made, before), files: vec![made], copy: None })
}

// ───────────────────────────── pictures ─────────────────────────────

fn temp_png(ctx: &Ctx) -> R<PathBuf> {
    let scratch = ctx.outputs.borrow_mut().in_folder(&std::env::temp_dir())?;
    Ok(scratch.join(format!("pixo-{}.png", unique())))
}

// Never let a failed Windows decode turn arbitrary content into an auto-probed
// media input. Require the signature and select exactly one image demuxer.
fn image_reader(bytes: &[u8]) -> Option<&'static str> {
    Some(match bytes {
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', b'V', b'P', b'8', b' ' | b'X' | b'L', ..] => "webp_pipe",
        [_, _, _, _, b'f', b't', b'y', b'p', ..] if matches!(bytes.get(8..12)?, b"heic" | b"heix" | b"hevc" | b"hevx" | b"mif1" | b"msf1" | b"avif" | b"avis") => "mov",
        [0xff, 0xd8, 0xff, ..] => "jpeg_pipe",
        [0x89, b'P', b'N', b'G', 13, 10, 26, 10, ..] => "png_pipe",
        [b'I', b'I', 42, 0, ..] | [b'M', b'M', 0, 42, ..] => "tiff_pipe",
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => "gif_pipe",
        [b'B', b'M', ..] => "bmp_pipe",
        [0, 0, 1, 0, ..] => "ico",
        _ => return None,
    })
}

fn load(path: &Path, fit_longest: Option<u32>, scale: f64, turn: Turn, ctx: &mut Ctx) -> R<Pixels> {
    ctx.check()?;
    if let Ok(p) = image::decode_file(path, fit_longest, scale, turn) {
        return Ok(p);
    }
    ctx.check()?;
    let mut header = Vec::with_capacity(16);
    io(fs::File::open(path).and_then(|file| file.take(16).read_to_end(&mut header)))?;
    let Some(reader) = image_reader(&header) else { return refuse("This picture can't be read") };
    let png = temp_png(ctx)?;
    let read = ffmpeg(vec!["-f".into(), reader.into(), "-i".into(), path.into(), "-frames:v".into(), "1".into(), png.clone().into()], false, 0.0, ctx)
        .and_then(|()| image::decode_file(&png, fit_longest, scale, turn).map_err(|_| ToolboxError::Refused("This picture can't be read".into())));
    let _ = fs::remove_file(&png);
    match read {
        Ok(p) => Ok(p),
        Err(e @ (ToolboxError::Cancelled | ToolboxError::NeedsFfmpeg)) => Err(e),
        // (no internet to fetch the reader with: said as it is)
        Err(ToolboxError::Refused(why)) if !heavy::is_ready(Tool::Ffmpeg) || ctx.o.allow_ffmpeg_download => Err(ToolboxError::Refused(why)),
        Err(_) => refuse("This picture can't be read"),
    }
}

fn save(made: &Path, p: &Pixels, format: Format) -> R<()> {
    io(fs::write(made, win(image::encode(p, format))?))
}

fn picture(key: &str, option: Option<&str>, src: &Path, ctx: &mut Ctx) -> R<Done> {
    let before = io(fs::metadata(src))?.len();
    let ext = ext_of(src);
    let jpg_in = JPEG_EXT.contains(&ext.as_str());
    let level = ctx.o.picture_level;
    match key {
        "resize" => {
            let option = option.unwrap_or_default();
            let p = match option {
                "75%" => load(src, None, 0.75, Turn::None, ctx)?,
                "50%" => load(src, None, 0.5, Turn::None, ctx)?,
                "25%" => load(src, None, 0.25, Turn::None, ctx)?,
                "1920 px" => load(src, Some(1920), 1.0, Turn::None, ctx)?,
                "1280 px" => load(src, Some(1280), 1.0, Turn::None, ctx)?,
                "512 px" => load(src, Some(512), 1.0, Turn::None, ctx)?,
                _ => return refuse("Pick a size"),
            };
            if !p.scaled {
                return refuse("It's already smaller than that");
            }
            save_like(&p, src, &format!("-{}", option.trim_end_matches('%').replace(" px", "")), Some(before), None, ctx)
        }
        "rotate" => {
            let turn = match option {
                Some("Right") => Turn::Right,
                Some("Left") => Turn::Left,
                Some("Upside down") => Turn::UpsideDown,
                _ => return refuse("Pick a side"),
            };
            save_like(&load(src, None, 1.0, turn, ctx)?, src, "-turned", None, None, ctx)
        }
        // a fresh file holds only the picture: the camera, the place and the date stay behind
        "clean" => save_like(&load(src, None, 1.0, Turn::None, ctx)?, src, "-clean", None, Some(0.95), ctx),
        "small" => {
            let p = load(src, Some(3840), 1.0, Turn::None, ctx)?; // (bigger than a 4K screen is weight nobody sees)
            let made = if image::has_alpha(&p.bgra) {
                webp(&p, src, "-small", q(level, 70, 80, 88), ctx)?
            } else {
                let made = out(src, "-small", ".jpg", ctx)?;
                save(&made, &p, Format::Jpeg(q(level, 0.7, 0.8, 0.88)))?;
                made
            };
            if fs::metadata(&made).map_or(0, |m| m.len()) >= before {
                let _ = fs::remove_file(&made);
                return refuse("It's already as small as it gets");
            }
            done(made, Some(before))
        }
        "png" | "jpg" | "tiff" => {
            let p = load(src, None, 1.0, Turn::None, ctx)?;
            let (ext, format) = match key {
                "png" => (".png", Format::Png),
                "tiff" => (".tiff", Format::Tiff),
                _ => (".jpg", Format::Jpeg(q(level, 0.85, 0.92, 0.97))),
            };
            let made = out(src, "", ext, ctx)?;
            save(&made, &p, format)?;
            done(made, None)
        }
        "webp" => {
            let p = load(src, None, 1.0, Turn::None, ctx)?;
            let made = webp(&p, src, "", q(level, if jpg_in { 75 } else { 80 }, if jpg_in { 85 } else { 90 }, 95), ctx)?;
            done(made, None)
        }
        "ico" => {
            // the picture square (centred, see-through around it) at 16, 32, 48 and 256, each as PNG
            let mut frames = Vec::new();
            for s in [16u32, 32, 48, 256] {
                let p = load(src, Some(s), 1.0, Turn::None, ctx)?;
                let mut square = vec![0u8; (s * s * 4) as usize];
                let (ox, oy) = ((s - p.w.min(s)) / 2, (s - p.h.min(s)) / 2);
                let row = (p.w.min(s) * 4) as usize;
                for y in 0..p.h.min(s) {
                    let (from, to) = ((y * p.w * 4) as usize, (((y + oy) * s + ox) * 4) as usize);
                    square[to..to + row].copy_from_slice(&p.bgra[from..from + row]);
                }
                frames.push((s, win(image::encode(&Pixels { bgra: square, w: s, h: s, dpi: 96.0, scaled: false }, Format::Png))?));
            }
            let made = out(src, "", ".ico", ctx)?;
            io(fs::write(&made, ico_file(&frames)))?;
            done(made, None)
        }
        _ => refuse("Unknown action"),
    }
}

/// Saved in the source's own format (JPEG stays JPEG, TIFF stays TIFF, WebP stays WebP, the rest becomes PNG).
fn save_like(p: &Pixels, src: &Path, suffix: &str, before: Option<u64>, keep: Option<f32>, ctx: &mut Ctx) -> R<Done> {
    let quality = keep.unwrap_or(q(ctx.o.picture_level, 0.85, 0.9, 0.95));
    let made = match ext_of(src).as_str() {
        ".jpg" | ".jpeg" | ".jfif" => {
            let made = out(src, suffix, ".jpg", ctx)?;
            save(&made, p, Format::Jpeg(quality))?;
            made
        }
        ".tif" | ".tiff" => {
            let made = out(src, suffix, ".tif", ctx)?;
            save(&made, p, Format::Tiff)?;
            made
        }
        ".webp" => webp(p, src, suffix, 90, ctx)?,
        _ => {
            let made = out(src, suffix, ".png", ctx)?;
            save(&made, p, Format::Png)?;
            made
        }
    };
    done(made, before)
}

/// WebP through ffmpeg (Windows reads WebP but can't write it), from a lossless copy of the pixels.
fn webp(p: &Pixels, src: &Path, suffix: &str, quality: i32, ctx: &mut Ctx) -> R<PathBuf> {
    let png = temp_png(ctx)?;
    let made = out(src, suffix, ".webp", ctx)?;
    let result = save(&png, p, Format::Png).and_then(|()| {
        let args: Vec<OsString> = vec!["-i".into(), png.clone().into(), "-c:v".into(), "libwebp".into(), "-quality".into(), quality.to_string().into(), "-map_metadata".into(), "-1".into(), made.clone().into()];
        ffmpeg(args, false, 0.0, ctx)
    });
    let _ = fs::remove_file(&png);
    if result.is_err() {
        let _ = fs::remove_file(&made);
    }
    result.map(|()| made)
}

/// The .ico container: a header, one entry per size, then each PNG as is (Windows Vista and later read them).
/// `frames`: (side in pixels, PNG bytes). Instant.
pub fn ico_file(frames: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut out = vec![0, 0, 1, 0];
    out.extend_from_slice(&(frames.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * frames.len() as u32;
    for (size, png) in frames {
        let side = if *size >= 256 { 0 } else { *size as u8 }; // (0 means 256)
        out.extend_from_slice(&[side, side, 0, 0, 1, 0, 32, 0]);
        out.extend_from_slice(&(png.len() as u32).to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        offset += png.len() as u32;
    }
    for (_, png) in frames {
        out.extend_from_slice(png);
    }
    out
}

/// The temporary directory lives until both the preview and its worker release it.
pub struct CopiedPicture {
    path: PathBuf,
    _storage: outputs::Outputs,
}

impl CopiedPicture {
    pub fn path(&self) -> &Path { &self.path }
}

/// The picture the user copied, kept as a PNG in Pixo's temporary folder so the page can work on it (what's made
/// from it goes to Downloads). `bgra`: straight BGRA, `w` × `h`. BLOCKS briefly (encodes and writes a file).
pub fn save_copied_picture(bgra: &[u8], w: u32, h: u32) -> Result<CopiedPicture, ToolboxError> {
    if image::byte_len(w, h) != Some(bgra.len()) {
        return refuse(WENT_WRONG);
    }
    let dir = std::env::temp_dir().join("Pixo Toolbox");
    io(fs::create_dir_all(&dir))?;
    let mut outputs = outputs::Outputs::default();
    let path = outputs.in_folder(&dir)?.join("Copied picture.png");
    save(&path, &Pixels { bgra: bgra.to_vec(), w, h, dpi: 96.0, scaled: false }, Format::Png)?;
    Ok(CopiedPicture { path, _storage: outputs })
}

/// Pictures as the pages of one PDF, each page the picture's own size (see-through ones kept so, others as JPEG).
fn images_to_pdf(files: &[PathBuf], ctx: &mut Ctx) -> R<Done> {
    let mut b = pdf::Builder::new();
    for (i, f) in files.iter().enumerate() {
        ctx.check()?;
        let p = load(f, Some(2480), 1.0, Turn::None, ctx)?; // (an A4 page at 300 dpi at most)
        if image::has_alpha(&p.bgra) {
            b.add_picture(p.w, p.h, pdf::Picture::Bgra(&p.bgra));
        } else {
            b.add_picture(p.w, p.h, pdf::Picture::Jpeg(&win(image::encode(&p, Format::Jpeg(0.9)))?));
        }
        if files.len() > 1 {
            ctx.fraction((i + 1) as f64 / files.len() as f64);
        }
    }
    let made = free_name(&ctx.folder(Some(&files[0]))?, &stem_of(&files[0]), ".pdf");
    io(fs::write(&made, b.finish()))?;
    let pages = if files.len() > 1 { format!(" · {} pages", files.len()) } else { String::new() };
    Ok(Done { note: note(&made, None) + &pages, files: vec![made], copy: None })
}

// ───────────────────────────── sound and video ─────────────────────────────

/// What an action asks of ffmpeg: (the name's suffix, the new extension, the arguments between input and output,
/// how many seconds it will make at most (0: the whole file)). `ext`: the source's, lowercase with its dot.
fn media_plan(key: &str, ext: &str, o: &ToolboxOptions) -> Option<(&'static str, String, Vec<String>, f64)> {
    let s = |list: &[&str]| list.iter().map(|a| a.to_string()).collect::<Vec<_>>();
    Some(match key {
        "mp4" => (
            "",
            ".mp4".into(),
            s(&["-c:v", "libx264", "-preset", "veryfast", "-crf", q(o.video_level, "26", "23", "20"), "-pix_fmt", "yuv420p", "-vf", "scale=trunc(iw/2)*2:trunc(ih/2)*2", "-c:a", "aac", "-b:a", "160k", "-movflags", "+faststart"]),
            0.0,
        ),
        "vsmall" => (
            "-small",
            ".mp4".into(),
            s(&["-c:v", "libx264", "-preset", "veryfast", "-crf", q(o.video_level, "30", "28", "25"), "-pix_fmt", "yuv420p", "-vf", "scale='trunc(min(1280,iw)/2)*2':-2", "-c:a", "aac", "-b:a", "128k", "-movflags", "+faststart"]),
            0.0,
        ),
        "mp3" => ("", ".mp3".into(), s(&["-vn", "-c:a", "libmp3lame", "-q:a", "2"]), 0.0),
        "flac" => ("", ".flac".into(), s(&["-vn", "-c:a", "flac"]), 0.0),
        "wav" => ("", ".wav".into(), s(&["-vn", "-c:a", "pcm_s16le"]), 0.0),
        // a GIF of a whole film would weigh hundreds of MB: the first seconds (10 unless chosen), at a size that shares well
        "gif" => (
            "",
            ".gif".into(),
            vec![
                "-t".into(),
                o.gif_seconds.to_string(),
                "-vf".into(),
                format!("fps={},scale='min({},iw)':-2:flags=lanczos,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=4", o.gif_fps, o.gif_width),
                "-loop".into(),
                "0".into(),
            ],
            f64::from(o.gif_seconds),
        ),
        "even" => {
            let mut args = s(&["-vn", "-af", "loudnorm=I=-16:TP=-1.5:LRA=11"]);
            args.extend(s(match ext {
                ".wav" => &["-c:a", "pcm_s16le"],
                ".m4a" => &["-c:a", "aac", "-b:a", "192k"],
                ".flac" => &["-c:a", "flac"],
                ".ogg" => &["-c:a", "libvorbis", "-q:a", "6"],
                ".opus" => &["-c:a", "libopus", "-b:a", "160k"],
                _ => &["-c:a", "libmp3lame", "-q:a", "2"],
            }));
            let keeps = matches!(ext, ".mp3" | ".wav" | ".m4a" | ".flac" | ".ogg" | ".opus");
            ("-even", if keeps { ext.to_string() } else { ".mp3".into() }, args, 0.0)
        }
        _ => return None,
    })
}

fn media(key: &str, src: &Path, report: bool, ctx: &mut Ctx) -> R<Done> {
    let Some((suffix, out_ext, plan, cap)) = media_plan(key, &ext_of(src), ctx.o) else { return refuse("Unknown action") };
    let before = io(fs::metadata(src))?.len();
    let made = out(src, suffix, &out_ext, ctx)?;
    let mut args: Vec<OsString> = vec!["-i".into(), src.into()];
    args.extend(plan.into_iter().map(OsString::from));
    args.push(made.clone().into());
    match ffmpeg(args, report, cap, ctx) {
        Err(ToolboxError::Refused(why)) if why == NO_STREAM => return refuse(if matches!(key, "mp3" | "wav" | "flac" | "even") { "There's no sound in it" } else { "There's no picture in it" }),
        other => other?,
    }
    if key == "vsmall" && fs::metadata(&made).map_or(0, |m| m.len()) >= before {
        let _ = fs::remove_file(&made);
        return refuse("It's already as small as it gets");
    }
    let seconds = if key == "gif" { format!(" · {} s", ctx.o.gif_seconds) } else { String::new() };
    Ok(Done { note: note(&made, (key == "vsmall").then_some(before)) + &seconds, files: vec![made], copy: None })
}

/// The seconds in "…<marker>HH:MM:SS.ss…".
fn clock_after(line: &str, marker: &str) -> Option<f64> {
    let rest = &line[line.find(marker)? + marker.len()..];
    let end = rest.find(|c: char| !(c.is_ascii_digit() || c == ':' || c == '.')).unwrap_or(rest.len());
    let mut parts = rest[..end].split(':');
    let (h, m, s) = (parts.next()?, parts.next()?, parts.next()?);
    if h.is_empty() || m.is_empty() || !s.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    Some(h.parse::<f64>().ok()? * 3600.0 + m.parse::<f64>().ok()? * 60.0 + s.trim_end_matches('.').parse::<f64>().ok()?)
}

/// ffmpeg's progress, read from what it prints: the length first ("Duration:"), then how far it is ("time=").
struct FfmpegProgress {
    total: f64,
}

impl FfmpegProgress {
    fn line(&mut self, line: &str) -> Option<f64> {
        if self.total <= 0.0 {
            if let Some(d) = clock_after(line, "Duration: ") {
                self.total = d;
                return None;
            }
        }
        if self.total > 0.0 {
            return clock_after(line, "time=").map(|t| (t / self.total).clamp(0.0, 1.0));
        }
        None
    }
}

/// Runs FFmpeg on local inputs. Only the current job can authorize a missing tool download.
/// A failure or a stop deletes the half-made file.
fn ffmpeg(args: Vec<OsString>, report: bool, cap: f64, ctx: &mut Ctx) -> R<()> {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    ctx.check()?;
    // Keep the no-download path separate. Even if the tool disappears between
    // the readiness check and launch, an unapproved job cannot start a fetch.
    let _runtime = if let Some(locks) = heavy::checked_ffmpeg(ctx.cancel) {
        locks
    } else if ctx.o.allow_ffmpeg_download {
        let progress = &mut *ctx.progress;
        heavy::ensure_tool(Tool::Ffmpeg, &mut |p| progress(&Progress { fraction: None, fetching: Some(p.clone()) }), ctx.cancel).map_err(|e| match e {
            heavy::ToolError::Cancelled => ToolboxError::Cancelled,
            other => ToolboxError::Refused(other.to_string()),
        })?;
        ctx.check()?;
        heavy::checked_ffmpeg(ctx.cancel).ok_or_else(|| ToolboxError::Refused("Could not verify FFmpeg".into()))?
    } else {
        ctx.check()?;
        return Err(ToolboxError::NeedsFfmpeg);
    };
    let exe = heavy::tool_path(Tool::Ffmpeg);
    ctx.check()?;
    let made = PathBuf::from(args.last().cloned().unwrap_or_default());
    // no window, and below normal priority: the PC stays quick while it works
    let spawned = Command::new(exe).args(["-hide_banner", "-nostdin", "-y", "-protocol_whitelist", "file"]).args(&args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).creation_flags(0x0800_0000 | 0x0000_4000).spawn();
    let Ok(mut child) = spawned else { return refuse("ffmpeg didn't start") };
    // Media metadata also goes to stderr. Bound both the queue and the size of
    // a single progress line while still draining the entire stream.
    let (tx, rx) = std::sync::mpsc::sync_channel::<String>(32);
    let reader = child.stderr.take().map(|stderr| {
        std::thread::spawn(move || {
            // (ffmpeg ends its progress lines with a bare carriage return)
            let mut line = Vec::new();
            for byte in std::io::BufReader::new(stderr).bytes() {
                match byte {
                    Ok(b'\r' | b'\n') => {
                        if !line.is_empty() && tx.send(String::from_utf8_lossy(&line).into_owned()).is_err() {
                            return;
                        }
                        line.clear();
                    }
                    Ok(b) if line.len() < 4096 => line.push(b),
                    Ok(_) => {}
                    Err(_) => break,
                }
            }
            if !line.is_empty() {
                let _ = tx.send(String::from_utf8_lossy(&line).into_owned());
            }
        })
    });
    let mut state = FfmpegProgress { total: cap };
    let mut no_stream = false;
    loop {
        match rx.recv_timeout(std::time::Duration::from_millis(100)) {
            Ok(line) => {
                no_stream |= line.contains(NO_STREAM) || line.contains("matches no streams");
                if let Some(v) = state.line(&line).filter(|_| report) {
                    ctx.fraction(v);
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
        if is_cancelled(ctx.cancel) {
            // stopped: ffmpeg lets go of the half-made file once it's gone, then the file goes too
            let _ = child.kill();
            let _ = child.wait();
            for _ in 0..10 {
                if !made.exists() || fs::remove_file(&made).is_ok() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            return Err(ToolboxError::Cancelled);
        }
    }
    let status = child.wait();
    if let Some(reader) = reader {
        let _ = reader.join();
    }
    if !status.as_ref().is_ok_and(|s| s.success()) || fs::metadata(&made).map_or(0, |m| m.len()) == 0 {
        let _ = fs::remove_file(&made);
        // (what ffmpeg printed names the file: only its exit code is logged)
        pixo_core::log!("toolbox: ffmpeg failed (exit {:?})", status.ok().and_then(|s| s.code()));
        return refuse(if no_stream { NO_STREAM } else { "This file couldn't be converted" });
    }
    if report {
        ctx.fraction(1.0);
    }
    Ok(())
}

// ───────────────────────────── PDF ─────────────────────────────

fn open_pdf(path: &Path) -> R<pdf::Doc> {
    pdf::Doc::open(io(fs::read(path))?).or_else(|e| refuse(if e == pdf::PdfError::Password { "This PDF has a password" } else { "This PDF can't be read" }))
}

fn pdf_pages(doc: &pdf::Doc) -> R<Vec<pdf::Page>> {
    doc.pages().or_else(|_| refuse("This PDF can't be read"))
}

fn merge_pdfs(files: &[PathBuf], ctx: &mut Ctx) -> R<Done> {
    // (a locked or broken one is named before anything is made)
    let docs = files.iter().map(|f| open_pdf(f)).collect::<R<Vec<_>>>()?;
    let mut b = pdf::Builder::new();
    for doc in &docs {
        ctx.check()?;
        b.add_pages(doc, &pdf_pages(doc)?, 0);
    }
    let pages = b.page_count();
    let made = free_name(&ctx.folder(Some(&files[0]))?, &format!("{} + {}", stem_of(&files[0]), files.len() - 1), ".pdf");
    io(fs::write(&made, b.finish()))?;
    Ok(Done { note: format!("{} · {pages} pages", note(&made, None)), files: vec![made], copy: None })
}

fn split_pdf(src: &Path, ctx: &mut Ctx) -> R<Done> {
    let doc = open_pdf(src)?;
    let pages = pdf_pages(&doc)?;
    if pages.len() < 2 {
        return refuse("It has only one page");
    }
    let stem = stem_of(src);
    let folder = free_name(&ctx.folder(Some(src))?, &format!("{stem} pages"), "");
    io(fs::create_dir_all(&folder))?;
    let digits = pages.len().to_string().len();
    for (i, page) in pages.iter().enumerate() {
        ctx.check()?;
        let mut b = pdf::Builder::new();
        b.add_pages(&doc, std::slice::from_ref(page), 0);
        io(fs::write(folder.join(format!("{stem} {:0digits$}.pdf", i + 1)), b.finish()))?;
    }
    Ok(Done { note: format!("{} · {} files", name_of(&folder), pages.len()), files: vec![folder], copy: None })
}

fn rotate_pdf(src: &Path, option: Option<&str>, ctx: &mut Ctx) -> R<Done> {
    let by = match option {
        Some("Right") => 90,
        Some("Left") => 270,
        Some("Upside down") => 180,
        _ => return refuse("Pick a side"),
    };
    let doc = open_pdf(src)?;
    let mut b = pdf::Builder::new();
    b.add_pages(&doc, &pdf_pages(&doc)?, by);
    let made = out(src, "-turned", ".pdf", ctx)?;
    io(fs::write(&made, b.finish()))?;
    done(made, None)
}

/// Each page drawn as a PNG (twice its size on screen, so text stays sharp), in a folder of its own.
fn pdf_pictures(src: &Path, ctx: &mut Ctx) -> R<Done> {
    let opened = image::open_pdf(src).and_then(|pdf| Ok((pdf.PageCount()?, pdf)));
    let Ok((count, pdf)) = opened else { return refuse("This PDF can't be read") };
    let stem = stem_of(src);
    let folder = free_name(&ctx.folder(Some(src))?, &format!("{stem} pictures"), "");
    io(fs::create_dir_all(&folder))?;
    let digits = count.to_string().len();
    for i in 0..count {
        ctx.check()?;
        io(fs::write(folder.join(format!("{stem} {:0digits$}.png", i + 1)), win(image::render_page(&pdf, i))?))?;
    }
    Ok(Done { note: format!("{} · {count} pictures", name_of(&folder)), files: vec![folder], copy: None })
}

fn pdf_text(src: &Path, reader: Option<&PdfText>) -> R<Done> {
    let Some(reader) = reader else { return refuse("Unknown action") };
    let text = reader(src).map_err(ToolboxError::Refused)?;
    // (spaces left at the end of lines go)
    let all = text.replace("\r\n", "\n").split('\n').map(|l| l.trim_end_matches([' ', '\t'])).collect::<Vec<_>>().join("\n");
    let all = all.trim();
    if all.is_empty() {
        return refuse("No text in it (it's scanned pictures)");
    }
    Ok(Done { files: Vec::new(), note: format!("Copied · {}", count_line(all)), copy: Some(all.to_string()) })
}

// ───────────────────────────── text ─────────────────────────────

fn copied(note: &str, text: String) -> R<Done> {
    Ok(Done { files: Vec::new(), note: note.to_string(), copy: Some(text) })
}

/// JSON laid out with two-space indents, its keys, numbers and order as written. Comments and a comma before a
/// closing bracket are let through (and dropped). Instant.
pub fn tidy(text: &str) -> Result<Done, ToolboxError> {
    let text = text.trim();
    let mut j = Json { s: text.as_bytes(), at: 0, out: String::with_capacity(text.len() * 2) };
    let whole = j.value(0).and_then(|()| {
        j.skip()?;
        (j.at == j.s.len()).then_some(()).ok_or(())
    });
    match whole {
        Ok(()) => copied("Tidy JSON copied", j.out),
        Err(()) => {
            let line = text.as_bytes()[..j.at.min(text.len())].iter().filter(|&&b| b == b'\n').count() + 1;
            refuse(&format!("Not valid JSON (line {line})"))
        }
    }
}

struct Json<'a> {
    s: &'a [u8],
    at: usize,
    out: String,
}

impl Json<'_> {
    fn peek(&self) -> Option<u8> {
        self.s.get(self.at).copied()
    }

    /// Past spaces and comments.
    fn skip(&mut self) -> Result<(), ()> {
        loop {
            match (self.peek(), self.s.get(self.at + 1)) {
                (Some(b' ' | b'\t' | b'\r' | b'\n'), _) => self.at += 1,
                (Some(b'/'), Some(b'/')) => {
                    while self.peek().is_some_and(|c| c != b'\n') {
                        self.at += 1;
                    }
                }
                (Some(b'/'), Some(b'*')) => {
                    let end = self.s[self.at + 2..].windows(2).position(|w| w == b"*/").ok_or(())?;
                    self.at += end + 4;
                }
                _ => return Ok(()),
            }
        }
    }

    fn line(&mut self, depth: usize) {
        self.out.push_str("\r\n");
        for _ in 0..depth {
            self.out.push_str("  ");
        }
    }

    fn value(&mut self, depth: usize) -> Result<(), ()> {
        if depth > 64 {
            return Err(());
        }
        self.skip()?;
        match self.peek().ok_or(())? {
            open @ (b'{' | b'[') => {
                let close = if open == b'{' { b'}' } else { b']' };
                self.at += 1;
                self.out.push(open as char);
                self.skip()?;
                if self.peek() == Some(close) {
                    self.at += 1;
                    self.out.push(close as char);
                    return Ok(());
                }
                loop {
                    self.line(depth + 1);
                    if open == b'{' {
                        self.skip()?;
                        self.string()?;
                        self.skip()?;
                        if self.peek() != Some(b':') {
                            return Err(());
                        }
                        self.at += 1;
                        self.out.push_str(": ");
                    }
                    self.value(depth + 1)?;
                    self.skip()?;
                    match self.peek().ok_or(())? {
                        b',' => {
                            self.at += 1;
                            self.skip()?;
                            if self.peek() == Some(close) {
                                break; // (a comma before the end: let through)
                            }
                            self.out.push(',');
                        }
                        c if c == close => break,
                        _ => return Err(()),
                    }
                }
                self.at += 1;
                self.line(depth);
                self.out.push(close as char);
                Ok(())
            }
            b'"' => self.string(),
            b'-' | b'0'..=b'9' => {
                let start = self.at;
                let digits = |j: &mut Self| {
                    let from = j.at;
                    while j.peek().is_some_and(|c| c.is_ascii_digit()) {
                        j.at += 1;
                    }
                    j.at > from
                };
                if self.peek() == Some(b'-') {
                    self.at += 1;
                }
                if self.peek() == Some(b'0') {
                    self.at += 1;
                } else if !digits(self) {
                    return Err(());
                }
                if self.peek() == Some(b'.') {
                    self.at += 1;
                    if !digits(self) {
                        return Err(());
                    }
                }
                if matches!(self.peek(), Some(b'e' | b'E')) {
                    self.at += 1;
                    if matches!(self.peek(), Some(b'+' | b'-')) {
                        self.at += 1;
                    }
                    if !digits(self) {
                        return Err(());
                    }
                }
                self.out.push_str(std::str::from_utf8(&self.s[start..self.at]).map_err(|_| ())?);
                Ok(())
            }
            _ => {
                let word = ["true", "false", "null"].into_iter().find(|w| self.s[self.at..].starts_with(w.as_bytes())).ok_or(())?;
                self.at += word.len();
                self.out.push_str(word);
                Ok(())
            }
        }
    }

    /// A string read (its escapes undone) and written again with only what must be escaped.
    fn string(&mut self) -> Result<(), ()> {
        if self.peek() != Some(b'"') {
            return Err(());
        }
        self.at += 1;
        let mut text = String::new();
        loop {
            let start = self.at;
            while self.peek().is_some_and(|c| c != b'"' && c != b'\\' && c >= 0x20) {
                self.at += 1;
            }
            text.push_str(std::str::from_utf8(&self.s[start..self.at]).map_err(|_| ())?);
            match self.peek().ok_or(())? {
                b'"' => break,
                b'\\' => {
                    self.at += 1;
                    let e = self.peek().ok_or(())?;
                    self.at += 1;
                    text.push(match e {
                        b'"' | b'\\' | b'/' => e as char,
                        b'b' => '\u{8}',
                        b'f' => '\u{C}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => {
                            let hi = self.hex4()?;
                            let code = if (0xD800..0xDC00).contains(&hi) {
                                if !self.s[self.at..].starts_with(b"\\u") {
                                    return Err(());
                                }
                                self.at += 2;
                                let lo = self.hex4()?;
                                if !(0xDC00..0xE000).contains(&lo) {
                                    return Err(());
                                }
                                0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
                            } else {
                                hi
                            };
                            char::from_u32(code).ok_or(())?
                        }
                        _ => {
                            self.at -= 1;
                            return Err(());
                        }
                    });
                }
                _ => return Err(()), // (a raw control character)
            }
        }
        self.at += 1;
        self.out.push('"');
        for c in text.chars() {
            match c {
                '"' => self.out.push_str("\\\""),
                '\\' => self.out.push_str("\\\\"),
                '\n' => self.out.push_str("\\n"),
                '\r' => self.out.push_str("\\r"),
                '\t' => self.out.push_str("\\t"),
                '\u{8}' => self.out.push_str("\\b"),
                '\u{C}' => self.out.push_str("\\f"),
                c if c < ' ' || ('\u{7F}'..='\u{9F}').contains(&c) || matches!(c, '\u{2028}' | '\u{2029}') => self.out.push_str(&format!("\\u{:04X}", c as u32)),
                c => self.out.push(c),
            }
        }
        self.out.push('"');
        Ok(())
    }

    fn hex4(&mut self) -> Result<u32, ()> {
        let digits = self.s.get(self.at..self.at + 4).filter(|d| d.iter().all(u8::is_ascii_hexdigit)).ok_or(())?;
        self.at += 4;
        u32::from_str_radix(std::str::from_utf8(digits).map_err(|_| ())?, 16).map_err(|_| ())
    }
}

/// An accent written as its own character after a letter: part of the word.
fn is_mark(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36F}' | '\u{1AB0}'..='\u{1AFF}' | '\u{1DC0}'..='\u{1DFF}' | '\u{20D0}'..='\u{20FF}' | '\u{FE20}'..='\u{FE2F}')
}

/// The capital of `c` when it's one character (ß stays ß).
fn capital(c: char) -> char {
    let mut up = c.to_uppercase();
    match (up.next(), up.next()) {
        (Some(u), None) => u,
        _ => c,
    }
}

/// UPPER, lower, Title Case or Sentence case. Instant.
/// shortcut: the casing rules are Unicode's own, not the region's (Turkish dotted İ); use LCMapStringEx if asked.
pub fn change_case(text: &str, option: Option<&str>) -> Result<Done, ToolboxError> {
    let lower = text.to_lowercase();
    let result = match option {
        Some("UPPER") => text.to_uppercase(),
        Some("lower") => lower,
        Some("Title Case") => {
            // a word starts at a letter; letters, digits, accents and apostrophes carry it on
            let mut in_word = false;
            lower
                .chars()
                .map(|c| {
                    let starts = !in_word && c.is_alphabetic();
                    in_word = c.is_alphabetic() || (in_word && (c == '\'' || c.is_numeric() || is_mark(c)));
                    if starts {
                        capital(c)
                    } else {
                        c
                    }
                })
                .collect()
        }
        Some("Sentence case") => {
            // the first letter, and each letter after ". ", "! " or "? "
            #[derive(PartialEq)]
            enum At {
                Start,
                Mark,
                Gap,
                Inside,
            }
            let mut at = At::Start;
            lower
                .chars()
                .map(|c| {
                    let starts = matches!(at, At::Start | At::Gap) && c.is_lowercase();
                    at = if c.is_whitespace() {
                        match at {
                            At::Start => At::Start,
                            At::Mark | At::Gap => At::Gap,
                            At::Inside => At::Inside,
                        }
                    } else if matches!(c, '.' | '!' | '?') {
                        At::Mark
                    } else {
                        At::Inside
                    };
                    if starts {
                        capital(c)
                    } else {
                        c
                    }
                })
                .collect()
        }
        _ => return refuse("Pick a case"),
    };
    copied(&format!("{} copied", option.unwrap_or_default()), result)
}

fn count_with(text: &str, mark: &str) -> String {
    let mut words = 0;
    let mut in_word = false;
    for c in text.chars() {
        let starts = c.is_alphanumeric();
        if starts && !in_word {
            words += 1;
        }
        in_word = starts || (in_word && matches!(c, '\'' | '’' | '-'));
    }
    let lines = if text.is_empty() { 0 } else { text.split('\n').count() };
    // (characters as Windows counts them: UTF-16 units)
    format!("{} words · {} characters · {} lines", grouped(words, mark), grouped(text.encode_utf16().count(), mark), grouped(lines, mark))
}

/// "1,204 words · 7,015 characters · 88 lines" (digits grouped with the mark of the user's region). Instant.
pub fn count_line(text: &str) -> String {
    count_with(text, &separators().1)
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Text to Base64 ("Encode") or back ("Decode": also the URL-safe alphabet, spaces and missing padding). Instant.
pub fn base64(text: &str, option: Option<&str>) -> Result<Done, ToolboxError> {
    match option {
        Some("Encode") => {
            let mut out = String::with_capacity(text.len() * 4 / 3 + 4);
            for chunk in text.as_bytes().chunks(3) {
                let n = u32::from(chunk[0]) << 16 | u32::from(*chunk.get(1).unwrap_or(&0)) << 8 | u32::from(*chunk.get(2).unwrap_or(&0));
                for i in 0..4 {
                    out.push(if i <= chunk.len() { B64[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
                }
            }
            copied("Base64 copied", out)
        }
        Some("Decode") => {
            let decoded = (|| {
                let clean: Vec<u8> = text.bytes().filter(|b| !b.is_ascii_whitespace()).map(|b| if b == b'-' { b'+' } else if b == b'_' { b'/' } else { b }).collect();
                if text.chars().any(|c| !c.is_ascii() && !c.is_whitespace()) || clean.len() % 4 == 1 {
                    return None;
                }
                let data = clean.strip_suffix(b"==").or_else(|| clean.strip_suffix(b"=")).unwrap_or(&clean);
                if clean.len() > data.len() && !clean.len().is_multiple_of(4) {
                    return None;
                }
                let mut out = Vec::with_capacity(data.len() * 3 / 4);
                for chunk in data.chunks(4) {
                    if chunk.len() == 1 {
                        return None;
                    }
                    let mut n = 0u32;
                    for &c in chunk {
                        n = n << 6 | B64.iter().position(|&a| a == c)? as u32;
                    }
                    n <<= 6 * (4 - chunk.len());
                    out.extend_from_slice(&n.to_be_bytes()[1..chunk.len()]);
                }
                String::from_utf8(out).ok()
            })();
            match decoded {
                Some(text) => copied("Decoded text copied", text),
                None => refuse("This isn't Base64 text"),
            }
        }
        _ => refuse("Pick a way"),
    }
}

fn qr(text: &str, source: Option<&Path>, ctx: &Ctx) -> R<Done> {
    let text = text.trim();
    if text.is_empty() {
        return refuse("There's no text");
    }
    let code = if text.len() > 1200 { None } else { crate::qr::encode(text.as_bytes(), crate::qr::Ecc::Medium) };
    let Some(code) = code else { return refuse("Too long for a QR code a phone can read") };
    let stem = match source {
        Some(s) => format!("{}-qr", stem_of(s)),
        None => {
            let bare = text.strip_prefix("https://").or_else(|| text.strip_prefix("http://")).map_or(text, |t| t.strip_prefix("www.").unwrap_or(t));
            format!("QR {}", bare.replace('/', " ").chars().take(24).collect::<String>().trim())
        }
    };
    let made = free_name(&ctx.folder(source)?, &stem, ".png");
    io(fs::write(&made, code.to_png(12)))?;
    done(made, None)
}

// ───────────────────────────── any file ─────────────────────────────

fn zip_error(e: crate::zip::ZipError) -> ToolboxError {
    use crate::zip::ZipError;
    ToolboxError::Refused(
        match e {
            ZipError::Cancelled => return ToolboxError::Cancelled,
            ZipError::Damaged | ZipError::Locked => "This zip is damaged or locked",
            ZipError::Outside => "This zip tries to write outside its folder",
            ZipError::Io(_) => IN_USE,
        }
        .to_string(),
    )
}

/// Every file under `dir` (links and junctions are not followed).
fn files_under(dir: &Path, found: &mut Vec<PathBuf>, ctx: &Ctx) -> R<()> {
    use std::os::windows::fs::MetadataExt;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        ctx.check()?;
        for entry in io(fs::read_dir(&d))? {
            let entry = io(entry)?;
            let meta = io(entry.metadata())?;
            if meta.file_attributes() & 0x400 != 0 {
                continue;
            }
            if meta.is_dir() {
                stack.push(entry.path());
            } else {
                found.push(entry.path());
            }
        }
    }
    Ok(())
}

// ZIP entry roots share a case-insensitive namespace on Windows.
fn archive_root(path: &Path, used: &mut std::collections::HashSet<String>) -> String {
    let original = name_of(path);
    let (stem, ext) = if path.is_dir() {
        (original.as_str(), "")
    } else {
        let split = path.file_stem().unwrap_or_default().to_string_lossy().len();
        original.split_at(split)
    };
    let mut name = original.clone();
    let mut n = 2;
    while !used.insert(name.to_lowercase()) {
        name = format!("{stem} ({n}){ext}");
        n += 1;
    }
    name
}

fn zip(files: &[PathBuf], ctx: &mut Ctx) -> R<Done> {
    let first = &files[0];
    let more = if files.len() > 1 { format!(" + {}", files.len() - 1) } else { String::new() };
    let dir = ctx.folder(Some(first))?;
    let made = free_name(&dir, &format!("{}{more}", stem_of(first)), ".zip");
    let part = dir.join(format!(".pixo-{}.part", unique()));
    let stop = || is_cancelled(ctx.cancel);
    let result = (|| {
        let mut zip = crate::zip::ZipWriter::create(&part).map_err(zip_error)?;
        let mut used = std::collections::HashSet::new();
        for f in files {
            ctx.check()?;
            let p = io(std::path::absolute(f))?;
            let root = archive_root(&p, &mut used);
            if p.is_dir() {
                let mut inside = Vec::new();
                files_under(&p, &mut inside, ctx)?;
                for file in inside.iter().filter(|file| **file != part) {
                    let name = file.strip_prefix(&p).unwrap_or(file).components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
                    zip.add_file(file, &format!("{root}/{name}"), &stop).map_err(zip_error)?;
                }
            } else {
                zip.add_file(&p, &root, &stop).map_err(zip_error)?;
            }
        }
        zip.finish().map_err(zip_error)?;
        ctx.check()?;
        io(fs::rename(&part, &made))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result?;
    done(made, None)
}

fn unzip(src: &Path, ctx: &mut Ctx) -> R<Done> {
    let dir = ctx.folder(Some(src))?;
    let folder = free_name(&dir, &stem_of(src), "");
    let staging = dir.join(format!(".pixo-{}", unique()));
    let result = crate::zip::extract_all(src, &staging, &|| is_cancelled(ctx.cancel)).map_err(zip_error).and_then(|n| {
        ctx.check()?;
        io(fs::rename(&staging, &folder))?;
        Ok(Done { note: format!("{} · {n} files", name_of(&folder)), files: vec![folder.clone()], copy: None })
    });
    if staging.exists() {
        let _ = fs::remove_dir_all(&staging);
    }
    result
}

fn hash(src: &Path, ctx: &Ctx) -> R<Done> {
    let digest = crate::hash::sha256_file(src, &|| is_cancelled(ctx.cancel));
    ctx.check()?;
    let Some(digest) = digest else { return refuse(IN_USE) };
    let hex = crate::hash::hex(&digest);
    copied(&format!("SHA-256 {}…{} copied", &hex[..8], &hex[56..]), hex)
}

// ───────────────────────────── what the page keeps ─────────────────────────────

/// Something made earlier: where it is, and the line shown under it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Recent {
    pub path: String,
    pub note: String,
}

const RECENT_MAX: usize = 6;

/// What was made before Pixo last closed (nothing when the list isn't kept). Instant.
pub fn recent_from_settings(s: &Settings) -> Vec<Recent> {
    if !s.toolbox_keep {
        return Vec::new();
    }
    let lines = s.toolbox_recent.iter().take(RECENT_MAX);
    lines.filter_map(|line| line.split_once('\t')).filter(|(p, n)| !p.is_empty() && !n.contains('\t')).map(|(p, n)| Recent { path: p.into(), note: n.into() }).collect()
}

/// The list as Settings keeps it (`keep` false: an empty list, so nothing stays on the disk). Save it when it
/// differs from `settings.toolbox_recent`. Instant.
pub fn recent_to_settings(list: &[Recent], keep: bool) -> Vec<String> {
    if !keep {
        return Vec::new();
    }
    list.iter().map(|r| format!("{}\t{}", r.path, r.note.replace('\t', " "))).collect()
}

/// Puts a job's files at the top of the list (six are kept). Instant.
pub fn recent_add(list: &mut Vec<Recent>, done: &Done) {
    for f in &done.files {
        let path = f.to_string_lossy().into_owned();
        list.retain(|r| r.path != path);
        list.insert(0, Recent { note: if done.files.len() == 1 { done.note.clone() } else { name_of(f) }, path });
    }
    list.truncate(RECENT_MAX);
}

/// "Tidy JSON copied" → "Tidy JSON" (for when the text isn't copied at once: a Copy button is shown). Instant.
pub fn uncopied(note: &str) -> &str {
    note.strip_prefix("Copied · ").or_else(|| note.strip_suffix(" copied")).unwrap_or(note)
}

/// What's in hand, in the user's language: (its name, a line about it: "240 KB · JPG", "3 pictures" and their
/// size, or the word count of copied text). Quick (looks at each file).
pub fn describe(files: &[PathBuf], text: Option<&str>) -> (String, String) {
    use pixo_core::loc;
    let Some(first) = files.first() else {
        return (loc::t("Copied text"), count_line(text.unwrap_or_default()).split(" · ").next().unwrap_or_default().to_string());
    };
    let size: u64 = files.iter().filter_map(|f| fs::metadata(f).ok()).filter(|m| m.is_file()).map(|m| m.len()).sum();
    if files.len() == 1 {
        let meta = if first.is_dir() { loc::t("Folder") } else { format!("{} · {}", size_text(size), ext_of(first).trim_start_matches('.').to_uppercase()) };
        return (name_of(first), meta);
    }
    let what = match kind_of_all(files) {
        Kind::Image => "{0} pictures",
        Kind::Video => "{0} videos",
        Kind::Audio => "{0} sound files",
        Kind::Pdf => "{0} PDFs",
        _ => "{0} files",
    };
    (loc::fmt(what, &[&files.len()]), if size > 0 { size_text(size) } else { String::new() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn go(key: &str, option: Option<&str>, files: &[PathBuf], text: Option<&str>) -> R<Done> {
        go_with(key, option, files, text, &ToolboxOptions::default(), &crate::new_cancel())
    }

    fn go_with(key: &str, option: Option<&str>, files: &[PathBuf], text: Option<&str>, options: &ToolboxOptions, cancel: &Cancel) -> R<Done> {
        run(&Job { key, option, files, text, options, pdf_text: None }, &mut |_| {}, cancel)
    }

    fn refused(r: R<Done>) -> String {
        match r {
            Err(ToolboxError::Refused(why)) => why,
            other => panic!("not refused: {other:?}"),
        }
    }

    fn keys(acts: &[Act]) -> Vec<&'static str> {
        acts.iter().map(|a| a.key).collect()
    }

    #[test]
    fn kinds_and_actions() {
        let dir = crate::test_dir("toolbox-acts");
        let p = |name: &str| dir.join(name);
        assert_eq!((kind_of(&p("a.JPG")), kind_of(&p("a.mkv")), kind_of(&p("a.opus")), kind_of(&p("a.pdf"))), (Kind::Image, Kind::Video, Kind::Audio, Kind::Pdf));
        assert_eq!((kind_of(&p("a.zip")), kind_of(&p("a.yml")), kind_of(&p("a.exe")), kind_of(&p("noext")), kind_of(&dir)), (Kind::Zip, Kind::Text, Kind::Other, Kind::Other, Kind::Other));
        assert_eq!(kind_of_all(&[p("a.png"), p("b.jpg")]), Kind::Image);
        assert_eq!(kind_of_all(&[p("a.png"), p("b.mp4")]), Kind::Other);
        assert_eq!(kind_of_all(&[]), Kind::Other);

        assert_eq!(keys(&acts_for(&[p("a.jpg")], None, false)), ["small", "resize", "png", "webp", "tiff", "ico", "rotate", "clean", "pdf", "zip"]);
        assert_eq!(keys(&acts_for(&[p("a.webp"), p("b.png")], None, false)), ["small", "resize", "png", "jpg", "webp", "tiff", "ico", "rotate", "pdf", "zip"]);
        assert_eq!(acts_for(&[p("a.png"), p("b.png")], None, false).iter().find(|a| a.key == "pdf").map(|a| a.label), Some("Into one PDF"));
        assert_eq!(keys(&acts_for(&[p("a.mp4")], None, false)), ["vsmall", "mp3", "wav", "gif", "zip"]);
        assert_eq!(keys(&acts_for(&[p("a.mov")], None, false)), ["mp4", "vsmall", "mp3", "wav", "gif", "zip"]);
        assert_eq!(keys(&acts_for(&[p("a.mp3")], None, false)), ["wav", "flac", "even", "zip"]);
        assert_eq!(keys(&acts_for(&[p("a.flac")], None, false)), ["mp3", "wav", "even", "zip"]);
        assert_eq!(keys(&acts_for(&[p("a.pdf")], None, false)), ["split", "pages", "protate", "zip"]);
        assert_eq!(keys(&acts_for(&[p("a.pdf")], None, true)), ["split", "pages", "protate", "ptext", "zip"]);
        assert_eq!(keys(&acts_for(&[p("a.pdf"), p("b.pdf")], None, true)), ["merge", "split", "pages", "protate", "zip"]);
        assert_eq!(keys(&acts_for(&[p("a.zip")], None, false)), Vec::<&str>::new(), "a zip that isn't there: nothing");
        assert_eq!(keys(&acts_for(&[p("a.png"), p("b.txt")], None, false)), ["zip"]);
        assert_eq!(keys(&acts_for(&[dir.clone()], None, false)), ["zip"]);

        fs::write(p("real.zip"), b"x").unwrap();
        fs::write(p("data.txt"), b" [1, 2] ").unwrap();
        fs::write(p("plain.txt"), b"hello").unwrap();
        fs::write(p("broken.json"), b"{").unwrap();
        assert_eq!(keys(&acts_for(&[p("real.zip")], None, false)), ["unzip", "hash"]);
        assert_eq!(keys(&acts_for(&[p("data.txt")], None, false)), ["json", "case", "count", "b64", "qr", "zip", "hash"]);
        assert_eq!(keys(&acts_for(&[p("plain.txt")], None, false)), ["case", "count", "b64", "qr", "zip", "hash"]);
        assert_eq!(keys(&acts_for(&[p("broken.json")], None, false))[0], "json", "by its name");

        assert_eq!(keys(&acts_for(&[], Some("{\"a\":1}"), false)), ["json", "case", "count", "b64", "qr"]);
        assert_eq!(keys(&acts_for(&[], Some("{a:1,}"), false)), ["case", "count", "b64", "qr"]);
        assert!(acts_for(&[], Some(""), false).is_empty() && acts_for(&[], None, false).is_empty());
        let resize = acts_for(&[p("a.jpg")], None, false).into_iter().find(|a| a.key == "resize").unwrap();
        assert_eq!((resize.label, resize.glyph, resize.options.len()), ("Resize", "\u{E799}", 6));
    }

    #[test]
    fn options_from_settings() {
        let s = Settings { toolbox_save_to: "folder".into(), toolbox_folder: "D:\\Out".into(), toolbox_picture_quality: "small".into(), toolbox_video_quality: "best".into(), toolbox_gif_seconds: 99, toolbox_gif_fps: 1, toolbox_gif_width: 5000, ..Default::default() };
        let o = ToolboxOptions::from_settings(&s);
        assert_eq!((o.save_to.as_str(), o.folder.as_str(), o.picture_level, o.video_level, o.gif_seconds, o.gif_fps, o.gif_width), ("folder", "D:\\Out", 0, 2, 30, 5, 1280));
        assert_eq!((level_of("balanced"), level_of(""), q(0, 1, 2, 3), q(1, 1, 2, 3), q(2, 1, 2, 3), q(-4, 1, 2, 3), q(9, 1, 2, 3)), (1, 1, 1, 2, 3, 1, 3));
    }

    #[test]
    fn names_folders_and_notes() {
        let dir = crate::test_dir("toolbox-names");
        assert_eq!(free_name(&dir, "photo-small", ".jpg"), dir.join("photo-small.jpg"));
        fs::write(dir.join("photo-small.jpg"), b"x").unwrap();
        assert_eq!(free_name(&dir, "photo-small", ".jpg"), dir.join("photo-small (2).jpg"));
        fs::create_dir(dir.join("photo-small (2).jpg")).unwrap();
        assert_eq!(free_name(&dir, "photo-small", ".jpg"), dir.join("photo-small (3).jpg"), "a folder of that name counts too");
        assert_eq!(free_name(&dir, " a<b>:c*?\"|/\\\u{1}d ", ".x"), dir.join("abcd.x"));
        assert_eq!(free_name(&dir, " :?* ", ""), dir.join("Result"));
        assert_eq!(free_name(&dir, "été 日本", ".png"), dir.join("été 日本.png"));

        let beside = ToolboxOptions::default();
        let source = dir.join("photo.jpg");
        assert_eq!(out_folder(Some(&source), &beside), dir);
        let chosen = ToolboxOptions { save_to: "folder".into(), folder: dir.join("made here").to_string_lossy().into_owned(), ..Default::default() };
        assert_eq!(out_folder(Some(&source), &chosen), dir.join("made here"));
        assert!(dir.join("made here").is_dir());
        // a chosen folder that can't be made (its "parent" is a file): beside the original
        let gone = ToolboxOptions { save_to: "folder".into(), folder: dir.join("photo-small.jpg").join("sub").to_string_lossy().into_owned(), ..Default::default() };
        assert_eq!(out_folder(Some(&source), &gone), dir);
        assert_eq!(fs::read_dir(&dir).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(".pixo-")).count(), 0, "the write test leaves nothing");
        // a source in the temporary folder, or none: Downloads
        let downloads = pixo_core::paths::downloads_dir();
        assert_eq!(out_folder(Some(&std::env::temp_dir().join("Pixo Toolbox").join("Copied picture.png")), &beside), downloads);
        assert_eq!(out_folder(None, &beside), downloads);
        assert_eq!(out_folder(Some(&source), &ToolboxOptions { save_to: "downloads".into(), ..Default::default() }), downloads);

        assert_eq!((size_with(0, "."), size_with(1023, "."), size_with(1024, "."), size_with(1536, ",")), ("0 B".into(), "1023 B".into(), "1 KB".into(), "1,5 KB".into()));
        assert_eq!((size_with(245_760, "."), size_with(5 * 1_048_576 + 52_429, "."), size_with(3 * 1_073_741_824 + 268_435_456, ".")), ("240 KB".into(), "5.1 MB".into(), "3.25 GB".into()));
        assert_eq!(size_with(1_073_741_824, "."), "1 GB");
        assert_eq!(note_with("a.jpg", 320, Some(1000), "."), "a.jpg · 320 B · 68% smaller");
        assert_eq!(note_with("a.jpg", 1500, Some(1000), "."), "a.jpg · 1.5 KB · 50% bigger");
        assert_eq!(note_with("a.jpg", 995, Some(1000), "."), "a.jpg · 995 B", "under 1 %: not worth saying");
        assert_eq!(note_with("a.jpg", 995, None, "."), "a.jpg · 995 B");
        assert_eq!((grouped(0, ","), grouped(999, ","), grouped(1000, ","), grouped(1_234_567, "\u{A0}")), ("0".into(), "999".into(), "1,000".into(), "1\u{A0}234\u{A0}567".into()));
    }

    #[test]
    fn ico_container() {
        let ico = ico_file(&[(16, vec![1, 2, 3]), (256, vec![9; 5])]);
        assert_eq!(&ico[..6], &[0, 0, 1, 0, 2, 0]);
        assert_eq!(&ico[6..22], &[16, 16, 0, 0, 1, 0, 32, 0, 3, 0, 0, 0, 38, 0, 0, 0]);
        assert_eq!(&ico[22..38], &[0, 0, 0, 0, 1, 0, 32, 0, 5, 0, 0, 0, 41, 0, 0, 0], "0 means 256");
        assert_eq!(&ico[38..], &[1, 2, 3, 9, 9, 9, 9, 9]);
    }

    #[test]
    fn tidies_json() {
        let copy = |t: &str| tidy(t).unwrap().copy.unwrap();
        assert_eq!(copy(" {\"b\":1,\"a\":[1.0,2e5,-0.5,true,null,{}],\"c\":{\"d\":[]}} "), "{\r\n  \"b\": 1,\r\n  \"a\": [\r\n    1.0,\r\n    2e5,\r\n    -0.5,\r\n    true,\r\n    null,\r\n    {}\r\n  ],\r\n  \"c\": {\r\n    \"d\": []\r\n  }\r\n}");
        assert_eq!(copy("[1, // one\n 2, /* two */ ]"), "[\r\n  1,\r\n  2\r\n]", "comments and a last comma are let through");
        assert_eq!(copy("\"a\\u00e9\\n\\\"<&'+\\/\\ud83d\\ude00\\u0001 é\""), "\"aé\\n\\\"<&'+/😀\\u0001 é\"");
        assert_eq!(copy("12345678901234567890123.5"), "12345678901234567890123.5", "numbers as written");
        assert_eq!(copy("{\"a\":1,\"a\":2}"), "{\r\n  \"a\": 1,\r\n  \"a\": 2\r\n}");
        assert_eq!(tidy("[]").unwrap().note, "Tidy JSON copied");
        for (bad, line) in [("{\"a\":1,\n\"b\":}", 2), ("", 1), ("[1 2]", 1), ("{\n\n'a':1}", 3), ("[01]", 1), ("[1.]", 1), ("\"\\x\"", 1), ("[1] x", 1), ("\"a\nb\"", 1), ("/* open", 1), ("\"\\ud800\"", 1), ("nul", 1), ("[,]", 1), ("{,}", 1)] {
            assert_eq!(refused(tidy(bad)), format!("Not valid JSON (line {line})"), "{bad:?}");
        }
        assert_eq!(refused(tidy(&"[".repeat(100_000))), "Not valid JSON (line 1)", "no stack overflow");
    }

    #[test]
    fn changes_case() {
        let c = |t: &str, o: &str| change_case(t, Some(o)).unwrap().copy.unwrap();
        assert_eq!(c("héllo World", "UPPER"), "HÉLLO WORLD");
        assert_eq!(c("HÉLLO World", "lower"), "héllo world");
        assert_eq!(c("the quick-brown fox's DEN, o'neil. 3d a3d été_là", "Title Case"), "The Quick-Brown Fox's Den, O'neil. 3D A3d Été_Là");
        assert_eq!(c("straße e\u{301}cole", "Title Case"), "Straße E\u{301}cole");
        assert_eq!(c("  hello WORLD. how are you?  fine!thanks. ok\n\n?! yes. 2 be. élan", "Sentence case"), "  Hello world. How are you?  Fine!thanks. Ok\n\n?! Yes. 2 be. Élan");
        assert_eq!(c("1. first", "Sentence case"), "1. First");
        assert_eq!(change_case("x", Some("Title Case")).unwrap().note, "Title Case copied");
        assert_eq!(refused(change_case("x", None)), "Pick a case");
        assert_eq!(refused(change_case("x", Some("other"))), "Pick a case");
    }

    #[test]
    fn counts() {
        assert_eq!(count_with("", ","), "0 words · 0 characters · 0 lines");
        assert_eq!(count_with("Hello, wörld! It's a well-known fact… 42", ","), "7 words · 40 characters · 1 lines");
        assert_eq!(count_with("a\nb\n", ","), "2 words · 4 characters · 3 lines");
        assert_eq!(count_with("😀 x", ","), "1 words · 4 characters · 1 lines", "characters as Windows counts them");
        assert_eq!(count_with(&"w ".repeat(1500), "."), "1.500 words · 3.000 characters · 1 lines");
        assert_eq!(count_with("- ' ’", ","), "0 words · 5 characters · 1 lines");
    }

    #[test]
    fn base64_both_ways() {
        let enc = |t: &str| base64(t, Some("Encode")).unwrap().copy.unwrap();
        let dec = |t: &str| base64(t, Some("Decode")).map(|d| d.copy.unwrap());
        assert_eq!((enc(""), enc("f"), enc("fo"), enc("foo"), enc("foob"), enc("fooba"), enc("foobar")), ("".into(), "Zg==".into(), "Zm8=".into(), "Zm9v".into(), "Zm9vYg==".into(), "Zm9vYmE=".into(), "Zm9vYmFy".into()));
        assert_eq!(enc("héllo ☕"), "aMOpbGxvIOKYlQ==");
        for (text, want) in [("Zm9vYmFy", "foobar"), ("Zm9vYg==", "foob"), ("Zm9vYg", "foob"), (" Zm9v\r\nYmE= ", "fooba"), ("aMOpbGxvIOKYlQ", "héllo ☕"), ("", ""), ("Pz8_Pj4-", "???>>>")] {
            assert_eq!(dec(text).unwrap(), want, "{text}");
        }
        for bad in ["Zm9vY", "Zm9v!A==", "Zg=", "Z=g=", "====", "/w==", "aé=="] {
            assert_eq!(dec(bad).err(), Some(ToolboxError::Refused("This isn't Base64 text".into())), "{bad}");
        }
        assert_eq!(base64("x", Some("Decode")).err(), Some(ToolboxError::Refused("This isn't Base64 text".into())));
        assert_eq!(refused(base64("x", None)), "Pick a way");
        assert_eq!(base64("x", Some("Encode")).unwrap().note, "Base64 copied");
        assert_eq!(dec("eA==").unwrap(), "x");
    }

    #[test]
    fn ffmpeg_arguments() {
        let o = ToolboxOptions::default();
        let (suffix, ext, args, cap) = media_plan("mp4", ".mov", &o).unwrap();
        assert_eq!((suffix, ext.as_str(), cap), ("", ".mp4", 0.0));
        assert_eq!(args.join(" "), "-c:v libx264 -preset veryfast -crf 23 -pix_fmt yuv420p -vf scale=trunc(iw/2)*2:trunc(ih/2)*2 -c:a aac -b:a 160k -movflags +faststart");
        let best = ToolboxOptions { video_level: 2, gif_seconds: 4, gif_fps: 20, gif_width: 320, ..Default::default() };
        assert!(media_plan("mp4", ".mov", &best).unwrap().2.join(" ").contains("-crf 20"));
        let (suffix, ext, args, _) = media_plan("vsmall", ".mp4", &ToolboxOptions { video_level: 0, ..Default::default() }).unwrap();
        assert_eq!((suffix, ext.as_str()), ("-small", ".mp4"));
        assert_eq!(args.join(" "), "-c:v libx264 -preset veryfast -crf 30 -pix_fmt yuv420p -vf scale='trunc(min(1280,iw)/2)*2':-2 -c:a aac -b:a 128k -movflags +faststart");
        assert_eq!(media_plan("mp3", ".mkv", &o).unwrap().2, ["-vn", "-c:a", "libmp3lame", "-q:a", "2"]);
        assert_eq!(media_plan("wav", ".mp3", &o).unwrap().2, ["-vn", "-c:a", "pcm_s16le"]);
        let (_, ext, args, cap) = media_plan("gif", ".mp4", &best).unwrap();
        assert_eq!((ext.as_str(), cap), (".gif", 4.0));
        assert_eq!(args, ["-t", "4", "-vf", "fps=20,scale='min(320,iw)':-2:flags=lanczos,split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=bayer:bayer_scale=4", "-loop", "0"]);
        for (ext, out_ext, codec) in [(".wav", ".wav", "pcm_s16le"), (".m4a", ".m4a", "aac -b:a 192k"), (".flac", ".flac", "flac"), (".ogg", ".ogg", "libvorbis -q:a 6"), (".opus", ".opus", "libopus -b:a 160k"), (".mp3", ".mp3", "libmp3lame -q:a 2"), (".wma", ".mp3", "libmp3lame -q:a 2")] {
            let (suffix, made, args, _) = media_plan("even", ext, &o).unwrap();
            assert_eq!((suffix, made.as_str(), args.join(" ")), ("-even", out_ext, format!("-vn -af loudnorm=I=-16:TP=-1.5:LRA=11 -c:a {codec}")));
        }
        assert!(media_plan("zip", ".mp4", &o).is_none());
    }

    #[test]
    fn ffmpeg_progress_from_what_it_prints() {
        assert_eq!(clock_after("  Duration: 00:03:25.48, start: 0.000000, bitrate: 1411 kb/s", "Duration: "), Some(205.48));
        assert_eq!(clock_after("frame=  240 fps= 60 q=28.0 size=     512kB time=01:00:08.00 bitrate= 523.1kbits/s speed=2.5x", "time="), Some(3608.0));
        assert_eq!(clock_after("size=N/A time=N/A bitrate=N/A", "time="), None);
        assert_eq!(clock_after("time=-00:00:00.02", "time="), None);
        assert_eq!(clock_after("  Duration: N/A, bitrate: N/A", "Duration: "), None);
        assert_eq!(clock_after("time=00:01", "time="), None);

        let mut p = FfmpegProgress { total: 0.0 };
        assert_eq!(p.line("size=0kB time=00:00:01.00 bitrate=0"), None, "no length known yet");
        assert_eq!(p.line("  Duration: 00:00:10.00, start: 0.000000, bitrate: 128 kb/s"), None);
        assert_eq!(p.line("size=  64kB time=00:00:02.50 bitrate= 209.7kbits/s speed=5x"), Some(0.25));
        assert_eq!(p.line("  Duration: 00:59:00.00, start: 0"), None, "the first length stays");
        assert_eq!(p.line("size= 256kB time=00:00:12.00 bitrate= 209.7kbits/s"), Some(1.0), "never past the end");
        assert_eq!(p.line("video:0kB audio:250kB subtitle:0kB"), None);
        // a GIF: the seconds asked for, not the film's length
        let mut gif = FfmpegProgress { total: 4.0 };
        assert_eq!(gif.line("  Duration: 01:30:00.00, start: 0"), None);
        assert_eq!(gif.line("frame=40 time=00:00:02.00"), Some(0.5));
    }

    #[test]
    fn text_jobs_and_refusals() {
        let dir = crate::test_dir("toolbox-text");
        assert_eq!(refused(go("zip", None, &[], Some("text"))), "Pick a file first");
        assert_eq!(refused(go("count", None, &[], None)), "Pick a file first");
        assert_eq!(go("count", None, &[], Some("one two")).unwrap().note.split(" · ").next(), Some("2 words"));
        assert_eq!(go("case", Some("UPPER"), &[], Some("abc")).unwrap().copy.as_deref(), Some("ABC"));
        assert_eq!(refused(go("nothing", None, &[dir.join("a.bin")], None)), "Unknown action");
        // a text file, with Notepad's marks
        let file = dir.join("ü.txt");
        fs::write(&file, b"\xEF\xBB\xBF{\"a\": [1]}").unwrap();
        assert_eq!(go("json", None, &[file.clone()], None).unwrap().copy.as_deref(), Some("{\r\n  \"a\": [\r\n    1\r\n  ]\r\n}"));
        let wide: Vec<u8> = [0xFF, 0xFE].into_iter().chain("hé".encode_utf16().flat_map(u16::to_le_bytes)).collect();
        fs::write(&file, wide).unwrap();
        assert_eq!(go("case", Some("UPPER"), &[file.clone()], None).unwrap().copy.as_deref(), Some("HÉ"));
        fs::write(&file, vec![b'a'; TEXT_MAX as usize + 1]).unwrap();
        assert_eq!(refused(go("count", None, &[file], None)), "This file is too big to read as text");
        assert_eq!(refused(go("count", None, &[dir.join("missing.txt")], None)), IN_USE);
        assert_eq!(refused(go("ptext", None, &[dir.join("a.pdf")], None)), "Unknown action");
    }

    #[test]
    fn stopped_batch_leaves_no_partial_files() {
        let dir = crate::test_dir("cancel-batch");
        let pixels = Pixels { bgra: checker(32, 24, false), w: 32, h: 24, dpi: 96.0, scaled: false };
        let files = [dir.join("a.png"), dir.join("b.png")];
        for f in &files { fs::write(f, image::encode(&pixels, Format::Png).unwrap()).unwrap(); }
        let cancel = crate::new_cancel();
        let options = ToolboxOptions::default();
        let job = Job { key: "jpg", option: None, files: &files, text: None, options: &options, pdf_text: None };
        assert_eq!(run(&job, &mut |_| cancel.store(true, Ordering::Release), &cancel), Err(ToolboxError::Cancelled));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        assert!(files.iter().all(|f| f.is_file()));
    }

    #[test]
    fn zip_keeps_same_named_inputs_from_different_folders() {
        let root = crate::test_dir("archive-collisions");
        let a = root.join("A/photos");
        let b = root.join("B/photos");
        for (dir, contents) in [(&a, "first"), (&b, "second")] {
            fs::create_dir_all(dir).unwrap();
            fs::write(dir.join("notes.txt"), contents).unwrap();
        }
        let archive = go("zip", None, &[a.join("notes.txt"), b.join("notes.txt"), a, b], None).unwrap();
        let result = go("unzip", None, &archive.files, None).unwrap();
        let out = &result.files[0];
        for (file, expected) in [("notes.txt", "first"), ("notes (2).txt", "second"),
            ("photos/notes.txt", "first"), ("photos (2)/notes.txt", "second")] {
            assert_eq!(fs::read_to_string(out.join(file)).unwrap(), expected);
        }
    }

    #[test]
    fn qr_zip_unzip_hash() {
        let dir = crate::test_dir("toolbox-files");
        let o = ToolboxOptions { save_to: "folder".into(), folder: dir.join("out").to_string_lossy().into_owned(), ..Default::default() };
        let cancel = crate::new_cancel();

        // a QR code from copied text, named after it
        let made = go_with("qr", None, &[], Some("  https://www.example.com/a/b?c=1  "), &o, &cancel).unwrap();
        assert_eq!(made.files, [dir.join("out").join("QR example.com a bc=1.png")]);
        assert!(made.note.starts_with("QR example.com a bc=1.png · ") && fs::read(&made.files[0]).unwrap().starts_with(&[0x89, b'P', b'N', b'G']));
        assert_eq!(refused(go_with("qr", None, &[], Some("   "), &o, &cancel)), "There's no text");
        assert_eq!(refused(go_with("qr", None, &[], Some(&"é".repeat(601)), &o, &cancel)), "Too long for a QR code a phone can read");
        assert!(go_with("qr", None, &[], Some(&"é".repeat(600)), &o, &cancel).is_ok());
        let note = dir.join("note.txt");
        fs::write(&note, "hello").unwrap();
        assert_eq!(go("qr", None, &[note.clone()], None).unwrap().files, [dir.join("note-qr.png")]);

        // a file and a folder into one zip, and back out
        let tree = dir.join("tree é");
        fs::create_dir_all(tree.join("deep").join("empty")).unwrap();
        fs::write(tree.join("a.txt"), "aaa").unwrap();
        fs::write(tree.join("deep").join("b ü.bin"), vec![7u8; 100_000]).unwrap();
        let zipped = go("zip", None, &[note.clone(), tree.clone()], None).unwrap();
        assert_eq!(zipped.files, [dir.join("note + 1.zip")]);
        assert!(zipped.note.starts_with("note + 1.zip · "));
        assert_eq!(go("zip", None, &[tree.clone()], None).unwrap().files, [dir.join("tree é.zip")]);
        assert_eq!(keys(&acts_for(&zipped.files, None, false)), ["unzip", "hash"]);
        let unzipped = go("unzip", None, &zipped.files, None).unwrap();
        assert_eq!((unzipped.files.clone(), unzipped.note.as_str()), (vec![dir.join("note + 1")], "note + 1 · 3 files"));
        let root = &unzipped.files[0];
        assert_eq!(fs::read_to_string(root.join("note.txt")).unwrap(), "hello");
        assert_eq!(fs::read_to_string(root.join("tree é").join("a.txt")).unwrap(), "aaa");
        assert_eq!(fs::read(root.join("tree é").join("deep").join("b ü.bin")).unwrap().len(), 100_000);
        assert_eq!(go("unzip", None, &zipped.files, None).unwrap().files, [dir.join("note + 1 (2)")], "never over what's there");

        // a zip that isn't one; a job stopped: nothing half-made stays
        let fake = dir.join("fake.zip");
        fs::write(&fake, "not a zip").unwrap();
        assert_eq!(refused(go("unzip", None, &[fake], None)), "This zip is damaged or locked");
        let stopped = crate::new_cancel();
        stopped.store(true, Ordering::Relaxed);
        assert_eq!(go_with("zip", None, &[tree], None, &ToolboxOptions::default(), &stopped), Err(ToolboxError::Cancelled));
        assert_eq!(go_with("unzip", None, &zipped.files, None, &ToolboxOptions::default(), &stopped), Err(ToolboxError::Cancelled));
        assert_eq!(go_with("hash", None, &[note.clone()], None, &ToolboxOptions::default(), &stopped), Err(ToolboxError::Cancelled));
        let left: Vec<String> = fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with(".pixo-")).collect();
        assert!(left.is_empty(), "{left:?}");

        let hashed = go("hash", None, &[note], None).unwrap();
        assert_eq!(hashed.copy.as_deref(), Some("2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"));
        assert_eq!(hashed.note, "SHA-256 2cf24dba…938b9824 copied");
        assert!(hashed.files.is_empty());
    }

    #[test]
    fn pdf_jobs() {
        let dir = crate::test_dir("toolbox-pdf");
        let (a, b) = (dir.join("a ü.pdf"), dir.join("b.pdf"));
        fs::write(&a, pdf::tests::three_pages()).unwrap();
        fs::write(&b, pdf::tests::three_pages()).unwrap();
        let count = |p: &Path| pdf::Doc::open(fs::read(p).unwrap()).unwrap().pages().unwrap().len();

        let merged = go("merge", None, &[a.clone(), b.clone()], None).unwrap();
        assert_eq!(merged.files, [dir.join("a ü + 1.pdf")]);
        assert!(merged.note.starts_with("a ü + 1.pdf · ") && merged.note.ends_with(" · 6 pages"), "{}", merged.note);
        assert_eq!(count(&merged.files[0]), 6);

        let split = go("split", None, &[a.clone()], None).unwrap();
        assert_eq!((split.files.clone(), split.note.as_str()), (vec![dir.join("a ü pages")], "a ü pages · 3 files"));
        for n in 1..=3 {
            assert_eq!(count(&dir.join("a ü pages").join(format!("a ü {n}.pdf"))), 1);
        }
        let both = go("split", None, &[a.clone(), b.clone()], None).unwrap();
        assert_eq!((both.files.len(), both.note.as_str()), (2, "2 files made"));

        let turned = go("protate", Some("Left"), &[a.clone()], None).unwrap();
        assert_eq!(turned.files, [dir.join("a ü-turned.pdf")]);
        assert_eq!(count(&turned.files[0]), 3);
        assert_eq!(refused(go("protate", Some("Sideways"), &[a.clone()], None)), "Pick a side");

        let one = dir.join("one.pdf");
        let mut single = pdf::Builder::new();
        single.add_picture(10, 10, pdf::Picture::Bgra(&[0u8; 400]));
        fs::write(&one, single.finish()).unwrap();
        assert_eq!(refused(go("split", None, &[one.clone()], None)), "It has only one page");
        let junk = dir.join("junk.pdf");
        fs::write(&junk, "nothing").unwrap();
        assert_eq!(refused(go("split", None, &[junk.clone()], None)), "This PDF can't be read");
        assert_eq!(refused(go("merge", None, &[a.clone(), junk], None)), "This PDF can't be read");
        assert!(!dir.join("a ü + 1 (2).pdf").exists(), "nothing made when one of them can't be read");
        let locked = dir.join("locked.pdf");
        fs::write(&locked, pdf::tests::classic(&["<< /Type /Catalog /Pages 2 0 R >>", "<< /Type /Pages /Kids [3 0 R] /Count 1 >>", "<< /Type /Page /Parent 2 0 R >>", "<< /Filter /Standard >>"], "/Encrypt 4 0 R")).unwrap();
        assert_eq!(refused(go("protate", Some("Right"), &[locked], None)), "This PDF has a password");

        // its text, through the reader the app gives
        let reader = |_: &Path| Ok::<_, String>("  Page one  \r\nsecond line\t\n\n".to_string());
        let job = Job { key: "ptext", option: None, files: &[a.clone()], text: None, options: &ToolboxOptions::default(), pdf_text: Some(&reader) };
        let text = run(&job, &mut |_| {}, &crate::new_cancel()).unwrap();
        assert_eq!(text.copy.as_deref(), Some("Page one\nsecond line"));
        assert!(text.note.starts_with("Copied · 4 words"));
        let empty = |_: &Path| Ok::<_, String>(" \n ".to_string());
        assert_eq!(refused(run(&Job { pdf_text: Some(&empty), ..job }, &mut |_| {}, &crate::new_cancel())), "No text in it (it's scanned pictures)");
        let failing = |_: &Path| Err::<String, _>("This PDF can't be read".to_string());
        assert_eq!(refused(run(&Job { pdf_text: Some(&failing), ..job }, &mut |_| {}, &crate::new_cancel())), "This PDF can't be read");
    }

    #[test]
    fn what_the_page_keeps() {
        let mut s = Settings { toolbox_keep: true, toolbox_recent: vec!["C:\\a.png\ta.png · 1 KB".into(), "no tab".into(), "\tno path".into(), "C:\\b\tx\ty".into()], ..Default::default() };
        s.toolbox_recent.extend((0..9).map(|i| format!("C:\\{i}\tn")));
        let mut list = recent_from_settings(&s);
        assert_eq!(list.len(), 3, "six lines are read, the broken ones dropped");
        assert_eq!(list[0], Recent { path: "C:\\a.png".into(), note: "a.png · 1 KB".into() });
        assert!(recent_from_settings(&Settings { toolbox_keep: false, ..s.clone() }).is_empty());

        recent_add(&mut list, &Done { files: vec!["C:\\new.zip".into()], note: "new.zip · 2 KB".into(), copy: None });
        assert_eq!(list[0], Recent { path: "C:\\new.zip".into(), note: "new.zip · 2 KB".into() });
        recent_add(&mut list, &Done { files: vec!["C:\\a.png".into(), "C:\\z\\b.png".into()], note: "2 files made".into(), copy: None });
        assert_eq!(list.iter().map(|r| (r.path.as_str(), r.note.as_str())).collect::<Vec<_>>()[..3], [("C:\\z\\b.png", "b.png"), ("C:\\a.png", "a.png"), ("C:\\new.zip", "new.zip · 2 KB")]);
        for i in 0..9 {
            recent_add(&mut list, &Done { files: vec![format!("C:\\more{i}").into()], note: "tab\there".into(), copy: None });
        }
        assert_eq!(list.len(), 6);
        assert_eq!(recent_to_settings(&list, true)[0], "C:\\more8\ttab here");
        assert!(recent_to_settings(&list, false).is_empty());
        recent_add(&mut list, &Done { note: "Tidy JSON copied".into(), ..Default::default() });
        assert_eq!(list.len(), 6, "a text result isn't a file");

        assert_eq!((uncopied("Tidy JSON copied"), uncopied("Copied · 4 words · 20 characters · 1 lines"), uncopied("a.png · 1 KB")), ("Tidy JSON", "4 words · 20 characters · 1 lines", "a.png · 1 KB"));

        let dir = crate::test_dir("toolbox-describe");
        fs::write(dir.join("a.JPeg"), vec![0u8; 2048]).unwrap();
        fs::write(dir.join("b.png"), vec![0u8; 1024]).unwrap();
        assert_eq!(describe(&[dir.join("a.JPeg")], None), ("a.JPeg".into(), format!("{} · JPEG", size_text(2048))));
        assert_eq!(describe(&[dir.join("a.JPeg"), dir.join("b.png")], None).1, size_text(3072));
        assert_eq!(describe(&[dir.join("gone.mp4"), dir.join("gone2.mp4")], None).1, "");
        assert_eq!(describe(&[], Some("one two three")).1, "3 words");
        assert_eq!(describe(&[dir.clone()], None).0, "toolbox-describe");
    }

    // Exercise Windows image and PDF rendering with local fixtures.

    fn checker(w: u32, h: u32, alpha: bool) -> Vec<u8> {
        (0..w * h).flat_map(|i| [(i % w * 255 / w) as u8, (i / w * 255 / h) as u8, ((i * 7919) % 251) as u8, if alpha && i % w < w / 2 { 0 } else { 255 }]).collect()
    }

    #[test]
    fn fallback_is_limited_to_recognized_pictures() {
        assert_eq!(image_reader(b"RIFF....WEBPVP8X"), Some("webp_pipe"));
        assert_eq!(image_reader(b"....ftypavif"), Some("mov"));
        assert_eq!(image_reader(b"....ftypheic"), Some("mov"));
        for invalid in [b"....ftyp".as_slice(), b"....ftypmp42", b"RIFF....WAVE", b"#EXTM3U", b""] {
            assert_eq!(image_reader(invalid), None);
        }
        let dir = crate::test_dir("toolbox-invalid-image");
        for name in ["invalid.png", "invalid.webp"] {
            let path = dir.join(name);
            fs::write(&path, b"Not an image").unwrap();
            assert_eq!(refused(go("resize", Some("50%"), std::slice::from_ref(&path), None)), "This picture can't be read");
            assert_eq!(fs::read(path).unwrap(), b"Not an image");
        }
    }

    #[test]
    fn missing_tools_need_approval_even_when_a_picture_requires_them_unexpectedly() {
        let dir = crate::test_dir("toolbox-consent");
        if heavy::is_ready(Tool::Ffmpeg) { return; }
        let opts = ToolboxOptions::from_settings(&Settings::default());
        assert!(!opts.allow_ffmpeg_download);
        let good = dir.join("transparent.png");
        fs::write(&good, image::encode(&Pixels { bgra: checker(16, 16, true), w: 16, h: 16, dpi: 96.0, scaled: false }, Format::Png).unwrap()).unwrap();
        let unsupported = dir.join("truncated.heic");
        fs::write(&unsupported, b"....ftypheic").unwrap();
        for (key, option, path) in [("small", None, &good), ("webp", None, &good), ("resize", Some("50%"), &unsupported)] {
            let job = Job { key, option, files: std::slice::from_ref(path), text: None, options: &opts, pdf_text: None };
            let got = run(&job, &mut |p| assert!(p.fetching.is_none()), &crate::new_cancel());
            assert_eq!(got, Err(ToolboxError::NeedsFfmpeg));
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        }
        assert!(!heavy::is_ready(Tool::Ffmpeg));
    }

    #[test]
    fn probe_picture_jobs() {
        let dir = crate::test_dir("toolbox-probe-pictures");
        let started = std::time::Instant::now();
        let src = dir.join("photo é.png");
        fs::write(&src, image::encode(&Pixels { bgra: checker(400, 200, false), w: 400, h: 200, dpi: 96.0, scaled: false }, Format::Png).unwrap()).unwrap();
        let size = |p: &Path| image::decode(&fs::read(p).unwrap(), None, 1.0, Turn::None).map(|p| (p.w, p.h)).unwrap();

        let half = go("resize", Some("50%"), &[src.clone()], None).unwrap();
        assert_eq!((half.files.clone(), size(&half.files[0])), (vec![dir.join("photo é-50.png")], (200, 100)));
        assert_eq!(go("resize", Some("512 px"), &[half.files[0].clone()], None).err(), Some(ToolboxError::Refused("It's already smaller than that".into())));
        assert_eq!(refused(go("resize", None, &[src.clone()], None)), "Pick a size");
        let turned = go("rotate", Some("Right"), &[src.clone()], None).unwrap();
        assert_eq!((turned.files.clone(), size(&turned.files[0])), (vec![dir.join("photo é-turned.png")], (200, 400)));
        let jpg = go("jpg", None, &[src.clone()], None).unwrap();
        assert_eq!((jpg.files.clone(), size(&jpg.files[0])), (vec![dir.join("photo é.jpg")], (400, 200)));
        let mixed = [src.clone(), jpg.files[0].clone()];
        assert_eq!(acts_for(&mixed, None, true), acts_for(&[mixed[1].clone(), mixed[0].clone()], None, true));
        let original = fs::read(&src).unwrap();
        let png = go("png", None, &mixed, None).unwrap();
        assert_eq!(png.files, [dir.join("photo é (2).png")]);
        assert!(png.note.contains("1 already in format"));
        assert_eq!(fs::read(&src).unwrap(), original);
        let tif = go("tiff", None, &[src.clone()], None).unwrap();
        assert_eq!(size(&tif.files[0]), (400, 200));
        let clean = go("clean", None, &jpg.files, None).unwrap();
        assert_eq!(clean.files, [dir.join("photo é-clean.jpg")]);
        // A flat PNG is already smaller than the JPEG header. Refuse it
        // without leaving a larger file or touching the source.
        let flat = dir.join("flat.png");
        let bytes = image::encode(&Pixels { bgra: vec![255; 16 * 16 * 4], w: 16, h: 16, dpi: 96.0, scaled: false }, Format::Png).unwrap();
        fs::write(&flat, &bytes).unwrap();
        assert_eq!(refused(go("small", None, &[flat.clone()], None)), "It's already as small as it gets");
        assert!(!dir.join("flat-small.jpg").exists());
        assert_eq!(fs::read(&flat).unwrap(), bytes);

        // Deterministic texture avoids the repeating pattern of the gradient
        // fixture, which Windows can sometimes encode more compactly as PNG.
        let texture = dir.join("grain é.png");
        let mut seed = 23u32;
        let mut bgra = checker(400, 200, false);
        for pixel in bgra.chunks_exact_mut(4) {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            pixel[2] = (seed >> 24) as u8;
        }
        fs::write(&texture, image::encode(&Pixels { bgra, w: 400, h: 200, dpi: 96.0, scaled: false }, Format::Png).unwrap()).unwrap();
        let small = go("small", None, &[texture.clone()], None).unwrap();
        assert!(small.files == [dir.join("grain é-small.jpg")] && small.note.ends_with("% smaller"), "{}", small.note);
        assert!(fs::metadata(&small.files[0]).unwrap().len() < fs::metadata(&texture).unwrap().len());
        assert_eq!(size(&small.files[0]), (400, 200));

        let ico = go("ico", None, &[src.clone()], None).unwrap();
        let bytes = fs::read(&ico.files[0]).unwrap();
        assert_eq!((&bytes[..6], bytes[6], bytes[22], bytes[38], bytes[54]), (&[0u8, 0, 1, 0, 4, 0][..], 16, 32, 48, 0));
        let first = u32::from_le_bytes(bytes[18..22].try_into().unwrap()) as usize;
        let frame = image::decode(&bytes[first..first + u32::from_le_bytes(bytes[14..18].try_into().unwrap()) as usize], None, 1.0, Turn::None).unwrap();
        assert_eq!((frame.w, frame.h, frame.bgra[3], frame.bgra[(8 * 16 + 8) * 4 + 3]), (16, 16, 0, 255), "square, see-through above and below the picture");

        // pictures into one PDF (one of them see-through), then its pages back as pictures
        let glass = dir.join("glass.png");
        fs::write(&glass, image::encode(&Pixels { bgra: checker(300, 300, true), w: 300, h: 300, dpi: 96.0, scaled: false }, Format::Png).unwrap()).unwrap();
        let made = go("pdf", None, &[src.clone(), glass], None).unwrap();
        assert!(made.files == [dir.join("photo é.pdf")] && made.note.ends_with(" · 2 pages"), "{}", made.note);
        let pages = go("pages", None, &made.files, None).unwrap();
        assert_eq!((pages.files.clone(), pages.note.as_str()), (vec![dir.join("photo é pictures")], "photo é pictures · 2 pictures"));
        // Windows reports PDF size in 96-DPI units. The original renders at
        // twice that size, so 400 px at 150 dpi becomes 400 * 96 * 2 / 150.
        assert_eq!(size(&pages.files[0].join("photo é 1.png")), (512, 256));
        assert_eq!(size(&pages.files[0].join("photo é 2.png")), (384, 384));
        // our own turned PDF is one Windows reads too
        let turned = go("protate", Some("Right"), &made.files, None).unwrap();
        let again = go("pages", None, &turned.files, None).unwrap();
        let (w, h) = size(&again.files[0].join("photo é-turned 1.png"));
        assert!(h > w, "the page stands on its side now: {w}×{h}");

        let copied = save_copied_picture(&checker(20, 10, false), 20, 10).unwrap();
        let path = copied.path().to_owned();
        assert_eq!(size(&path), (20, 10));
        drop(copied);
        assert!(!path.exists());
        assert!(save_copied_picture(&[0; 3], 1, 1).is_err());
        assert!(save_copied_picture(&[], u32::MAX, u32::MAX).is_err());

        let junk = dir.join("junk.pdf");
        fs::write(&junk, "nothing").unwrap();
        assert_eq!(refused(go("pages", None, &[junk], None)), "This PDF can't be read");
        println!("picture jobs: {} ms", started.elapsed().as_millis());
    }

    #[test]
    #[ignore]
    fn probe_media_jobs_when_ffmpeg_is_here() {
        // (never fetched by a test: skipped when ffmpeg isn't in the data folder)
        let dir = crate::test_dir("toolbox-probe-media");
        // An isolated test profile never inherits a real installation.
        // Allow an explicit local executable without fetching anything.
        struct Fixture(PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) { let _ = fs::remove_file(&self.0); }
        }
        let _fixture = std::env::var_os("PIXO_TEST_FFMPEG").map(|source| {
            let path = heavy::tool_path(Tool::Ffmpeg);
            assert!(path.starts_with(dir.parent().unwrap()) && !path.exists());
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::copy(source, &path).unwrap();
            Fixture(path)
        });
        if !heavy::is_ready(Tool::Ffmpeg) {
            println!("ffmpeg isn't installed here: skipped");
            assert!(will_fetch_ffmpeg("mp3", &[dir.join("a.wav")]) && !will_fetch_ffmpeg("zip", &[dir.join("a.wav")]));
            return;
        }
        // one second of silence as a WAV, made by hand
        let mut wav = b"RIFF".to_vec();
        let data = vec![0u8; 16000];
        wav.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data");
        wav.extend_from_slice(&(data.len() as u32).to_le_bytes());
        wav.extend_from_slice(&data);
        let src = dir.join("tone.wav");
        fs::write(&src, wav).unwrap();
        let mp3 = go("mp3", None, &[src.clone()], None).unwrap();
        assert_eq!(mp3.files, [dir.join("tone.mp3")]);
        let flac = go("flac", None, &[src.clone()], None).unwrap();
        assert!(fs::read(&flac.files[0]).unwrap().starts_with(b"fLaC"));
        assert_eq!(refused(go("gif", None, &[src], None)), "There's no picture in it");
    }
}
