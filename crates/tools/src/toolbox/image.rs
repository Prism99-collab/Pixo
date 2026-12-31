//! Pictures through Windows' own image engine (WIC, reached through WinRT): the photo's turn respected, smooth
//! scaling, sRGB. And PDF pages drawn by Windows' PDF reader. Everything here blocks: worker threads only.

use std::path::Path;
use windows::core::{Error, Result, HRESULT, HSTRING};
use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
use windows::Foundation::{PropertyType, PropertyValue};
use windows::Graphics::Imaging::{
    BitmapAlphaMode, BitmapDecoder, BitmapEncoder, BitmapInterpolationMode, BitmapPixelFormat, BitmapPropertySet, BitmapRotation, BitmapTransform, BitmapTypedValue, ColorManagementMode,
    ExifOrientationMode,
};
use windows::Storage::{FileAccessMode, StorageFile};
use windows::Storage::Streams::{DataReader, FileRandomAccessStream, InMemoryRandomAccessStream};
#[cfg(test)]
use windows::Storage::Streams::DataWriter;

/// A picture's pixels, upright (the camera's turn applied), as straight BGRA.
#[derive(Clone, Debug, Default)]
pub(super) struct Pixels {
    pub bgra: Vec<u8>,
    pub w: u32,
    pub h: u32,
    pub dpi: f64,
    /// Made smaller than the file's picture.
    pub scaled: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Turn {
    None,
    Right,
    Left,
    UpsideDown,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Format {
    Png,
    /// Quality 0 to 1.
    Jpeg(f32),
    Tiff,
}

#[cfg(test)]
fn stream_of(bytes: &[u8]) -> Result<InMemoryRandomAccessStream> {
    let stream = InMemoryRandomAccessStream::new()?;
    // (written through its own writer, so the stream itself still stands at the start)
    let writer = DataWriter::CreateDataWriter(&stream.GetOutputStreamAt(0)?)?;
    writer.WriteBytes(bytes)?;
    writer.StoreAsync()?.get()?;
    writer.FlushAsync()?.get()?;
    Ok(stream)
}

fn bytes_of(stream: &InMemoryRandomAccessStream) -> Result<Vec<u8>> {
    let size = u32::try_from(stream.Size()?).map_err(|_| Error::from(HRESULT(0x8007_000Eu32 as i32)))?;
    let mut out = vec![0u8; size as usize];
    if size > 0 {
        let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
        reader.LoadAsync(size)?.get()?;
        reader.ReadBytes(&mut out)?;
    }
    Ok(out)
}

/// The size a `w` × `h` picture comes out at: fitted so its longest side is `fit_longest` at most, or scaled by
/// `scale`; never bigger than it is. (Halves round to the even number, as the original did.)
pub(super) fn scaled_size(w: u32, h: u32, fit_longest: Option<u32>, scale: f64) -> (u32, u32, bool) {
    let longest = w.max(h);
    let mut k = scale;
    if let Some(fit) = fit_longest.filter(|&fit| longest > fit) {
        k = f64::from(fit) / f64::from(longest);
    }
    let k = k.min(1.0);
    let side = |v: u32| ((f64::from(v) * k).round_ties_even() as u32).max(1);
    (side(w), side(h), k < 1.0)
}

/// WinRT passes the length of a pixel array as a u32.
pub(super) fn byte_len(w: u32, h: u32) -> Option<usize> {
    let n = w.checked_mul(h)?.checked_mul(4)?;
    (n > 0).then_some(n as usize)
}

/// Let the Windows codec seek in the file. Staging both a Vec and a WinRT
/// memory stream kept two full compressed copies alive during the decode.
pub(super) fn decode_file(path: &Path, fit_longest: Option<u32>, scale: f64, turn: Turn) -> Result<Pixels> {
    let full = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let stream = FileRandomAccessStream::OpenAsync(&HSTRING::from(full.as_os_str()), FileAccessMode::Read)?.get()?;
    pixels(BitmapDecoder::CreateAsync(&stream)?.get()?, fit_longest, scale, turn)
}

#[cfg(test)]
pub(super) fn decode(bytes: &[u8], fit_longest: Option<u32>, scale: f64, turn: Turn) -> Result<Pixels> {
    let stream = stream_of(bytes)?;
    pixels(BitmapDecoder::CreateAsync(&stream)?.get()?, fit_longest, scale, turn)
}

fn pixels(dec: BitmapDecoder, fit_longest: Option<u32>, scale: f64, turn: Turn) -> Result<Pixels> {
    // the upright size (a phone photo is often stored on its side with a note to turn it)
    let (w, h) = (dec.OrientedPixelWidth()?, dec.OrientedPixelHeight()?);
    let (ow, oh, scaled) = scaled_size(w, h, fit_longest, scale);
    let expected = byte_len(ow, oh).ok_or_else(|| Error::from(HRESULT(0x8007_0057u32 as i32)))?;
    let t = BitmapTransform::new()?;
    t.SetInterpolationMode(BitmapInterpolationMode::Fant)?;
    t.SetRotation(match turn {
        Turn::None => BitmapRotation::None,
        Turn::Right => BitmapRotation::Clockwise90Degrees,
        Turn::UpsideDown => BitmapRotation::Clockwise180Degrees,
        Turn::Left => BitmapRotation::Clockwise270Degrees,
    })?;
    // the transform's size is before its own turn: the stored picture's sides, swapped when the camera turned it
    let sideways = w != dec.PixelWidth()?;
    if scaled {
        t.SetScaledWidth(if sideways { oh } else { ow })?;
        t.SetScaledHeight(if sideways { ow } else { oh })?;
    }
    let data = dec.GetPixelDataTransformedAsync(BitmapPixelFormat::Bgra8, BitmapAlphaMode::Straight, &t, ExifOrientationMode::RespectExifOrientation, ColorManagementMode::ColorManageToSRgb)?.get()?;
    let detached = data.DetachPixelData()?;
    let (pw, ph) = if matches!(turn, Turn::Right | Turn::Left) { (oh, ow) } else { (ow, oh) };
    if detached.len() != expected {
        return Err(Error::from(HRESULT(0x8000_4005u32 as i32)));
    }
    let mut bgra = Vec::new();
    bgra.try_reserve_exact(expected).map_err(|_| Error::from(HRESULT(0x8007_000Eu32 as i32)))?;
    bgra.extend_from_slice(&detached);
    let dpi = dec.DpiX().ok().filter(|d| *d > 0.0).unwrap_or(96.0);
    Ok(Pixels { bgra, w: pw, h: ph, dpi, scaled })
}

/// Over white (a JPEG has no see-through): transparent parts become white, not black.
pub(super) fn on_white(bgra: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bgra.len());
    for px in bgra.chunks_exact(4) {
        let a = u32::from(px[3]);
        for &c in &px[..3] {
            out.push(((u32::from(c) * a + 255 * (255 - a)) / 255) as u8);
        }
        out.push(255);
    }
    out
}

pub(super) fn has_alpha(bgra: &[u8]) -> bool {
    bgra.chunks_exact(4).any(|px| px[3] < 255)
}

/// The pixels as a PNG, JPEG or TIFF file's bytes.
pub(super) fn encode(p: &Pixels, format: Format) -> Result<Vec<u8>> {
    if byte_len(p.w, p.h) != Some(p.bgra.len()) {
        return Err(Error::from(HRESULT(0x8007_0057u32 as i32)));
    }
    let stream = InMemoryRandomAccessStream::new()?;
    let enc = match format {
        Format::Jpeg(quality) => {
            let options = BitmapPropertySet::new()?;
            options.Insert(&HSTRING::from("ImageQuality"), &BitmapTypedValue::Create(&PropertyValue::CreateSingle(quality)?, PropertyType::Single)?)?;
            BitmapEncoder::CreateWithEncodingOptionsAsync(BitmapEncoder::JpegEncoderId()?, &stream, &options)?.get()?
        }
        Format::Png => BitmapEncoder::CreateAsync(BitmapEncoder::PngEncoderId()?, &stream)?.get()?,
        Format::Tiff => BitmapEncoder::CreateAsync(BitmapEncoder::TiffEncoderId()?, &stream)?.get()?,
    };
    if matches!(format, Format::Jpeg(_)) {
        enc.SetPixelData(BitmapPixelFormat::Bgra8, BitmapAlphaMode::Ignore, p.w, p.h, p.dpi, p.dpi, &on_white(&p.bgra))?;
    } else {
        enc.SetPixelData(BitmapPixelFormat::Bgra8, BitmapAlphaMode::Straight, p.w, p.h, p.dpi, p.dpi, &p.bgra)?;
    }
    enc.FlushAsync()?.get()?;
    bytes_of(&stream)
}

/// Opens a PDF with Windows' PDF reader (for drawing its pages).
pub(super) fn open_pdf(src: &Path) -> Result<PdfDocument> {
    let full = std::path::absolute(src).unwrap_or_else(|_| src.to_path_buf());
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(full.as_os_str()))?.get()?;
    PdfDocument::LoadFromFileAsync(&file)?.get()
}

/// One page drawn as a PNG, twice its size on screen (so text stays sharp), 200 to 4000 pixels wide.
pub(super) fn render_page(pdf: &PdfDocument, index: u32) -> Result<Vec<u8>> {
    let page = pdf.GetPage(index)?;
    let stream = InMemoryRandomAccessStream::new()?;
    let options = PdfPageRenderOptions::new()?;
    options.SetDestinationWidth((f64::from(page.Size()?.Width) * 2.0).clamp(200.0, 4000.0) as u32)?;
    options.SetBitmapEncoderId(BitmapEncoder::PngEncoderId()?)?;
    let drawn = page.RenderWithOptionsToStreamAsync(&stream, &options).and_then(|op| op.get());
    let _ = page.Close();
    drawn?;
    bytes_of(&stream)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_never_grow_and_halves_round_to_even() {
        assert_eq!(scaled_size(4000, 3000, Some(1920), 1.0), (1920, 1440, true));
        assert_eq!(scaled_size(800, 600, Some(1920), 1.0), (800, 600, false));
        assert_eq!(scaled_size(800, 600, None, 0.5), (400, 300, true));
        assert_eq!(scaled_size(5, 3, None, 0.5), (2, 2, true), "2.5 → 2, 1.5 → 2");
        assert_eq!(scaled_size(3, 1, None, 0.25), (1, 1, true), "never 0");
        assert_eq!(scaled_size(100, 50, None, 2.0), (100, 50, false));
        assert_eq!(scaled_size(100, 50, Some(100), 0.5), (50, 25, true), "the fit only matters when it's bigger");
    }

    #[test]
    fn see_through_becomes_white() {
        let px = [0u8, 0, 0, 0, 10, 20, 30, 255, 0, 0, 255, 128];
        assert_eq!(on_white(&px), [255, 255, 255, 255, 10, 20, 30, 255, 127, 127, 255, 255]);
        assert!(has_alpha(&px) && !has_alpha(&px[4..8]));
    }

    // These use the local Windows image engine.

    fn test_picture(w: u32, h: u32) -> Pixels {
        let mut bgra = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                // blue on the left half, red on the right; the top-left quarter see-through
                let left = x < w / 2;
                bgra.extend_from_slice(&[if left { 255 } else { 0 }, 0, if left { 0 } else { 255 }, if left && y < h / 2 { 0 } else { 255 }]);
            }
        }
        Pixels { bgra, w, h, dpi: 96.0, scaled: false }
    }

    #[test]
    fn malformed_pixel_dimensions_are_rejected_before_encoding() {
        assert_eq!(byte_len(0, 1), None);
        assert_eq!(byte_len(u32::MAX, u32::MAX), None);
        assert_eq!(byte_len(32768, 32768), None);
        assert_eq!(byte_len(1920, 1080), Some(8294400));
        assert!(encode(&Pixels { w: 2, h: 2, bgra: vec![0; 15], ..Default::default() }, Format::Png).is_err());
    }

    #[test]
    fn probe_png_round_trip_resize_and_turn() {
        let started = std::time::Instant::now();
        let p = test_picture(64, 32);
        let png = encode(&p, Format::Png).expect("png");
        assert_eq!(&png[..4], &[0x89, b'P', b'N', b'G']);
        let back = decode(&png, None, 1.0, Turn::None).expect("decode");
        assert_eq!((back.w, back.h, back.scaled), (64, 32, false));
        // (a fully see-through pixel's colour isn't kept by every codec: the opaque ones and the alpha are)
        for (a, b) in p.bgra.chunks_exact(4).zip(back.bgra.chunks_exact(4)) {
            assert_eq!(a[3], b[3]);
            if a[3] == 255 {
                assert_eq!(a, b);
            }
        }
        let half = decode(&png, None, 0.5, Turn::None).expect("half");
        assert_eq!((half.w, half.h, half.scaled), (32, 16, true));
        let fit = decode(&png, Some(16), 1.0, Turn::None).expect("fit");
        assert_eq!((fit.w, fit.h), (16, 8));
        // turned right: 32 wide, 64 high, and what was the left (blue, opaque at the bottom) is now at the top
        let right = decode(&png, None, 1.0, Turn::Right).expect("turn");
        assert_eq!((right.w, right.h), (32, 64));
        let at = |p: &Pixels, x: u32, y: u32| p.bgra[((y * p.w + x) * 4) as usize..((y * p.w + x) * 4 + 4) as usize].to_vec();
        assert_eq!(at(&right, 2, 2), [255, 0, 0, 255], "the old bottom-left corner is the new top-left");
        assert_eq!(at(&right, 2, 60), [0, 0, 255, 255], "the old right side is the new bottom");
        assert_eq!(at(&right, 29, 2)[3], 0, "the see-through quarter went to the top-right");
        let down = decode(&png, None, 1.0, Turn::UpsideDown).expect("turn");
        assert_eq!((down.w, down.h, at(&down, 2, 2)), (64, 32, vec![0, 0, 255, 255]));
        println!("png round trip, resize and turns: {} ms", started.elapsed().as_millis());
    }

    #[test]
    fn probe_jpeg_and_tiff() {
        let p = test_picture(64, 32);
        let small = encode(&p, Format::Jpeg(0.3)).expect("jpeg");
        let big = encode(&p, Format::Jpeg(0.98)).expect("jpeg");
        assert_eq!(&small[..2], &[0xFF, 0xD8]);
        assert!(small.len() < big.len(), "quality changes the weight: {} < {}", small.len(), big.len());
        let back = decode(&big, None, 1.0, Turn::None).expect("decode");
        assert_eq!((back.w, back.h), (64, 32));
        let px = &back.bgra[..4];
        assert!(px[0] > 240 && px[1] > 240 && px[2] > 240 && px[3] == 255, "see-through became white, not black: {px:?}");
        let tiff = encode(&p, Format::Tiff).expect("tiff");
        assert!(tiff.starts_with(b"II") || tiff.starts_with(b"MM"));
        assert!(decode(b"this is not a picture", None, 1.0, Turn::None).is_err());
    }
}
