//! Shapes: a builder for custom outlines, and a parser for the path strings the designs are written in
//! ("M2,8 Q11,0.4 20,8 ...", the same mini-language as SVG and XAML).

use windows::core::Interface;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows_numerics::Vector2;

use crate::cache::Key;
use crate::geom::{pt, Point, Rect};
use crate::gfx::Gfx;

/// A finished outline, ready to fill, stroke or clip to.
#[derive(Clone)]
pub struct Geometry {
    pub(crate) raw: ID2D1Geometry,
    pub bounds: Rect,
}

pub struct PathBuilder {
    geo: ID2D1PathGeometry,
    sink: ID2D1GeometrySink,
    open: bool,
    start: Point,
    cur: Point,
}

fn v(p: Point) -> Vector2 {
    Vector2 { X: p.x, Y: p.y }
}

impl PathBuilder {
    pub fn new(g: &Gfx) -> Option<PathBuilder> {
        unsafe {
            let geo: ID2D1PathGeometry = g.d2d_factory.CreatePathGeometry().ok()?.cast().ok()?;
            let sink = geo.Open().ok()?;
            Some(PathBuilder { geo, sink, open: false, start: Point::default(), cur: Point::default() })
        }
    }

    /// Fill overlapping parts by the non-zero rule instead of even-odd.
    pub fn winding(self) -> Self {
        unsafe { self.sink.SetFillMode(D2D1_FILL_MODE_WINDING) };
        self
    }

    pub fn move_to(&mut self, p: Point) -> &mut Self {
        unsafe {
            if self.open {
                self.sink.EndFigure(D2D1_FIGURE_END_OPEN);
            }
            self.sink.BeginFigure(v(p), D2D1_FIGURE_BEGIN_FILLED);
        }
        self.open = true;
        self.start = p;
        self.cur = p;
        self
    }

    fn ensure(&mut self) {
        if !self.open {
            let p = self.cur;
            self.move_to(p);
        }
    }

    pub fn line_to(&mut self, p: Point) -> &mut Self {
        self.ensure();
        unsafe { self.sink.AddLine(v(p)) };
        self.cur = p;
        self
    }

    pub fn quad_to(&mut self, c: Point, p: Point) -> &mut Self {
        self.ensure();
        unsafe { self.sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: v(c), point2: v(p) }) };
        self.cur = p;
        self
    }

    pub fn cubic_to(&mut self, c1: Point, c2: Point, p: Point) -> &mut Self {
        self.ensure();
        unsafe { self.sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: v(c1), point2: v(c2), point3: v(p) }) };
        self.cur = p;
        self
    }

    /// An elliptical arc to `p` (SVG's A command): `large` picks the long way round, `clockwise` the direction.
    pub fn arc_to(&mut self, p: Point, rx: f32, ry: f32, rotation_deg: f32, large: bool, clockwise: bool) -> &mut Self {
        self.ensure();
        unsafe {
            self.sink.AddArc(&D2D1_ARC_SEGMENT {
                point: v(p),
                size: D2D_SIZE_F { width: rx, height: ry },
                rotationAngle: rotation_deg,
                sweepDirection: if clockwise { D2D1_SWEEP_DIRECTION_CLOCKWISE } else { D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE },
                arcSize: if large { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL },
            })
        };
        self.cur = p;
        self
    }

    pub fn close(&mut self) -> &mut Self {
        if self.open {
            unsafe { self.sink.EndFigure(D2D1_FIGURE_END_CLOSED) };
            self.open = false;
            self.cur = self.start;
        }
        self
    }

    pub fn current(&self) -> Point {
        self.cur
    }

    pub fn finish(mut self) -> Option<Geometry> {
        unsafe {
            if self.open {
                self.sink.EndFigure(D2D1_FIGURE_END_OPEN);
                self.open = false;
            }
            self.sink.Close().ok()?;
            let b = self.geo.GetBounds(None).ok()?;
            let bounds = if b.right >= b.left { Rect::from_ltrb(b.left, b.top, b.right, b.bottom) } else { Rect::ZERO };
            Some(Geometry { raw: self.geo.cast().ok()?, bounds })
        }
    }
}

struct Scanner<'a> {
    s: &'a [u8],
    i: usize,
}

impl Scanner<'_> {
    fn skip(&mut self) {
        while self.i < self.s.len() && (self.s[self.i].is_ascii_whitespace() || self.s[self.i] == b',') {
            self.i += 1;
        }
    }

    fn command(&mut self) -> Option<u8> {
        self.skip();
        let c = *self.s.get(self.i)?;
        if c.is_ascii_alphabetic() {
            self.i += 1;
            Some(c)
        } else {
            None
        }
    }

    fn more_numbers(&mut self) -> bool {
        self.skip();
        matches!(self.s.get(self.i), Some(c) if c.is_ascii_digit() || *c == b'-' || *c == b'+' || *c == b'.')
    }

    fn number(&mut self) -> Option<f32> {
        self.skip();
        let start = self.i;
        if matches!(self.s.get(self.i), Some(b'-') | Some(b'+')) {
            self.i += 1;
        }
        let mut dot = false;
        while let Some(&c) = self.s.get(self.i) {
            if c.is_ascii_digit() {
                self.i += 1;
            } else if c == b'.' && !dot {
                dot = true;
                self.i += 1;
            } else if (c == b'e' || c == b'E') && self.i > start {
                self.i += 1;
                if matches!(self.s.get(self.i), Some(b'-') | Some(b'+')) {
                    self.i += 1;
                }
            } else {
                break;
            }
        }
        std::str::from_utf8(&self.s[start..self.i]).ok()?.parse().ok()
    }

    /// An arc flag: a single 0 or 1, which may be glued to the next number.
    fn flag(&mut self) -> Option<bool> {
        self.skip();
        match self.s.get(self.i) {
            Some(b'0') => {
                self.i += 1;
                Some(false)
            }
            Some(b'1') => {
                self.i += 1;
                Some(true)
            }
            _ => None,
        }
    }

    fn point(&mut self, rel: bool, cur: Point) -> Option<Point> {
        let x = self.number()?;
        let y = self.number()?;
        Some(if rel { pt(cur.x + x, cur.y + y) } else { pt(x, y) })
    }
}

/// Builds the outline a path string describes. Returns None for a string that isn't one.
pub fn parse_path(g: &Gfx, d: &str) -> Option<Geometry> {
    let mut b = PathBuilder::new(g)?;
    let mut sc = Scanner { s: d.as_bytes(), i: 0 };
    let mut cmd = 0u8;
    let mut last_ctrl: Option<Point> = None; // for S / T
    let mut last_was_cubic = false;
    loop {
        if let Some(c) = sc.command() {
            cmd = c;
            if c == b'F' {
                // fill rule: F1 = non-zero
                if sc.number()? as i32 == 1 {
                    unsafe { b.sink.SetFillMode(D2D1_FILL_MODE_WINDING) };
                }
                continue;
            }
            if c == b'Z' || c == b'z' {
                b.close();
                last_ctrl = None;
                continue;
            }
        } else if !sc.more_numbers() {
            break;
        } else if cmd == 0 {
            return None;
        }
        let rel = cmd.is_ascii_lowercase();
        let cur = b.current();
        match cmd.to_ascii_uppercase() {
            b'M' => {
                let p = sc.point(rel, cur)?;
                b.move_to(p);
                // further pairs after a move are lines
                cmd = if rel { b'l' } else { b'L' };
                last_ctrl = None;
            }
            b'L' => {
                let p = sc.point(rel, cur)?;
                b.line_to(p);
                last_ctrl = None;
            }
            b'H' => {
                let x = sc.number()?;
                b.line_to(pt(if rel { cur.x + x } else { x }, cur.y));
                last_ctrl = None;
            }
            b'V' => {
                let y = sc.number()?;
                b.line_to(pt(cur.x, if rel { cur.y + y } else { y }));
                last_ctrl = None;
            }
            b'C' => {
                let c1 = sc.point(rel, cur)?;
                let c2 = sc.point(rel, cur)?;
                let p = sc.point(rel, cur)?;
                b.cubic_to(c1, c2, p);
                last_ctrl = Some(c2);
                last_was_cubic = true;
            }
            b'S' => {
                let c1 = match last_ctrl {
                    Some(c) if last_was_cubic => pt(2.0 * cur.x - c.x, 2.0 * cur.y - c.y),
                    _ => cur,
                };
                let c2 = sc.point(rel, cur)?;
                let p = sc.point(rel, cur)?;
                b.cubic_to(c1, c2, p);
                last_ctrl = Some(c2);
                last_was_cubic = true;
            }
            b'Q' => {
                let c = sc.point(rel, cur)?;
                let p = sc.point(rel, cur)?;
                b.quad_to(c, p);
                last_ctrl = Some(c);
                last_was_cubic = false;
            }
            b'T' => {
                let c = match last_ctrl {
                    Some(c) if !last_was_cubic => pt(2.0 * cur.x - c.x, 2.0 * cur.y - c.y),
                    _ => cur,
                };
                let p = sc.point(rel, cur)?;
                b.quad_to(c, p);
                last_ctrl = Some(c);
                last_was_cubic = false;
            }
            b'A' => {
                let rx = sc.number()?;
                let ry = sc.number()?;
                let rot = sc.number()?;
                let large = sc.flag()?;
                let sweep = sc.flag()?;
                let p = sc.point(rel, cur)?;
                b.arc_to(p, rx, ry, rot, large, sweep);
                last_ctrl = None;
            }
            _ => return None,
        }
    }
    b.finish()
}

impl Gfx {
    /// The outline for a path string, parsed once and kept.
    pub fn path(&self, d: &str) -> Option<Geometry> {
        let key = Key::new().str(d).0;
        {
            let mut c = self.caches.borrow_mut();
            let frame = c.frame;
            if let Some((geo, bounds, used)) = c.paths.get_mut(&key) {
                *used = frame;
                return Some(Geometry { raw: geo.cast().ok()?, bounds: *bounds });
            }
        }
        let geo = parse_path(self, d)?;
        let mut c = self.caches.borrow_mut();
        let frame = c.frame;
        c.paths.insert(key, (geo.raw.cast().ok()?, geo.bounds, frame));
        Some(geo)
    }

    /// A rectangle with a radius for each corner: top-left, top-right, bottom-right, bottom-left.
    pub fn rrect4(&self, r: Rect, radii: [f32; 4]) -> Option<Geometry> {
        let max = r.w.min(r.h) / 2.0;
        let [tl, tr, br, bl] = radii.map(|x| x.clamp(0.0, max));
        let mut b = PathBuilder::new(self)?;
        b.move_to(pt(r.x + tl, r.y));
        b.line_to(pt(r.right() - tr, r.y));
        if tr > 0.0 {
            b.arc_to(pt(r.right(), r.y + tr), tr, tr, 0.0, false, true);
        }
        b.line_to(pt(r.right(), r.bottom() - br));
        if br > 0.0 {
            b.arc_to(pt(r.right() - br, r.bottom()), br, br, 0.0, false, true);
        }
        b.line_to(pt(r.x + bl, r.bottom()));
        if bl > 0.0 {
            b.arc_to(pt(r.x, r.bottom() - bl), bl, bl, 0.0, false, true);
        }
        b.line_to(pt(r.x, r.y + tl));
        if tl > 0.0 {
            b.arc_to(pt(r.x + tl, r.y), tl, tl, 0.0, false, true);
        }
        b.close();
        b.finish()
    }

    /// A closed polygon through `points`.
    pub fn polygon(&self, points: &[Point]) -> Option<Geometry> {
        let mut b = PathBuilder::new(self)?;
        let (first, rest) = points.split_first()?;
        b.move_to(*first);
        for p in rest {
            b.line_to(*p);
        }
        b.close();
        b.finish()
    }

    /// An open arc of a circle: angles in degrees, 0 = up, clockwise (a gauge, a progress ring).
    pub fn arc(&self, center: Point, radius: f32, start_deg: f32, sweep_deg: f32) -> Option<Geometry> {
        let sweep = sweep_deg.clamp(-359.99, 359.99);
        let at = |deg: f32| {
            let a = (deg - 90.0).to_radians();
            pt(center.x + radius * a.cos(), center.y + radius * a.sin())
        };
        let mut b = PathBuilder::new(self)?;
        b.move_to(at(start_deg));
        b.arc_to(at(start_deg + sweep), radius, radius, 0.0, sweep.abs() > 180.0, sweep > 0.0);
        b.finish()
    }
}
