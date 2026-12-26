//! What a frame is drawn with. Coordinates are device-independent pixels; Direct2D maps them to the
//! screen's real pixels, so everything stays sharp at any scale.

use windows::core::Interface;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows_numerics::{Matrix3x2, Vector2};

use crate::cache::{Gradient, Key};
use crate::color::{Color, Paint, Stop};
use crate::geom::{pt, rect, Point, Rect, Size};
use crate::gfx::Gfx;
use crate::image::{Fit, Image};
use crate::path::Geometry;
use crate::text::{origin_in, TextLayout, TextStyle};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cap {
    Flat,
    Round,
    Square,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Join {
    Miter,
    Round,
    Bevel,
}

/// How a line is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stroke<'a> {
    pub width: f32,
    pub cap: Cap,
    pub join: Join,
    /// Dash and gap lengths, in multiples of the width (empty: a solid line).
    pub dash: &'a [f32],
    pub dash_offset: f32,
}

impl<'a> Stroke<'a> {
    pub const fn new(width: f32) -> Stroke<'a> {
        Stroke { width, cap: Cap::Flat, join: Join::Miter, dash: &[], dash_offset: 0.0 }
    }
    /// Round ends and corners.
    pub const fn round(width: f32) -> Stroke<'a> {
        Stroke { width, cap: Cap::Round, join: Join::Round, dash: &[], dash_offset: 0.0 }
    }
    pub const fn dash(mut self, dash: &'a [f32], offset: f32) -> Stroke<'a> {
        self.dash = dash;
        self.dash_offset = offset;
        self
    }
    pub const fn cap(mut self, cap: Cap) -> Stroke<'a> {
        self.cap = cap;
        self
    }
    pub const fn join(mut self, join: Join) -> Stroke<'a> {
        self.join = join;
        self
    }
}

enum Pushed {
    Alpha(f32),
    Transform(Matrix3x2),
    Clip,
    Layer,
}

pub struct Canvas<'a> {
    pub g: &'a Gfx,
    scale: f32,
    alpha: f32,
    transform: Matrix3x2,
    stack: Vec<Pushed>,
}

fn d2d_rect(r: Rect) -> D2D_RECT_F {
    D2D_RECT_F { left: r.x, top: r.y, right: r.x + r.w, bottom: r.y + r.h }
}

fn d2d_color(c: Color) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: c.r, g: c.g, b: c.b, a: c.a }
}

fn v(p: Point) -> Vector2 {
    Vector2 { X: p.x, Y: p.y }
}

impl<'a> Canvas<'a> {
    pub(crate) fn new(g: &'a Gfx, scale: f32) -> Canvas<'a> {
        g.caches.borrow_mut().next_frame();
        unsafe { g.dc.SetTransform(&Matrix3x2::identity()) };
        Canvas { g, scale, alpha: 1.0, transform: Matrix3x2::identity(), stack: Vec::new() }
    }

    pub(crate) fn finish(mut self) {
        // anything left pushed is a bug in the caller, but a frame must still end cleanly
        debug_assert!(self.stack.is_empty(), "canvas: {} push without pop", self.stack.len());
        while !self.stack.is_empty() {
            self.pop();
        }
    }

    /// Physical pixels per device-independent pixel.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// One physical pixel, in device-independent pixels: the width of a true hairline.
    pub fn px(&self) -> f32 {
        1.0 / self.scale
    }

    // ───────────────────────────── state ─────────────────────────────

    /// Everything drawn until the matching `pop` is this much more see-through (cheap: no layer).
    pub fn push_alpha(&mut self, a: f32) {
        self.stack.push(Pushed::Alpha(self.alpha));
        self.alpha *= a.clamp(0.0, 1.0);
    }

    pub fn alpha(&self) -> f32 {
        self.alpha
    }

    pub fn push_transform(&mut self, m: Matrix3x2) {
        self.stack.push(Pushed::Transform(self.transform));
        self.transform = m * self.transform;
        unsafe { self.g.dc.SetTransform(&self.transform) };
    }

    pub fn push_translate(&mut self, dx: f32, dy: f32) {
        self.push_transform(Matrix3x2::translation(dx, dy));
    }

    pub fn push_scale(&mut self, sx: f32, sy: f32, center: Point) {
        self.push_transform(Matrix3x2::scale_around(sx, sy, v(center)));
    }

    pub fn push_rotate(&mut self, degrees: f32, center: Point) {
        self.push_transform(Matrix3x2::rotation_around(degrees, v(center)));
    }

    pub fn push_clip(&mut self, r: Rect) {
        unsafe { self.g.dc.PushAxisAlignedClip(&d2d_rect(r), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
        self.stack.push(Pushed::Clip);
    }

    /// Clips to an outline (smooth edges). Costs a layer: use `push_clip` for plain rectangles.
    pub fn push_clip_geom(&mut self, geo: &Geometry) {
        self.push_layer(1.0, Some(geo));
    }

    pub fn push_clip_rrect(&mut self, r: Rect, radius: f32) {
        if radius <= 0.0 {
            return self.push_clip(r);
        }
        unsafe {
            let rr = D2D1_ROUNDED_RECT { rect: d2d_rect(r), radiusX: radius, radiusY: radius };
            match self.g.d2d_factory.CreateRoundedRectangleGeometry(&rr).and_then(|x| x.cast::<ID2D1Geometry>()) {
                Ok(raw) => self.push_layer(1.0, Some(&Geometry { raw, bounds: r })),
                Err(_) => self.push_clip(r),
            }
        }
    }

    /// Draws what follows as one group: faded together (overlaps don't show through) and/or cut to a shape.
    pub fn push_layer(&mut self, opacity: f32, mask: Option<&Geometry>) {
        unsafe {
            let params = D2D1_LAYER_PARAMETERS1 {
                // Limit temporary layers for tiny artwork and gauges. Leave a
                // margin for antialiasing at fractional DPI and during zoom.
                contentBounds: match mask {
                    Some(geo) => d2d_rect(geo.bounds.inset(-2.)),
                    None => D2D_RECT_F { left: -f32::MAX, top: -f32::MAX, right: f32::MAX, bottom: f32::MAX },
                },
                geometricMask: std::mem::ManuallyDrop::new(mask.map(|m| m.raw.clone())),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: opacity.clamp(0.0, 1.0),
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS1_NONE,
            };
            self.g.dc.PushLayer(&params, None);
            drop(std::mem::ManuallyDrop::into_inner(params.geometricMask));
        }
        self.stack.push(Pushed::Layer);
    }

    /// A group whose opacity follows a brush: fades an edge out (a list that scrolls under a soft edge).
    pub fn push_fade(&mut self, bounds: Rect, mask: &Paint) {
        unsafe {
            let brush = self.brush_raw(mask, bounds, 1.0);
            let params = D2D1_LAYER_PARAMETERS1 {
                contentBounds: d2d_rect(bounds),
                geometricMask: std::mem::ManuallyDrop::new(None),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(brush),
                layerOptions: D2D1_LAYER_OPTIONS1_NONE,
            };
            self.g.dc.PushLayer(&params, None);
            drop(std::mem::ManuallyDrop::into_inner(params.opacityBrush));
        }
        self.stack.push(Pushed::Layer);
    }

    /// Undoes the last push.
    pub fn pop(&mut self) {
        match self.stack.pop() {
            Some(Pushed::Alpha(a)) => self.alpha = a,
            Some(Pushed::Transform(m)) => {
                self.transform = m;
                unsafe { self.g.dc.SetTransform(&self.transform) };
            }
            Some(Pushed::Clip) => unsafe { self.g.dc.PopAxisAlignedClip() },
            Some(Pushed::Layer) => unsafe { self.g.dc.PopLayer() },
            None => {}
        }
    }

    // ───────────────────────────── brushes ─────────────────────────────

    fn stops(&self, stops: &[Stop]) -> Option<u64> {
        let mut key = Key::new();
        for s in stops {
            key = key.f32(s.at).f32(s.color.r).f32(s.color.g).f32(s.color.b).f32(s.color.a);
        }
        let mut c = self.g.caches.borrow_mut();
        let frame = c.frame;
        if let Some(g) = c.gradients.get_mut(&key.0) {
            g.used = frame;
            return Some(key.0);
        }
        let raw: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|s| D2D1_GRADIENT_STOP { position: s.at, color: d2d_color(s.color) }).collect();
        let collection = unsafe { self.g.dc.CreateGradientStopCollection(&raw, D2D1_COLOR_SPACE_SRGB, D2D1_COLOR_SPACE_SRGB, D2D1_BUFFER_PRECISION_8BPC_UNORM, D2D1_EXTEND_MODE_CLAMP, D2D1_COLOR_INTERPOLATION_MODE_STRAIGHT).ok()? };
        c.gradients.insert(key.0, Gradient { stops: collection.cast().ok()?, linear: None, radial: None, used: frame });
        Some(key.0)
    }

    fn brush_raw(&self, paint: &Paint, bounds: Rect, alpha: f32) -> Option<ID2D1Brush> {
        unsafe {
            match paint {
                Paint::Solid(c) => {
                    let caches = self.g.caches.borrow();
                    caches.solid.SetColor(&d2d_color(c.fade(alpha)));
                    Some(caches.solid_base.clone())
                }
                Paint::Linear { from, to, stops, absolute } => {
                    let key = self.stops(stops)?;
                    let (p0, p1) = if *absolute { (*from, *to) } else { (pt(bounds.x + from.x * bounds.w, bounds.y + from.y * bounds.h), pt(bounds.x + to.x * bounds.w, bounds.y + to.y * bounds.h)) };
                    let mut c = self.g.caches.borrow_mut();
                    let g = c.gradients.get_mut(&key)?;
                    if g.linear.is_none() {
                        g.linear = self.g.dc.CreateLinearGradientBrush(&D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: v(p0), endPoint: v(p1) }, None, &g.stops).ok();
                    }
                    let b = g.linear.as_ref()?;
                    b.SetStartPoint(v(p0));
                    b.SetEndPoint(v(p1));
                    b.SetOpacity(alpha);
                    b.cast().ok()
                }
                Paint::Radial { center, radius, stops, absolute } => {
                    let key = self.stops(stops)?;
                    let (ctr, rad) = if *absolute { (*center, *radius) } else { (pt(bounds.x + center.x * bounds.w, bounds.y + center.y * bounds.h), pt(radius.x * bounds.w, radius.y * bounds.h)) };
                    let mut c = self.g.caches.borrow_mut();
                    let g = c.gradients.get_mut(&key)?;
                    if g.radial.is_none() {
                        let props = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES { center: v(ctr), gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 }, radiusX: rad.x, radiusY: rad.y };
                        g.radial = self.g.dc.CreateRadialGradientBrush(&props, None, &g.stops).ok();
                    }
                    let b = g.radial.as_ref()?;
                    b.SetCenter(v(ctr));
                    b.SetRadiusX(rad.x);
                    b.SetRadiusY(rad.y);
                    b.SetOpacity(alpha);
                    b.cast().ok()
                }
            }
        }
    }

    fn brush(&self, paint: &Paint, bounds: Rect) -> Option<ID2D1Brush> {
        if self.alpha <= 0.001 {
            return None;
        }
        if let Paint::Solid(c) = paint {
            if c.a <= 0.001 {
                return None;
            }
        }
        self.brush_raw(paint, bounds, self.alpha)
    }

    fn stroke_style(&self, s: &Stroke) -> Option<ID2D1StrokeStyle> {
        if s.cap == Cap::Flat && s.join == Join::Miter && s.dash.is_empty() {
            return None;
        }
        let mut key = Key::new().u32(s.cap as u32).u32(s.join as u32).f32(s.dash_offset);
        for d in s.dash {
            key = key.f32(*d);
        }
        let mut c = self.g.caches.borrow_mut();
        if let Some(st) = c.strokes.get(&key.0) {
            return Some(st.clone());
        }
        let cap = match s.cap {
            Cap::Flat => D2D1_CAP_STYLE_FLAT,
            Cap::Round => D2D1_CAP_STYLE_ROUND,
            Cap::Square => D2D1_CAP_STYLE_SQUARE,
        };
        let props = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: cap,
            endCap: cap,
            dashCap: cap,
            lineJoin: match s.join {
                Join::Miter => D2D1_LINE_JOIN_MITER,
                Join::Round => D2D1_LINE_JOIN_ROUND,
                Join::Bevel => D2D1_LINE_JOIN_BEVEL,
            },
            miterLimit: 10.0,
            dashStyle: if s.dash.is_empty() { D2D1_DASH_STYLE_SOLID } else { D2D1_DASH_STYLE_CUSTOM },
            dashOffset: s.dash_offset,
        };
        let factory: ID2D1Factory = self.g.d2d_factory.cast().ok()?;
        let st = unsafe { factory.CreateStrokeStyle(&props, if s.dash.is_empty() { None } else { Some(s.dash) }).ok()? };
        c.strokes.insert(key.0, st.clone());
        Some(st)
    }

    // ───────────────────────────── shapes ─────────────────────────────

    pub fn fill_rect(&mut self, r: Rect, paint: impl Into<Paint>) {
        let paint = paint.into();
        if let Some(b) = self.brush(&paint, r) {
            unsafe { self.g.dc.FillRectangle(&d2d_rect(r), &b) };
        }
    }

    /// A rounded rectangle (radius 0: a plain one; radius >= half its height: a capsule).
    pub fn fill_rrect(&mut self, r: Rect, radius: f32, paint: impl Into<Paint>) {
        if radius <= 0.0 {
            return self.fill_rect(r, paint);
        }
        let paint = paint.into();
        if let Some(b) = self.brush(&paint, r) {
            let radius = radius.min(r.w / 2.0).min(r.h / 2.0);
            unsafe { self.g.dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: d2d_rect(r), radiusX: radius, radiusY: radius }, &b) };
        }
    }

    /// An outline drawn just inside `r` (like a border), `width` thick.
    pub fn stroke_rrect(&mut self, r: Rect, radius: f32, paint: impl Into<Paint>, width: f32) {
        let paint = paint.into();
        if let Some(b) = self.brush(&paint, r) {
            let inner = r.inset(width / 2.0);
            let radius = (radius - width / 2.0).max(0.0).min(inner.w / 2.0).min(inner.h / 2.0);
            unsafe {
                if radius <= 0.0 {
                    self.g.dc.DrawRectangle(&d2d_rect(inner), &b, width, None);
                } else {
                    self.g.dc.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: d2d_rect(inner), radiusX: radius, radiusY: radius }, &b, width, None);
                }
            }
        }
    }

    /// A rounded rectangle with its own radius per corner: top-left, top-right, bottom-right, bottom-left.
    pub fn fill_rrect4(&mut self, r: Rect, radii: [f32; 4], paint: impl Into<Paint>) {
        if radii.iter().all(|x| (*x - radii[0]).abs() < 0.01) {
            return self.fill_rrect(r, radii[0], paint);
        }
        if let Some(geo) = self.g.rrect4(r, radii) {
            self.fill_geom(&geo, paint);
        }
    }

    pub fn stroke_rrect4(&mut self, r: Rect, radii: [f32; 4], paint: impl Into<Paint>, width: f32) {
        if radii.iter().all(|x| (*x - radii[0]).abs() < 0.01) {
            return self.stroke_rrect(r, radii[0], paint, width);
        }
        let inner = r.inset(width / 2.0);
        if let Some(geo) = self.g.rrect4(inner, radii.map(|x| (x - width / 2.0).max(0.0))) {
            self.stroke_geom(&geo, paint, &Stroke::new(width));
        }
    }

    pub fn fill_ellipse(&mut self, center: Point, rx: f32, ry: f32, paint: impl Into<Paint>) {
        let paint = paint.into();
        let bounds = rect(center.x - rx, center.y - ry, rx * 2.0, ry * 2.0);
        if let Some(b) = self.brush(&paint, bounds) {
            unsafe { self.g.dc.FillEllipse(&D2D1_ELLIPSE { point: v(center), radiusX: rx, radiusY: ry }, &b) };
        }
    }

    pub fn fill_circle(&mut self, center: Point, radius: f32, paint: impl Into<Paint>) {
        self.fill_ellipse(center, radius, radius, paint);
    }

    /// An ellipse filling a box (WPF's Ellipse).
    pub fn fill_oval(&mut self, r: Rect, paint: impl Into<Paint>) {
        self.fill_ellipse(r.center(), r.w / 2.0, r.h / 2.0, paint);
    }

    /// A circle's outline, centred on the radius.
    pub fn stroke_circle(&mut self, center: Point, radius: f32, paint: impl Into<Paint>, s: &Stroke) {
        let paint = paint.into();
        let bounds = rect(center.x - radius, center.y - radius, radius * 2.0, radius * 2.0);
        if let Some(b) = self.brush(&paint, bounds) {
            let style = self.stroke_style(s);
            unsafe { self.g.dc.DrawEllipse(&D2D1_ELLIPSE { point: v(center), radiusX: radius, radiusY: radius }, &b, s.width, style.as_ref()) };
        }
    }

    /// An ellipse's outline drawn just inside a box (WPF's Ellipse with a Stroke).
    pub fn stroke_oval(&mut self, r: Rect, paint: impl Into<Paint>, s: &Stroke) {
        let paint = paint.into();
        if let Some(b) = self.brush(&paint, r) {
            let style = self.stroke_style(s);
            let e = D2D1_ELLIPSE { point: v(r.center()), radiusX: (r.w - s.width) / 2.0, radiusY: (r.h - s.width) / 2.0 };
            unsafe { self.g.dc.DrawEllipse(&e, &b, s.width, style.as_ref()) };
        }
    }

    pub fn line(&mut self, a: Point, b: Point, paint: impl Into<Paint>, s: &Stroke) {
        let paint = paint.into();
        let bounds = Rect::from_ltrb(a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y));
        if let Some(br) = self.brush(&paint, bounds) {
            let style = self.stroke_style(s);
            unsafe { self.g.dc.DrawLine(v(a), v(b), &br, s.width, style.as_ref()) };
        }
    }

    /// An arc of a circle: degrees, 0 = up, clockwise.
    pub fn arc(&mut self, center: Point, radius: f32, start_deg: f32, sweep_deg: f32, paint: impl Into<Paint>, s: &Stroke) {
        if sweep_deg.abs() < 0.01 {
            return;
        }
        if sweep_deg.abs() >= 359.99 {
            return self.stroke_circle(center, radius, paint, s);
        }
        if let Some(geo) = self.g.arc(center, radius, start_deg, sweep_deg) {
            let paint = paint.into();
            let bounds = rect(center.x - radius, center.y - radius, radius * 2.0, radius * 2.0);
            if let Some(b) = self.brush(&paint, bounds) {
                let style = self.stroke_style(s);
                unsafe { self.g.dc.DrawGeometry(&geo.raw, &b, s.width, style.as_ref()) };
            }
        }
    }

    pub fn fill_geom(&mut self, geo: &Geometry, paint: impl Into<Paint>) {
        let paint = paint.into();
        if let Some(b) = self.brush(&paint, geo.bounds) {
            unsafe { self.g.dc.FillGeometry(&geo.raw, &b, None) };
        }
    }

    pub fn stroke_geom(&mut self, geo: &Geometry, paint: impl Into<Paint>, s: &Stroke) {
        let paint = paint.into();
        if let Some(b) = self.brush(&paint, geo.bounds) {
            let style = self.stroke_style(s);
            unsafe { self.g.dc.DrawGeometry(&geo.raw, &b, s.width, style.as_ref()) };
        }
    }

    fn placed(&self, d: &str, at: Point, scale: f32) -> Option<Geometry> {
        let geo = self.g.path(d)?;
        if at == Point::default() && scale == 1.0 {
            return Some(geo);
        }
        let m = Matrix3x2 { M11: scale, M12: 0.0, M21: 0.0, M22: scale, M31: at.x, M32: at.y };
        let raw: ID2D1Geometry = unsafe { self.g.d2d_factory.CreateTransformedGeometry(&geo.raw, &m).ok()?.cast().ok()? };
        let b = geo.bounds;
        Some(Geometry { raw, bounds: rect(at.x + b.x * scale, at.y + b.y * scale, b.w * scale, b.h * scale) })
    }

    /// Fills a path string, its coordinates scaled by `scale` and moved to `at`.
    pub fn fill_path(&mut self, d: &str, at: Point, scale: f32, paint: impl Into<Paint>) {
        if let Some(geo) = self.placed(d, at, scale) {
            self.fill_geom(&geo, paint);
        }
    }

    /// Strokes a path string; the line keeps its width whatever the scale.
    pub fn stroke_path(&mut self, d: &str, at: Point, scale: f32, paint: impl Into<Paint>, s: &Stroke) {
        if let Some(geo) = self.placed(d, at, scale) {
            self.stroke_geom(&geo, paint, s);
        }
    }

    /// A path string scaled evenly to fit a box and centred in it (WPF's Stretch="Uniform"), filled and/or stroked.
    pub fn fit_path(&mut self, d: &str, into: Rect, fill: Option<&Paint>, stroke: Option<(&Paint, &Stroke)>) {
        let Some(geo) = self.g.path(d) else { return };
        let pad = stroke.map(|(_, s)| s.width).unwrap_or(0.0);
        let (bw, bh) = (geo.bounds.w.max(0.001), geo.bounds.h.max(0.001));
        let k = ((into.w - pad) / bw).min((into.h - pad) / bh).max(0.0);
        let at = pt(into.cx() - (geo.bounds.x + bw / 2.0) * k, into.cy() - (geo.bounds.y + bh / 2.0) * k);
        let Some(placed) = self.placed(d, at, k) else { return };
        if let Some(p) = fill {
            self.fill_geom(&placed, p);
        }
        if let Some((p, s)) = stroke {
            self.stroke_geom(&placed, p, s);
        }
    }

    // ───────────────────────────── text ─────────────────────────────

    /// Draws text in a box by the style's alignment. Returns the room the text took.
    pub fn text(&mut self, text: &str, r: Rect, s: &TextStyle) -> Size {
        if text.is_empty() {
            return Size::default();
        }
        let Some(l) = self.g.layout(text, s, r.w, if s.wrap { r.h.max(s.size) } else { f32::INFINITY }) else { return Size::default() };
        self.draw_layout(&l, origin_in(r, &l, s, true), s.color);
        l.size
    }

    /// Draws one line starting at a point (no box: nothing is trimmed or wrapped).
    pub fn text_at(&mut self, text: &str, at: Point, s: &TextStyle) -> Size {
        if text.is_empty() {
            return Size::default();
        }
        let mut plain = *s;
        plain.align = crate::text::Align::Left;
        plain.trim = false;
        plain.wrap = false;
        let Some(l) = self.g.layout(text, &plain, f32::INFINITY, f32::INFINITY) else { return Size::default() };
        self.draw_layout(&l, at, s.color);
        l.size
    }

    pub fn measure(&self, text: &str, s: &TextStyle, max_w: f32) -> Size {
        self.g.measure(text, s, max_w)
    }

    pub fn draw_layout(&mut self, l: &TextLayout, at: Point, color: Color) {
        if let Some(b) = self.brush(&Paint::Solid(color), Rect::ZERO) {
            let mut options = D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT | D2D1_DRAW_TEXT_OPTIONS_CLIP;
            // Keep text attached to its row during fractional translations.
            if (self.transform.M32 * self.scale).fract() != 0. {
                options |= D2D1_DRAW_TEXT_OPTIONS_NO_SNAP;
            }
            unsafe { self.g.dc.DrawTextLayout(v(at), &l.raw, &b, options) };
        }
    }

    // ───────────────────────────── pictures ─────────────────────────────

    /// Draws a picture into a box with rounded corners.
    pub fn image(&mut self, img: &Image, dest: Rect, radius: f32, opacity: f32, fit: Fit) {
        let alpha = self.alpha * opacity;
        if alpha <= 0.001 || dest.w <= 0.0 || dest.h <= 0.0 || img.width == 0 || img.height == 0 {
            return;
        }
        let (iw, ih) = (img.width as f32, img.height as f32);
        let (sx, sy) = match fit {
            Fit::Fill => (dest.w / iw, dest.h / ih),
            Fit::Cover => {
                let k = (dest.w / iw).max(dest.h / ih);
                (k, k)
            }
            Fit::Contain => {
                let k = (dest.w / iw).min(dest.h / ih);
                (k, k)
            }
        };
        let shown = Rect::centered(dest.center(), iw * sx, ih * sy);
        let target = if fit == Fit::Contain { shown } else { dest };
        unsafe {
            // drawn much smaller than it is: the high-quality filter keeps covers and icons smooth
            let interp = if sx < 0.6 { D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC } else { D2D1_INTERPOLATION_MODE_LINEAR };
            let props = D2D1_BITMAP_BRUSH_PROPERTIES1 { extendModeX: D2D1_EXTEND_MODE_CLAMP, extendModeY: D2D1_EXTEND_MODE_CLAMP, interpolationMode: interp };
            let brush_props = D2D1_BRUSH_PROPERTIES { opacity: alpha, transform: Matrix3x2 { M11: sx, M12: 0.0, M21: 0.0, M22: sy, M31: shown.x, M32: shown.y } };
            let Ok(brush) = self.g.dc.CreateBitmapBrush(&img.bmp, Some(&props), Some(&brush_props)) else { return };
            if radius > 0.0 {
                let radius = radius.min(target.w / 2.0).min(target.h / 2.0);
                self.g.dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: d2d_rect(target), radiusX: radius, radiusY: radius }, &brush);
            } else {
                self.g.dc.FillRectangle(&d2d_rect(target), &brush);
            }
        }
    }

    /// A picture filling an ellipse (a round cover, an avatar).
    pub fn image_oval(&mut self, img: &Image, dest: Rect, opacity: f32) {
        self.image(img, dest, dest.w.min(dest.h) / 2.0, opacity, Fit::Cover);
    }

    /// Draws whatever `draw` draws, blurred by `sigma` pixels: a glow, a soft shadow, a frosted picture.
    pub fn blurred(&mut self, sigma: f32, draw: impl FnOnce(&mut Canvas)) {
        if sigma <= 0.05 {
            return draw(self);
        }
        unsafe {
            let dc = &self.g.dc;
            let Ok(list) = dc.CreateCommandList() else { return draw(self) };
            let previous = dc.GetTarget().ok();
            dc.SetTarget(&list);
            let depth = self.stack.len();
            draw(self);
            while self.stack.len() > depth {
                self.pop();
            }
            let closed = list.Close();
            match &previous {
                Some(t) => self.g.dc.SetTarget(t),
                None => self.g.dc.SetTarget(None),
            }
            if closed.is_err() {
                return;
            }
            let effect = {
                let mut c = self.g.caches.borrow_mut();
                if c.blur.is_none() {
                    c.blur = self.g.dc.CreateEffect(&CLSID_D2D1GaussianBlur).ok();
                }
                c.blur.clone()
            };
            let Some(effect) = effect else { return };
            effect.SetInput(0, &list, true);
            let _ = effect.SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &sigma.to_le_bytes());
            let _ = effect.SetValue(D2D1_GAUSSIANBLUR_PROP_OPTIMIZATION.0 as u32, D2D1_PROPERTY_TYPE_ENUM, &(D2D1_GAUSSIANBLUR_OPTIMIZATION_SPEED.0 as u32).to_le_bytes());
            if let Ok(out) = effect.GetOutput() {
                // the list was recorded with the transform already applied
                self.g.dc.SetTransform(&Matrix3x2::identity());
                self.g.dc.DrawImage(&out, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
                self.g.dc.SetTransform(&self.transform);
            }
            effect.SetInput(0, None, true);
        }
    }

    /// A soft glow of a colour behind a rounded box.
    pub fn glow_rrect(&mut self, r: Rect, radius: f32, color: Color, sigma: f32) {
        self.blurred(sigma, |cv| cv.fill_rrect(r, radius, color));
    }
}
