//! The graphics device: Direct3D 11 + Direct2D + DirectWrite + DirectComposition, shared by every Pixo window.
//!
//! A window's pixels live in a composition swap chain, so Windows' compositor shows them straight from the
//! graphics card with real per-pixel transparency. Nothing is drawn unless a frame is asked for: at rest the
//! app renders zero frames.

use std::cell::RefCell;
use std::path::Path;

use windows::core::{Interface, Result, PCWSTR};
use windows::Win32::Foundation::{GENERIC_WRITE, HMODULE, HWND};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

use crate::cache::Caches;
use crate::canvas::Canvas;

pub struct Gfx {
    pub d3d: ID3D11Device,
    pub dxgi_device: IDXGIDevice,
    pub dxgi_factory: IDXGIFactory2,
    pub d2d_factory: ID2D1Factory1,
    pub d2d_device: ID2D1Device,
    pub dc: ID2D1DeviceContext,
    pub dwrite: IDWriteFactory,
    pub wic: IWICImagingFactory,
    pub dcomp: IDCompositionDevice,
    /// False when Windows fell back to its software renderer (no usable graphics card, a remote desktop).
    pub hardware: bool,
    pub(crate) caches: RefCell<Caches>,
}

/// Only the free-threaded D3D device crosses threads. Direct2D and the
/// composition surfaces are created and owned by the window thread.
pub struct HardwareDevice(ID3D11Device);

impl HardwareDevice {
    pub fn create() -> Result<Self> {
        let mut device = None;
        unsafe {
            D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut device), None, None)?;
        }
        device.map(Self).ok_or_else(windows::core::Error::empty)
    }

    pub fn finish(self) -> Result<Gfx> {
        Gfx::from_device(self.0, true)
    }
}

impl Gfx {
    /// Creates the device. COM must be initialised on this thread. `software` forces the CPU renderer.
    pub fn new(software: bool) -> Result<Gfx> {
        if !software {
            if let Ok(device) = HardwareDevice::create() {
                return device.finish();
            }
        }
        let mut device = None;
        unsafe {
            D3D11CreateDevice(None, D3D_DRIVER_TYPE_WARP, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut device), None, None)?;
        }
        Self::from_device(device.ok_or_else(windows::core::Error::empty)?, false)
    }

    fn from_device(d3d: ID3D11Device, hardware: bool) -> Result<Gfx> {
        unsafe {
            let dxgi_device: IDXGIDevice = d3d.cast()?;
            let dxgi_factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
            let d2d_factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let d2d_device = d2d_factory.CreateDevice(&dxgi_device)?;
            let dc = d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            // a see-through surface can't use ClearType (it needs to know what's behind): greyscale, like Pixo 2
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            dc.SetUnitMode(D2D1_UNIT_MODE_DIPS);
            let dwrite: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let dcomp: IDCompositionDevice = DCompositionCreateDevice(&dxgi_device)?;
            let caches = RefCell::new(Caches::new(&dc, &dwrite)?);
            Ok(Gfx { d3d, dxgi_device, dxgi_factory, d2d_factory, d2d_device, dc, dwrite, wic, dcomp, hardware, caches })
        }
    }

    /// True once the graphics device is gone (driver update, card removed): the app builds a new `Gfx`.
    pub fn lost(&self) -> bool {
        unsafe { self.d3d.GetDeviceRemovedReason().is_err() }
    }

    pub fn trim_inactive(&self) {
        self.caches.borrow_mut().trim_inactive();
    }

    /// Lets go of cached text layouts, brushes and geometries not used lately (called when the notch has rested a while).
    pub fn trim(&self) {
        self.caches.borrow_mut().trim();
        unsafe {
            self.d2d_device.ClearResources(0);
            if let Ok(d) = self.dxgi_device.cast::<IDXGIDevice3>() {
                d.Trim();
            }
        }
    }

    /// A picture to draw into, off screen: every page and theme can be looked at without touching the desktop.
    pub fn offscreen(&self, width_px: u32, height_px: u32, scale: f32) -> Result<Offscreen> {
        unsafe {
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0 * scale,
                dpiY: 96.0 * scale,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET,
                ..Default::default()
            };
            let bitmap = self.dc.CreateBitmap(D2D_SIZE_U { width: width_px.max(1), height: height_px.max(1) }, None, 0, &props)?;
            Ok(Offscreen { bitmap, width: width_px.max(1), height: height_px.max(1), scale })
        }
    }
}

/// One window's drawing surface.
pub struct Surface {
    swap: IDXGISwapChain1,
    target: Option<ID2D1Bitmap1>,
    topmost: bool,
    _comp_target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
}

impl Surface {
    /// `hwnd` must have been created with WS_EX_NOREDIRECTIONBITMAP. Sizes are physical pixels.
    pub fn new(g: &Gfx, hwnd: HWND, width: u32, height: u32, scale: f32) -> Result<Surface> {
        Self::attach(g, hwnd, width, height, scale, g.hardware)
    }

    // Keep the current target alive during device recovery. Its slot is occupied
    // even when both the old and new devices use hardware acceleration.
    pub fn replacement(&self, g: &Gfx, hwnd: HWND, width: u32, height: u32, scale: f32) -> Result<Surface> {
        Self::attach(g, hwnd, width, height, scale, !self.topmost)
    }

    fn attach(g: &Gfx, hwnd: HWND, width: u32, height: u32, scale: f32, topmost: bool) -> Result<Surface> {
        unsafe {
            let (width, height) = (width.max(1), height.max(1));
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: width,
                Height: height,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                ..Default::default()
            };
            let swap = g.dxgi_factory.CreateSwapChainForComposition(&g.d3d, &desc, None)?;
            // Windows permits one target on either side of child windows.
            // The first software frame remains visible until the GPU surface is ready.
            let comp_target = g.dcomp.CreateTargetForHwnd(hwnd, topmost)?;
            let visual = g.dcomp.CreateVisual()?;
            visual.SetContent(&swap)?;
            comp_target.SetRoot(&visual)?;
            g.dcomp.Commit()?;
            Ok(Surface { topmost, swap, target: None, _comp_target: comp_target, _visual: visual, width, height, scale })
        }
    }

    /// The window changed size or moved to a screen with another scale.
    pub fn resize(&mut self, g: &Gfx, width: u32, height: u32, scale: f32) -> Result<()> {
        let (width, height) = (width.max(1), height.max(1));
        self.scale = scale;
        if width == self.width && height == self.height {
            if self.target.is_some() {
                // same pixels, another scale: only the target's DPI changes
                self.target = None;
            }
            return Ok(());
        }
        unsafe {
            g.dc.SetTarget(None);
            self.target = None;
            self.swap.ResizeBuffers(0, width, height, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))?;
        }
        self.width = width;
        self.height = height;
        Ok(())
    }

    fn target(&mut self, g: &Gfx) -> Result<ID2D1Bitmap1> {
        if let Some(t) = &self.target {
            return Ok(t.clone());
        }
        unsafe {
            let back: IDXGISurface = self.swap.GetBuffer(0)?;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0 * self.scale,
                dpiY: 96.0 * self.scale,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            let t = g.dc.CreateBitmapFromDxgiSurface(&back, Some(&props))?;
            self.target = Some(t.clone());
            Ok(t)
        }
    }

    /// Starts a frame: the whole surface is cleared to fully transparent.
    pub fn begin<'a>(&mut self, g: &'a Gfx) -> Result<Canvas<'a>> {
        let t = self.target(g)?;
        unsafe {
            g.dc.SetTarget(&t);
            g.dc.SetDpi(96.0 * self.scale, 96.0 * self.scale);
            g.dc.BeginDraw();
            g.dc.Clear(None);
        }
        Ok(Canvas::new(g, self.scale))
    }

    /// Ends the frame and shows it at the screen's next refresh. An error means the device was lost.
    pub fn present(&mut self, g: &Gfx, canvas: Canvas<'_>) -> Result<()> {
        canvas.finish();
        unsafe {
            let drawn = g.dc.EndDraw(None, None);
            g.dc.SetTarget(None);
            // flip model: the back buffer changes every frame, so the target is taken again next time
            self.target = None;
            drawn?;
            self.swap.Present(1, DXGI_PRESENT(0)).ok()
        }
    }
}

/// A bitmap drawn into off screen, saved as a PNG.
pub struct Offscreen {
    bitmap: ID2D1Bitmap1,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
}

impl Offscreen {
    pub fn begin<'a>(&self, g: &'a Gfx) -> Canvas<'a> {
        unsafe {
            g.dc.SetTarget(&self.bitmap);
            g.dc.SetDpi(96.0 * self.scale, 96.0 * self.scale);
            g.dc.BeginDraw();
            g.dc.Clear(None);
        }
        Canvas::new(g, self.scale)
    }

    pub fn end(&self, g: &Gfx, canvas: Canvas<'_>) -> Result<()> {
        canvas.finish();
        unsafe {
            let drawn = g.dc.EndDraw(None, None);
            g.dc.SetTarget(None);
            drawn
        }
    }

    /// The pixels as straight-alpha BGRA, top row first.
    pub fn pixels(&self, g: &Gfx) -> Result<Vec<u8>> {
        unsafe {
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED },
                dpiX: 96.0,
                dpiY: 96.0,
                bitmapOptions: D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            let cpu = g.dc.CreateBitmap(D2D_SIZE_U { width: self.width, height: self.height }, None, 0, &props)?;
            cpu.CopyFromBitmap(None, &self.bitmap, None)?;
            let map = cpu.Map(D2D1_MAP_OPTIONS_READ)?;
            let (w, h) = (self.width as usize, self.height as usize);
            let mut out = vec![0u8; w * h * 4];
            for y in 0..h {
                let row = std::slice::from_raw_parts(map.bits.add(y * map.pitch as usize), w * 4);
                let dst = &mut out[y * w * 4..(y + 1) * w * 4];
                for x in 0..w {
                    let (b, gr, r, a) = (row[x * 4] as u32, row[x * 4 + 1] as u32, row[x * 4 + 2] as u32, row[x * 4 + 3] as u32);
                    if a == 0 {
                        continue;
                    }
                    // un-premultiply, rounding to nearest
                    dst[x * 4] = ((b * 255 + a / 2) / a).min(255) as u8;
                    dst[x * 4 + 1] = ((gr * 255 + a / 2) / a).min(255) as u8;
                    dst[x * 4 + 2] = ((r * 255 + a / 2) / a).min(255) as u8;
                    dst[x * 4 + 3] = a as u8;
                }
            }
            cpu.Unmap()?;
            Ok(out)
        }
    }

    pub fn save_png(&self, g: &Gfx, path: &Path) -> Result<()> {
        let mut pixels = self.pixels(g)?;
        save_png(g, path, self.width, self.height, &mut pixels)
    }
}

/// Writes straight-alpha BGRA pixels as a PNG.
pub fn save_png(g: &Gfx, path: &Path, width: u32, height: u32, bgra: &mut [u8]) -> Result<()> {
    unsafe {
        let wide: Vec<u16> = path.as_os_str().to_string_lossy().encode_utf16().chain(std::iter::once(0)).collect();
        let stream = g.wic.CreateStream()?;
        stream.InitializeFromFilename(PCWSTR(wide.as_ptr()), GENERIC_WRITE.0)?;
        let encoder = g.wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.ok_or_else(windows::core::Error::empty)?;
        frame.Initialize(None)?;
        frame.SetSize(width, height)?;
        let mut format = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut format)?;
        frame.WritePixels(height, width * 4, bgra)?;
        frame.Commit()?;
        encoder.Commit()
    }
}
