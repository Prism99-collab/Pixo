//! What a cover says about itself without drawing it: whether Windows can read it at all, the part inside its black
//! bars (a 4:3 thumbnail of a 16:9 video), and two colours for bars and glows. The UI decodes the bytes itself to
//! draw them; here they're only looked at, 64 pixels wide.

use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

pub const WHITE: [u8; 3] = [255, 255, 255];
pub const SILVER: [u8; 3] = [0x9A, 0xA4, 0xB8];

/// A cover, looked at once.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArtInfo {
    /// The picture's own size, in pixels.
    pub width: u32,
    pub height: u32,
    /// The part to show, as fractions of the picture (x, y, width, height): all of it, or what's inside real black
    /// bars.
    pub crop: [f32; 4],
    /// A vivid colour from the cover (RGB), bright enough to read on black; white for a colourless one.
    pub accent: [u8; 3],
    /// A second colour: the cover's next strongest hue, or a neighbour of the first; silver for a colourless one.
    pub accent2: [u8; 3],
}

impl Default for ArtInfo {
    fn default() -> Self {
        ArtInfo { width: 0, height: 0, crop: [0.0, 0.0, 1.0, 1.0], accent: WHITE, accent2: SILVER }
    }
}

/// Looks at encoded picture bytes (JPEG, PNG, …). `None`: not a picture Windows can read (an .svg, a web page).
/// May block for a few milliseconds, and needs COM on the calling thread: a worker thread's job.
pub fn analyze(bytes: &[u8]) -> Option<ArtInfo> {
    let (px, w, h, width, height) = decode_small(bytes)?;
    // A completely transparent browser placeholder decodes successfully but draws a blank disc.
    if !px.chunks_exact(4).any(|p| p[3] != 0) {
        return None;
    }
    let (accent, accent2) = accents(&shrink(&px, w, h));
    Some(ArtInfo { width, height, crop: unbar(&px, w, h), accent, accent2 })
}

/// The picture as BGRA pixels, 64 wide at most: (pixels, width, height, full width, full height).
fn decode_small(bytes: &[u8]) -> Option<(Vec<u8>, usize, usize, u32, u32)> {
    if bytes.is_empty() || bytes.len() > u32::MAX as usize {
        return None;
    }
    unsafe {
        let factory: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let stream = factory.CreateStream().ok()?;
        stream.InitializeFromMemory(bytes).ok()?;
        let frame = factory.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?.GetFrame(0).ok()?;
        let (mut width, mut height) = (0u32, 0u32);
        frame.GetSize(&mut width, &mut height).ok()?;
        if width == 0 || height == 0 {
            return None;
        }
        let w = width.min(64);
        let h = ((height as u64 * w as u64 + width as u64 / 2) / width as u64).clamp(1, 256) as u32;
        let scaler = factory.CreateBitmapScaler().ok()?;
        scaler.Initialize(&frame, w, h, WICBitmapInterpolationModeFant).ok()?;
        let bgra = factory.CreateFormatConverter().ok()?;
        bgra.Initialize(&scaler, &GUID_WICPixelFormat32bppBGRA, WICBitmapDitherTypeNone, None::<&IWICPalette>, 0.0, WICBitmapPaletteTypeCustom).ok()?;
        let mut px = vec![0u8; (w * h * 4) as usize];
        bgra.CopyPixels(std::ptr::null(), w * 4, &mut px).ok()?;
        Some((px, w as usize, h as usize, width, height))
    }
}

/// The picture a quarter the size (16 wide from 64): the colours are weighed on that few pixels.
fn shrink(px: &[u8], w: usize, h: usize) -> Vec<u8> {
    let (tw, th) = (w.div_ceil(4), h.div_ceil(4));
    let mut out = Vec::with_capacity(tw * th * 4);
    for ty in 0..th {
        for tx in 0..tw {
            let (mut sum, mut n) = ([0u32; 4], 0u32);
            for y in ty * 4..(ty * 4 + 4).min(h) {
                for x in tx * 4..(tx * 4 + 4).min(w) {
                    for (c, s) in sum.iter_mut().enumerate() {
                        *s += px[(y * w + x) * 4 + c] as u32;
                    }
                    n += 1;
                }
            }
            out.extend(sum.map(|s| (s / n.max(1)) as u8));
        }
    }
    out
}

/// The part of a picture inside its black bars, as fractions (x, y, width, height). Only real bars count (both
/// sides, over 6% of the picture): a dark cover stays whole. Instant.
pub fn unbar(px: &[u8], w: usize, h: usize) -> [f32; 4] {
    const FULL: [f32; 4] = [0.0, 0.0, 1.0, 1.0];
    if w < 16 || h < 16 || px.len() < w * h * 4 {
        return FULL;
    }
    let dark = |x: usize, y: usize| px[(y * w + x) * 4..(y * w + x) * 4 + 3].iter().all(|&c| c <= 24);
    let dark_row = |y: usize| (0..w).step_by(2).all(|x| dark(x, y));
    let dark_col = |x: usize| (0..h).step_by(2).all(|y| dark(x, y));
    let (mut top, mut bottom, mut left, mut right) = (0, h - 1, 0, w - 1);
    while top < h / 3 && dark_row(top) {
        top += 1;
    }
    while bottom > h * 2 / 3 && dark_row(bottom) {
        bottom -= 1;
    }
    while left < w / 3 && dark_col(left) {
        left += 1;
    }
    while right > w * 2 / 3 && dark_col(right) {
        right -= 1;
    }
    let (fw, fh) = (w as f32, h as f32);
    // (a scan that ran to its limit found no picture edge: that's a dark picture, not a bar)
    let rows = top as f32 > fh * 0.06 && (h - 1 - bottom) as f32 > fh * 0.06 && top < h / 3 && bottom > h * 2 / 3;
    let cols = left as f32 > fw * 0.06 && (w - 1 - right) as f32 > fw * 0.06 && left < w / 3 && right > w * 2 / 3;
    if !rows && !cols {
        return FULL;
    }
    let (y, ch) = if rows { (top as f32 / fh, (bottom + 1 - top) as f32 / fh) } else { (0.0, 1.0) };
    let (x, cw) = if cols { (left as f32 / fw, (right + 1 - left) as f32 / fw) } else { (0.0, 1.0) };
    [x, y, cw, ch]
}

fn hue(r: f64, g: f64, b: f64) -> f64 {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    if d <= 0.0 {
        return 0.0;
    }
    let h = if max == r { (g - b) / d % 6.0 } else if max == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
    (h * 60.0 + 360.0) % 360.0
}

fn bright(r: f64, g: f64, b: f64, to: f64) -> [u8; 3] {
    let k = to / r.max(g).max(b).max(1.0);
    [(r * k).min(255.0) as u8, (g * k).min(255.0) as u8, (b * k).min(255.0) as u8]
}

/// The pixels sorted into twelve hues, each weighted by how vivid it is: (weight, summed r g b) per hue.
fn hues(px: &[u8]) -> [(f64, [f64; 3]); 12] {
    let mut bins = [(0.0, [0.0; 3]); 12];
    for p in px.chunks_exact(4) {
        let (b, g, r) = (p[0] as f64, p[1] as f64, p[2] as f64);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        if max < 40.0 || max - min < 25.0 {
            continue;
        }
        let bin = &mut bins[(hue(r, g, b) / 30.0) as usize % 12];
        let wgt = ((max - min) / max).powi(2) * (max / 255.0);
        bin.0 += wgt;
        for (s, c) in bin.1.iter_mut().zip([r, g, b]) {
            *s += c * wgt;
        }
    }
    bins
}

/// The same colour moved round the wheel and made deeper.
fn shift(c: [u8; 3], degrees: f64, value: f64) -> [u8; 3] {
    let (r, g, b) = (c[0] as f64 / 255.0, c[1] as f64 / 255.0, c[2] as f64 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let s = if max <= 0.0 { 0.0 } else { (max - min) / max };
    let v = max * value;
    let h = (hue(c[0] as f64, c[1] as f64, c[2] as f64) + degrees) % 360.0;
    let cc = v * s;
    let x = cc * (1.0 - (h / 60.0 % 2.0 - 1.0).abs());
    let m = v - cc;
    let (rr, gg, bb) = match h {
        h if h < 60.0 => (cc, x, 0.0),
        h if h < 120.0 => (x, cc, 0.0),
        h if h < 180.0 => (0.0, cc, x),
        h if h < 240.0 => (0.0, x, cc),
        h if h < 300.0 => (x, 0.0, cc),
        _ => (cc, 0.0, x),
    };
    [((rr + m) * 255.0) as u8, ((gg + m) * 255.0) as u8, ((bb + m) * 255.0) as u8]
}

/// Two colours from a small picture's BGRA pixels (about 16 wide): a vivid one that stands for it, and its second
/// (the strongest hue at least 35° away; a one-colour cover gets a neighbour of its own hue; a colourless one, white
/// and silver). Instant.
pub fn accents(px: &[u8]) -> ([u8; 3], [u8; 3]) {
    let (mut r, mut g, mut b, mut total) = (0.0, 0.0, 0.0, 0.0);
    for p in px.chunks_exact(4) {
        let (bb, gg, rr) = (p[0] as f64, p[1] as f64, p[2] as f64);
        let (max, min) = (rr.max(gg).max(bb), rr.min(gg).min(bb));
        if max < 30.0 {
            continue;
        }
        let sat = (max - min) / max;
        let wgt = sat * sat * (max / 255.0) + 0.01;
        r += rr * wgt;
        g += gg * wgt;
        b += bb * wgt;
        total += wgt;
    }
    if total <= 0.0 {
        return (WHITE, SILVER);
    }
    let (r, g, b) = (r / total, g / total, b / total);
    let bins = hues(px);
    let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
    let main = if mx <= 0.0 || (mx - mn) / mx < 0.18 {
        // colours that average out to grey (a busy video frame): its strongest one
        let mut best = 0;
        for k in 1..12 {
            if bins[k].0 > bins[best].0 {
                best = k;
            }
        }
        let (w, s) = bins[best];
        if w < 0.15 {
            return (WHITE, SILVER);
        }
        bright(s[0] / w, s[1] / w, s[2] / w, 245.0)
    } else {
        bright(r, g, b, 245.0)
    };
    if main == WHITE {
        return (WHITE, SILVER);
    }
    let main_hue = hue(main[0] as f64, main[1] as f64, main[2] as f64);
    let mut best: Option<usize> = None;
    for (k, bin) in bins.iter().enumerate() {
        let d = (k as f64 * 30.0 + 15.0 - main_hue).abs();
        if d.min(360.0 - d) < 35.0 || bin.0 < 0.15 {
            continue;
        }
        if best.is_none_or(|b| bin.0 > bins[b].0) {
            best = Some(k);
        }
    }
    let second = match best {
        Some(k) => bright(bins[k].1[0] / bins[k].0, bins[k].1[1] / bins[k].0, bins[k].1[2] / bins[k].0, 235.0),
        None => shift(main, 28.0, 0.85), // one colour: its neighbour on the wheel, a little deeper
    };
    (main, second)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: usize, h: usize, bgr: [u8; 3]) -> Vec<u8> {
        (0..w * h).flat_map(|_| [bgr[0], bgr[1], bgr[2], 255]).collect()
    }

    #[test]
    fn letterbox_bars_are_cut_and_dark_covers_are_not() {
        let (w, h) = (64, 48);
        let mut px = solid(w, h, [200, 120, 40]);
        for y in (0..6).chain(42..48) {
            for x in 0..w {
                px[(y * w + x) * 4..(y * w + x) * 4 + 3].fill(3);
            }
        }
        assert_eq!(unbar(&px, w, h), [0.0, 6.0 / 48.0, 1.0, 36.0 / 48.0]);
        assert_eq!(unbar(&solid(w, h, [2, 2, 2]), w, h), [0.0, 0.0, 1.0, 1.0]); // all dark: whole
        // a bar on one side only isn't letterboxing
        let mut one = solid(w, h, [200, 120, 40]);
        for y in 0..6 {
            for x in 0..w {
                one[(y * w + x) * 4..(y * w + x) * 4 + 3].fill(0);
            }
        }
        assert_eq!(unbar(&one, w, h), [0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn colours_come_out_vivid_or_neutral() {
        assert_eq!(accents(&solid(16, 16, [128, 128, 128])), (WHITE, SILVER));
        assert_eq!(accents(&solid(16, 16, [0, 0, 0])), (WHITE, SILVER));
        let (main, second) = accents(&solid(16, 16, [20, 40, 200])); // a red cover (BGR)
        assert!(main[0] >= 244 && (48..=49).contains(&main[1]) && main[2] == 24, "{main:?}");
        assert_ne!(second, main);
        assert!(second[0] > second[2], "a neighbour of red, not its opposite: {second:?}");
        // half red, half blue: the first is their mix (as in Pixo 2), the second one of the two themselves
        let mut two = solid(16, 8, [20, 30, 220]);
        two.extend(solid(16, 8, [230, 60, 20]));
        let (a, b) = accents(&two);
        assert!(a[0] > 200 && a[2] > 200, "{a:?}");
        assert!((b[0] > 200) != (b[2] > 200) && b[1] < 100, "{b:?}");
    }

    #[test]
    fn a_tiny_png_is_read_and_junk_is_not() {
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
        }
        // a 1×1 red PNG
        let png: [u8; 69] = [
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
            0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
            0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0x00,
            0x00, 0x03, 0x01, 0x01, 0x00, 0xC9, 0xFE, 0x92, 0xEF, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E,
            0x44, 0xAE, 0x42, 0x60, 0x82,
        ];
        let info = analyze(&png).expect("a png");
        assert_eq!((info.width, info.height), (1, 1));
        assert_eq!(info.accent, [245, 0, 0]);
        assert!(analyze(b"<svg xmlns='http://www.w3.org/2000/svg'/>").is_none());
        assert!(analyze(&[]).is_none());
    }
}
