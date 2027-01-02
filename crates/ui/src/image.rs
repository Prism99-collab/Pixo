//! Pictures: decoded by Windows' own codecs (PNG, JPEG, BMP, GIF, ICO, WebP where installed), kept on the
//! graphics card. Decoding can shrink on the way in, so a 3000-pixel cover costs what a 300-pixel one does.

use std::path::Path;

use windows::core::{Interface, PCWSTR};
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::HBITMAP;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::UI::WindowsAndMessaging::HICON;

use crate::gfx::Gfx;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// Stretched to the box.
    Fill,
    /// Fills the box, cropping what doesn't fit.
    Cover,
    /// Whole picture inside the box.
    Contain,
}

/// A picture ready to draw. Cloning is cheap (the pixels are shared).
#[derive(Clone)]
pub struct Image {
    pub(crate) bmp: ID2D1Bitmap1,
    pub width: u32,
    pub height: u32,
}

/// Pixels decoded for looking at (a cover's colours), not for drawing: premultiplied BGRA, top row first.
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

impl Gfx {
    fn converted(wic: &IWICImagingFactory, source: &IWICBitmapSource, max_px: u32) -> Option<IWICFormatConverter> {
        unsafe {
            let (mut w, mut h) = (0u32, 0u32);
            source.GetSize(&mut w, &mut h).ok()?;
            if w == 0 || h == 0 {
                return None;
            }
            let mut src: IWICBitmapSource = source.clone();
            if max_px > 0 && (w > max_px || h > max_px) {
                let k = max_px as f32 / w.max(h) as f32;
                let scaler = wic.CreateBitmapScaler().ok()?;
                scaler.Initialize(source, ((w as f32 * k).round() as u32).max(1), ((h as f32 * k).round() as u32).max(1), WICBitmapInterpolationModeFant).ok()?;
                src = scaler.cast().ok()?;
            }
            let conv = wic.CreateFormatConverter().ok()?;
            conv.Initialize(&src, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeMedianCut).ok()?;
            Some(conv)
        }
    }

    fn from_source(&self, source: &IWICBitmapSource, max_px: u32) -> Option<Image> {
        unsafe {
            let conv = Self::converted(&self.wic, source, max_px)?;
            let bmp = self.dc.CreateBitmapFromWicBitmap(&conv, None).ok()?;
            let size = bmp.GetPixelSize();
            Some(Image { bmp, width: size.width, height: size.height })
        }
    }

    fn decoder_frame(&self, decoder: &IWICBitmapDecoder) -> Option<IWICBitmapSource> {
        unsafe { decoder.GetFrame(0).ok()?.cast().ok() }
    }

    fn decode_bytes(&self, bytes: &[u8]) -> Option<IWICBitmapSource> {
        if bytes.is_empty() || bytes.len() > u32::MAX as usize { return None; }
        unsafe {
            let stream = self.wic.CreateStream().ok()?;
            stream.InitializeFromMemory(bytes).ok()?;
            let decoder = self.wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()?;
            self.decoder_frame(&decoder)
        }
    }

    /// Decodes a picture held in memory. `max_px` caps its longer side (0: as it is).
    pub fn image_from_bytes(&self, bytes: &[u8], max_px: u32) -> Option<Image> {
        // the stream reads `bytes` lazily: the bitmap is made before this returns
        let frame = self.decode_bytes(bytes)?;
        self.from_source(&frame, max_px)
    }

    pub fn image_from_file(&self, path: &Path, max_px: u32) -> Option<Image> {
        unsafe {
            let wide: Vec<u16> = path.as_os_str().to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
            let decoder = self.wic.CreateDecoderFromFilename(PCWSTR(wide.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
            let frame = self.decoder_frame(&decoder)?;
            self.from_source(&frame, max_px)
        }
    }

    /// From premultiplied BGRA pixels, top row first.
    pub fn image_from_bgra(&self, width: u32, height: u32, bgra: &[u8]) -> Option<Image> {
        // Validate the pitch and total before handing a raw pointer to Direct2D.
        let pitch = width.checked_mul(4)?;
        let required = pitch.checked_mul(height)?;
        if required == 0 || bgra.len() < required as usize {
            return None;
        }
        unsafe {
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
                ..Default::default()
            };
            let bmp = self.dc.CreateBitmap(D2D_SIZE_U { width, height }, Some(bgra.as_ptr() as *const _), pitch, &props).ok()?;
            Some(Image { bmp, width, height })
        }
    }

    /// An app's icon. The caller keeps (and frees) the HICON.
    pub fn image_from_hicon(&self, icon: HICON) -> Option<Image> {
        unsafe {
            let wic_bmp = self.wic.CreateBitmapFromHICON(icon).ok()?;
            self.from_source(&wic_bmp.cast().ok()?, 0)
        }
    }

    /// A thumbnail from the shell. The caller keeps (and frees) the HBITMAP.
    pub fn image_from_hbitmap(&self, bitmap: HBITMAP, has_alpha: bool) -> Option<Image> {
        unsafe {
            let alpha = if has_alpha { WICBitmapUsePremultipliedAlpha } else { WICBitmapIgnoreAlpha };
            let wic_bmp = self.wic.CreateBitmapFromHBITMAP(bitmap, windows::Win32::Graphics::Gdi::HPALETTE::default(), alpha).ok()?;
            self.from_source(&wic_bmp.cast().ok()?, 0)
        }
    }

    /// Decodes to raw pixels (for reading a cover's colours), shrunk to `max_px`.
    pub fn pixels_from_bytes(&self, bytes: &[u8], max_px: u32) -> Option<Pixels> {
        let frame = self.decode_bytes(bytes)?;
        let conv = Self::converted(&self.wic, &frame, max_px)?;
        Pixels::copy(&conv)
    }
}

impl Pixels {
    /// Decode a bounded preview on a worker. No graphics device crosses threads.
    pub fn from_file(path: &Path, max_px: u32) -> Option<Self> {
        Self::on_worker(max_px, |wic| unsafe {
            let wide: Vec<_> = path.as_os_str().to_string_lossy().encode_utf16().chain([0]).collect();
            wic.CreateDecoderFromFilename(PCWSTR(wide.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()
        })
    }

    /// As with from_file, all WIC objects are released before leaving the
    /// worker's apartment. The source bytes stay borrowed through CopyPixels.
    pub fn from_bytes(bytes: &[u8], max_px: u32) -> Option<Self> {
        if bytes.is_empty() || bytes.len() > u32::MAX as usize { return None; }
        Self::on_worker(max_px, |wic| unsafe {
            let stream = wic.CreateStream().ok()?;
            stream.InitializeFromMemory(bytes).ok()?;
            wic.CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand).ok()
        })
    }

    fn on_worker(max_px: u32, decode: impl FnOnce(&IWICImagingFactory) -> Option<IWICBitmapDecoder>) -> Option<Self> {
        use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
        if max_px == 0 { return None; }
        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) { unsafe { CoUninitialize() } }
        }
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
            let _apartment = Apartment;
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
            let decoder = decode(&wic)?;
            let frame = decoder.GetFrame(0).ok()?.cast().ok()?;
            // Keep COM releases ahead of CoUninitialize, including on Rust
            // 2021 where a tail-expression temporary can outlive locals.
            let converted = Gfx::converted(&wic, &frame, max_px)?;
            Self::copy(&converted)
        }
    }

    fn copy(conv: &IWICFormatConverter) -> Option<Self> {
        unsafe {
            let (mut w, mut h) = (0u32, 0u32);
            conv.GetSize(&mut w, &mut h).ok()?;
            let pitch = w.checked_mul(4)?;
            let len = pitch.checked_mul(h)? as usize;
            if len == 0 { return None; }
            let mut bgra = Vec::new();
            bgra.try_reserve_exact(len).ok()?;
            bgra.resize(len, 0);
            conv.CopyPixels(std::ptr::null(), pitch, &mut bgra).ok()?;
            Some(Pixels { width: w, height: h, bgra })
        }
    }
}

#[test]
fn upload_rejects_invalid_sizes_before_calling_direct2d() {
    crate::win::init_com();
    let gfx = Gfx::new(true).unwrap();
    for (w, h) in [(0, 1), (1, 0), (1, 2), (u32::MAX, 2), (32768, 32768)] {
        assert!(gfx.image_from_bgra(w, h, &[0; 4]).is_none());
    }
    assert!(gfx.image_from_bgra(1, 1, &[0; 4]).is_some());
    assert!(gfx.pixels_from_bytes(&[], 64).is_none());
}
