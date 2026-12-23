//! Device objects kept between frames: brushes, gradient stops, text formats and layouts, path geometries,
//! stroke styles. Building one costs microseconds; a frame uses hundreds, so each is made once and reused.
//! Anything not used for a while is dropped by `trim` (the notch at rest holds almost nothing).

use std::collections::HashMap;

use windows::core::{Interface, Result};
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;

use crate::geom::Rect;
use crate::text::TextLayout;

/// FNV-1a, fed by hand: the cache keys are small and this needs no allocation.
#[derive(Clone, Copy)]
pub struct Key(pub u64);

impl Key {
    pub const fn new() -> Key {
        Key(0xcbf29ce484222325)
    }
    pub fn bytes(mut self, b: &[u8]) -> Key {
        for &x in b {
            self.0 ^= x as u64;
            self.0 = self.0.wrapping_mul(0x100000001b3);
        }
        self
    }
    pub fn str(self, s: &str) -> Key {
        self.bytes(s.as_bytes()).u32(s.len() as u32)
    }
    pub fn u32(self, v: u32) -> Key {
        self.bytes(&v.to_le_bytes())
    }
    pub fn u64(self, v: u64) -> Key {
        self.bytes(&v.to_le_bytes())
    }
    pub fn f32(self, v: f32) -> Key {
        self.u32(v.to_bits())
    }
    pub fn bool(self, v: bool) -> Key {
        self.bytes(&[v as u8])
    }
}

impl Default for Key {
    fn default() -> Self {
        Key::new()
    }
}

pub(crate) struct Gradient {
    pub stops: ID2D1GradientStopCollection,
    pub linear: Option<ID2D1LinearGradientBrush>,
    pub radial: Option<ID2D1RadialGradientBrush>,
    pub used: u64,
}

pub(crate) struct FontSlot {
    /// Family name, zero-terminated UTF-16.
    pub family: Vec<u16>,
    /// The app's own fonts (None: Windows' fonts).
    pub private: bool,
}

// Charge notes, streamed messages and pasted text to a separate source-byte
// budget. Even a 2 KB edit creates a new DirectWrite layout for every revision.
const DOCUMENT_MIN: usize = 512;
const DOCUMENT_BUDGET: usize = 256 * 1024;

pub(crate) struct Caches {
    pub solid: ID2D1SolidColorBrush,
    pub solid_base: ID2D1Brush,
    pub frame: u64,
    pub gradients: HashMap<u64, Gradient>,
    pub formats: HashMap<u64, (IDWriteTextFormat, u64)>,
    pub layouts: HashMap<u64, (TextLayout, u64)>,
    // Track large retained documents separately from short widget labels.
    long_text: Vec<(u64, usize)>,
    document_bytes: usize,
    pub paths: HashMap<u64, (ID2D1PathGeometry, Rect, u64)>,
    pub strokes: HashMap<u64, ID2D1StrokeStyle>,
    pub fonts: Vec<FontSlot>,
    pub ui_family: String,
    pub private_fonts: Option<IDWriteFontCollection>,
    pub tabular: Option<IDWriteTypography>,
    pub blur: Option<ID2D1Effect>,
}

impl Caches {
    pub fn new(dc: &ID2D1DeviceContext, dwrite: &IDWriteFactory) -> Result<Caches> {
        unsafe {
            let solid = dc.CreateSolidColorBrush(&Default::default(), None)?;
            let solid_base: ID2D1Brush = solid.cast()?;
            let fonts = crate::text::default_fonts(dwrite);
            Ok(Caches {
                solid,
                solid_base,
                frame: 0,
                gradients: HashMap::new(),
                formats: HashMap::new(),
                layouts: HashMap::new(),
                long_text: Vec::new(),
                document_bytes: 0,
                paths: HashMap::new(),
                strokes: HashMap::new(),
                fonts,
                ui_family: String::new(),
                private_fonts: None,
                tabular: None,
                blur: None,
            })
        }
    }

    pub fn cache_layout(&mut self, key: u64, layout: TextLayout, bytes: usize) {
        // Only called on a layout miss. Prune the index at eviction time,
        // instead of looking up every document again on every insertion.
        debug_assert!(!self.layouts.contains_key(&key));
        if bytes >= DOCUMENT_MIN {
            self.document_bytes += bytes;
            self.long_text.push((key, bytes));
        }
        self.layouts.insert(key, (layout, self.frame));
    }

    fn prune_document_index(&mut self) {
        self.long_text.retain(|(key, bytes)| {
            if self.layouts.contains_key(key) { return true; }
            self.document_bytes -= bytes;
            false
        });
    }

    /// Keep recent versions of a large note out of the 512-label cache budget.
    /// Never evict a layout drawn last frame, including a single huge document.
    fn compact_documents(&mut self) {
        let mut budget = DOCUMENT_BUDGET;
        let now = self.frame;
        for (key, bytes) in &self.long_text {
            if now - self.layouts[key].1 <= 1 {
                budget = budget.saturating_sub(*bytes);
            }
        }
        for (key, bytes) in self.long_text.iter().rev() {
            if now - self.layouts[key].1 > 1 {
                if *bytes <= budget { budget -= *bytes; }
                else { self.layouts.remove(key); }
            }
        }
        self.prune_document_index();
    }

    /// Keep the active frame and recently drawn neighbours. Animated colours,
    /// paths and live numbers can otherwise produce thousands of one-use keys.
    pub fn next_frame(&mut self) {
        self.frame += 1;
        if self.document_bytes > DOCUMENT_BUDGET && self.long_text.len() > 1 {
            self.compact_documents();
        }
        // Spread COM releases over separate frames. Under pressure, clean up
        // each table once per four frames to avoid large 32-frame bursts.
        let now = self.frame;
        let periodic = now % 256 < 4;
        match now % 4 {
            0 if periodic || self.layouts.len() > 512 => {
                let age = if self.layouts.len() > 512 { 8 } else { 256 };
                self.layouts.retain(|_, (_, used)| now - *used <= age);
                self.prune_document_index();
            }
            1 if periodic || self.gradients.len() > 128 => {
                let age = if self.gradients.len() > 128 { 4 } else { 256 };
                self.gradients.retain(|_, g| now - g.used <= age);
            }
            2 if periodic || self.paths.len() > 256 => {
                let age = if self.paths.len() > 256 { 8 } else { 512 };
                self.paths.retain(|_, (_, _, used)| now - *used <= age);
            }
            3 if periodic || self.formats.len() > 128 => {
                let age = if self.formats.len() > 128 { 32 } else { 256 };
                self.formats.retain(|_, (_, used)| now - *used <= age);
            }
            _ => {}
        }
    }

    // A playing track can keep the closed notch animating indefinitely.
    // Keep recent frames warm without retaining the expanded pages' resources.
    pub fn trim_inactive(&mut self) {
        let oldest = self.frame.saturating_sub(3);
        self.layouts.retain(|_, (_, used)| *used >= oldest);
        self.prune_document_index();
        self.gradients.retain(|_, g| g.used >= oldest);
        self.paths.retain(|_, (_, _, used)| *used >= oldest);
        self.formats.retain(|_, (_, used)| *used >= oldest);
    }

    /// At rest return large table allocations as well as the COM objects.
    pub fn trim(&mut self) {
        self.layouts = HashMap::new();
        self.long_text = Vec::new();
        self.document_bytes = 0;
        self.gradients = HashMap::new();
        self.paths = HashMap::new();
        self.formats = HashMap::new();
        self.strokes = HashMap::new();
        self.blur = None;
    }

    /// A font or the text settings changed: every layout is stale.
    pub fn reset_text(&mut self) {
        self.layouts.clear();
        self.long_text.clear();
        self.document_bytes = 0;
        self.formats.clear();
    }
}

#[test]
fn hot_layouts_survive_pressure_and_trim_releases_storage() {
    crate::win::init_com();
    let g = crate::Gfx::new(true).unwrap();
    let style = crate::TextStyle::new(12., crate::Color::WHITE);
    let layout = g.layout("active", &style, 120., 20.).unwrap();
    let mut c = g.caches.borrow_mut();
    c.layouts.clear();
    // Reuse one layout object to test retention without allocating hundreds of layouts.
    for key in 0..513 {
        c.layouts.insert(key, (layout.clone(), 0));
    }
    c.frame = 31;
    c.layouts.get_mut(&0).unwrap().1 = 31;
    c.next_frame();
    assert_eq!(c.layouts.len(), 1);
    assert!(c.layouts.contains_key(&0));
    c.trim();
    assert_eq!(c.layouts.capacity(), 0);
}

#[test]
fn edited_messages_share_a_byte_budget_and_kept_text_stays_hot() {
    crate::win::init_com();
    let g = crate::Gfx::new(true).unwrap();
    let style = crate::TextStyle::new(12., crate::Color::WHITE);
    let layout = g.layout("active", &style, 120., 20.).unwrap();
    let mut c = g.caches.borrow_mut();
    c.cache_layout(1, layout.clone(), 2048);
    for key in 2..=320 {
        let now = c.frame;
        c.layouts.get_mut(&1).unwrap().1 = now;
        c.cache_layout(key, layout.clone(), 2048);
        c.next_frame();
        assert!(c.document_bytes <= DOCUMENT_BUDGET);
    }
    assert_eq!(c.long_text.len(), 128);
    assert!(c.layouts.contains_key(&1));
    assert!(!c.layouts.contains_key(&192));
    assert!(c.layouts.contains_key(&320));
    c.trim_inactive();
    assert_eq!(c.document_bytes, 4 * 2048);
    c.reset_text();
    assert_eq!(c.document_bytes, 0);
}

#[test]
fn animated_labels_are_recycled_before_a_long_burst_builds_up() {
    crate::win::init_com();
    let g = crate::Gfx::new(true).unwrap();
    let style = crate::TextStyle::new(12., crate::Color::WHITE);
    let layout = g.layout("active", &style, 120., 20.).unwrap();
    let mut c = g.caches.borrow_mut();
    c.reset_text();
    // Simulate 24 changing labels/frame using one shared test object.
    let mut peak = 0;
    for frame in 0..64 {
        for i in 0..24 { c.cache_layout(frame * 24 + i, layout.clone(), 10); }
        peak = peak.max(c.layouts.len());
        c.next_frame();
    }
    assert_eq!(peak, 576);
    assert!(c.layouts.contains_key(&(63 * 24)));
}

#[test]
fn large_revisions_do_not_displace_the_active_document_or_labels() {
    crate::win::init_com();
    let g = crate::Gfx::new(true).unwrap();
    let style = crate::TextStyle::new(12., crate::Color::WHITE);
    let layout = g.layout("active", &style, 120., 20.).unwrap();
    let mut c = g.caches.borrow_mut();
    c.cache_layout(1, layout.clone(), 10);
    for key in 2..102 {
        c.cache_layout(key, layout.clone(), 100_000);
        c.next_frame();
        assert!(c.long_text.len() <= 2);
        assert!(c.layouts.contains_key(&key));
    }
    c.cache_layout(102, layout.clone(), 1_000_000);
    c.next_frame();
    assert_eq!(c.long_text, [(102, 1_000_000)]);
    assert!(c.layouts.contains_key(&1));
    c.trim_inactive();
    assert!(c.layouts.contains_key(&102));
    assert!(!c.layouts.contains_key(&1));
    c.reset_text();
    assert!(c.long_text.is_empty());
}
