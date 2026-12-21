//! Getting things onto the shelf and back out in the shape each app wants, without the drag-and-drop plumbing
//! (that's the UI's: it reads the dropped data into a `Dropped`, and answers a drag out with what `drag_formats`,
//! `dib` and `png` give it).
//! In: real files, pictures (a browser image, a screenshot, a picture copied out of Word…) saved as PNG files,
//! "virtual" files (an e-mail attachment, a browser image) written out, web files fetched, or text.
//! Out: a drag that adapts to where it's dropped (Office and other editors get the picture / text itself, Explorer
//! and upload boxes get the file), and a copy for Ctrl+V anywhere.

use crate::phone_link::safe_name;
use crate::shelf::folder;
use crate::Cancel;
use pixo_core::http::{self, Request};
use pixo_core::log_err;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Mutex;
use windows::core::{HSTRING, PWSTR};
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat, BitmapTransform, ColorManagementMode, ExifOrientationMode};
use windows::Storage::{FileAccessMode, StorageFile};
use windows::Win32::Foundation::{CloseHandle, GlobalFree, HANDLE, HWND, POINT};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetWindowThreadProcessId, WindowFromPoint};

pub use crate::shelf::is_owned;

const MAX_TEXT_CHARS: usize = 20_000;
/// The most a file fetched from a web page may weigh.
pub const MAX_DOWNLOAD: u64 = 200 * 1024 * 1024;
const MAX_PIXELS: u64 = 64_000_000;

/// True for a picture by its name. Instant.
pub fn is_image(path: &str) -> bool {
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "tif" | "tiff")
}

/// A picture's pixels, upright, 4 bytes each (blue, green, red, alpha), top row first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Picture {
    pub bgra: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// What a drop carries, read by the UI from the dragged data while the drop lasts (each part only if it's there).
#[derive(Clone, Debug, Default)]
pub struct Dropped {
    /// CF_HDROP: real files and folders.
    pub files: Vec<String>,
    /// "FileGroupDescriptorW" and the first "FileContents": a file that only exists inside the app.
    pub descriptor: Option<Vec<u8>>,
    pub contents: Option<Vec<u8>>,
    /// "PNG" / "image/png", as it is.
    pub png: Option<Vec<u8>>,
    /// CF_DIB / CF_BITMAP, as pixels.
    pub bitmap: Option<Picture>,
    pub text: Option<String>,
    /// "HTML Format".
    pub html: Option<String>,
    /// Chrome's "DownloadURL".
    pub download_url: Option<String>,
}

/// What a drop became: file paths (some written into the shelf's folder from pictures / virtual files), or text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Captured {
    pub files: Vec<String>,
    pub text: Option<String>,
}

fn stamp() -> String {
    let t = pixo_core::time::local_now();
    format!("{:04}-{:02}-{:02} {:02}.{:02}.{:02}", t.year, t.month, t.day, t.hour, t.minute, t.second)
}

/// A free path in the shelf's folder for this name. Returns after a look at the disk.
fn unique(name: &str) -> PathBuf {
    crate::phone_link::free_path(&folder(), name)
}

fn keep(path: PathBuf, bytes: &[u8]) -> Option<String> {
    match fs::write(&path, bytes) {
        Ok(()) => Some(path.to_string_lossy().into_owned()),
        Err(e) => {
            log_err!("shelf: a dropped file couldn't be written ({})", e.kind());
            None
        }
    }
}

/// Files as they are; else a virtual file or a picture written into the shelf's folder; else the text (20,000
/// characters at most). BLOCKS for one small file write when a picture or a virtual file is saved.
pub fn capture(d: &Dropped) -> Captured {
    let files: Vec<String> = d.files.iter().filter(|f| !f.trim().is_empty()).cloned().collect();
    if !files.is_empty() {
        return Captured { files, text: None };
    }
    let saved = virtual_file(d).or_else(|| match (&d.png, &d.bitmap) {
        (Some(png), _) if png.starts_with(b"\x89PNG") => keep(unique(&format!("Picture {}.png", stamp())), png),
        (_, Some(bitmap)) => keep(unique(&format!("Picture {}.png", stamp())), &png(bitmap)?),
        _ => None,
    });
    if let Some(path) = saved {
        return Captured { files: vec![path], text: None };
    }
    let text = d.text.as_deref().map(str::trim).filter(|t| !t.is_empty()).map(|t| t.chars().take(MAX_TEXT_CHARS).collect());
    Captured { files: Vec::new(), text }
}

/// The name in the first record of a FILEGROUPDESCRIPTORW (a count, then 592-byte records with the name at 72).
fn descriptor_name(descriptor: &[u8]) -> Option<String> {
    if descriptor.len() < 4 + 592 || i32::from_le_bytes([descriptor[0], descriptor[1], descriptor[2], descriptor[3]]) < 1 {
        return None;
    }
    let wide: Vec<u16> = descriptor[4 + 72..4 + 72 + 520].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
    Some(String::from_utf16_lossy(&wide))
}

fn virtual_file(d: &Dropped) -> Option<String> {
    let contents = d.contents.as_deref().filter(|c| !c.is_empty())?;
    let name = descriptor_name(d.descriptor.as_deref()?)?;
    // (the name comes from another app: made a plain one, as a name from the phone is)
    keep(unique(&if name.trim().is_empty() { "File".to_string() } else { safe_name(&name) }), contents)
}

const WEB_FILE_EXTS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "avif", "ico", "pdf", "zip", "rar", "7z", "mp3", "mp4", "mov", "wav", "docx", "xlsx", "pptx", "txt", "csv", "exe", "msi"];

/// Something dragged out of a web page that's really a file: its address, and its name when the page gave one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WebSource {
    pub url: String,
    pub name: Option<String>,
}

fn starts_with_ci(s: &str, prefix: &str) -> bool {
    s.get(..prefix.len()).is_some_and(|p| p.eq_ignore_ascii_case(prefix))
}

/// An image (its address in the page's HTML, or a picture link), a download link (Chrome's DownloadURL), or a
/// picture carried inline as data; fetched afterwards with `download`. A plain page link isn't a file: it stays
/// text (`None`). Instant.
pub fn web_source(d: &Dropped) -> Option<WebSource> {
    // Chrome: "image/png:photo.png:https://…" for links marked downloadable
    if let Some(dl) = d.download_url.as_deref().map(|s| s.trim_end_matches('\0')) {
        let mut parts = dl.splitn(3, ':');
        if let (Some(_), Some(name), Some(url)) = (parts.next(), parts.next(), parts.next()) {
            if starts_with_ci(url, "http") {
                return Some(WebSource { url: url.to_string(), name: Some(name.to_string()) });
            }
        }
    }
    // an image in the page: its source, from the HTML the browser hands over
    if let Some(src) = d.html.as_deref().and_then(img_src).map(|s| html_decode(&s)) {
        if starts_with_ci(&src, "http") || starts_with_ci(&src, "data:image/") {
            return Some(WebSource { url: src, name: None });
        }
    }
    // a link that points straight at a file (a picture, a PDF, a zip…)
    let text = d.text.as_deref()?.trim();
    if text.contains('\n') {
        return None;
    }
    if starts_with_ci(text, "data:image/") {
        return Some(WebSource { url: text.to_string(), name: None });
    }
    let rest = ["http://", "https://"].iter().find(|p| starts_with_ci(text, p)).map(|p| &text[p.len()..])?;
    let path = rest.split(['?', '#']).next()?.split_once('/')?.1;
    let ext = path.rsplit('/').next()?.rsplit_once('.')?.1.to_ascii_lowercase();
    WEB_FILE_EXTS.contains(&ext.as_str()).then(|| WebSource { url: text.to_string(), name: None })
}

/// The `src` of the first `<img>` that has one in quotes.
fn img_src(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase(); // (same length as `html`: positions carry over)
    let mut from = 0;
    while let Some(at) = lower[from..].find("<img") {
        let start = from + at + 4;
        let end = lower[start..].find('>').map_or(lower.len(), |e| start + e);
        let tag = &lower[start..end];
        let mut look = 0;
        while let Some(s) = tag[look..].find("src") {
            let after = tag[look + s + 3..].trim_start();
            if let Some(value) = after.strip_prefix('=').map(str::trim_start).filter(|v| look + s > 0 && v.starts_with(['"', '\''])) {
                let open = end - value.len() + 1;
                let len = html[open..].find(['"', '\'']).unwrap_or(0);
                if len > 0 {
                    return Some(html[open..open + len].to_string());
                }
            }
            look += s + 3;
        }
        from = end;
    }
    None
}

fn html_decode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let decoded = rest[1..].find(';').filter(|&semi| semi <= 10).and_then(|semi| {
            let name = &rest[1..1 + semi];
            let c = match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                _ => {
                    let code = name.strip_prefix('#')?;
                    let n = match code.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => code.parse().ok()?,
                    };
                    char::from_u32(n)?
                }
            };
            Some((c, semi + 2))
        });
        match decoded {
            Some((c, used)) => {
                out.push(c);
                rest = &rest[used..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn ext_for(mime: &str) -> Option<&'static str> {
    Some(match mime.split(';').next()?.trim().to_ascii_lowercase().as_str() {
        "image/png" => ".png",
        "image/jpeg" => ".jpg",
        "image/gif" => ".gif",
        "image/webp" => ".webp",
        "image/svg+xml" => ".svg",
        "image/bmp" => ".bmp",
        "image/avif" => ".avif",
        "application/pdf" => ".pdf",
        "application/zip" => ".zip",
        "video/mp4" => ".mp4",
        "audio/mpeg" => ".mp3",
        "text/plain" => ".txt",
        _ => return None,
    })
}

fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in text.bytes().filter(|c| !c.is_ascii_whitespace()) {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            _ => return None,
        };
        acc = acc << 6 | u32::from(v);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// The file name a `Content-Disposition` header gives (`filename*=UTF-8''…` first, else `filename="…"`).
fn disposition_name(header: &str) -> Option<String> {
    let value = |key: &str| {
        let lower = header.to_ascii_lowercase();
        let at = lower.find(key)? + key.len();
        Some(header[at..].split(';').next()?.trim().trim_matches('"').to_string())
    };
    if let Some(star) = value("filename*=") {
        let encoded = star.split_once("''").map_or(star.as_str(), |(_, v)| v);
        let bytes = encoded.as_bytes();
        let (mut out, mut i) = (Vec::new(), 0);
        while i < bytes.len() {
            let hex = |b: Option<&u8>| b.and_then(|&c| (c as char).to_digit(16)).map(|d| d as u8);
            match (bytes[i], hex(bytes.get(i + 1)), hex(bytes.get(i + 2))) {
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
        return Some(String::from_utf8_lossy(&out).into_owned()).filter(|n| !n.is_empty());
    }
    value("filename=").filter(|n| !n.is_empty())
}

/// Fetches a web file (or decodes an inline picture) into the shelf's folder; `None` if it can't (not found, more
/// than 200 MB, no network, cancelled). BLOCKS (the network: up to 20 s without an answer): call it from a worker.
pub fn download(source: &WebSource, cancel: &Cancel) -> Option<String> {
    let url = source.url.as_str();
    if starts_with_ci(url, "data:image/") {
        let (head, data) = url.split_once(',')?;
        if !head.to_ascii_lowercase().contains(";base64") {
            return None;
        }
        let ext = ext_for(head[5..].split(';').next()?).unwrap_or(".png");
        return keep(unique(&format!("Picture {}{ext}", stamp())), &base64_decode(data)?);
    }
    // to a staging file first: the name is known only once the server has answered
    let part = folder().join(format!(".pixo-{}.part", crate::phone_link::new_token()?));
    let mut file = File::create(&part).ok()?;
    let (mut total, mut failed) = (0u64, false);
    let req = Request::get(url).header("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Pixo").timeout(20_000);
    let result = http::send_stream(&req, &mut |chunk| {
        total += chunk.len() as u64;
        failed = total > MAX_DOWNLOAD || cancel.load(Ordering::Relaxed) || file.write_all(chunk).is_err();
        !failed
    });
    drop(file);
    let kept = match result {
        Ok(res) if res.ok() && !failed => {
            let given = source.name.clone().or_else(|| res.header("content-disposition").and_then(disposition_name));
            let from_url = || url.split(['?', '#']).next().and_then(|u| u.rsplit('/').next()).unwrap_or("").to_string();
            let raw = given.filter(|n| !n.trim().is_empty()).unwrap_or_else(from_url);
            let mut name = if raw.trim().is_empty() || raw.contains("//") { format!("Download {}", stamp()) } else { safe_name(&raw) };
            if !name.contains('.') {
                name.push_str(res.header("content-type").and_then(ext_for).unwrap_or(""));
            }
            let target = unique(&name);
            fs::rename(&part, &target).ok().map(|()| {
                crate::grab::mark_from_web(&target); // as a browser would: Windows checks it before it runs
                target.to_string_lossy().into_owned()
            })
        }
        Ok(res) => {
            log_err!("shelf download: not kept (status {}, {} bytes)", res.status, total);
            None
        }
        Err(e) => {
            log_err!("shelf download: {e}");
            None
        }
    };
    if kept.is_none() {
        let _ = fs::remove_file(&part);
    }
    kept
}

// ───────────────────────────── out ─────────────────────────────

fn chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    out.extend_from_slice(&crate::hash::crc32(crate::hash::crc32(0, kind), data).to_be_bytes());
}

/// The picture as a PNG file's bytes (lossless, with its see-through parts). `None`: the pixels don't match the
/// size. Instant for a small picture; tens of milliseconds for a screenshot.
pub fn png(p: &Picture) -> Option<Vec<u8>> {
    let (w, h) = (p.width as usize, p.height as usize);
    if w == 0 || h == 0 || p.bgra.len() != w * h * 4 {
        return None;
    }
    // each row: "the difference with the pixel to the left" (packs far better than the pixels as they are)
    let mut raw = Vec::with_capacity((w * 4 + 1) * h);
    for row in p.bgra.chunks_exact(w * 4) {
        raw.push(1);
        let mut left = [0u8; 4];
        for px in row.chunks_exact(4) {
            let rgba = [px[2], px[1], px[0], px[3]];
            for k in 0..4 {
                raw.push(rgba[k].wrapping_sub(left[k]));
            }
            left = rgba;
        }
    }
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut head = Vec::with_capacity(13);
    head.extend_from_slice(&p.width.to_be_bytes());
    head.extend_from_slice(&p.height.to_be_bytes());
    head.extend_from_slice(&[8, 6, 0, 0, 0]); // 8 bits, red green blue alpha
    chunk(&mut out, b"IHDR", &head);
    chunk(&mut out, b"IDAT", &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6));
    chunk(&mut out, b"IEND", &[]);
    Some(out)
}

/// A packed device-independent bitmap (header + pixels, bottom row first), the format Office reads most reliably.
/// `None`: the pixels don't match the size. Instant.
pub fn dib(p: &Picture) -> Option<Vec<u8>> {
    let stride = p.width as usize * 4;
    if stride == 0 || p.height == 0 || p.bgra.len() != stride * p.height as usize {
        return None;
    }
    let mut out = Vec::with_capacity(40 + p.bgra.len());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(p.width as i32).to_le_bytes());
    out.extend_from_slice(&(p.height as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(p.bgra.len() as u32).to_le_bytes());
    out.extend_from_slice(&[0; 16]);
    for row in p.bgra.chunks_exact(stride).rev() {
        out.extend_from_slice(row);
    }
    Some(out)
}

/// Reads a picture file into pixels with Windows' own decoders (the photo's turn respected). `None`: not a picture
/// Windows can read, or a huge one. BLOCKS (disk and decoding): call it from a worker thread, never the UI thread.
pub fn load_image(path: &Path) -> Option<Picture> {
    // (this thread joins Windows' shared apartment if it's in none; an error only says it already is in one)
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    let read = || -> windows::core::Result<Option<Picture>> {
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path))?.get()?;
        let stream = file.OpenAsync(FileAccessMode::Read)?.get()?;
        let decoder = BitmapDecoder::CreateAsync(&stream)?.get()?;
        let (width, height) = (decoder.OrientedPixelWidth()?, decoder.OrientedPixelHeight()?);
        if u64::from(width) * u64::from(height) > MAX_PIXELS {
            return Ok(None);
        }
        let data = decoder.GetPixelDataTransformedAsync(BitmapPixelFormat::Bgra8, BitmapAlphaMode::Straight, &BitmapTransform::new()?, ExifOrientationMode::RespectExifOrientation, ColorManagementMode::ColorManageToSRgb)?.get()?;
        let bgra = data.DetachPixelData()?.to_vec();
        Ok((bgra.len() as u64 == u64::from(width) * u64::from(height) * 4).then_some(Picture { bgra, width, height }))
    };
    read().ok().flatten()
}

/// What a drag out of the shelf can hand over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragFormat {
    /// CF_HDROP: the file itself.
    FileDrop,
    /// CF_BITMAP.
    Bitmap,
    /// CF_DIB (`dib`).
    Dib,
    /// "PNG" (`png`).
    Png,
    /// CF_UNICODETEXT (and CF_TEXT).
    Text,
}

/// What to offer the app under the cursor, in order. A text: the text. A picture that could be read: editors get
/// the picture itself (so it lands in the document instead of opening as a file), everything else the file first.
/// Any other file: the file. Instant.
pub fn drag_formats(is_file: bool, picture_loaded: bool, over_editor: bool) -> &'static [DragFormat] {
    match (is_file, picture_loaded, over_editor) {
        (false, _, _) => &[DragFormat::Text],
        (true, true, true) => &[DragFormat::Bitmap, DragFormat::Dib, DragFormat::Png],
        (true, true, false) => &[DragFormat::FileDrop, DragFormat::Bitmap, DragFormat::Png],
        (true, false, _) => &[DragFormat::FileDrop],
    }
}

const EDITORS: &[&str] = &[
    "excel", "winword", "powerpnt", "onenote", "outlook", "mspub", "visio", "mspaint", "paint", "wordpad", "write", "soffice.bin", "scalc", "swriter", "simpress", "wps", "et", "wpp", "photoshop",
    "illustrator", "figma", "canva",
];

/// True for the programs that want the picture or the text itself (Excel, Word, PowerPoint, Paint…), by the name
/// of their .exe. Instant.
pub fn is_editor(exe_name: &str) -> bool {
    let name = exe_name.rsplit(['\\', '/']).next().unwrap_or("");
    let name = if starts_with_ci(&name[name.len().saturating_sub(4)..], ".exe") { &name[..name.len() - 4] } else { name };
    EDITORS.iter().any(|e| e.eq_ignore_ascii_case(name))
}

/// Whether the app under the cursor right now is an editor. The drop target asks many times a second while a drag
/// is over it: the answer is reused for 150 ms while the cursor stays over the same window. Instant (a few Windows
/// calls).
pub fn over_editor() -> bool {
    static LAST: Mutex<(isize, u64, bool)> = Mutex::new((0, 0, false));
    let mut point = POINT::default();
    if unsafe { GetCursorPos(&mut point) }.is_err() {
        return false;
    }
    let window = unsafe { WindowFromPoint(point) };
    if window.0.is_null() {
        return false;
    }
    let (key, now) = (window.0 as isize, pixo_core::time::tick_ms());
    let mut last = crate::lock(&LAST);
    if last.0 == key && now.saturating_sub(last.1) < 150 {
        return last.2;
    }
    let editor = process_of(window).is_some_and(|exe| is_editor(&exe));
    *last = (key, now, editor);
    editor
}

fn process_of(window: HWND) -> Option<String> {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    let named = unsafe { QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) };
    let _ = unsafe { CloseHandle(process) };
    named.ok().map(|()| String::from_utf16_lossy(&buf[..len as usize]))
}

/// CF_HDROP's bytes for one path: a DROPFILES header, the path, two NULs.
fn drop_files(path: &str) -> Vec<u8> {
    let mut out = vec![0u8; 20];
    out[0] = 20; // where the names start
    out[16] = 1; // wide characters
    for unit in path.encode_utf16().chain([0, 0]) {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

fn set_clipboard(format: u32, bytes: &[u8]) -> bool {
    unsafe {
        let Ok(memory) = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)) else { return false };
        let at = GlobalLock(memory);
        if at.is_null() {
            let _ = GlobalFree(Some(memory));
            return false;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), at.cast::<u8>(), bytes.len());
        let _ = GlobalUnlock(memory);
        // (once the clipboard has it, Windows owns the memory)
        let set = SetClipboardData(format, Some(HANDLE(memory.0))).is_ok();
        if !set {
            let _ = GlobalFree(Some(memory));
        }
        set
    }
}

/// Puts a shelf item on the clipboard the way Ctrl+V expects it: the file (and for a picture the picture too), or
/// the text. BLOCKS when it's a picture (it's read and decoded): call it from a worker thread. The clipboard
/// history must not take this for something new the user copied (the app tells it to look away for a moment).
pub fn copy_to_clipboard(path: Option<&str>, text: Option<&str>) -> bool {
    let picture = path.filter(|p| is_image(p)).and_then(|p| load_image(Path::new(p))).and_then(|p| dib(&p));
    // (another app may hold the clipboard for a moment)
    if !(0..10).any(|i| unsafe { OpenClipboard(None) }.is_ok() || { std::thread::sleep(std::time::Duration::from_millis(10 + i)); false }) {
        return false;
    }
    let done = unsafe { EmptyClipboard() }.is_ok()
        && match path {
            // (15: CF_HDROP, 8: CF_DIB, 13: CF_UNICODETEXT)
            Some(p) => set_clipboard(15, &drop_files(p)) && picture.is_none_or(|dib| set_clipboard(8, &dib)),
            None => set_clipboard(13, &text.unwrap_or("").encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes).collect::<Vec<u8>>()),
        };
    let _ = unsafe { CloseClipboard() };
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture() -> Picture {
        // 3×2: blue, green, red / white, half see-through black, clear
        Picture { bgra: vec![255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255, 0, 0, 0, 128, 0, 0, 0, 0], width: 3, height: 2 }
    }

    #[test]
    fn a_drop_becomes_files_or_text() {
        let _ = crate::test_dir("shelf-transfer-capture");
        // real files win over everything else
        let d = Dropped { files: vec!["C:\\a.txt".into(), "  ".into(), "D:\\b".into()], text: Some("ignored".into()), png: Some(b"\x89PNG...".to_vec()), ..Default::default() };
        assert_eq!(capture(&d), Captured { files: vec!["C:\\a.txt".into(), "D:\\b".into()], text: None });
        // text: trimmed, cut at 20,000 characters
        assert_eq!(capture(&Dropped { text: Some("  hi é \n".into()), ..Default::default() }).text.as_deref(), Some("hi é"));
        assert_eq!(capture(&Dropped { text: Some("é".repeat(30_000)), ..Default::default() }).text.map(|t| t.chars().count()), Some(20_000));
        assert_eq!(capture(&Dropped { text: Some(" \r\n".into()), ..Default::default() }), Captured::default());
        assert_eq!(capture(&Dropped::default()), Captured::default());

        // a virtual file: written into the shelf's folder under a plain name, whatever the other app called it
        let mut descriptor = vec![0u8; 4 + 592];
        descriptor[0] = 1;
        for (i, unit) in "..\\..\\évil:x.txt".encode_utf16().enumerate() {
            descriptor[4 + 72 + i * 2..4 + 72 + i * 2 + 2].copy_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(descriptor_name(&descriptor).as_deref(), Some("..\\..\\évil:x.txt"));
        let got = capture(&Dropped { descriptor: Some(descriptor.clone()), contents: Some(b"attachment".to_vec()), text: Some("t".into()), ..Default::default() });
        let path = PathBuf::from(&got.files[0]);
        assert_eq!((path.parent(), path.file_name().and_then(|n| n.to_str()), fs::read(&path).ok().as_deref(), got.text), (Some(folder().as_path()), Some("x.txt"), Some(&b"attachment"[..]), None));
        assert!(is_owned(&got.files[0]));
        // the same name again: beside it, never over it
        let again = capture(&Dropped { descriptor: Some(descriptor.clone()), contents: Some(b"2".to_vec()), ..Default::default() });
        assert!(again.files[0].ends_with("x (2).txt"));
        assert_eq!(capture(&Dropped { descriptor: Some(descriptor), contents: Some(Vec::new()), ..Default::default() }), Captured::default());
        assert_eq!(descriptor_name(&[1, 0, 0, 0]), None);
        assert_eq!(descriptor_name(&vec![0u8; 4 + 592]), None);

        // a picture: the PNG as it came, or the pixels made into one
        let got = capture(&Dropped { png: Some(b"\x89PNG-bytes".to_vec()), ..Default::default() });
        assert!(got.files[0].contains("Picture ") && got.files[0].ends_with(".png") && fs::read(&got.files[0]).unwrap() == b"\x89PNG-bytes");
        let got = capture(&Dropped { png: Some(b"not a png".to_vec()), bitmap: Some(picture()), ..Default::default() });
        assert_eq!(fs::read(&got.files[0]).ok(), png(&picture()));
    }

    #[test]
    fn web_drops_that_are_really_files() {
        let src = |d: Dropped| web_source(&d).map(|w| (w.url, w.name));
        assert_eq!(src(Dropped { download_url: Some("image/png:photo.png:https://a.test/p.png?x=1:2\0".into()), ..Default::default() }), Some(("https://a.test/p.png?x=1:2".into(), Some("photo.png".into()))));
        assert_eq!(src(Dropped { download_url: Some("image/png:photo.png:file:///c:/x".into()), ..Default::default() }), None);
        let html = "<html><body><!--StartFragment--><a href=\"x\"><IMG alt='src' class=\"a\" SRC = \"https://a.test/i.jpg?a=1&amp;b=2&#38;c=&#x33;\" width=1></a>";
        assert_eq!(src(Dropped { html: Some(html.into()), ..Default::default() }), Some(("https://a.test/i.jpg?a=1&b=2&c=3".into(), None)));
        assert_eq!(src(Dropped { html: Some("<img src='data:image/png;base64,AAAA'>".into()), ..Default::default() }), Some(("data:image/png;base64,AAAA".into(), None)));
        for not in ["<img src=unquoted.png>", "<img alt=\"x\"> src=\"https://a.test/x.png\"", "<p>src=\"https://a.test/x.png\"</p>", "<img src='javascript:alert(1)'>", "<img src=''>", "<imgsrc"] {
            assert_eq!(src(Dropped { html: Some(not.into()), ..Default::default() }), None, "{not}");
        }
        // a link straight to a file is one; a page link stays text
        for file in ["https://a.test/doc.PDF", "http://a.test/x/y.zip?dl=1#top", " https://a.test/p.png ", "data:image/gif;base64,R0lGOD"] {
            assert_eq!(src(Dropped { text: Some(file.into()), ..Default::default() }).map(|s| s.0), Some(file.trim().to_string()), "{file}");
        }
        for page in ["https://a.test/", "https://a.test", "https://a.test/page", "https://a.test/page.html", "https://a.test.zip", "https://a.test/a.pdf\nhttps://a.test/b.pdf", "ftp://a.test/a.zip", "a.pdf", "see https://a.test/a.pdf"] {
            assert_eq!(src(Dropped { text: Some(page.into()), ..Default::default() }), None, "{page}");
        }
        assert_eq!(html_decode("a &amp; b &lt;&gt;&quot;&apos;&#233;&#xE9; &nope; & &#xZZ; &#1114112;"), "a & b <>\"'éé &nope; & &#xZZ; &#1114112;");
    }

    #[test]
    fn inline_pictures_and_names_from_the_server() {
        let _ = crate::test_dir("shelf-transfer-inline");
        assert_eq!(base64_decode("aGVsbG8gd29ybGQ=").as_deref(), Some(&b"hello world"[..]));
        assert_eq!(base64_decode("aGVs\r\nbG8").as_deref(), Some(&b"hello"[..]));
        assert_eq!((base64_decode("").as_deref(), base64_decode("a*b")), (Some(&b""[..]), None));
        let cancel = crate::new_cancel();
        let got = download(&WebSource { url: "data:image/JPEG;base64,/9j/4AAQ".into(), name: None }, &cancel).unwrap();
        assert!(got.ends_with(".jpg") && is_owned(&got) && fs::read(&got).unwrap() == [0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10]);
        assert_eq!(download(&WebSource { url: "data:image/png,rawdata".into(), name: None }, &cancel), None);
        assert_eq!(download(&WebSource { url: "data:image/png;base64,***".into(), name: None }, &cancel), None);
        assert_eq!(download(&WebSource { url: "file:///C:/Windows/win.ini".into(), name: None }, &cancel), None, "only the web");
        assert!(!fs::read_dir(folder()).unwrap().flatten().any(|e| e.file_name().to_string_lossy().ends_with(".part")), "nothing half-made is left");

        assert_eq!(disposition_name("attachment; filename=\"a b.pdf\"").as_deref(), Some("a b.pdf"));
        assert_eq!(disposition_name("attachment; filename=plain.txt; size=3").as_deref(), Some("plain.txt"));
        assert_eq!(disposition_name("attachment; filename=\"fallback.txt\"; filename*=UTF-8''%C3%A9t%C3%A9%20.txt").as_deref(), Some("été .txt"));
        assert_eq!((disposition_name("inline"), disposition_name("attachment; filename=\"\"")), (None, None));
        assert_eq!((ext_for("IMAGE/PNG; charset=x"), ext_for("text/html"), ext_for("")), (Some(".png"), None, None));
    }

    #[test]
    fn pictures_out_as_png_and_dib() {
        let p = picture();
        let png_bytes = png(&p).unwrap();
        assert_eq!(&png_bytes[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        assert_eq!(&png_bytes[16..26], &[0, 0, 0, 3, 0, 0, 0, 2, 8, 6]);
        // unpacked again and the row filter undone: the same pixels, as red green blue alpha
        let idat_len = u32::from_be_bytes([png_bytes[33], png_bytes[34], png_bytes[35], png_bytes[36]]) as usize;
        assert_eq!(&png_bytes[37..41], b"IDAT");
        let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&png_bytes[41..41 + idat_len]).unwrap();
        let mut rgba = Vec::new();
        for row in raw.chunks_exact(13) {
            assert_eq!(row[0], 1);
            let mut left = [0u8; 4];
            for px in row[1..].chunks_exact(4) {
                for k in 0..4 {
                    left[k] = left[k].wrapping_add(px[k]);
                }
                rgba.extend_from_slice(&left);
            }
        }
        assert_eq!(rgba, [0, 0, 255, 255, 0, 255, 0, 255, 255, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 128, 0, 0, 0, 0]);
        assert_eq!(crate::hash::crc32(0, &png_bytes[29 + 8..41 + idat_len]).to_be_bytes(), png_bytes[41 + idat_len..45 + idat_len]);

        let d = dib(&p).unwrap();
        assert_eq!(d.len(), 40 + 24);
        assert_eq!((&d[..4], &d[4..8], &d[8..12], &d[12..16], &d[20..24]), (&[40, 0, 0, 0][..], &[3, 0, 0, 0][..], &[2, 0, 0, 0][..], &[1, 0, 32, 0][..], &[24, 0, 0, 0][..]));
        assert_eq!((&d[40..52], &d[52..64]), (&p.bgra[12..24], &p.bgra[..12]), "bottom row first");
        let bad = Picture { bgra: vec![0; 5], width: 3, height: 2 };
        assert_eq!((png(&bad), dib(&bad), png(&Picture::default())), (None, None, None));
    }

    #[test]
    fn a_drag_out_adapts_to_the_app() {
        use DragFormat::*;
        assert_eq!(drag_formats(false, false, true), [Text]);
        assert_eq!(drag_formats(true, true, true), [Bitmap, Dib, Png]);
        assert_eq!(drag_formats(true, true, false), [FileDrop, Bitmap, Png]);
        assert_eq!((drag_formats(true, false, true), drag_formats(true, false, false)), (&[FileDrop][..], &[FileDrop][..]));
        for editor in ["EXCEL.EXE", "C:\\Program Files\\Microsoft Office\\root\\Office16\\WINWORD.EXE", "mspaint.exe", "soffice.bin", "Figma.exe", "et"] {
            assert!(is_editor(editor), "{editor}");
        }
        for other in ["explorer.exe", "chrome.exe", "excel2.exe", "", ".exe", "notexcel.exe", "été.exe"] {
            assert!(!is_editor(other), "{other}");
        }
        assert!(is_image("C:\\a\\b.JPG") && is_image("x.webp") && !is_image("x.pdf") && !is_image("png"));
        let d = drop_files("C:\\é.txt");
        assert_eq!((d.len(), d[0], d[16], &d[20..24], &d[d.len() - 4..]), (20 + 9 * 2 + 2, 20, 1, &[b'C', 0, b':', 0][..], &[0, 0, 0, 0][..]));
    }

    // ── below: Windows itself and the network (`-- --include-ignored`) ──

    #[test]
    #[ignore]
    fn live_picture_through_windows_and_the_clipboard() {
        let dir = crate::test_dir("shelf-transfer-live");
        let file = dir.join("pic é.png");
        fs::write(&file, png(&picture()).unwrap()).unwrap();
        let started = std::time::Instant::now();
        assert_eq!(load_image(&file), Some(picture()), "Windows reads back the PNG made here, pixel for pixel");
        println!("decode: {} ms", started.elapsed().as_millis());
        assert_eq!(load_image(&dir.join("missing.png")), None);
        fs::write(dir.join("not.png"), b"nope").unwrap();
        assert_eq!(load_image(&dir.join("not.png")), None);
        let _ = over_editor();
        println!("over an editor right now: asked without trouble");
    }

    #[test]
    #[ignore]
    fn live_web_file_is_fetched_and_named() {
        let _ = crate::test_dir("shelf-transfer-web");
        let cancel = crate::new_cancel();
        let started = std::time::Instant::now();
        let got = download(&WebSource { url: "https://httpbin.org/image/png".into(), name: None }, &cancel).expect("fetched");
        println!("fetch: {} ms, {} bytes", started.elapsed().as_millis(), fs::metadata(&got).unwrap().len());
        assert!(got.ends_with("png.png") && fs::read(&got).unwrap().starts_with(b"\x89PNG") && is_owned(&got));
        assert_eq!(download(&WebSource { url: "https://httpbin.org/status/404".into(), name: None }, &cancel), None);
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(download(&WebSource { url: "https://httpbin.org/image/png".into(), name: Some("x.png".into()) }, &cancel), None);
        assert!(!fs::read_dir(folder()).unwrap().flatten().any(|e| e.file_name().to_string_lossy().ends_with(".part")));
    }
}
