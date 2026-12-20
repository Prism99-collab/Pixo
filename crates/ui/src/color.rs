//! Straight-alpha sRGB colours and the paints built from them.

use crate::geom::{lerp, Point};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

impl Color {
    pub const TRANSPARENT: Color = Color { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };
    pub const WHITE: Color = Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
    pub const BLACK: Color = Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };

    pub const fn rgba(r: f32, g: f32, b: f32, a: f32) -> Color {
        Color { r, g, b, a }
    }

    /// With this alpha instead (0..1).
    pub const fn a(self, a: f32) -> Color {
        Color { a, ..self }
    }
    /// Alpha multiplied by `k`.
    pub fn fade(self, k: f32) -> Color {
        Color { a: self.a * k, ..self }
    }
    pub fn mix(self, o: Color, t: f32) -> Color {
        Color { r: lerp(self.r, o.r, t), g: lerp(self.g, o.g, t), b: lerp(self.b, o.b, t), a: lerp(self.a, o.a, t) }
    }
    /// Brighter (k > 0, toward white) or darker (k < 0, toward black), alpha kept.
    pub fn shade(self, k: f32) -> Color {
        let t = if k >= 0.0 { 1.0 } else { 0.0 };
        let k = k.abs().min(1.0);
        Color { r: lerp(self.r, t, k), g: lerp(self.g, t, k), b: lerp(self.b, t, k), a: self.a }
    }
    pub fn luma(self) -> f32 {
        0.2126 * self.r + 0.7152 * self.g + 0.0722 * self.b
    }
    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", (self.r * 255.0).round() as u8, (self.g * 255.0).round() as u8, (self.b * 255.0).round() as u8)
    }

    /// "#RRGGBB" or "#AARRGGBB" (the order WPF and the settings file use), with or without the '#'.
    pub fn parse(s: &str) -> Option<Color> {
        let s = s.trim().trim_start_matches('#');
        let v = u32::from_str_radix(s, 16).ok()?;
        match s.len() {
            6 => Some(rgb(v)),
            8 => Some(argb(v)),
            3 => {
                let (r, g, b) = ((v >> 8) & 0xF, (v >> 4) & 0xF, v & 0xF);
                Some(rgb((r * 17) << 16 | (g * 17) << 8 | b * 17))
            }
            _ => None,
        }
    }

    pub fn from_hsv(h: f32, s: f32, v: f32) -> Color {
        let h = h.rem_euclid(360.0) / 60.0;
        let c = v * s;
        let x = c * (1.0 - (h % 2.0 - 1.0).abs());
        let (r, g, b) = match h as u32 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        let m = v - c;
        Color::rgba(r + m, g + m, b + m, 1.0)
    }

    /// Hue in degrees, saturation and value in 0..1.
    pub fn to_hsv(self) -> (f32, f32, f32) {
        let max = self.r.max(self.g).max(self.b);
        let min = self.r.min(self.g).min(self.b);
        let d = max - min;
        let h = if d < 1e-6 {
            0.0
        } else if max == self.r {
            60.0 * ((self.g - self.b) / d).rem_euclid(6.0)
        } else if max == self.g {
            60.0 * ((self.b - self.r) / d + 2.0)
        } else {
            60.0 * ((self.r - self.g) / d + 4.0)
        };
        (h, if max <= 0.0 { 0.0 } else { d / max }, max)
    }
}

/// 0xRRGGBB, opaque.
pub const fn rgb(v: u32) -> Color {
    Color { r: ((v >> 16) & 0xFF) as f32 / 255.0, g: ((v >> 8) & 0xFF) as f32 / 255.0, b: (v & 0xFF) as f32 / 255.0, a: 1.0 }
}

/// 0xAARRGGBB, the order of a WPF "#AARRGGBB" colour.
pub const fn argb(v: u32) -> Color {
    Color { r: ((v >> 16) & 0xFF) as f32 / 255.0, g: ((v >> 8) & 0xFF) as f32 / 255.0, b: (v & 0xFF) as f32 / 255.0, a: ((v >> 24) & 0xFF) as f32 / 255.0 }
}

/// White at this alpha: the ink most of the notch is drawn in.
pub const fn white(a: f32) -> Color {
    Color { r: 1.0, g: 1.0, b: 1.0, a }
}

pub const fn black(a: f32) -> Color {
    Color { r: 0.0, g: 0.0, b: 0.0, a }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop {
    pub at: f32,
    pub color: Color,
}

pub const fn stop(at: f32, color: Color) -> Stop {
    Stop { at, color }
}

/// What a shape is filled or stroked with. Gradient points are relative to the shape's bounds
/// (0,0 = top left, 1,1 = bottom right) unless `absolute` is set, like WPF's brushes.
#[derive(Clone, Debug, PartialEq)]
pub enum Paint {
    Solid(Color),
    Linear { from: Point, to: Point, stops: Vec<Stop>, absolute: bool },
    Radial { center: Point, radius: Point, stops: Vec<Stop>, absolute: bool },
}

impl Paint {
    /// Top to bottom.
    pub fn vertical(stops: &[Stop]) -> Paint {
        Paint::Linear { from: Point { x: 0.5, y: 0.0 }, to: Point { x: 0.5, y: 1.0 }, stops: stops.to_vec(), absolute: false }
    }
    /// Left to right.
    pub fn horizontal(stops: &[Stop]) -> Paint {
        Paint::Linear { from: Point { x: 0.0, y: 0.5 }, to: Point { x: 1.0, y: 0.5 }, stops: stops.to_vec(), absolute: false }
    }
    /// Top left to bottom right.
    pub fn diagonal(stops: &[Stop]) -> Paint {
        Paint::Linear { from: Point { x: 0.0, y: 0.0 }, to: Point { x: 1.0, y: 1.0 }, stops: stops.to_vec(), absolute: false }
    }
    pub fn linear(from: Point, to: Point, stops: &[Stop]) -> Paint {
        Paint::Linear { from, to, stops: stops.to_vec(), absolute: false }
    }
    /// From the centre out to the bounds' edge.
    pub fn radial(stops: &[Stop]) -> Paint {
        Paint::Radial { center: Point { x: 0.5, y: 0.5 }, radius: Point { x: 0.5, y: 0.5 }, stops: stops.to_vec(), absolute: false }
    }
    /// A soft glow: `c` at the centre fading to nothing at the edge.
    pub fn glow(c: Color) -> Paint {
        Paint::radial(&[stop(0.0, c), stop(1.0, c.a(0.0))])
    }
}

impl From<Color> for Paint {
    fn from(c: Color) -> Paint {
        Paint::Solid(c)
    }
}

impl From<&Paint> for Paint {
    fn from(p: &Paint) -> Paint {
        p.clone()
    }
}
