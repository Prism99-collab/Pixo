//! Points and rectangles in device-independent pixels (1 = 1/96 inch).

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

pub const fn pt(x: f32, y: f32) -> Point {
    Point { x, y }
}

impl core::ops::Add for Point {
    type Output = Point;
    fn add(self, o: Point) -> Point {
        pt(self.x + o.x, self.y + o.y)
    }
}

impl core::ops::Sub for Point {
    type Output = Point;
    fn sub(self, o: Point) -> Point {
        pt(self.x - o.x, self.y - o.y)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub w: f32,
    pub h: f32,
}

pub const fn size(w: f32, h: f32) -> Size {
    Size { w, h }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

pub const fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

impl Rect {
    pub const ZERO: Rect = rect(0.0, 0.0, 0.0, 0.0);

    pub fn from_ltrb(l: f32, t: f32, r: f32, b: f32) -> Rect {
        rect(l, t, r - l, b - t)
    }
    pub fn centered(c: Point, w: f32, h: f32) -> Rect {
        rect(c.x - w / 2.0, c.y - h / 2.0, w, h)
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn cx(&self) -> f32 {
        self.x + self.w / 2.0
    }
    pub fn cy(&self) -> f32 {
        self.y + self.h / 2.0
    }
    pub fn center(&self) -> Point {
        pt(self.cx(), self.cy())
    }
    pub fn pos(&self) -> Point {
        pt(self.x, self.y)
    }
    pub fn size(&self) -> Size {
        size(self.w, self.h)
    }
    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.x && p.x < self.right() && p.y >= self.y && p.y < self.bottom()
    }
    pub fn intersects(&self, o: &Rect) -> bool {
        self.x < o.right() && o.x < self.right() && self.y < o.bottom() && o.y < self.bottom()
    }
    pub fn intersect(&self, o: &Rect) -> Rect {
        let l = self.x.max(o.x);
        let t = self.y.max(o.y);
        let r = self.right().min(o.right());
        let b = self.bottom().min(o.bottom());
        rect(l, t, (r - l).max(0.0), (b - t).max(0.0))
    }
    pub fn union(&self, o: &Rect) -> Rect {
        Rect::from_ltrb(self.x.min(o.x), self.y.min(o.y), self.right().max(o.right()), self.bottom().max(o.bottom()))
    }
    /// Shrinks every side by `d` (negative grows).
    pub fn inset(&self, d: f32) -> Rect {
        rect(self.x + d, self.y + d, (self.w - 2.0 * d).max(0.0), (self.h - 2.0 * d).max(0.0))
    }
    pub fn inset_xy(&self, dx: f32, dy: f32) -> Rect {
        rect(self.x + dx, self.y + dy, (self.w - 2.0 * dx).max(0.0), (self.h - 2.0 * dy).max(0.0))
    }
    /// WPF-style margin: left, top, right, bottom.
    pub fn margin(&self, l: f32, t: f32, r: f32, b: f32) -> Rect {
        rect(self.x + l, self.y + t, (self.w - l - r).max(0.0), (self.h - t - b).max(0.0))
    }
    pub fn offset(&self, dx: f32, dy: f32) -> Rect {
        rect(self.x + dx, self.y + dy, self.w, self.h)
    }
    pub fn with_w(&self, w: f32) -> Rect {
        rect(self.x, self.y, w, self.h)
    }
    pub fn with_h(&self, h: f32) -> Rect {
        rect(self.x, self.y, self.w, h)
    }
    /// Scales about its own centre.
    pub fn scaled(&self, s: f32) -> Rect {
        Rect::centered(self.center(), self.w * s, self.h * s)
    }

    // Cutters: take a slice off one side and leave the rest in `self`. Layout by subtraction.
    pub fn cut_left(&mut self, w: f32) -> Rect {
        let w = w.min(self.w);
        let out = rect(self.x, self.y, w, self.h);
        self.x += w;
        self.w -= w;
        out
    }
    pub fn cut_right(&mut self, w: f32) -> Rect {
        let w = w.min(self.w);
        self.w -= w;
        rect(self.x + self.w, self.y, w, self.h)
    }
    pub fn cut_top(&mut self, h: f32) -> Rect {
        let h = h.min(self.h);
        let out = rect(self.x, self.y, self.w, h);
        self.y += h;
        self.h -= h;
        out
    }
    pub fn cut_bottom(&mut self, h: f32) -> Rect {
        let h = h.min(self.h);
        self.h -= h;
        rect(self.x, self.y + self.h, self.w, h)
    }

    /// A `w` x `h` box placed inside by alignment factors (0 = start, 0.5 = centre, 1 = end).
    pub fn place(&self, w: f32, h: f32, ax: f32, ay: f32) -> Rect {
        rect(self.x + (self.w - w) * ax, self.y + (self.h - h) * ay, w, h)
    }
    /// Column `i` of `n` equal columns separated by `gap`.
    pub fn col(&self, i: usize, n: usize, gap: f32) -> Rect {
        let w = (self.w - gap * (n as f32 - 1.0)) / n as f32;
        rect(self.x + (w + gap) * i as f32, self.y, w, self.h)
    }
    /// Row `i` of `n` equal rows separated by `gap`.
    pub fn row(&self, i: usize, n: usize, gap: f32) -> Rect {
        let h = (self.h - gap * (n as f32 - 1.0)) / n as f32;
        rect(self.x, self.y + (h + gap) * i as f32, self.w, h)
    }
    /// Snaps to whole device pixels at `scale`, so hairlines stay sharp.
    pub fn snap(&self, scale: f32) -> Rect {
        let l = (self.x * scale).round() / scale;
        let t = (self.y * scale).round() / scale;
        let r = (self.right() * scale).round() / scale;
        let b = (self.bottom() * scale).round() / scale;
        Rect::from_ltrb(l, t, r, b)
    }
}

pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

/// Maps `v` from `a0..a1` to `b0..b1`, clamped.
pub fn remap(v: f32, a0: f32, a1: f32, b0: f32, b1: f32) -> f32 {
    if (a1 - a0).abs() < f32::EPSILON {
        return b0;
    }
    lerp(b0, b1, clamp01((v - a0) / (a1 - a0)))
}
