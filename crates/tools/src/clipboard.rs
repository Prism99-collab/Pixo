//! Clipboard history (Clipboard & Files page): the texts and pictures you copied, newest first.
//!  • kept across restarts (`clipboard.json`, pictures as PNGs in the `clips` folder next to it; Pixo 2's format);
//!  • pin an item and it stays, through Clear and through the limit;
//!  • an item can be put on the clipboard again;
//!  • what password managers mark as secret is never read, and a lone key or token is never kept.
//!
//! One thread owns it all: it sits parked in a message loop behind a message-only window, Windows wakes it when
//! the clipboard changes (`AddClipboardFormatListener`), and it also does the delayed saves. Nothing polls.
//! Clipboard contents and file names are never logged.

use crate::hash::{hex, Sha256};
use crate::lock;
use crate::notes::{iso, load_list};
use pixo_core::settings::Settings;
use pixo_core::{log_err, store, time, Wake};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::HashSet;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use windows::core::{w, PCWSTR};
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapDecoder, BitmapEncoder, BitmapInterpolationMode, BitmapPixelFormat, BitmapTransform, ColorManagementMode, ExifOrientationMode};
use windows::Storage::Streams::{DataReader, DataWriter, InMemoryRandomAccessStream};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::*;

/// Pictures kept (pinned ones aside).
pub const KEEP_IMAGES: usize = 12;
/// A kept text's longest length, in characters.
pub const TEXT_MAX: usize = 4000;
/// A picture wider than this is kept scaled down to it.
pub const IMAGE_MAX_WIDTH: u32 = 2560;

const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;
const WM_SAVE_SOON: u32 = WM_APP + 1;
const WM_COPY_AGAIN: u32 = WM_APP + 2;
const SAVE_DELAY_MS: u32 = 800;

// ───────────────────────────── what the screens see ─────────────────────────────

/// Settings → Pages → Clipboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClipOptions {
    /// Off: nothing new is kept (what's there stays; "Copied" is still reported).
    pub history_on: bool,
    /// Texts kept (1 to 1000; pinned ones always stay).
    pub keep_texts: i32,
}

impl Default for ClipOptions {
    fn default() -> Self {
        ClipOptions { history_on: true, keep_texts: 40 }
    }
}

impl ClipOptions {
    pub fn from_settings(s: &Settings) -> ClipOptions {
        ClipOptions { history_on: s.clip_history_on, keep_texts: s.clip_keep_texts }
    }
}

/// One kept copy: a text, or a picture (the PNG's full path).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Clip {
    /// Stays the same for as long as Pixo runs.
    pub id: u64,
    pub text: Option<String>,
    pub image: Option<PathBuf>,
    /// Unix seconds.
    pub at: i64,
    pub pinned: bool,
    pub favorite: bool,
    pub collection: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CopiedKind {
    #[default]
    Text,
    Image,
    /// How many files.
    Files(usize),
}

/// The last thing copied anywhere on the PC (for the "Copied" nod), kept or not.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Copied {
    pub kind: CopiedKind,
    /// A text's first words on one line (at most 80 characters); empty for pictures and files.
    pub preview: String,
    /// Goes up with every copy: a new number means a new copy.
    pub count: u64,
    /// `pixo_core::time::tick_ms()` when it happened.
    pub tick: u64,
}

#[derive(Clone, Debug, Default)]
pub struct ClipSnapshot {
    /// Pinned ones first (in the order they stand), then the rest, newest first.
    pub clips: Vec<Clip>,
    /// clipboard.json was there but couldn't be read: nothing is saved over it this session.
    pub unreadable: bool,
    pub last_copy: Option<Copied>,
    /// Id of the clip that last arrived or moved to the top (to glow as it lands).
    pub fresh: Option<u64>,
}

/// How long ago, for a row's right side ("now", "4 min", "2 h", "Yesterday", or a date the screen words).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Age {
    Now,
    Minutes(i64),
    Hours(i64),
    Yesterday,
    /// Older: show the day (unix seconds).
    Date(i64),
}

/// Instant.
pub fn age(at: i64, now: i64) -> Age {
    let d = now - at;
    let day = |t: i64| {
        let l = time::local_from_unix(t);
        (l.year, l.month, l.day)
    };
    if d < 60 {
        Age::Now
    } else if d < 3600 {
        Age::Minutes(d / 60)
    } else if day(at) == day(now) {
        Age::Hours(d / 3600)
    } else if day(at) == day(now - 86400) {
        Age::Yesterday
    } else {
        Age::Date(at)
    }
}

/// Instant.
pub fn is_link(text: &str) -> bool {
    let b = text.as_bytes();
    (b.len() >= 7 && b[..7].eq_ignore_ascii_case(b"http://")) || (b.len() >= 8 && b[..8].eq_ignore_ascii_case(b"https://"))
}

/// A copied text in one readable line: a link shows its site and path, anything else its words. Instant.
pub fn nice_text(text: &str) -> String {
    let line = text.split(['\r', '\n', '\t']).filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ").trim().to_string();
    if is_link(&line) && !line.contains(' ') {
        let after = &line[line.find("://").map_or(0, |i| i + 3)..];
        let (authority, rest) = after.split_at(after.find(['/', '?', '#']).unwrap_or(after.len()));
        let host = authority.rsplit('@').next().unwrap_or(authority);
        let host = host.split(':').next().unwrap_or(host).to_lowercase().replace("www.", "");
        let path = rest.split(['?', '#']).next().unwrap_or("");
        if !host.is_empty() {
            return if path.len() > 1 { format!("{host}{path}") } else { host };
        }
    }
    line
}

/// "upper", "lower", "title" or "sentence" case (anything else: the text as it is). Instant.
pub fn transform_text(text: &str, op: &str) -> String {
    let capitalise = |lower: String, starts: &dyn Fn(Option<char>, &str) -> bool| -> String {
        let mut out = String::with_capacity(lower.len());
        let mut prev = None;
        for (i, c) in lower.char_indices() {
            if c.is_lowercase() && starts(prev, &lower[..i]) {
                out.extend(c.to_uppercase());
            } else {
                out.push(c);
            }
            prev = Some(c);
        }
        out
    };
    match op {
        "upper" => text.to_uppercase(),
        "lower" => text.to_lowercase(),
        // a word's first letter (an apostrophe doesn't start a new word: "don't")
        "title" => capitalise(text.to_lowercase(), &|prev, _| !prev.is_some_and(|p| p.is_alphanumeric() || p == '\'' || p == '’')),
        // the first letter of the text and of what follows ". ", "! " or "? "
        "sentence" => capitalise(text.to_lowercase(), &|_, before| {
            let t = before.trim_end();
            t.is_empty() || (t.len() < before.len() && t.ends_with(['.', '!', '?']))
        }),
        _ => text.to_string(),
    }
}

// ───────────────────────────── privacy ─────────────────────────────

/// A key, a token or a private key copied on its own: never kept in the history or shown. Instant.
pub fn looks_like_secret(s: &str) -> bool {
    let t = s.trim();
    let len = t.chars().count();
    if !(16..=4000).contains(&len) {
        return false;
    }
    if t.contains("PRIVATE KEY-----") {
        return true;
    }
    let bearer = t.len() >= 7 && t.is_char_boundary(7) && t[..7].eq_ignore_ascii_case("Bearer ");
    if len > 300 || (t.contains(' ') && !bearer) {
        return false;
    }
    let token = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    let word = |c: char| c.is_alphanumeric() || c == '_';
    // how many characters right after byte `at` are of the given kind
    let run = |at: usize, kind: &dyn Fn(char) -> bool| t[at..].chars().take_while(|c| kind(*c)).count();
    let starts_word = |at: usize| !t[..at].chars().next_back().is_some_and(word);
    let each = |needle: &str, hit: &dyn Fn(usize, usize) -> bool| t.match_indices(needle).any(|(at, m)| hit(at, at + m.len()));

    ["gsk_", "sk-or-", "sk-proj-", "sk-ant-", "ghp_", "gho_", "github_pat_", "xoxa-", "xoxb-", "xoxp-", "xoxr-", "glpat-"].iter().any(|p| each(p, &|_, end| run(end, &token) >= 16))
        || each("AIza", &|_, end| run(end, &token) >= 30)
        || each("AKIA", &|at, end| starts_word(at) && run(end, &|c| c.is_ascii_digit() || c.is_ascii_uppercase()) == 16 && run(end, &word) == 16)
        || each("eyJ", &|at, end| {
            // a signed web token: three runs with dots between, the second starting like the first
            let first = run(end, &token);
            let second_at = end + first;
            starts_word(at) && first >= 10 && t[second_at..].starts_with(".eyJ") && {
                let second = run(second_at + 4, &token);
                second >= 10 && t[second_at + 4 + second..].starts_with('.')
            }
        })
        || each("sk-", &|at, end| starts_word(at) && run(end, &|c| c.is_ascii_alphanumeric()) >= 32)
}

/// Whether what's on the clipboard is marked "not for clipboard tools". `can_include`: the
/// "CanIncludeInClipboardHistory" mark: `None` when absent, `Some(None)` when there but unreadable, else its value.
fn marked_private(has_exclude: bool, has_ignore: bool, can_include: Option<Option<u32>>) -> bool {
    // (a mark that's there but can't be read counts as "no": better to miss a copy than to keep a secret)
    has_exclude || has_ignore || matches!(can_include, Some(None | Some(0)))
}

// ───────────────────────────── the list ─────────────────────────────

/// clipboard.json's shape, as Pixo 2 wrote it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct Entry {
    text: Option<String>,
    /// A file name in the clips folder.
    image: Option<String>,
    #[serde(with = "iso")]
    at: i64,
    pinned: bool,
    #[serde(skip_serializing_if="std::ops::Not::not")]
    favorite: bool,
    #[serde(skip_serializing_if="String::is_empty")]
    collection: String,
    /// A picture's fingerprint (its pixels, without transparency): the same picture copied again is the same entry.
    hash: Option<String>,
}

/// Two copies of the same text: the same entry, even if one app ended lines differently or left spaces at a line's end.
fn clip_key(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n").replace('\u{A0}', " ").split('\n').map(str::trim_end).collect::<Vec<_>>().join("\n")
}

fn pixel_hash(width: u32, height: u32, bgra: &[u8]) -> String {
    let mut sha = Sha256::default();
    let mut block = Vec::with_capacity(64 * 1024);
    for chunk in bgra.chunks(64 * 1024) {
        block.clear();
        block.extend_from_slice(chunk);
        // the clipboard often drops transparency: it doesn't count
        block.iter_mut().skip(3).step_by(4).for_each(|a| *a = 0);
        sha.update(&block);
    }
    format!("{width}x{height}:{}", hex(&sha.finish()))
}

/// A fingerprint made by this version (Pixo 2's were made another way: those pictures are fingerprinted again).
fn own_hash(hash: &str) -> bool {
    hash.split_once(':').is_some_and(|(size, sum)| size.contains('x') && sum.len() == 64)
}

fn clips_dir() -> PathBuf {
    pixo_core::paths::data("clips")
}

/// Where an entry's picture is. A bare name is a file of the clips folder; a full path (saved by an older version)
/// is followed into Pixo 3's folder when the import copied it. Anything else (a name with folders in it) is refused.
fn image_path(name: &str) -> Option<PathBuf> {
    if Path::new(name).is_absolute() {
        Some(crate::remap_legacy(name))
    } else if !name.is_empty() && !name.contains(['/', '\\', ':']) && name != ".." && name != "." {
        Some(clips_dir().join(name))
    } else {
        None
    }
}

#[derive(Default)]
struct Store {
    clips: Vec<(u64, Entry)>,
    next_id: u64,
    keep_texts: usize,
    fresh: Option<u64>,
}

impl Store {
    fn push_front(&mut self, entry: Entry) -> u64 {
        self.next_id += 1;
        self.clips.insert(0, (self.next_id, entry));
        self.fresh = Some(self.next_id);
        self.trim();
        self.next_id
    }

    /// What the file held: entries with nothing to show are dropped, a text saved twice is kept once.
    fn load(&mut self, entries: Vec<Entry>, exists: &dyn Fn(&Path) -> bool) {
        let mut seen = HashSet::new();
        for e in entries {
            let keep = match (&e.text, &e.image) {
                (Some(t), _) if !t.is_empty() => seen.insert(clip_key(t)),
                (_, Some(name)) => image_path(name).is_some_and(|p| exists(&p)),
                _ => false,
            };
            if keep {
                self.next_id += 1;
                self.clips.push((self.next_id, e));
            }
        }
    }

    fn add_text(&mut self, text: &str, now: i64) -> bool {
        let text = text.trim();
        if text.is_empty() {
            return false;
        }
        let text: String = text.chars().take(TEXT_MAX).collect();
        let key = clip_key(&text);
        let same = self.clips.iter().position(|(_, c)| c.text.as_ref().is_some_and(|t| *t == text || clip_key(t) == key));
        let previous = same.map(|i| self.clips.remove(i).1).unwrap_or_default();
        self.push_front(Entry { text: Some(text), at: now, ..previous });
        true
    }

    /// The same picture again: it just moves to the top. False: not known.
    fn bump_hash(&mut self, hash: &str, now: i64) -> bool {
        match self.clips.iter().find(|(_, c)| c.hash.as_deref() == Some(hash)).map(|(id, _)| *id) {
            Some(id) => self.bump(id, now),
            None => false,
        }
    }

    /// Copied again: to the top with the new time (a pinned one keeps its place).
    fn bump(&mut self, id: u64, now: i64) -> bool {
        let Some(i) = self.clips.iter().position(|(cid, _)| *cid == id) else { return false };
        self.clips[i].1.at = now;
        if !self.clips[i].1.pinned {
            let item = self.clips.remove(i);
            self.clips.insert(0, item);
        }
        self.fresh = Some(id);
        true
    }

    /// The newest texts and pictures stay, pinned ones always.
    fn trim(&mut self) {
        let (mut texts, mut images) = (0, 0);
        let (keep_texts, fresh) = (self.keep_texts.clamp(1, 1000), self.fresh);
        self.clips.retain(|(_, c)| {
            if c.pinned {
                return true;
            }
            let count = if c.image.is_some() { &mut images } else { &mut texts };
            *count += 1;
            *count <= if c.image.is_some() { KEEP_IMAGES } else { keep_texts }
        });
        if !self.clips.iter().any(|(id, _)| Some(*id) == fresh) {
            self.fresh = None;
        }
    }

    fn set_pinned(&mut self, id: u64, pinned: Option<bool>) -> Option<bool> {
        let c = &mut self.clips.iter_mut().find(|(cid, _)| *cid == id)?.1;
        c.pinned = pinned.unwrap_or(!c.pinned);
        if !c.pinned { c.favorite = false; c.collection.clear(); }
        Some(c.pinned)
    }

    fn remove(&mut self, id: u64) -> bool {
        let before = self.clips.len();
        self.clips.retain(|(cid, _)| *cid != id);
        self.clips.len() != before
    }

    /// Everything but the pinned ones goes; how many went.
    fn clear(&mut self) -> usize {
        let before = self.clips.len();
        self.clips.retain(|(_, c)| c.pinned);
        before - self.clips.len()
    }

    /// Pictures fingerprinted after loading: one that turns out to be there twice is kept once (pinned ones stay).
    fn set_hashes(&mut self, hashes: Vec<(u64, String)>) {
        for (id, hash) in hashes {
            if let Some((_, c)) = self.clips.iter_mut().find(|(cid, _)| *cid == id) {
                c.hash = Some(hash);
            }
        }
        let mut seen = HashSet::new();
        self.clips.retain(|(_, c)| c.pinned || c.hash.as_ref().is_none_or(|h| seen.insert(h.clone())));
    }

    fn view(&self) -> Vec<Clip> {
        let clip = |(id, c): &(u64, Entry)| Clip { id: *id, text: c.text.clone(), image: c.image.as_deref().and_then(image_path), at: c.at, pinned: c.pinned, favorite:c.favorite, collection:c.collection.clone() };
        self.clips.iter().filter(|(_, c)| c.pinned).chain(self.clips.iter().filter(|(_, c)| !c.pinned)).map(clip).collect()
    }
}

// ───────────────────────────── pictures ─────────────────────────────

/// The pixels of a clipboard picture (a packed DIB: header, colour table, rows bottom-up), as top-down BGRA with
/// no transparency. `None`: a kind that isn't read (compressed, or 16 colours and fewer), or a buffer that's short.
fn dib_to_bgra(dib: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let u32_at = |at: usize| dib.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let header = u32_at(0)? as usize;
    if header < 40 {
        return None;
    }
    let (w, h_raw) = (u32_at(4)? as i32, u32_at(8)? as i32);
    let bits = u16::from_le_bytes([*dib.get(14)?, *dib.get(15)?]);
    let compression = u32_at(16)?;
    let (width, height) = (usize::try_from(w).ok()?, h_raw.unsigned_abs() as usize);
    if width == 0 || height == 0 || width.checked_mul(height)? > 64 * 1024 * 1024 {
        return None;
    }
    // shortcut: 8, 24 and 32 bits a pixel are read (what apps put there today); add 1/4/16-bit if one turns up
    let masks = match (bits, compression) {
        (32, 3) => {
            let at = if header >= 52 { 40 } else { header };
            Some([u32_at(at)?, u32_at(at + 4)?, u32_at(at + 8)?])
        }
        (8 | 24 | 32, 0) => None,
        _ => return None,
    };
    let colours = if bits == 8 {
        match u32_at(32)? {
            0 => 256,
            n => n.min(256) as usize,
        }
    } else {
        u32_at(32)? as usize
    };
    let pixels = header + if compression == 3 && header == 40 { 12 } else { 0 } + colours.checked_mul(4)?;
    let stride = (width * usize::from(bits)).div_ceil(32) * 4;
    let data = dib.get(pixels..pixels.checked_add(stride.checked_mul(height)?)?)?;
    let palette = dib.get(header..header + colours * 4)?;
    let mut out = vec![255u8; width * height * 4];
    for y in 0..height {
        let row = &data[(if h_raw < 0 { y } else { height - 1 - y }) * stride..][..stride];
        let line = &mut out[y * width * 4..(y + 1) * width * 4];
        for (x, px) in line.chunks_exact_mut(4).enumerate() {
            match (bits, masks) {
                (8, _) => px[..3].copy_from_slice(palette.get(usize::from(row[x]) * 4..usize::from(row[x]) * 4 + 3).unwrap_or(&[0, 0, 0])),
                (24, _) => px[..3].copy_from_slice(&row[x * 3..x * 3 + 3]),
                (_, None) => px[..3].copy_from_slice(&row[x * 4..x * 4 + 3]),
                (_, Some([r, g, b])) => {
                    let v = u32::from_le_bytes([row[x * 4], row[x * 4 + 1], row[x * 4 + 2], row[x * 4 + 3]]);
                    let part = |mask: u32| if mask == 0 { 0 } else { ((v & mask) >> mask.trailing_zeros()) as u8 };
                    px[..3].copy_from_slice(&[part(b), part(g), part(r)]);
                }
            }
        }
    }
    Some((width as u32, height as u32, out))
}

/// BGRA pixels as a packed 32-bit DIB (what `CF_DIB` holds).
fn bgra_to_dib(width: u32, height: u32, bgra: &[u8]) -> Vec<u8> {
    let mut dib = Vec::with_capacity(40 + bgra.len());
    dib.extend_from_slice(&40u32.to_le_bytes());
    dib.extend_from_slice(&(width as i32).to_le_bytes());
    dib.extend_from_slice(&(height as i32).to_le_bytes());
    dib.extend_from_slice(&[1, 0, 32, 0]);
    dib.extend_from_slice(&[0; 4]);
    dib.extend_from_slice(&(bgra.len() as u32).to_le_bytes());
    dib.extend_from_slice(&[0; 16]);
    for row in bgra.chunks_exact(width as usize * 4).rev() {
        dib.extend_from_slice(row);
    }
    dib
}

/// A PNG of these pixels (no transparency), scaled down smoothly when wider than `max_width`. Blocks (encoding).
fn png_encode(width: u32, height: u32, bgra: &[u8], max_width: u32) -> windows::core::Result<Vec<u8>> {
    let stream = InMemoryRandomAccessStream::new()?;
    let enc = BitmapEncoder::CreateAsync(BitmapEncoder::PngEncoderId()?, &stream)?.get()?;
    enc.SetPixelData(BitmapPixelFormat::Bgra8, BitmapAlphaMode::Ignore, width, height, 96.0, 96.0, bgra)?;
    if width > max_width {
        let t = enc.BitmapTransform()?;
        t.SetScaledWidth(max_width)?;
        t.SetScaledHeight(((f64::from(height) * f64::from(max_width) / f64::from(width)).round() as u32).max(1))?;
        t.SetInterpolationMode(BitmapInterpolationMode::Fant)?;
    }
    enc.FlushAsync()?.get()?;
    let size = stream.Size()? as u32;
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
    reader.LoadAsync(size)?.get()?;
    let mut bytes = vec![0u8; size as usize];
    reader.ReadBytes(&mut bytes)?;
    Ok(bytes)
}

/// A picture file's pixels as BGRA. Blocks (decoding).
fn image_pixels(bytes: &[u8]) -> windows::core::Result<(u32, u32, Vec<u8>)> {
    let stream = InMemoryRandomAccessStream::new()?;
    let writer = DataWriter::CreateDataWriter(&stream.GetOutputStreamAt(0)?)?;
    writer.WriteBytes(bytes)?;
    writer.StoreAsync()?.get()?;
    writer.FlushAsync()?.get()?;
    let dec = BitmapDecoder::CreateAsync(&stream)?.get()?;
    let data = dec.GetPixelDataTransformedAsync(BitmapPixelFormat::Bgra8, BitmapAlphaMode::Straight, &BitmapTransform::new()?, ExifOrientationMode::IgnoreExifOrientation, ColorManagementMode::DoNotColorManage)?.get()?;
    Ok((dec.PixelWidth()?, dec.PixelHeight()?, data.DetachPixelData()?.to_vec()))
}

// ───────────────────────────── the clipboard itself ─────────────────────────────

/// The clipboard, open; closed when dropped. Another app may hold it for a moment: tried a few times.
struct Open;

impl Open {
    fn new(owner: Option<HWND>) -> Option<Open> {
        for attempt in 0..5 {
            if unsafe { OpenClipboard(owner) }.is_ok() {
                return Some(Open);
            }
            if attempt < 4 {
                std::thread::sleep(std::time::Duration::from_millis(30));
            }
        }
        None
    }

    fn has(&self, format: u32) -> bool {
        format != 0 && unsafe { IsClipboardFormatAvailable(format) }.is_ok()
    }

    /// The bytes of one format (at most `max`).
    fn bytes(&self, format: u32, max: usize) -> Option<Vec<u8>> {
        self.with_bytes(format, max, |data| Some(data.to_vec()))
    }

    // The borrowed clipboard view cannot escape the lock, even on a decode error.
    fn with_bytes<T>(&self, format: u32, max: usize, read: impl FnOnce(&[u8]) -> Option<T>) -> Option<T> {
        struct Unlock(HGLOBAL);
        impl Drop for Unlock {
            fn drop(&mut self) { unsafe { let _ = GlobalUnlock(self.0); } }
        }
        unsafe {
            let handle = HGLOBAL(GetClipboardData(format).ok()?.0);
            let size = GlobalSize(handle);
            let p = GlobalLock(handle) as *const u8;
            if p.is_null() {
                return None;
            }
            let _guard = Unlock(handle);
            read(std::slice::from_raw_parts(p, size.min(max)))
        }
    }

    /// Replaces what's on the clipboard with these formats.
    fn put(&self, items: &[(u32, &[u8])]) -> bool {
        unsafe {
            if EmptyClipboard().is_err() {
                return false;
            }
            let mut all = true;
            for (format, data) in items {
                let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, data.len().max(1)) else { return false };
                let p = GlobalLock(mem) as *mut u8;
                if p.is_null() {
                    let _ = GlobalFree(Some(mem));
                    return false;
                }
                std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
                let _ = GlobalUnlock(mem);
                // (once given to the clipboard the memory is Windows'; ours to free only when it's refused)
                if *format == 0 || SetClipboardData(*format, Some(HANDLE(mem.0))).is_err() {
                    let _ = GlobalFree(Some(mem));
                    all = false;
                }
            }
            all
        }
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

fn format(name: PCWSTR) -> u32 {
    unsafe { RegisterClipboardFormatW(name) }
}

fn utf16_bytes(text: &str) -> Vec<u8> {
    text.encode_utf16().chain(Some(0)).flat_map(u16::to_le_bytes).collect()
}

fn text_from(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).take_while(|u| *u != 0).collect();
    String::from_utf16_lossy(&units)
}

/// The text on the clipboard right now, if any. Returns within milliseconds (up to ~150 ms while another app
/// holds the clipboard).
pub fn read_text() -> Option<String> {
    let open = Open::new(None)?;
    open.has(CF_UNICODETEXT).then(|| open.bytes(CF_UNICODETEXT, 64 * 1024 * 1024)).flatten().map(|b| text_from(&b))
}

// Check the privacy marks while holding the clipboard open. The data
// checked must be the same data we read.
fn may_read(open: &Open) -> bool {
    let include = format(w!("CanIncludeInClipboardHistory"));
    let can_include = open.has(include).then(|| open.bytes(include, 4).filter(|b| b.len() >= 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])));
    !marked_private(open.has(format(w!("ExcludeClipboardContentFromMonitorProcessing"))), open.has(format(w!("Clipboard Viewer Ignore"))), can_include)
}

/// The clipboard's text for something that reads it on the user's behalf (the AI): `None` when there's none, when
/// a password manager marked it private, or when it's a lone key or token.
pub fn shareable_text() -> Option<String> {
    let open = Open::new(None)?;
    if !may_read(&open) { return None; }
    let text = text_from(&open.bytes(CF_UNICODETEXT, 1024 * 1024)?);
    (!looks_like_secret(&text)).then_some(text)
}

/// Blocking. Automatic link suggestions only need a short, complete string.
/// Never interpret the prefix of a large selection as a download URL.
pub fn copied_link_text() -> Option<String> {
    let open = Open::new(None)?;
    if !open.has(CF_UNICODETEXT) || !may_read(&open) { return None; }
    open.with_bytes(CF_UNICODETEXT, 2 * (2000 + 1), link_text)
}

fn link_text(bytes: &[u8]) -> Option<String> {
    let end = bytes.chunks_exact(2).position(|unit| unit == [0, 0])?;
    let text = text_from(&bytes[..2 * end]);
    (text.len() <= 2000 && !looks_like_secret(&text)).then_some(text)
}

/// Inspect formats only. Text paste keeps precedence in a mixed clipboard.
pub fn has_pasted_image() -> bool {
    Open::new(None).is_some_and(|open| !open.has(CF_UNICODETEXT) && open.has(CF_DIB))
}

/// Read a user-requested image without adding it to clipboard history.
pub fn pasted_image() -> Option<crate::shelf_transfer::Picture> {
    let open = Open::new(None)?;
    if open.has(CF_UNICODETEXT) || !open.has(CF_DIB) { return None; }
    let (width, height, bgra) = open.with_bytes(CF_DIB, 128 * 1024 * 1024, dib_to_bgra)?;
    Some(crate::shelf_transfer::Picture {width, height, bgra})
}

/// In-memory encoding for a multimodal prompt. Limit the long edge, including portrait images.
pub fn chat_picture(p: &crate::shelf_transfer::Picture) -> Option<Vec<u8>> {
    let longest = p.width.max(p.height);
    if p.width == 0 || p.height == 0 || u64::from(p.width)*u64::from(p.height) != (p.bgra.len()/4) as u64 { return None; }
    let width = if longest <= 1280 { p.width } else {
        (u64::from(p.width)*1280/u64::from(longest)).max(1) as u32
    };
    let initialized = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
    let encoded = png_encode(p.width, p.height, &p.bgra, width).ok();
    if initialized { unsafe { windows::Win32::System::WinRT::RoUninitialize() } }
    encoded
}

enum Read {
    ImageNotice,
    Text(String),
    Image(u32, u32, Vec<u8>),
    Files(usize),
}

/// What was just copied; `None` for nothing readable, something marked private, or a lone key or token.
fn read_clipboard(owner: HWND, history: bool) -> Option<Read> {
    let open = Open::new(Some(owner))?;
    if !may_read(&open) { return None; }
    if open.has(CF_UNICODETEXT) {
        // (its first 20,000 characters: an app like Excel only makes the data when asked, and it can be huge)
        let text = text_from(&open.bytes(CF_UNICODETEXT, 40_000)?);
        (!looks_like_secret(&text)).then_some(Read::Text(text))
    } else if open.has(CF_DIB) {
        if !history { return Some(Read::ImageNotice); }
        let (w, h, px) = open.with_bytes(CF_DIB, 512 * 1024 * 1024, dib_to_bgra)?;
        Some(Read::Image(w, h, px))
    } else if open.has(CF_HDROP) {
        // (how many, never which)
        let drop = unsafe { GetClipboardData(CF_HDROP) }.ok()?;
        Some(Read::Files(unsafe { DragQueryFileW(HDROP(drop.0), u32::MAX, None) } as usize))
    } else {
        None
    }
}

// ───────────────────────────── the service ─────────────────────────────

struct State {
    store: Store,
    options: ClipOptions,
    unreadable: bool,
    /// The next save keeps no old copy beside it (Clear).
    forgetting: bool,
    dirty: bool,
    /// Our own copies aren't history: until this tick, and the clipboard version we wrote ourselves.
    ignore_until: u64,
    own_seq: u32,
    last_copy: Option<Copied>,
    copies: u64,
    shared: Arc<ClipSnapshot>,
}

impl State {
    fn rebuild(&mut self) {
        self.shared = Arc::new(ClipSnapshot { clips: self.store.view(), unreadable: self.unreadable, last_copy: self.last_copy.clone(), fresh: self.store.fresh });
    }
}

struct Inner {
    state: Mutex<State>,
    /// Held while a picture is written and joins the list, and while the list is saved and leftovers are removed.
    io: Mutex<()>,
    hwnd: AtomicIsize,
    wake: Wake,
}

pub struct ClipboardHistory {
    inner: Arc<Inner>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

thread_local! {
    static LISTENER: RefCell<Option<Arc<Inner>>> = const { RefCell::new(None) };
}

impl ClipboardHistory {
    /// Reads clipboard.json and starts listening. BLOCKS for the read only (milliseconds); the listening thread
    /// then sits parked until Windows says the clipboard changed.
    pub fn start(wake: Wake, options: ClipOptions) -> ClipboardHistory {
        let (entries, unreadable) = load_list::<Entry>("clipboard.json");
        let mut store = Store { keep_texts: options.keep_texts.clamp(1, 1000) as usize, ..Default::default() };
        store.load(entries, &|p| p.is_file());
        let mut state = State { store, options, unreadable, forgetting: false, dirty: false, ignore_until: 0, own_seq: 0, last_copy: None, copies: 0, shared: Arc::default() };
        state.rebuild();
        let inner = Arc::new(Inner { state: Mutex::new(state), io: Mutex::new(()), hwnd: AtomicIsize::new(0), wake });
        let for_thread = inner.clone();
        let thread = std::thread::Builder::new().name("pixo clipboard".into()).spawn(move || for_thread.run()).map_err(|e| log_err!("clipboard: no listening thread ({e})")).ok();
        ClipboardHistory { inner, thread: Mutex::new(thread) }
    }

    /// Instant (a shared copy made when the list last changed).
    pub fn snapshot(&self) -> Arc<ClipSnapshot> {
        lock(&self.inner.state).shared.clone()
    }

    /// Settings changed. Instant.
    pub fn set_options(&self, options: ClipOptions) {
        let mut s = lock(&self.inner.state);
        s.options = options;
        s.store.keep_texts = options.keep_texts.clamp(1, 1000) as usize;
    }

    /// Pixo is about to copy something itself (a colour, a file's path): for this long, what lands on the clipboard
    /// isn't history and isn't reported. Instant.
    pub fn ignore_for(&self, ms: u64) {
        lock(&self.inner.state).ignore_until = time::tick_ms() + ms;
    }

    /// Saving to a collection explicitly pins the existing clip. Never duplicate
    /// clipboard contents into a second file or bypass the history setting.
    pub fn organize(&self, id:u64, favorite:bool, collection:&str) -> bool {
        let mut state=lock(&self.inner.state);
        let Some((_,clip))=state.store.clips.iter_mut().find(|(key,_)| *key==id) else { return false };
        if collection.chars().count()>24 || collection.chars().any(char::is_control){ return false; }
        clip.favorite=favorite;
        clip.collection=collection.trim().to_owned();
        clip.pinned=true;
        drop(state);
        self.inner.changed();
        true
    }

    /// Pins or unpins (`None`: the other way round); the new state. Instant.
    pub fn set_pinned(&self, id: u64, pinned: Option<bool>) -> Option<bool> {
        let done = lock(&self.inner.state).store.set_pinned(id, pinned);
        if done.is_some() {
            self.inner.changed();
        }
        done
    }

    /// Instant (its picture leaves the disk with the next save, within a second).
    pub fn remove(&self, id: u64) -> bool {
        let done = lock(&self.inner.state).store.remove(id);
        if done {
            self.inner.changed();
        }
        done
    }

    /// Everything but the pinned ones goes, the old copy of the file too; how many went. Instant.
    pub fn clear(&self) -> usize {
        let gone = {
            let mut s = lock(&self.inner.state);
            s.forgetting = true;
            s.store.clear()
        };
        store::delete_backup(&pixo_core::paths::data("clipboard.json"));
        self.inner.changed();
        gone
    }

    /// Puts a kept item on the clipboard again; it moves to the top (a pinned one keeps its place). Instant: the
    /// listening thread does it (a picture is read from its file there). False: not listening.
    pub fn copy_again(&self, id: u64) -> bool {
        self.inner.post(WM_COPY_AGAIN, id as usize)
    }

    /// Puts a text on the clipboard as Pixo's own copy (not history, not reported). Returns within milliseconds
    /// (up to ~150 ms while another app holds the clipboard).
    pub fn set_text(&self, text: &str) -> bool {
        self.inner.put_own(&[(CF_UNICODETEXT, &utf16_bytes(text))])
    }

    /// A password goes to the clipboard but not into any history, ours or Windows', nor to its cloud clipboard.
    /// Timing as `set_text`.
    pub fn copy_secret(&self, text: &str) -> bool {
        let zero = [0u8; 4];
        self.inner.put_own(&[
            (CF_UNICODETEXT, &utf16_bytes(text)),
            (format(w!("ExcludeClipboardContentFromMonitorProcessing")), &zero),
            (format(w!("CanIncludeInClipboardHistory")), &zero),
            (format(w!("CanUploadToCloudClipboard")), &zero),
        ])
    }

    /// Empties the clipboard (the history stays). Timing as `set_text`.
    pub fn clear_clipboard(&self) -> bool {
        self.inner.put_own(&[])
    }

    /// Writes the list now if it changed (Pixo closing). BLOCKS for the write (milliseconds).
    pub fn flush(&self) {
        self.inner.save();
    }

    /// Stops listening and writes what's unsaved. BLOCKS until the listening thread has ended (at once, unless it's
    /// in the middle of reading a big copy).
    pub fn stop(&self) {
        if let Some(thread) = lock(&self.thread).take() {
            self.inner.post(WM_CLOSE, 0);
            let _ = thread.join();
        }
        self.inner.save();
    }
}

impl Drop for ClipboardHistory {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Inner {
    fn window(&self) -> Option<HWND> {
        let raw = self.hwnd.load(Ordering::Acquire);
        (raw != 0).then_some(HWND(raw as *mut c_void))
    }

    fn post(&self, msg: u32, wparam: usize) -> bool {
        self.window().is_some_and(|h| unsafe { PostMessageW(Some(h), msg, WPARAM(wparam), LPARAM(0)) }.is_ok())
    }

    /// The list changed: the screens hear of it, and it's saved a moment later.
    fn changed(&self) {
        {
            let mut s = lock(&self.state);
            s.dirty = true;
            s.rebuild();
        }
        // (not listening yet, or no more: the thread saves when it starts and when it ends)
        self.post(WM_SAVE_SOON, 0);
        (self.wake)();
    }

    fn put_own(&self, items: &[(u32, &[u8])]) -> bool {
        // (the state is held across the write, so the listener can't judge this copy before it's known as ours)
        let mut s = lock(&self.state);
        let done = Open::new(self.window()).is_some_and(|open| open.put(items));
        s.own_seq = unsafe { GetClipboardSequenceNumber() };
        done
    }

    fn save(&self) {
        let _io = lock(&self.io);
        let (entries, forgetting) = {
            let mut s = lock(&self.state);
            if !s.dirty || s.unreadable {
                return; // (a file that couldn't be read is kept as it is, and no picture is cleaned up after it)
            }
            s.dirty = false;
            (s.store.clips.iter().map(|(_, c)| c.clone()).collect::<Vec<_>>(), std::mem::take(&mut s.forgetting))
        };
        let file = pixo_core::paths::data("clipboard.json");
        let saved = if forgetting { serde_json::to_vec(&entries).is_ok_and(|json| store::write_bytes(&file, &json, false)) } else { store::save_path(&file, &entries) };
        if !saved {
            log_err!("clipboard: the history couldn't be saved");
            lock(&self.state).dirty = true;
            return;
        }
        // pictures nobody points at any more (only ever in Pixo 3's own clips folder)
        let keep: HashSet<String> = entries.iter().filter_map(|c| c.image.as_ref()).map(|n| n.to_lowercase()).collect();
        for f in std::fs::read_dir(clips_dir()).into_iter().flatten().flatten() {
            let name = f.file_name().to_string_lossy().to_lowercase();
            if name.ends_with(".png") && !keep.contains(&name) && !crate::is_legacy(&f.path()) {
                let _ = std::fs::remove_file(f.path());
            }
        }
    }

    /// The listening thread: fingerprints old pictures, then waits for Windows.
    fn run(self: Arc<Self>) {
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        self.fingerprint_old();
        let hwnd = unsafe {
            let instance = GetModuleHandleW(None).map(|m| m.into()).unwrap_or_default();
            let class = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: instance, lpszClassName: w!("PixoClipboardListener"), ..Default::default() };
            RegisterClassW(&class); // (0 when it's registered already: fine)
            CreateWindowExW(WINDOW_EX_STYLE(0), class.lpszClassName, PCWSTR::null(), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, Some(instance), None)
        };
        let Ok(hwnd) = hwnd else {
            log_err!("clipboard: no listening window");
            self.save();
            return;
        };
        LISTENER.with(|l| *l.borrow_mut() = Some(self.clone()));
        if unsafe { AddClipboardFormatListener(hwnd) }.is_err() {
            log_err!("clipboard: Windows refused the listener");
        }
        self.hwnd.store(hwnd.0 as isize, Ordering::Release);
        if lock(&self.state).dirty {
            self.post(WM_SAVE_SOON, 0);
        }
        let mut msg = MSG::default();
        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
            unsafe {
                DispatchMessageW(&msg);
            }
        }
        self.hwnd.store(0, Ordering::Release);
        LISTENER.with(|l| *l.borrow_mut() = None);
        self.save();
    }

    /// Pictures saved without a fingerprint of this version (Pixo 2's): fingerprinted from their files.
    fn fingerprint_old(&self) {
        let old: Vec<(u64, PathBuf)> = lock(&self.state).store.clips.iter().filter(|(_, c)| !c.hash.as_deref().is_some_and(own_hash)).filter_map(|(id, c)| Some((*id, image_path(c.image.as_deref()?)?))).collect();
        if old.is_empty() {
            return;
        }
        let hashes: Vec<(u64, String)> = old.into_iter().filter_map(|(id, path)| image_pixels(&std::fs::read(path).ok()?).ok().map(|(w, h, px)| (id, pixel_hash(w, h, &px)))).collect();
        if !hashes.is_empty() {
            lock(&self.state).store.set_hashes(hashes);
            self.changed();
        }
    }

    fn on_clipboard(&self, hwnd: HWND) {
        let seq = unsafe { GetClipboardSequenceNumber() };
        let options = {
            let s = lock(&self.state);
            if time::tick_ms() < s.ignore_until || seq == s.own_seq {
                return;
            }
            s.options
        };
        let read = read_clipboard(hwnd, options.history_on);
        // copies in quick succession: only the newest one counts (its own message is on the way)
        let Some(read) = read.filter(|_| unsafe { GetClipboardSequenceNumber() } == seq) else { return };
        let now = time::now_unix();
        let (kind, preview) = match &read {
            Read::Text(text) => {
                let start: String = text.chars().take(400).collect();
                (CopiedKind::Text, start.split(['\r', '\n', '\t']).filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ").chars().take(80).collect())
            }
            Read::ImageNotice | Read::Image(..) => (CopiedKind::Image, String::new()),
            Read::Files(n) => (CopiedKind::Files(*n), String::new()),
        };
        if options.history_on {
            match read {
                Read::Text(text) => {
                    lock(&self.state).store.add_text(&text, now);
                }
                Read::Image(w, h, px) => self.add_image(w, h, &px, now),
                Read::ImageNotice | Read::Files(_) => {}
            }
        }
        {
            let mut s = lock(&self.state);
            s.copies += 1;
            s.last_copy = Some(Copied { kind, preview, count: s.copies, tick: time::tick_ms() });
        }
        self.changed();
    }

    /// A copied picture: kept as a PNG (at most 2560 px wide).
    fn add_image(&self, width: u32, height: u32, bgra: &[u8], now: i64) {
        if width < 8 || height < 8 {
            return;
        }
        let hash = pixel_hash(width, height, bgra);
        // the same picture again (an app announcing it twice, or one of ours copied back): it just moves to the top
        if lock(&self.state).store.bump_hash(&hash, now) {
            return;
        }
        let Ok(png) = png_encode(width, height, bgra, IMAGE_MAX_WIDTH) else { return };
        let _io = lock(&self.io);
        let t = time::local_now();
        let stem = format!("{:04}{:02}{:02}-{:02}{:02}{:02}-{:03}", t.year, t.month, t.day, t.hour, t.minute, t.second, t.millis);
        let dir = clips_dir();
        let name = (1..100).map(|n| if n == 1 { format!("{stem}.png") } else { format!("{stem}-{n}.png") }).find(|n| !dir.join(n).exists()).unwrap_or_else(|| format!("{stem}.png"));
        if std::fs::create_dir_all(&dir).is_err() || std::fs::write(dir.join(&name), png).is_err() {
            log_err!("clipboard: a copied picture couldn't be saved");
            return;
        }
        lock(&self.state).store.push_front(Entry { image: Some(name), at: now, hash: Some(hash), ..Default::default() });
    }

    fn on_copy_again(&self, id: u64) {
        let Some(entry) = lock(&self.state).store.clips.iter().find(|(cid, _)| *cid == id).map(|(_, c)| c.clone()) else { return };
        let done = if let Some(text) = &entry.text {
            self.put_own(&[(CF_UNICODETEXT, &utf16_bytes(text))])
        } else {
            // the picture as apps expect it, and its PNG for the ones that read that
            let Some(bytes) = entry.image.as_deref().and_then(image_path).and_then(|p| std::fs::read(p).ok()) else { return };
            let Ok((w, h, px)) = image_pixels(&bytes) else { return };
            self.put_own(&[(CF_DIB, &bgra_to_dib(w, h, &px)), (format(w!("PNG")), &bytes)])
        };
        if done && lock(&self.state).store.bump(id, time::now_unix()) {
            self.changed();
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let this = LISTENER.with(|l| l.borrow().clone());
    match (msg, this) {
        (WM_CLIPBOARDUPDATE, Some(this)) => this.on_clipboard(hwnd),
        (WM_SAVE_SOON, _) => {
            // (set again on every change: the save comes 0.8 s after the last one)
            SetTimer(Some(hwnd), 1, SAVE_DELAY_MS, None);
        }
        (WM_TIMER, Some(this)) => {
            let _ = KillTimer(Some(hwnd), 1);
            this.save();
        }
        (WM_COPY_AGAIN, Some(this)) => this.on_copy_again(wparam.0 as u64),
        (WM_CLOSE, _) => {
            let _ = DestroyWindow(hwnd);
        }
        (WM_DESTROY, _) => {
            let _ = RemoveClipboardFormatListener(hwnd);
            PostQuitMessage(0);
        }
        _ => return DefWindowProcW(hwnd, msg, wparam, lparam),
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: i64 = 1_795_369_620;

    fn store(keep_texts: usize) -> Store {
        Store { keep_texts, ..Default::default() }
    }

    fn texts(s: &Store) -> Vec<&str> {
        s.clips.iter().map(|(_, c)| c.text.as_deref().unwrap_or("<picture>")).collect()
    }

    #[test]
    fn texts_dedupe_limits_and_pins() {
        let mut s = store(3);
        assert!(!s.add_text("  \r\n ", T));
        for (i, t) in ["one", "two", " three "].iter().enumerate() {
            assert!(s.add_text(t, T + i as i64));
        }
        assert_eq!(texts(&s), ["three", "two", "one"]);
        // the same text again (other line ends, spaces at a line's end, a hard space): one entry, on top
        s.add_text("a b\r\nc  ", T + 10);
        s.add_text("one", T + 11);
        s.add_text("a\u{A0}b \nc", T + 12);
        assert_eq!(texts(&s), ["a\u{A0}b \nc", "one", "three"], "the oldest fell off the end");
        // pinned: stays through the limit and through Clear, and stays pinned when copied again
        let three = s.clips[2].0;
        assert_eq!(s.set_pinned(three, None), Some(true));
        for t in ["x1", "x2", "x3", "x4"] {
            s.add_text(t, T + 20);
        }
        assert_eq!(texts(&s), ["x4", "x3", "x2", "three"]);
        s.add_text("three", T + 30);
        assert!(s.clips[0].1.pinned && s.clips[0].1.at == T + 30 && texts(&s) == ["three", "x4", "x3", "x2"]);
        assert_eq!(s.view().iter().map(|c| c.pinned).collect::<Vec<_>>(), [true, false, false, false]);
        assert_eq!((s.clear(), texts(&s)), (3, vec!["three"]));
        assert_eq!((s.set_pinned(999, None), s.remove(999), s.remove(s.clips[0].0)), (None, false, true));
        // long texts are cut (by characters, never inside one)
        s.add_text(&"é".repeat(5000), T);
        assert_eq!(s.clips[0].1.text.as_ref().map(|t| t.chars().count()), Some(TEXT_MAX));
        // the setting is kept within 1..1000
        let mut s = store(0);
        s.add_text("a", T);
        s.add_text("b", T);
        assert_eq!(texts(&s), ["b"]);
    }

    #[test]
    fn pictures_limit_bump_and_view_order() {
        let _ = crate::test_dir("clipboard-view");
        let mut s = store(40);
        let picture = |n: usize| Entry { image: Some(format!("{n}.png")), at: T, hash: Some(format!("8x8:{n:064}")), ..Default::default() };
        for n in 0..KEEP_IMAGES + 3 {
            s.push_front(picture(n));
            s.add_text(&format!("t{n}"), T);
        }
        assert_eq!(s.clips.iter().filter(|(_, c)| c.image.is_some()).count(), KEEP_IMAGES);
        assert_eq!(s.clips.iter().filter(|(_, c)| c.text.is_some()).count(), KEEP_IMAGES + 3, "texts have their own limit");
        // the same picture again moves to the top; an unknown one doesn't
        let known = format!("8x8:{:064}", 5);
        assert!(s.bump_hash(&known, T + 9) && s.clips[0].1.hash.as_deref() == Some(known.as_str()) && s.clips[0].1.at == T + 9 && s.fresh == Some(s.clips[0].0));
        assert!(!s.bump_hash("8x8:nope", T));
        // a pinned one keeps its place when copied again, and shows first
        let last = s.clips.last().map(|(id, _)| *id).unwrap();
        s.set_pinned(last, Some(true));
        assert!(s.bump(last, T + 50) && s.clips.last().map(|(id, c)| (*id, c.at)) == Some((last, T + 50)));
        assert_eq!(s.view()[0].id, last);
        // fingerprints found after loading: a picture there twice is kept once, pinned ones always
        let (a, b, c) = (s.push_front(Entry { image: Some("a.png".into()), ..Default::default() }), s.push_front(Entry { image: Some("b.png".into()), ..Default::default() }), s.push_front(Entry { image: Some("c.png".into()), pinned: true, ..Default::default() }));
        let before = s.clips.len();
        s.set_hashes(vec![(a, "1x1:same".into()), (b, "1x1:same".into()), (c, "1x1:same".into())]);
        assert_eq!(s.clips.len(), before - 1);
        assert!(s.clips.iter().any(|(id, _)| *id == c) && s.clips.iter().any(|(id, _)| *id == b) && !s.clips.iter().any(|(id, _)| *id == a));
    }

    #[test]
    fn saved_metadata_stays_with_the_snippet_after_recopy_and_reload() {
        let mut s = Store::default();
        s.add_text("hello", T);
        let item = &mut s.clips[0].1;
        item.pinned=true;
        item.favorite=true;
        item.collection="Work".into();
        s.add_text("hello",T+2);
        let bytes=serde_json::to_vec(&s.clips[0].1).unwrap();
        let row:Entry=serde_json::from_slice(&bytes).unwrap();
        assert!(row.favorite && row.pinned && row.collection=="Work");
        assert_eq!(s.clear(),0);
        assert!(s.set_pinned(s.clips[0].0,Some(false))==Some(false));
        assert_eq!(s.clear(),1);
    }

    #[test]
    fn reads_and_writes_pixo_2_format() {
        let _ = crate::test_dir("clip-format");
        let json = r#"[{"Text":"hello","Image":null,"At":"2026-11-22T18:47:00.1234567+01:00","Pinned":true,"Hash":null},
            {"Text":null,"Image":"20261122-184700-123.png","At":"2026-11-22T17:47:00Z","Pinned":false,"Hash":"8x8:0A0B"},
            {"Text":"hello","At":"2026-11-20T10:00:00Z"},
            {"Text":"","At":"2026-11-20T10:00:00Z"},
            {"Image":"gone.png","At":"2026-11-20T10:00:00Z"},
            {"Image":"..\\settings.json","At":"2026-11-20T10:00:00Z"},
            {"Image":"sub/x.png","At":"2026-11-20T10:00:00Z"}]"#;
        let entries: Vec<Entry> = serde_json::from_str(json).unwrap();
        let mut s = store(40);
        s.load(entries, &|p| !p.ends_with("gone.png"));
        assert_eq!(s.clips.len(), 2, "a text saved twice once; no file, no entry; a name with folders in it is refused");
        assert_eq!((s.clips[0].1.text.as_deref(), s.clips[0].1.pinned, s.clips[0].1.at), (Some("hello"), true, T));
        assert_eq!(s.view()[1].image, Some(clips_dir().join("20261122-184700-123.png")));
        let out = serde_json::to_string(&s.clips.iter().map(|(_, c)| c.clone()).collect::<Vec<_>>()).unwrap();
        assert_eq!(out, r#"[{"Text":"hello","Image":null,"At":"2026-11-22T17:47:00Z","Pinned":true,"Hash":null},{"Text":null,"Image":"20261122-184700-123.png","At":"2026-11-22T17:47:00Z","Pinned":false,"Hash":"8x8:0A0B"}]"#);
        assert!(serde_json::from_str::<Vec<Entry>>("[null]").is_err());
        assert!(own_hash(&pixel_hash(2, 1, &[1, 2, 3, 4, 5, 6, 7, 8])) && !own_hash("8x8:0A0B"));
        // a full path saved by an older version: followed (into Pixo 3's folder when the file is there), never refused
        assert_eq!(image_path("C:\\somewhere\\else\\p.png"), Some(PathBuf::from("C:\\somewhere\\else\\p.png")));
        assert_eq!((image_path(""), image_path(".."), image_path("a:b")), (None, None, None));
    }

    #[test]
    fn fingerprints_ignore_transparency() {
        let a = pixel_hash(1, 2, &[1, 2, 3, 255, 4, 5, 6, 255]);
        assert_eq!(a, pixel_hash(1, 2, &[1, 2, 3, 0, 4, 5, 6, 77]));
        assert_ne!(a, pixel_hash(2, 1, &[1, 2, 3, 255, 4, 5, 6, 255]));
        assert_ne!(a, pixel_hash(1, 2, &[1, 2, 9, 255, 4, 5, 6, 255]));
        // (the same whatever the pieces it's fed in)
        let big: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        let mut zeroed = big.clone();
        zeroed.iter_mut().skip(3).step_by(4).for_each(|a| *a = 0);
        assert_eq!(pixel_hash(300, 250, &big), format!("300x250:{}", hex(&crate::hash::sha256(&zeroed))));
    }

    fn dib(width: i32, height: i32, bits: u16, compression: u32, extra: &[u8], rows: &[u8]) -> Vec<u8> {
        let mut d = Vec::new();
        d.extend_from_slice(&40u32.to_le_bytes());
        d.extend_from_slice(&width.to_le_bytes());
        d.extend_from_slice(&height.to_le_bytes());
        d.extend_from_slice(&1u16.to_le_bytes());
        d.extend_from_slice(&bits.to_le_bytes());
        d.extend_from_slice(&compression.to_le_bytes());
        d.extend_from_slice(&[0; 20]);
        d.extend_from_slice(extra);
        d.extend_from_slice(rows);
        d
    }

    #[test]
    fn reads_clipboard_pictures() {
        // 24-bit, bottom-up, rows padded to 4 bytes: 2×2 (blue, green / red, white on top)
        let rows = [0, 0, 255, 255, 255, 255, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0];
        let (w, h, px) = dib_to_bgra(&dib(2, 2, 24, 0, &[], &rows)).unwrap();
        assert_eq!((w, h, px), (2, 2, vec![255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255]));
        // 32-bit top-down, the alpha byte ignored (always opaque)
        let (_, _, px) = dib_to_bgra(&dib(1, -2, 32, 0, &[], &[1, 2, 3, 0, 4, 5, 6, 9])).unwrap();
        assert_eq!(px, [1, 2, 3, 255, 4, 5, 6, 255]);
        // 32-bit with colour masks (here red and blue swapped: RGBA order)
        let masks = [0xFFu32, 0xFF00, 0xFF0000].iter().flat_map(|m| m.to_le_bytes()).collect::<Vec<_>>();
        let (_, _, px) = dib_to_bgra(&dib(1, 1, 32, 3, &masks, &[10, 20, 30, 0])).unwrap();
        assert_eq!(px, [30, 20, 10, 255]);
        // 8-bit with a colour table
        let mut d = dib(2, 1, 8, 0, &[9, 8, 7, 0, 1, 2, 3, 0], &[1, 0, 0, 0]);
        d[32] = 2;
        assert_eq!(dib_to_bgra(&d).unwrap().2, [1, 2, 3, 255, 9, 8, 7, 255]);
        // what isn't read, and what's cut short or absurd, is refused without a panic
        assert!(dib_to_bgra(&dib(2, 2, 16, 0, &[], &[0; 8])).is_none());
        assert!(dib_to_bgra(&dib(2, 2, 24, 1, &[], &rows)).is_none());
        assert!(dib_to_bgra(&dib(2, 2, 24, 0, &[], &rows[..15])).is_none());
        assert!(dib_to_bgra(&dib(0, 2, 24, 0, &[], &rows)).is_none());
        assert!(dib_to_bgra(&dib(-2, 2, 24, 0, &[], &rows)).is_none());
        assert!(dib_to_bgra(&dib(i32::MAX, i32::MAX, 32, 0, &[], &rows)).is_none());
        assert!(dib_to_bgra(&[40, 0, 0]).is_none() && dib_to_bgra(&[]).is_none());
        // and back: what we put on the clipboard reads as the same pixels
        let px = vec![1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255, 10, 11, 12, 255, 13, 14, 15, 255, 16, 17, 18, 255];
        assert_eq!(dib_to_bgra(&bgra_to_dib(3, 2, &px)), Some((3, 2, px)));
    }

    #[test]
    fn pictures_survive_the_png() {
        unsafe {
            let _ = RoInitialize(RO_INIT_MULTITHREADED);
        }
        let (w, h) = (40u32, 10u32);
        let px: Vec<u8> = (0..w * h).flat_map(|i| [(i % 256) as u8, (i / 3 % 256) as u8, 200, 255]).collect();
        let png = png_encode(w, h, &px, IMAGE_MAX_WIDTH).expect("encode");
        assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        let (w2, h2, back) = image_pixels(&png).expect("decode");
        assert_eq!((w2, h2), (w, h));
        assert_eq!(pixel_hash(w2, h2, &back), pixel_hash(w, h, &px));
        // wider than the limit: scaled down, proportions kept
        let (w3, h3, _) = image_pixels(&png_encode(w, h, &px, 20).expect("encode")).expect("decode");
        assert_eq!((w3, h3), (20, 5));
        assert!(image_pixels(b"not a picture").is_err());
    }

    #[test]
    fn suggestions_ignore_truncated_oversized_and_sensitive_copies() {
        let url = "https://example.org/α";
        assert_eq!(link_text(&utf16_bytes(url)).as_deref(), Some(url));
        let mut block = utf16_bytes(url);
        block.pop();
        assert!(link_text(&block).is_none());
        assert!(link_text(&utf16_bytes(&"a".repeat(2001))).is_none());
        assert!(link_text(&utf16_bytes(&"α".repeat(1001))).is_none());
        assert!(link_text(&utf16_bytes("-----BEGIN PRIVATE KEY-----")).is_none());
    }

    #[test]
    fn private_marks_are_respected() {
        assert!(!marked_private(false, false, None));
        assert!(!marked_private(false, false, Some(Some(1))));
        assert!(marked_private(true, false, None) && marked_private(false, true, Some(Some(1))));
        assert!(marked_private(false, false, Some(Some(0))));
        assert!(marked_private(false, false, Some(None)), "a mark that can't be read counts as private");
    }

    #[test]
    fn lone_keys_and_tokens_are_secrets() {
        // Construct deliberately fake examples so fixtures cannot be mistaken for credentials.
        let payload = "a".repeat(36);
        for secret in [
            &format!("sk-proj-{payload}")[..],
            &format!("  ghp_{payload}\n"),
            &format!("github_pat_{payload}"),
            &format!("xoxb-{}-{payload}", "0".repeat(12)),
            &format!("AIza{payload}"),
            "AKIAIOSFODNN7EXAMPLE",
            "key=AKIAIOSFODNN7EXAMPLE;",
            "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.abc",
            "Bearer sk-ant-api03-abcdefghijklmnop",
            "sk-0123456789abcdefghijklmnopqrstuvwxyz",
            "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXk\n-----END OPENSSH PRIVATE KEY-----",
        ] {
            assert!(looks_like_secret(secret), "{secret}");
        }
        for plain in [
            "hello world, this is a sentence",
            "sk-short",
            "ghp_tooshort",
            "my key is ghp_0123456789abcdefABCDEF0123456789abcd ok",
            "AKIAIOSFODNN7EXAMPLEX",
            "XAKIAIOSFODNN7EXAMPLE",
            "task-0123456789abcdefghijklmnopqrstuvwxyz",
            "https://example.com/a/very/long/path/without/secrets",
            "eyJhbGciOiJIUzI1NiJ9.notatoken.abc",
            "",
            "ünïcödé ünïcödé ünïcödé",
        ] {
            assert!(!looks_like_secret(plain), "{plain}");
        }
        assert!(!looks_like_secret(&format!("{}sk-proj-abcdefghijklmnopqrstuvwx", "a".repeat(300))), "inside a long text: not a lone key");
    }

    #[test]
    fn words_for_the_rows() {
        assert!(is_link("HTTPS://Example.com") && is_link("http://x") && !is_link("ftp://x") && !is_link("https:/"));
        assert_eq!(nice_text("https://www.Example.com/a/b?q=1#top"), "example.com/a/b");
        assert_eq!(nice_text("http://user@host.test:8080/"), "host.test");
        assert_eq!(nice_text(" line one\r\n\tline two\n"), "line one line two");
        assert_eq!(nice_text("https://x.test and words"), "https://x.test and words");
        assert_eq!(transform_text("héllo wörld. it's FINE! ok", "upper"), "HÉLLO WÖRLD. IT'S FINE! OK");
        assert_eq!(transform_text("HÉLLO Wörld", "lower"), "héllo wörld");
        assert_eq!(transform_text("héllo wörld. it's FINE", "title"), "Héllo Wörld. It's Fine");
        assert_eq!(transform_text("  héllo wörld. it's FINE! ok? yes.no", "sentence"), "  Héllo wörld. It's fine! Ok? Yes.no");
        assert_eq!(transform_text("As Is", "plain"), "As Is");

        let noon = time::parse_iso("2026-11-22T12:00:00").unwrap();
        assert_eq!(age(noon - 59, noon), Age::Now);
        assert_eq!(age(noon - 240, noon), Age::Minutes(4));
        assert_eq!(age(noon - 2 * 3600, noon), Age::Hours(2));
        assert_eq!(age(noon - 13 * 3600, noon), Age::Yesterday);
        assert_eq!(age(noon - 40 * 3600, noon), Age::Date(noon - 40 * 3600));
        assert_eq!(text_from(&utf16_bytes("héllo ☕")), "héllo ☕");
        assert_eq!(ClipOptions::from_settings(&Settings::default()), ClipOptions { history_on: Settings::default().clip_history_on, keep_texts: Settings::default().clip_keep_texts });
    }

    /// The real listener, without touching what the user has on the clipboard: it starts, sees the window, takes a
    /// pin and a clear through its delayed save, and stops. `cargo test … -- --include-ignored`.
    #[test]
    #[ignore]
    fn live_listener_starts_saves_and_stops() {
        let _ = crate::test_dir("clip-live");
        let file = pixo_core::paths::data("clipboard.json");
        std::fs::write(&file, r#"[{"Text":"kept","At":"2026-11-22T17:47:00Z","Pinned":true},{"Text":"old","At":"2026-11-21T17:47:00Z"}]"#).unwrap();
        std::fs::create_dir_all(clips_dir()).unwrap();
        std::fs::write(clips_dir().join("leftover.png"), b"x").unwrap();
        let started = std::time::Instant::now();
        let history = ClipboardHistory::start(pixo_core::no_wake(), ClipOptions::default());
        let load_ms = started.elapsed().as_millis();
        while history.inner.window().is_none() && started.elapsed().as_secs() < 5 {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(history.inner.window().is_some(), "the listening window exists");
        let formats = Open::new(history.inner.window()).map(|_| unsafe { CountClipboardFormats() });
        println!("listener up in {} ms (file read {load_ms} ms); clipboard holds {formats:?} formats (none read)", started.elapsed().as_millis());
        assert_eq!(history.snapshot().clips.len(), 2);
        assert_eq!(history.clear(), 1);
        std::thread::sleep(std::time::Duration::from_millis(u64::from(SAVE_DELAY_MS) + 600));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), r#"[{"Text":"kept","Image":null,"At":"2026-11-22T17:47:00Z","Pinned":true,"Hash":null}]"#);
        assert!(!clips_dir().join("leftover.png").exists() && !pixo_core::paths::data("clipboard.json.bak").exists());
        let stopping = std::time::Instant::now();
        history.stop();
        println!("stopped in {} ms", stopping.elapsed().as_millis());
        assert!(history.inner.window().is_none() && !history.copy_again(1));
    }
}
