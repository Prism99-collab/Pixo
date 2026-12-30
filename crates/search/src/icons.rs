//! Shell icons and image thumbnails as plain pixels: BGRA, 8 bits each, premultiplied by alpha, rows from the top,
//! no padding (`bgra.len() == width * height * 4`). The UI turns them into bitmaps.
//!
//! Everything that asks the shell runs on a short-lived thread of its own (shell extensions expect a
//! single-threaded apartment) and is given 3 seconds: call these off the screen's thread.

use crate::date::wide;
use crate::shell::Com;
use std::collections::VecDeque;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use windows::core::PCWSTR;
use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC, DeleteObject, GetDIBits, GetObjectW, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, HBITMAP};
use windows::Win32::Graphics::Imaging::{CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory, WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand};
use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
use windows::Win32::System::Com::{CoCreateInstance, IBindCtx, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::{IShellItemImageFactory, SHCreateItemFromParsingName, SHGetFileInfoW, SHFILEINFOW, SHGFI_FLAGS, SIIGBF};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

/// A picture: BGRA, premultiplied, top row first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Icon {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

const IMAGE_EXTS: [&str; 6] = ["png", "jpg", "jpeg", "bmp", "gif", "webp"];

fn ext(path: &str) -> Option<&str> {
    let name = path.rsplit(['\\', '/']).next()?;
    name.rfind('.').map(|dot| &name[dot + 1..]).filter(|e| !e.is_empty())
}

/// Is this a picture a thumbnail can be made of (by its extension)? Instant.
pub fn is_image(path: &str) -> bool {
    ext(path).is_some_and(|e| IMAGE_EXTS.iter().any(|i| i.eq_ignore_ascii_case(e)))
}

// Keep frequently used icons across searches while bounding actual pixel memory.
// Views holding an Arc remain valid even after their cache entry is evicted.
const PIXEL_BUDGET: usize = 3 * 1024 * 1024;
const MAX_CACHED: usize = 120;

#[derive(Default)]
struct IconCache {
    entries: VecDeque<(String, Option<Arc<Icon>>)>,
    bytes: usize,
}

impl IconCache {
    fn get(&mut self, key: &str) -> Option<Option<Arc<Icon>>> {
        let index = self.entries.iter().position(|(k, _)| k == key)?;
        let entry = self.entries.remove(index)?;
        let icon = entry.1.clone();
        self.entries.push_front(entry);
        Some(icon)
    }

    fn insert(&mut self, key: String, icon: Option<Arc<Icon>>) {
        let size = icon.as_ref().map_or(0, |i| i.bgra.capacity());
        if size > PIXEL_BUDGET { return; }
        while self.bytes + size > PIXEL_BUDGET || self.entries.len() >= MAX_CACHED {
            let Some((_, old)) = self.entries.pop_back() else { break };
            self.bytes -= old.as_ref().map_or(0, |i| i.bgra.capacity());
        }
        self.bytes += size;
        self.entries.push_front((key, icon));
    }
}

static CACHE: Mutex<Option<IconCache>> = Mutex::new(None);

fn cached(key: &str, make: impl FnOnce() -> Option<Icon>) -> Option<Arc<Icon>> {
    let key = key.to_lowercase();
    if let Some(known) = CACHE.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert_with(IconCache::default).get(&key) {
        return known;
    }
    let icon = make().map(Arc::new);
    let mut guard = CACHE.lock().unwrap_or_else(PoisonError::into_inner);
    let cache = guard.get_or_insert_with(IconCache::default);
    if let Some(known) = cache.get(&key) {
        return known;
    }
    cache.insert(key, icon.clone());
    icon
}

#[test]
fn recently_used_icons_survive_pixel_pressure() {
    let mut cache = IconCache::default();
    let picture = || Some(Arc::new(Icon { bgra: vec![0; PIXEL_BUDGET / 2], ..Default::default() }));
    cache.insert("first".into(), picture());
    cache.insert("second".into(), picture());
    assert!(cache.get("first").is_some());
    cache.insert("third".into(), picture());
    assert!(cache.get("second").is_none());
    assert!(cache.get("first").is_some());
    assert!(cache.bytes <= PIXEL_BUDGET);
}

/// Shell extensions expect a single-threaded apartment: run there, briefly.
fn on_sta<T: Send + 'static>(work: impl FnOnce() -> Option<T> + Send + 'static) -> Option<T> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("Shell icon".into())
        .spawn(move || {
            let _com = Com::sta();
            let _ = tx.send(work());
        })
        .ok()?;
    rx.recv_timeout(Duration::from_secs(3)).ok().flatten()
}

/// Icon for a file, folder, exe or app ("shell:AppsFolder\…"): the shell's large artwork (128 px, crisp at any
/// scaling), else the 32 px icon. Kept: one per kind of file, one each for programs, shortcuts, folders and apps.
/// Instant when kept; else blocks 5 to 100 ms (3 s at the very most).
pub fn for_path(path: &str) -> Option<Arc<Icon>> {
    // Programs, shortcuts and the like draw their own icon; so does each folder and each app. (Pixo 2 filed
    // anything with a dot in its name under what followed the dot: two apps whose ids ended alike, or a folder
    // called "v1.2" and every ".2" file, shared one picture.)
    let own = |e: &str| ["exe", "lnk", "ico", "url", "scr", "cur", "ani", "appref-ms", "msc", "cpl"].iter().any(|o| o.eq_ignore_ascii_case(e));
    let by_type = ext(path).filter(|e| !own(e) && !path.starts_with("shell:") && !path.contains("::{") && !Path::new(path).is_dir());
    let key = by_type.map_or_else(|| path.to_string(), |e| format!(".{e}"));
    let path = path.to_string();
    cached(&key, move || {
        let large = path.clone();
        // Ask for a scaled icon. BIGGERSIZEOK can return a much larger
        // shell bitmap than these small page tiles will ever display.
        on_sta(move || shell_image(&large, 128, 0x4)).or_else(|| file_info_icon(&path, 0, 0x100))
    })
}

/// The icon for a kind of file (".zip", ".exe"…) without the file existing yet: a download in progress. Kept.
/// Instant when kept; else a few milliseconds.
pub fn for_type(ext: &str) -> Option<Arc<Icon>> {
    // SHGFI_ICON | SHGFI_USEFILEATTRIBUTES, as a normal file
    cached(&format!("type:{ext}"), || file_info_icon(&format!("file{ext}"), 0x80, 0x100 | 0x10))
}

/// What Explorer shows for a file in its big views: a picture's or a video's frame, a PDF's or a document's first
/// page, when Windows has a thumbnail for that kind of file; `None` otherwise (then its icon is used). Not kept.
/// Blocks 10 ms to 3 s: call it off the screen's thread.
pub fn shell_thumb(path: &str, px: u32) -> Option<Icon> {
    let path = path.to_string();
    on_sta(move || shell_image(&path, px, 0x1 | 0x8)) // SIIGBF_BIGGERSIZEOK | SIIGBF_THUMBNAILONLY
}

/// A picture file made small: `px` wide at most (120 is usual), its shape kept. The file stays shared, so a
/// file another program still has open works too. Not kept. Blocks while the picture is decoded (5 to 200 ms).
pub fn thumbnail(path: &str, px: u32) -> Option<Icon> {
    let path = path.to_string();
    on_sta(move || decode(&path, px.max(1)))
}

/// A picture's thumbnail (80 px), anything else's icon. Blocks like `thumbnail` and `for_path`.
pub fn for_file(path: &str) -> Option<Arc<Icon>> {
    if is_image(path) {
        if let Some(t) = thumbnail(path, 80) {
            return Some(Arc::new(t));
        }
    }
    for_path(path)
}

// ───────────── the shell's big icon artwork (IShellItemImageFactory) ─────────────

struct Bitmap(HBITMAP);

impl Drop for Bitmap {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: a bitmap handed to us to own.
            let _ = unsafe { DeleteObject(self.0.into()) };
        }
    }
}

/// Request scaled icon art (4) or a thumbnail (8) with larger sizes allowed (1).
fn shell_image(path: &str, px: u32, flags: i32) -> Option<Icon> {
    let wpath = wide(path);
    // SAFETY: the path is null-terminated; the bitmap is ours until dropped, and its pixels are read within its size.
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(wpath.as_ptr()), None::<&IBindCtx>).ok()?;
        let hbm = Bitmap(factory.GetImage(SIZE { cx: px as i32, cy: px as i32 }, SIIGBF(flags)).ok()?);
        let mut bm = BITMAP::default();
        if GetObjectW(hbm.0.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as _)) == 0 || bm.bmBits.is_null() || bm.bmBitsPixel != 32 {
            return None;
        }
        let (w, h) = (bm.bmWidth.max(0) as usize, bm.bmHeight.unsigned_abs() as usize);
        if w == 0 || h == 0 || w > 4096 || h > 4096 || (bm.bmWidthBytes as usize) < w * 4 {
            return None;
        }
        let src = std::slice::from_raw_parts(bm.bmBits as *const u8, bm.bmWidthBytes as usize * h);
        let mut bgra = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            // DIB sections are usually stored bottom-up
            let row = if bm.bmHeight > 0 { h - 1 - y } else { y } * bm.bmWidthBytes as usize;
            bgra.extend_from_slice(&src[row..row + w * 4]);
        }
        if bgra.chunks_exact(4).all(|p| p[3] == 0) {
            bgra.chunks_exact_mut(4).for_each(|p| p[3] = 255);
        }
        // Icon art comes with its colours at full strength under the see-through edges (thumbnails come already
        // multiplied). A colour brighter than its pixel is solid can only be the first kind. (Pixo 2 drew both as
        // multiplied, which left a bright fringe round some icons.)
        if bgra.chunks_exact(4).any(|p| p[0] > p[3] || p[1] > p[3] || p[2] > p[3]) {
            premultiply(&mut bgra);
        }
        Some(Icon { width: w as u32, height: h as u32, bgra })
    }
}

fn premultiply(bgra: &mut [u8]) {
    for p in bgra.chunks_exact_mut(4) {
        let a = p[3] as u32;
        for c in &mut p[..3] {
            *c = ((*c as u32 * a + 127) / 255) as u8;
        }
    }
}

/// The 32 px icon Windows keeps for a file (`attributes` 0) or a kind of file.
fn file_info_icon(path: &str, attributes: u32, flags: u32) -> Option<Icon> {
    let wpath = wide(path);
    let mut info = SHFILEINFOW::default();
    // SAFETY: the path is null-terminated and `info` is ours; the icon is always given back.
    unsafe {
        if SHGetFileInfoW(PCWSTR(wpath.as_ptr()), FILE_FLAGS_AND_ATTRIBUTES(attributes), Some(&mut info), std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_FLAGS(flags)) == 0 || info.hIcon.is_invalid() {
            return None;
        }
        let icon = icon_pixels(info.hIcon);
        let _ = DestroyIcon(info.hIcon); // (always given back: a failed picture never leaks a Windows handle)
        icon
    }
}

/// # Safety
/// `icon` must be a live icon handle.
unsafe fn icon_pixels(icon: HICON) -> Option<Icon> {
    let mut ii = ICONINFO::default();
    unsafe { GetIconInfo(icon, &mut ii) }.ok()?;
    let (colour, mask) = (Bitmap(ii.hbmColor), Bitmap(ii.hbmMask));
    let mut bm = BITMAP::default();
    // (no colour picture: a one-colour cursor-style icon, not worth drawing)
    if colour.0.is_invalid() || unsafe { GetObjectW(colour.0.into(), std::mem::size_of::<BITMAP>() as i32, Some(&mut bm as *mut _ as _)) } == 0 {
        return None;
    }
    let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
    if !(1..=1024).contains(&w) || !(1..=1024).contains(&h) {
        return None;
    }
    let read = |bitmap: HBITMAP| -> Option<Vec<u8>> {
        let mut px = vec![0u8; (w * h * 4) as usize];
        let mut bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
        // SAFETY: the buffer holds w × h pixels of 32 bits, as the header says.
        unsafe {
            let dc = CreateCompatibleDC(None);
            let lines = GetDIBits(dc, bitmap, 0, h as u32, Some(px.as_mut_ptr() as _), &mut bi, DIB_RGB_COLORS);
            let _ = DeleteDC(dc);
            (lines == h).then_some(px)
        }
    };
    let mut bgra = read(colour.0)?;
    if bgra.chunks_exact(4).all(|p| p[3] == 0) {
        // an old icon with no transparency of its own: its mask says what shows (black) and what doesn't
        let mask = if mask.0.is_invalid() { None } else { read(mask.0) };
        for (i, p) in bgra.chunks_exact_mut(4).enumerate() {
            p[3] = if mask.as_ref().is_some_and(|m| m[i * 4] != 0) { 0 } else { 255 };
        }
    }
    premultiply(&mut bgra);
    Some(Icon { width: w as u32, height: h as u32, bgra })
}

fn decode(path: &str, px: u32) -> Option<Icon> {
    // Decode through the shared handle so a tiny preview doesn't require a
    // second allocation the size of the entire source file.
    let file = std::fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > 256 * 1024 * 1024 {
        return None;
    }
    // SAFETY: file stays open until the decoder and all derived objects drop.
    unsafe {
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let decoder = factory.CreateDecoderFromFileHandle(
            file.as_raw_handle() as usize, std::ptr::null(), WICDecodeMetadataCacheOnDemand,
        ).ok()?;
        let mut frame = decoder.GetFrame(0).ok()?;
        // ICO files often start with a tiny 16px frame. Pick the smallest
        // native size that covers the requested pixels, or the largest below.
        if ext(path).is_some_and(|e| e.eq_ignore_ascii_case("ico")) {
            let mut best = (true, u32::MAX);
            for i in 0..decoder.GetFrameCount().unwrap_or(1).min(32) {
                let Ok(candidate) = decoder.GetFrame(i) else { continue };
                let (mut w, mut h) = (0, 0);
                if candidate.GetSize(&mut w, &mut h).is_err() || w == 0 || w != h { continue; }
                let score = (w < px, w.abs_diff(px));
                if score < best {
                    best = score;
                    frame = candidate;
                    if w == px { break; }
                }
            }
        }
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h).ok()?;
        if w == 0 || h == 0 {
            return None;
        }
        let width = px.min(w);
        let height = ((h as u64 * width as u64 + w as u64 / 2) / w as u64).clamp(1, 16384) as u32;
        let scaler = factory.CreateBitmapScaler().ok()?;
        scaler.Initialize(&frame, width, height, WICBitmapInterpolationModeFant).ok()?;
        let converter = factory.CreateFormatConverter().ok()?;
        converter.Initialize(&scaler, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let mut bgra = vec![0u8; width as usize * height as usize * 4];
        converter.CopyPixels(std::ptr::null(), width * 4, &mut bgra).ok()?;
        Some(Icon { width, height, bgra })
    }
}

/// The most vivid colour of an icon or picture (Teams → purple, WhatsApp → green…) as (red, green, blue), or
/// `None` if it's grey. Instant (about 20 µs for a 128 px icon); not kept.
pub fn accent(img: &Icon) -> Option<(u8, u8, u8)> {
    let (w, h) = (img.width as usize, img.height as usize);
    if w == 0 || h == 0 || img.bgra.len() < w * h * 4 {
        return None;
    }
    // looked at as a 16 × 16 picture: each cell the average of what it covers
    let (cols, rows) = (w.min(16), h.min(16));
    let (mut r, mut g, mut b, mut total) = (0f64, 0f64, 0f64, 0f64);
    for cy in 0..rows {
        for cx in 0..cols {
            let (mut sum, mut n) = ([0u32; 4], 0u32);
            for y in cy * h / rows..((cy + 1) * h / rows).max(cy * h / rows + 1) {
                for x in cx * w / cols..((cx + 1) * w / cols).max(cx * w / cols + 1) {
                    let p = &img.bgra[(y * w + x) * 4..][..4];
                    for k in 0..4 {
                        sum[k] += p[k] as u32;
                    }
                    n += 1;
                }
            }
            let a = sum[3] as f64 / n as f64;
            if a < 128.0 {
                continue; // transparent edges of an icon
            }
            // (the colours are stored already multiplied by how solid they are)
            let straight = |c: u32| (c as f64 / n as f64 * 255.0 / a).min(255.0);
            let (bb, gg, rr) = (straight(sum[0]), straight(sum[1]), straight(sum[2]));
            let (max, min) = (rr.max(gg).max(bb), rr.min(gg).min(bb));
            if max < 40.0 {
                continue;
            }
            let sat = (max - min) / max;
            let wgt = sat * sat * (max / 255.0) + 0.005;
            r += rr * wgt;
            g += gg * wgt;
            b += bb * wgt;
            total += wgt;
        }
    }
    if total <= 0.0 {
        return None;
    }
    let (r, g, b) = (r / total, g / total, b / total);
    let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
    if mx <= 0.0 || (mx - mn) / mx < 0.2 {
        return None;
    }
    let k = 245.0 / mx; // bright enough to glow on black
    Some(((r * k).min(255.0) as u8, (g * k).min(255.0) as u8, (b * k).min(255.0) as u8))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(w: u32, h: u32, bgra: [u8; 4]) -> Icon {
        Icon { width: w, height: h, bgra: bgra.repeat((w * h) as usize) }
    }

    #[test]
    fn extensions() {
        assert!(is_image("C:\\a\\Photo.JPG") && is_image("x.webp") && !is_image("x.pdf") && !is_image("C:\\a.png\\notes") && !is_image("png"));
        assert_eq!((ext("C:\\a.b\\c"), ext("c.tar.gz"), ext("c."), ext("shell:AppsFolder\\A.B!App")), (None, Some("gz"), None, Some("B!App")));
    }

    #[test]
    fn accents() {
        assert_eq!(accent(&flat(128, 128, [200, 40, 40, 255])), Some((49, 49, 245))); // blue, brightened
        assert_eq!(accent(&flat(32, 32, [128, 128, 128, 255])), None); // grey
        assert_eq!(accent(&flat(32, 32, [0, 0, 255, 40])), None); // nearly all transparent
        assert_eq!(accent(&flat(3, 5, [0, 100, 0, 255])), Some((0, 245, 0)));
        assert_eq!(accent(&Icon::default()), None);
        // half-solid red, stored premultiplied, is still red
        assert_eq!(accent(&flat(16, 16, [0, 0, 100, 200])), Some((245, 0, 0)));
        // a vivid corner outweighs a grey field
        let mut mixed = flat(16, 16, [90, 90, 90, 255]);
        mixed.bgra[..4 * 16 * 4].copy_from_slice(&[0, 200, 0, 255].repeat(64));
        assert!(accent(&mixed).is_some_and(|c| c.1 == 245 && c.0 < 120));
    }

    /// Asks the shell on this PC. Sizes and times only.
    #[test]
    #[ignore]
    fn probe_icons() {
        let ok = |i: &Icon| i.bgra.len() == (i.width * i.height * 4) as usize && i.bgra.chunks_exact(4).all(|p| p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]) && i.bgra.chunks_exact(4).any(|p| p[3] != 0);
        let system = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
        for (what, path) in [("a program", format!("{system}\\notepad.exe")), ("a folder", system.clone()), ("a kind of file", format!("{system}\\win.ini")), ("a store app", "shell:AppsFolder\\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".to_string()), ("nothing there", "Z:\\no\\such.thing-at-all".to_string())] {
            let t = std::time::Instant::now();
            let icon = for_path(&path);
            let first = t.elapsed();
            let t = std::time::Instant::now();
            let again = for_path(&path);
            println!("icon for {what}: {:?}, {} ms, then {} µs kept, premultiplied and sized right: {:?}, accent: {}", icon.as_ref().map(|i| (i.width, i.height)), first.as_millis(), t.elapsed().as_micros(), icon.as_ref().map(|i| ok(i)), icon.as_ref().is_some_and(|i| accent(i).is_some()));
            assert!(icon.as_ref().is_none_or(|i| ok(i)));
            assert_eq!(icon, again);
        }
        let t = std::time::Instant::now();
        let zip = for_type(".zip");
        println!("icon for a type: {:?}, {} ms, ok: {:?}", zip.as_ref().map(|i| (i.width, i.height)), t.elapsed().as_millis(), zip.as_ref().map(|i| ok(i)));
        assert!(zip.is_some());
        // a picture made here: 300 × 150, one colour (a BMP, the one format written by hand in a few lines)
        let dir = std::env::temp_dir().join(format!("pixo-search-icons-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("folder");
        let file = dir.join("été.bmp");
        let mut bmp = Vec::new();
        bmp.extend_from_slice(b"BM");
        bmp.extend_from_slice(&(54u32 + 300 * 150 * 4).to_le_bytes());
        bmp.extend_from_slice(&[0; 4]);
        bmp.extend_from_slice(&54u32.to_le_bytes());
        bmp.extend_from_slice(&40u32.to_le_bytes());
        bmp.extend_from_slice(&300i32.to_le_bytes());
        bmp.extend_from_slice(&150i32.to_le_bytes());
        bmp.extend_from_slice(&1u16.to_le_bytes());
        bmp.extend_from_slice(&32u16.to_le_bytes());
        bmp.extend_from_slice(&[0; 24]);
        bmp.extend_from_slice(&[10, 200, 30, 255].repeat(300 * 150));
        std::fs::write(&file, &bmp).expect("file");
        let path = file.to_string_lossy().into_owned();
        let t = std::time::Instant::now();
        // A browser or editor can still have the file open for writing.
        let writer = std::fs::OpenOptions::new().write(true).open(&file).unwrap();
        let small = thumbnail(&path, 120).expect("thumbnail");
        println!("thumbnail: {} × {}, {} ms", small.width, small.height, t.elapsed().as_millis());
        assert!((small.width, small.height) == (120, 60) && ok(&small) && small.bgra[..3] == [10, 200, 30]);
        assert_eq!(for_file(&path).map(|i| i.width), Some(80));
        let t = std::time::Instant::now();
        drop(writer);
        let shown = shell_thumb(&path, 96);
        println!("shell thumbnail: {:?}, {} ms", shown.as_ref().map(|i| (i.width, i.height)), t.elapsed().as_millis());
        assert!(thumbnail(&format!("{path}.missing"), 120).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
