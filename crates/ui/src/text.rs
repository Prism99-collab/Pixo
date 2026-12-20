//! Text through DirectWrite: shaping, font fallback, colour emoji, right-to-left, trimming with an ellipsis.

use std::path::Path;

use windows::core::{Interface, Result, PCWSTR};
use windows::Win32::Graphics::DirectWrite::*;

use crate::cache::{FontSlot, Key};
use crate::color::Color;
use crate::geom::{pt, rect, size, Point, Rect, Size};
use crate::gfx::Gfx;

/// A font slot. The app decides which family sits in each (`Gfx::set_font`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Font(pub u8);

impl Font {
    /// Body text: Segoe UI Variable Text.
    pub const TEXT: Font = Font(0);
    /// Large and numeric text: Segoe UI Variable Display.
    pub const DISPLAY: Font = Font(1);
    /// Segoe Fluent Icons (Segoe MDL2 Assets on Windows 10).
    pub const ICON: Font = Font(2);
    pub const MONO: Font = Font(3);
    /// A theme's own font.
    pub const THEME: Font = Font(4);
    pub const THEME_ALT: Font = Font(5);
    pub const COUNT: usize = 6;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub font: Font,
    pub size: f32,
    /// 100..900 (400 regular, 500 medium, 600 semibold, 700 bold).
    pub weight: u16,
    pub color: Color,
    pub italic: bool,
    /// Digits all the same width, so a clock or a counter doesn't jitter.
    pub tabular: bool,
    pub wrap: bool,
    /// Too long for its box: cut with an ellipsis.
    pub trim: bool,
    pub align: Align,
    /// 0 top, 0.5 middle, 1 bottom of the box it's drawn in.
    pub valign: f32,
    /// Line height in pixels (0: the font's own).
    pub line_height: f32,
    /// At most this many lines when wrapping (0: no limit).
    pub max_lines: u32,
    /// Extra space between characters, in pixels.
    pub tracking: f32,
}

impl TextStyle {
    pub const fn new(size: f32, color: Color) -> TextStyle {
        TextStyle { font: Font::TEXT, size, weight: 400, color, italic: false, tabular: false, wrap: false, trim: false, align: Align::Left, valign: 0.0, line_height: 0.0, max_lines: 0, tracking: 0.0 }
    }
    pub const fn font(mut self, f: Font) -> Self {
        self.font = f;
        self
    }
    pub const fn weight(mut self, w: u16) -> Self {
        self.weight = w;
        self
    }
    pub const fn medium(self) -> Self {
        self.weight(500)
    }
    pub const fn semibold(self) -> Self {
        self.weight(600)
    }
    pub const fn bold(self) -> Self {
        self.weight(700)
    }
    pub const fn color(mut self, c: Color) -> Self {
        self.color = c;
        self
    }
    pub const fn size(mut self, s: f32) -> Self {
        self.size = s;
        self
    }
    pub const fn italic(mut self) -> Self {
        self.italic = true;
        self
    }
    pub const fn tabular(mut self) -> Self {
        self.tabular = true;
        self
    }
    pub const fn wrap(mut self) -> Self {
        self.wrap = true;
        self
    }
    pub const fn trim(mut self) -> Self {
        self.trim = true;
        self
    }
    pub const fn center(mut self) -> Self {
        self.align = Align::Center;
        self
    }
    pub const fn right(mut self) -> Self {
        self.align = Align::Right;
        self
    }
    /// Centred vertically in its box.
    pub const fn middle(mut self) -> Self {
        self.valign = 0.5;
        self
    }
    pub const fn bottom(mut self) -> Self {
        self.valign = 1.0;
        self
    }
    pub const fn line_height(mut self, h: f32) -> Self {
        self.line_height = h;
        self
    }
    pub const fn max_lines(mut self, n: u32) -> Self {
        self.max_lines = n;
        self
    }
    pub const fn tracking(mut self, t: f32) -> Self {
        self.tracking = t;
        self
    }
    /// An icon glyph: the icon font, centred both ways.
    pub const fn icon(size: f32, color: Color) -> TextStyle {
        TextStyle::new(size, color).font(Font::ICON).center().middle()
    }
}

/// Text laid out and measured, ready to draw or to ask where a character is.
#[derive(Clone)]
pub struct TextLayout {
    pub(crate) raw: IDWriteTextLayout,
    /// What the text really takes (width without trailing spaces).
    pub size: Size,
    pub lines: u32,
    /// Offset of the ink from the layout box's left (centred / right-aligned text).
    pub left: f32,
}

impl TextLayout {
    /// The UTF-16 position nearest to a point (relative to the layout's top left).
    pub fn hit(&self, p: Point) -> usize {
        unsafe {
            let mut trailing = Default::default();
            let mut inside = Default::default();
            let mut m = DWRITE_HIT_TEST_METRICS::default();
            if self.raw.HitTestPoint(p.x, p.y, &mut trailing, &mut inside, &mut m).is_err() {
                return 0;
            }
            m.textPosition as usize + if trailing.as_bool() { m.length as usize } else { 0 }
        }
    }

    /// Where the caret stands before UTF-16 position `at`: a rectangle of zero width.
    pub fn caret(&self, at: usize) -> Rect {
        unsafe {
            let (mut x, mut y) = (0.0, 0.0);
            let mut m = DWRITE_HIT_TEST_METRICS::default();
            if self.raw.HitTestTextPosition(at as u32, false, &mut x, &mut y, &mut m).is_err() {
                return Rect::ZERO;
            }
            rect(x, m.top, 0.0, m.height)
        }
    }

    /// The boxes covering UTF-16 positions `from..to` (one per line).
    pub fn range(&self, from: usize, to: usize) -> Vec<Rect> {
        if to <= from {
            return Vec::new();
        }
        unsafe {
            let mut n = 0u32;
            let mut buf = [DWRITE_HIT_TEST_METRICS::default(); 16];
            let mut big: Vec<DWRITE_HIT_TEST_METRICS>;
            let mut slice: &mut [DWRITE_HIT_TEST_METRICS] = &mut buf;
            if self.raw.HitTestTextRange(from as u32, (to - from) as u32, 0.0, 0.0, Some(slice), &mut n).is_err() {
                if n as usize <= slice.len() {
                    return Vec::new();
                }
                big = vec![DWRITE_HIT_TEST_METRICS::default(); n as usize];
                slice = &mut big;
                if self.raw.HitTestTextRange(from as u32, (to - from) as u32, 0.0, 0.0, Some(slice), &mut n).is_err() {
                    return Vec::new();
                }
            }
            slice[..n as usize].iter().map(|m| rect(m.left, m.top, m.width, m.height)).collect()
        }
    }

    /// Top-left of each line, with its height and the UTF-16 length it holds.
    pub fn line_metrics(&self) -> Vec<(f32, u32)> {
        unsafe {
            let mut n = 0u32;
            let mut buf = vec![DWRITE_LINE_METRICS::default(); self.lines.max(1) as usize];
            if self.raw.GetLineMetrics(Some(&mut buf), &mut n).is_err() {
                return Vec::new();
            }
            buf[..n.min(buf.len() as u32) as usize].iter().map(|l| (l.height, l.length)).collect()
        }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn has_family(c: &IDWriteFontCollection, family: &[u16]) -> bool {
    unsafe {
        let mut index = 0u32;
        let mut exists = Default::default();
        c.FindFamilyName(PCWSTR(family.as_ptr()), &mut index, &mut exists).is_ok() && exists.as_bool()
    }
}

fn first_installed(dwrite: &IDWriteFactory, families: &[&str]) -> Vec<u16> {
    unsafe {
        let mut system = None;
        let _ = dwrite.GetSystemFontCollection(&mut system, false);
        if let Some(c) = &system {
            for f in families {
                let w = wide(f);
                if has_family(c, &w) {
                    return w;
                }
            }
        }
    }
    wide(families.last().copied().unwrap_or("Segoe UI"))
}

pub(crate) fn default_fonts(dwrite: &IDWriteFactory) -> Vec<FontSlot> {
    let text = first_installed(dwrite, &["Segoe UI Variable Text", "Segoe UI"]);
    let display = first_installed(dwrite, &["Segoe UI Variable Display", "Segoe UI"]);
    let icon = first_installed(dwrite, &["Segoe Fluent Icons", "Segoe MDL2 Assets"]);
    let mono = first_installed(dwrite, &["Cascadia Mono", "Consolas"]);
    vec![
        FontSlot { family: text.clone(), private: false },
        FontSlot { family: display, private: false },
        FontSlot { family: icon, private: false },
        FontSlot { family: mono, private: false },
        FontSlot { family: text.clone(), private: false },
        FontSlot { family: text, private: false },
    ]
}

impl Gfx {
    /// Keep icons, theme faces and code in their own slots. Falling back to
    /// Default restores the two original cuts, including on GPU replacement.
    pub fn apply_ui_family(&self, family: &str) {
        if self.caches.borrow().ui_family == family {
            return;
        }
        let custom = !family.is_empty() && !family.contains('\0') && self.font_exists(family);
        let mut c = self.caches.borrow_mut();
        c.ui_family = family.to_owned();
        for (slot, fallback) in [(Font::TEXT, "Segoe UI Variable Text"), (Font::DISPLAY, "Segoe UI Variable Display")] {
            let name = if custom { wide(family) } else { first_installed(&self.dwrite, &[fallback, "Segoe UI"]) };
            c.fonts[slot.0 as usize] = FontSlot { family: name, private: false };
        }
        c.reset_text();
    }

    /// Reuse a preview slot per family without evicting the live text cache.
    pub fn preview_font(&self, family: &str) -> Font {
        let family = if family.is_empty() {
            first_installed(&self.dwrite, &["Segoe UI Variable Text", "Segoe UI"])
        } else {
            wide(family)
        };
        let mut c = self.caches.borrow_mut();
        if let Some(index) = c.fonts[Font::COUNT..].iter().position(|f| f.family == family) {
            return Font((Font::COUNT + index) as u8);
        }
        let Ok(slot) = u8::try_from(c.fonts.len()) else { return Font::TEXT };
        c.fonts.push(FontSlot { family, private: false });
        Font(slot)
    }

    /// Puts the first of `families` that exists (among the app's own fonts, then Windows') in a slot.
    /// Returns the family chosen.
    pub fn set_font(&self, slot: Font, families: &[&str]) -> String {
        let mut c = self.caches.borrow_mut();
        let mut chosen = None;
        if let Some(private) = &c.private_fonts {
            for f in families {
                let w = wide(f);
                if has_family(private, &w) {
                    chosen = Some(FontSlot { family: w, private: true });
                    break;
                }
            }
        }
        let slot_new = chosen.unwrap_or_else(|| FontSlot { family: first_installed(&self.dwrite, families), private: false });
        let name = String::from_utf16_lossy(&slot_new.family[..slot_new.family.len().saturating_sub(1)]);
        if let Some(s) = c.fonts.get_mut(slot.0 as usize) {
            *s = slot_new;
        }
        c.reset_text();
        name
    }

    /// Is this family installed in Windows (or among the app's own fonts)?
    pub fn font_exists(&self, family: &str) -> bool {
        let w = wide(family);
        let c = self.caches.borrow();
        if c.private_fonts.as_ref().is_some_and(|p| has_family(p, &w)) {
            return true;
        }
        unsafe {
            let mut system = None;
            let _ = self.dwrite.GetSystemFontCollection(&mut system, false);
            system.is_some_and(|s| has_family(&s, &w))
        }
    }

    /// Every font family installed in Windows, sorted (the font picker in Settings).
    pub fn font_families(&self) -> Vec<String> {
        let mut out = Vec::new();
        unsafe {
            let mut system = None;
            let _ = self.dwrite.GetSystemFontCollection(&mut system, false);
            let Some(c) = system else { return out };
            for i in 0..c.GetFontFamilyCount() {
                let Ok(f) = c.GetFontFamily(i) else { continue };
                let Ok(names) = f.GetFamilyNames() else { continue };
                let mut index = 0u32;
                let mut exists = Default::default();
                let _ = names.FindLocaleName(windows::core::w!("en-us"), &mut index, &mut exists);
                if !exists.as_bool() {
                    index = 0;
                }
                let Ok(len) = names.GetStringLength(index) else { continue };
                let mut buf = vec![0u16; len as usize + 1];
                if names.GetString(index, &mut buf).is_ok() {
                    out.push(String::from_utf16_lossy(&buf[..len as usize]));
                }
            }
        }
        out.sort_by_key(|s| s.to_lowercase());
        out.dedup();
        out
    }

    /// Loads the app's own font files (a theme's fonts) so `set_font` can find their families.
    pub fn load_fonts(&self, files: &[&Path]) -> Result<()> {
        unsafe {
            let f5: IDWriteFactory5 = self.dwrite.cast()?;
            let builder = f5.CreateFontSetBuilder()?;
            for p in files {
                let w = wide(&p.to_string_lossy());
                if let Ok(file) = self.dwrite.CreateFontFileReference(PCWSTR(w.as_ptr()), None) {
                    let _ = builder.AddFontFile(&file);
                }
            }
            let set = builder.CreateFontSet()?;
            let collection = f5.CreateFontCollectionFromFontSet(&set)?;
            let mut c = self.caches.borrow_mut();
            c.private_fonts = Some(collection.cast()?);
            c.reset_text();
            Ok(())
        }
    }

    /// How sharp text is drawn: gamma 1.0..2.2, contrast 0..1; `natural` keeps the font's own widths.
    pub fn set_text_rendering(&self, gamma: f32, contrast: f32, natural: bool) {
        unsafe {
            let mode = if natural { DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC } else { DWRITE_RENDERING_MODE_NATURAL };
            if let Ok(p) = self.dwrite.CreateCustomRenderingParams(gamma, contrast, 0.0, DWRITE_PIXEL_GEOMETRY_FLAT, mode) {
                self.dc.SetTextRenderingParams(&p);
            }
        }
    }

    fn format(&self, s: &TextStyle) -> Option<IDWriteTextFormat> {
        let key = Key::new().u32(s.font.0 as u32).f32(s.size).u32(s.weight as u32).bool(s.italic).bool(s.wrap).bool(s.trim).u32(s.align as u32).f32(s.line_height).0;
        let mut c = self.caches.borrow_mut();
        let frame = c.frame;
        if let Some((f, used)) = c.formats.get_mut(&key) {
            *used = frame;
            return Some(f.clone());
        }
        unsafe {
            // A GPU switch can happen while a font preview popup is open.
            let slot = c.fonts.get(s.font.0 as usize).unwrap_or(&c.fonts[Font::TEXT.0 as usize]);
            let collection = if slot.private { c.private_fonts.clone() } else { None };
            let style = if s.italic { DWRITE_FONT_STYLE_ITALIC } else { DWRITE_FONT_STYLE_NORMAL };
            let f = self
                .dwrite
                .CreateTextFormat(PCWSTR(slot.family.as_ptr()), collection.as_ref(), DWRITE_FONT_WEIGHT(s.weight as i32), style, DWRITE_FONT_STRETCH_NORMAL, s.size.max(1.0), windows::core::w!(""))
                .ok()?;
            let _ = f.SetWordWrapping(if s.wrap { DWRITE_WORD_WRAPPING_WRAP } else { DWRITE_WORD_WRAPPING_NO_WRAP });
            let _ = f.SetTextAlignment(match s.align {
                Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            });
            if s.trim {
                let trimming = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
                if let Ok(sign) = self.dwrite.CreateEllipsisTrimmingSign(&f) {
                    let _ = f.SetTrimming(&trimming, &sign);
                }
            }
            if s.line_height > 0.0 {
                let _ = f.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, s.line_height, s.line_height * 0.8);
            }
            c.formats.insert(key, (f.clone(), frame));
            Some(f)
        }
    }

    /// Lays text out in a box `max_w` wide (f32::INFINITY: as wide as it needs). Cached between frames.
    pub fn layout(&self, text: &str, s: &TextStyle, max_w: f32, max_h: f32) -> Option<TextLayout> {
        // an unbounded box can't centre or trim: measure against a huge one
        let box_w = if max_w.is_finite() { max_w.max(0.0) } else { 100_000.0 };
        let box_h = if max_h.is_finite() { max_h.max(0.0) } else { 100_000.0 };
        let key = Key::new()
            .str(text)
            .u32(s.font.0 as u32)
            .f32(s.size)
            .u32(s.weight as u32)
            .bool(s.italic)
            .bool(s.tabular)
            .bool(s.wrap)
            .bool(s.trim)
            .u32(s.align as u32)
            .f32(s.line_height)
            .u32(s.max_lines)
            .f32(s.tracking)
            .f32((box_w * 4.0).round())
            .f32(if s.max_lines > 0 || s.wrap { (box_h * 4.0).round() } else { 0.0 })
            .0;
        {
            let mut c = self.caches.borrow_mut();
            let frame = c.frame;
            if let Some((l, used)) = c.layouts.get_mut(&key) {
                *used = frame;
                return Some(l.clone());
            }
        }
        let format = self.format(s)?;
        unsafe {
            let w16: Vec<u16> = text.encode_utf16().collect();
            let raw = self.dwrite.CreateTextLayout(&w16, &format, box_w, box_h).ok()?;
            let all = DWRITE_TEXT_RANGE { startPosition: 0, length: w16.len() as u32 };
            if s.tabular {
                let typo = {
                    let mut c = self.caches.borrow_mut();
                    if c.tabular.is_none() {
                        if let Ok(t) = self.dwrite.CreateTypography() {
                            let _ = t.AddFontFeature(DWRITE_FONT_FEATURE { nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES, parameter: 1 });
                            c.tabular = Some(t);
                        }
                    }
                    c.tabular.clone()
                };
                if let Some(t) = typo {
                    let _ = raw.SetTypography(&t, all);
                }
            }
            if s.tracking != 0.0 {
                if let Ok(l1) = raw.cast::<IDWriteTextLayout1>() {
                    let _ = l1.SetCharacterSpacing(0.0, s.tracking, 0.0, all);
                }
            }
            if s.max_lines > 0 && s.wrap {
                // cut to the lines asked for: shrink the box to their height so trimming takes over
                let mut lines = vec![DWRITE_LINE_METRICS::default(); s.max_lines as usize + 1];
                let mut n = 0u32;
                let _ = raw.GetLineMetrics(Some(&mut lines), &mut n);
                if n > s.max_lines {
                    let h: f32 = lines[..s.max_lines as usize].iter().map(|l| l.height).sum();
                    let _ = raw.SetMaxHeight(h + 0.5);
                    if !s.trim {
                        let trimming = DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
                        if let Ok(sign) = self.dwrite.CreateEllipsisTrimmingSign(&format) {
                            let _ = raw.SetTrimming(&trimming, &sign);
                        }
                    }
                }
            }
            let mut m = DWRITE_TEXT_METRICS::default();
            raw.GetMetrics(&mut m).ok()?;
            let shown_h = if s.max_lines > 0 && s.wrap { m.height.min(raw.GetMaxHeight()) } else { m.height };
            let layout = TextLayout { raw, size: size(m.width.min(box_w), shown_h), lines: m.lineCount, left: m.left };
            let mut c = self.caches.borrow_mut();
            let frame = c.frame;
            c.layouts.insert(key, (layout.clone(), frame));
            Some(layout)
        }
    }

    /// The room a piece of text takes.
    pub fn measure(&self, text: &str, s: &TextStyle, max_w: f32) -> Size {
        if text.is_empty() {
            return size(0.0, self.line_height(s));
        }
        self.layout(text, s, max_w, f32::INFINITY).map(|l| l.size).unwrap_or_default()
    }

    /// One line's height in this style.
    pub fn line_height(&self, s: &TextStyle) -> f32 {
        if s.line_height > 0.0 {
            return s.line_height;
        }
        self.layout("X", s, f32::INFINITY, f32::INFINITY).map(|l| l.size.h).unwrap_or(s.size * 1.33)
    }
}

/// Byte offset in `s` -> UTF-16 position.
pub fn utf16_pos(s: &str, byte: usize) -> usize {
    s[..byte.min(s.len())].encode_utf16().count()
}

/// UTF-16 position -> byte offset in `s` (clamped, never inside a character).
pub fn byte_pos(s: &str, utf16: usize) -> usize {
    let mut n = 0;
    for (i, ch) in s.char_indices() {
        if n >= utf16 {
            return i;
        }
        n += ch.len_utf16();
    }
    s.len()
}

pub(crate) fn origin_in(r: Rect, l: &TextLayout, s: &TextStyle, boxed: bool) -> Point {
    // a layout made for the box's width already places its lines by alignment; one made unbounded starts at x
    let x = if boxed { r.x } else { r.x - l.left };
    pt(x, r.y + (r.h - l.size.h) * s.valign)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_positions_round_trip() {
        let s = "a😀é";
        assert_eq!(utf16_pos(s, 1), 1);
        assert_eq!(utf16_pos(s, 5), 3);
        assert_eq!(byte_pos(s, 3), 5);
        assert_eq!(byte_pos(s, 2), 5, "never inside a surrogate pair");
        assert_eq!(byte_pos(s, 99), s.len());
    }
}
