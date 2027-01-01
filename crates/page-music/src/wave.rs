//! Disc view meters. Wide curves use page coordinates to keep stroke weights
//! independent of track length. Compact designs use a 26 × 16 local space.

use std::f32::consts::{PI, TAU};

use pixo_ui::{pt, rect, stop, Canvas, Cap, Color, Join, Paint, PathBuilder, Point, Rect, Stroke};

use crate::logic::level_at;

pub const W: f32 = 26.0;
pub const H: f32 = 16.0;
/// Where Mirror's bars stand (a little below the middle: the reflection is shorter than the bars).
const MIRROR_LINE: f32 = 10.4;

pub(super) fn bounds(area: Rect) -> Rect {
    let width = (area.w * 0.66).clamp(104., 164.).min(area.w);
    let height = area.h.min(34.);
    rect(area.x, area.cy() - height * 0.5, width, height)
}

struct Ink {
    a: Color,
    b: Color,
    /// Lines are this much finer than in the 26 × 16 original.
    fine: f32,
}

impl Ink {
    /// The two colours along the width, at this alpha, leaning this much toward white.
    fn along(&self, alpha: f32, white: f32) -> Paint {
        let (a, b) = (self.a.mix(Color::WHITE, white).a(alpha), self.b.mix(Color::WHITE, white).a(alpha));
        Paint::Linear { from: pt(0.0, H / 2.0), to: pt(W, H / 2.0), stops: vec![stop(0.0, a), stop(1.0, b)], absolute: true }
    }
}

fn line(cv: &mut Canvas, pts: &[Point], paint: &Paint, s: &Stroke) {
    let Some(mut b) = PathBuilder::new(cv.g) else { return };
    let Some((first, rest)) = pts.split_first() else { return };
    b.move_to(*first);
    for p in rest {
        b.line_to(*p);
    }
    if let Some(geo) = b.finish() {
        cv.stroke_geom(&geo, paint, s);
    }
}

/// The filled band between two lines: along the first, back along the second.
fn band(cv: &mut Canvas, along: &[Point], back: &[Point], paint: &Paint) {
    let Some(mut b) = PathBuilder::new(cv.g) else { return };
    let Some((first, rest)) = along.split_first() else { return };
    b.move_to(*first);
    for p in rest {
        b.line_to(*p);
    }
    for p in back.iter().rev() {
        b.line_to(*p);
    }
    b.close();
    if let Some(geo) = b.finish() {
        cv.fill_geom(&geo, paint);
    }
}

fn poly(cv: &mut Canvas, pts: &[Point], paint: &Paint) {
    if let Some(geo) = cv.g.polygon(pts) {
        cv.fill_geom(&geo, paint);
    }
}

fn layer(cv: &mut Canvas, opacity: f32, draw: impl FnOnce(&mut Canvas)) {
    cv.push_alpha(opacity);
    draw(cv);
    cv.pop();
}

/// Draws the visualizer centred in `into`, as large as fits. `a`, `b`: its two colours, left to right.
pub fn draw(cv: &mut Canvas, into: Rect, style: &str, levels: &[f32; 5], phase: f32, angular: bool, a: Color, b: Color) {
    if into.w < 8. || into.h < 4. { return; }
    let ink = Ink { a, b, fine: 1. };
    match crate::logic::wave_key(style) {
        "ribbon" => return ribbon(cv, into, &ink, levels, phase, angular),
        "helix" => return helix(cv, into, &ink, levels, phase, angular),
        "comet" => return comet(cv, into, &ink, levels, phase, angular),
        "halo" => return halo(cv, into, &ink, levels, phase, angular),
        _ => {}
    }
    let k = (into.w / W).min(into.h / H);
    let fine = (2.0 / k).clamp(0.55, 1.0);
    // At page width keep a single continuous meter. Dots have a round
    // resting shape and grow into soft capsules as their level increases.
    if into.w > into.h * 2.5 && matches!(style, "dots" | "pillars") {
        let count = (into.w / 5.).round().clamp(16., 54.) as usize;
        let step = into.w / count as f32;
        let width = step * 0.52;
        for i in 0..count {
            let u = i as f32 / (count - 1) as f32;
            let level = level_at(levels, u);
            let shape = 0.68 + 0.32 * (u * 24. + phase * 1.6).sin();
            let height = width + (into.h - width).max(0.) * level * shape;
            let x = into.x + (i as f32 + 0.5) * step;
            let y = if style == "dots" { into.cy() - height * 0.5 } else { into.bottom() - height };
            cv.fill_rrect(rect(x - width * 0.5, y, width, height), width * 0.5,
                a.mix(b, u).mix(Color::WHITE, 0.14).a(0.76 + 0.24 * level));
        }
        return;
    }
    // Circular styles keep their proportions inside the shorter strip.
    let sx = if matches!(style, "pulse" | "bounce") { k } else { into.w / W };
    cv.push_translate(into.cx() - W * sx / 2.0, into.cy() - H * k / 2.0);
    cv.push_scale(sx, k, pt(0.0, 0.0));
    let ink = Ink { a, b, fine };
    match style {
        "pillars" => pillars(cv, &ink, levels, angular),
        "bounce" => bounce(cv, &ink, levels, phase, angular),
        "pulse" => pulse(cv, &ink, levels, phase, angular),
        "mirror" => mirror(cv, &ink, levels, angular),
        "silk" => silk(cv, &ink, levels, phase, angular),
        "spikes" => spikes(cv, &ink, levels, phase, angular),
        "dots" => dots(cv, &ink, levels, angular),
        _ => {}
    }
    cv.pop();
    cv.pop();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_strip_keeps_the_title_edge_and_fits_narrow_pages() {
        for width in [80., 150., 245., 340.] {
            let r = bounds(rect(12., 10., width, 40.));
            assert_eq!((r.x, r.cy()), (12., 30.));
            assert!(r.w <= width.min(164.) && r.h <= 40.);
            if width == 245. { assert!((r.w - 162.).abs() < 1.); }
        }
    }

    #[test]
    fn meters_draw_in_both_themes_and_new_styles_move_inside_the_strip() {
        pixo_ui::win::init_com();
        let gfx = pixo_ui::Gfx::new(true).unwrap();
        let surface = gfx.offscreen(200, 64, 1.).unwrap();
        for angular in [false, true] {
            for (style, _) in crate::logic::WAVES {
                let render = |phase| {
                    let mut cv = surface.begin(&gfx);
                    draw(&mut cv, rect(18., 15., 164., 34.), style, &[1., 0.9, 0.5, 0.7, 1.],
                         phase, angular, pixo_ui::rgb(0xff5566), pixo_ui::rgb(0xffcc88));
                    surface.end(&gfx, cv).unwrap();
                    surface.pixels(&gfx).unwrap()
                };
                let first = render(0.);
                assert!(first.chunks_exact(4).any(|p| p[3] > 0), "{style}");
                if matches!(style, "ribbon" | "helix" | "comet" | "halo") {
                    for phase in [0.85, 2.15, 3.25] {
                        let next = render(phase);
                        assert!(next != first, "{style}");
                        for (i, p) in next.chunks_exact(4).enumerate().filter(|(_, p)| p[3] > 8) {
                            let (x, y) = (i % 200, i / 200);
                            assert!((17..183).contains(&x) && (14..50).contains(&y),
                                    "{style} pixel at {x}, {y} alpha {}", p[3]);
                        }
                    }
                }
            }
        }
    }
}

fn pen(width: f32, angular: bool) -> Stroke<'static> {
    if angular {
        Stroke::new(width).cap(Cap::Square).join(Join::Miter)
    } else {
        Stroke::round(width)
    }
}

/// Two waves (a bright one in front, a softer one behind, a little out of step) with a glow between them,
/// pinned at the ends like a plucked string.
fn ribbon(cv: &mut Canvas, r: Rect, ink: &Ink, levels: &[f32; 5], phase: f32, angular: bool) {
    let n = if angular { 19 } else { 56 };
    let (mid, room) = (r.cy(), r.h * 0.45);
    let (mut front, mut back) = ([pt(0., 0.); 56], [pt(0., 0.); 56]);
    for k in 0..n {
        let u = k as f32 / (n - 1) as f32;
        let x = r.x + 2. + u * (r.w - 4.);
        let amp = level_at(levels, u) * (PI * u).sin() * room;
        front[k] = pt(x, mid - amp * (TAU * u * 1.85 - phase).sin());
        back[k] = pt(x, mid - amp * 0.82 * (TAU * u * 2.1 - phase * 1.3 + 1.9).sin());
    }
    let gradient = |alpha, white| Paint::Linear {
        from: pt(r.x, mid), to: pt(r.right(), mid), absolute: true,
        stops: vec![stop(0., ink.a.mix(Color::WHITE, white).a(alpha)),
                    stop(0.5, ink.a.mix(ink.b, 0.5).mix(Color::WHITE, white + 0.16).a(alpha)),
                    stop(1., ink.b.mix(Color::WHITE, white).a(alpha))],
    };
    band(cv, &front[..n], &back[..n], &gradient(0.23, 0.));
    line(cv, &back[..n], &gradient(0.62, 0.), &pen(1.2, angular));
    line(cv, &front[..n], &gradient(1., 0.16), &pen(2.25, angular));
}

/// Beads on opposite sides of a twisting strand. Paint the distant bead first
/// so the two colors alternate in front at each crossing.
fn helix(cv: &mut Canvas, r: Rect, ink: &Ink, levels: &[f32; 5], phase: f32, angular: bool) {
    let count = (r.w / 5.).round().clamp(8., 34.) as usize;
    let size = (r.h / 15.).min(2.1);
    for i in 0..count {
        let u = i as f32 / (count - 1) as f32;
        let x = r.x + size + (r.w - 2. * size) * u;
        let (wave, z) = (TAU * u * 1.65 - phase * 0.8).sin_cos();
        let dy = wave * r.h * (0.13 + 0.28 * level_at(levels, u));
        let color = ink.a.mix(ink.b, u);
        if i % 2 == 0 && dy.abs() > size {
            cv.line(pt(x, r.cy() - dy), pt(x, r.cy() + dy), color.a(0.23), &Stroke::new(1.));
        }
        let near = if z >= 0. { 1. } else { -1. };
        for side in [-near, near] {
            let depth = (1. + side * z) * 0.5;
            let radius = size * (0.52 + 0.48 * depth);
            let center = pt(x, r.cy() + side * dy);
            let base = if side > 0. { color } else { ink.b.mix(ink.a, u) };
            let paint = base.mix(Color::WHITE, depth * 0.32).a(0.32 + depth * 0.68);
            if angular {
                cv.fill_rect(Rect::centered(center, radius * 1.8, radius * 1.8), paint);
            } else {
                cv.fill_circle(center, radius, paint);
            }
        }
    }
}

/// A moving highlight rides a continuous waveform. The tail follows the
/// curve through each turn instead of jumping back to the opposite edge.
fn comet(cv: &mut Canvas, r: Rect, ink: &Ink, levels: &[f32; 5], phase: f32, angular: bool) {
    let radius = (r.h * 0.2).min(5.);
    let curve = |u: f32| {
        let y = (u * TAU * 2.3 - phase * 0.7).sin() + 0.24 * (u * TAU * 4. + phase).cos();
        pt(r.x + radius + u * (r.w - 2. * radius), r.cy() + y * r.h * 0.24 * level_at(levels, u))
    };
    let track: [Point; 49] = std::array::from_fn(|i| curve(i as f32 / 48.));
    line(cv, &track, &Paint::Solid(ink.a.mix(ink.b, 0.5).a(0.45)), &pen(1.25, angular));
    let travel = phase * 0.48;
    let mut prev = None;
    for i in 0..=22 {
        let t = i as f32 / 22.;
        let u = 0.5 + 0.5 * (travel - 1.05 * (1. - t)).sin();
        let p = curve(u);
        let color = ink.a.mix(ink.b, u);
        if let Some(last) = prev {
            cv.line(last, p, color.mix(Color::WHITE, 0.25 * t).a(t), &pen(1. + 1.8 * t, angular));
        }
        if i == 22 {
            cv.fill_circle(p, radius, color.a(0.27));
            cv.fill_circle(p, radius * 0.60, color.mix(Color::WHITE, 0.68));
        }
        prev = Some(p);
    }
}

/// A radial meter with a slowly orbiting glint and mirrored side beats.
fn halo(cv: &mut Canvas, r: Rect, ink: &Ink, levels: &[f32; 5], phase: f32, angular: bool) {
    let c = r.center();
    let radius = r.h.min(r.w) * 0.47;
    let center = ink.a.mix(ink.b, 0.5);
    let stroke = pen(1.6, angular);
    let count = ((r.w * 0.5 - radius - 5.) / 5.).clamp(0., 12.) as usize;
    for i in 0..count {
        let u = i as f32 / count as f32;
        let dx = radius + 6. + i as f32 * 5.;
        let pulse = (phase * 1.6 - 8. * u).cos() * 0.5 + 0.5;
        for side in [-1., 1.] {
            let height = 1. + radius * (1. - u) * level_at(levels, 0.5 + side * u * 0.5) * pulse;
            let color = center.mix(if side < 0. { ink.a } else { ink.b }, u);
            cv.fill_rrect(rect(c.x + side * dx - 1., c.y - height, 2., height * 2.),
                          if angular { 0. } else { 1. }, color.a(0.95 - 0.58 * u));
        }
    }
    for i in 0..24 {
        let angle = TAU * i as f32 / 24.;
        let (dy, dx) = angle.sin_cos();
        let energy = level_at(levels, 0.5 + 0.5 * dx);
        let shine = (angle - phase * 0.78).cos().max(0.).powi(6);
        let at = |k: f32| pt(c.x + dx * radius * k, c.y + dy * radius * k);
        cv.line(at(0.46), at(0.56 + 0.31 * energy + 0.12 * shine),
                ink.a.mix(ink.b, 0.5 + 0.5 * dx).mix(Color::WHITE, 0.1 + 0.75 * shine), &stroke);
    }
    cv.fill_circle(c, radius * (0.08 + 0.13 * level_at(levels, 0.5)), center.mix(Color::WHITE, 0.4));
}

/// Six slim capsules, mirrored round the middle line; a wider, fainter one behind each (its halo).
fn pillars(cv: &mut Canvas, ink: &Ink, levels: &[f32; 5], angular: bool) {
    const N: usize = 6;
    let w = 2.4;
    let (gap, mid) = ((W - N as f32 * w) / (N - 1) as f32, H / 2.0);
    let (halo, fill) = (ink.along(0.376, 0.0), ink.along(1.0, 0.2));
    for pass in 0..2 {
        for k in 0..N {
            let u = k as f32 / (N - 1) as f32;
            let mut lv = level_at(levels, u) * (0.72 + 0.28 * (PI * (0.15 + u * 0.7)).sin()); // the middle stands a little taller
            if angular {
                lv = (lv * 5.0).ceil() / 5.0;
            }
            let h = (lv * H).max(w);
            let x = k as f32 * (w + gap);
            let r = if angular { 0.0 } else { w / 2.0 };
            if pass == 0 {
                layer(cv, 0.45, |cv| cv.fill_rrect(rect(x - 0.9, mid - h / 2.0 - 1.2, w + 1.8, h + 2.4), if angular { 0.0 } else { r + 0.9 }, &halo));
            } else {
                cv.fill_rrect(rect(x, mid - h / 2.0, w, h), r, &fill);
            }
        }
    }
}

/// Five beads hopping on the beat (lower when quiet), each with a faint trail down to the floor line.
fn bounce(cv: &mut Canvas, ink: &Ink, levels: &[f32; 5], phase: f32, angular: bool) {
    const N: usize = 5;
    let d = 3.4;
    let (floor, room) = (H - 1.6, H - d - 2.6);
    let gap = (W - N as f32 * d) / (N - 1) as f32;
    layer(cv, 0.5, |cv| cv.line(pt(0.0, floor + 0.6), pt(W, floor + 0.6), ink.along(0.44, 0.0), &pen(0.8, angular)));
    let (trail, bead) = (ink.along(0.63, 0.0), ink.along(1.0, 0.3));
    for k in 0..N {
        let u = k as f32 / (N - 1) as f32;
        // the level, with a little hop of its own so quiet passages still bounce a bit
        let hop = 0.08 * (phase * 1.3 + k as f32 * 1.2).sin().abs();
        let mut lv = (level_at(levels, u) - 0.12 + hop).clamp(0.0, 1.0);
        if angular {
            lv = (lv * 5.0).round() / 5.0;
        }
        let x = k as f32 * (d + gap);
        let y = floor - d / 2.0 - lv * room;
        let tw = 1.2;
        if floor - (y + d / 2.0) > 0.6 {
            layer(cv, 0.35, |cv| cv.fill_rrect(rect(x + d / 2.0 - tw / 2.0, y, tw, floor - y), if angular { 0.0 } else { tw / 2.0 }, &trail));
        }
        cv.fill_rrect(rect(x, y - d / 2.0, d, d), if angular { 0.0 } else { d / 2.0 }, &bead);
    }
}

/// A core that swells with the sound, two rings rippling out of it (faster when it's louder).
fn pulse(cv: &mut Canvas, ink: &Ink, levels: &[f32; 5], phase: f32, angular: bool) {
    let loud = (levels.iter().sum::<f32>() / 5.0).clamp(0.0, 1.0);
    let c = pt(W / 2.0, H / 2.0);
    let core = 1.8 + loud * 2.6;
    let fill = |cv: &mut Canvas, r: f32, p: &Paint| {
        if angular {
            cv.fill_rect(rect(c.x - r, c.y - r, 2.0 * r, 2.0 * r), p)
        } else {
            cv.fill_circle(c, r, p)
        }
    };
    layer(cv, 0.3, |cv| fill(cv, core + 2.2, &ink.along(0.565, 0.0)));
    let ring = ink.along(1.0, 0.0);
    for k in 0..2 {
        let t = (phase * 0.32 + k as f32 * 0.5).rem_euclid(1.0); // each ring grows outward, then starts again from the core
        let r = core + 0.4 + t * (H / 2.0 - core - 1.4);
        layer(cv, 0.64 * (PI * t).sin(), |cv| {
            if angular {
                cv.stroke_rrect(rect(c.x - r - 0.5, c.y - r - 0.5, 2.0 * r + 1.0, 2.0 * r + 1.0), 0.0, &ring, 1.0)
            } else {
                cv.stroke_circle(c, r, &ring, &Stroke::new(1.0))
            }
        });
    }
    fill(cv, core, &ink.along(1.0, 0.3));
}

/// Nine slim bars standing on a line, a softer glow round each, their reflection fading below.
fn mirror(cv: &mut Canvas, ink: &Ink, levels: &[f32; 5], angular: bool) {
    const N: usize = 9;
    let w = 1.6;
    let (gap, up, down) = ((W - N as f32 * w) / (N - 1) as f32, MIRROR_LINE - 0.6, H - MIRROR_LINE - 0.4);
    let m = ink.a.mix(ink.b, 0.5);
    let fade = Paint::Linear { from: pt(0.0, MIRROR_LINE), to: pt(0.0, H), stops: vec![stop(0.0, m.a(0.44)), stop(1.0, m.a(0.0))], absolute: true };
    let (glow, bar) = (ink.along(0.5, 0.0), ink.along(1.0, 0.15));
    for k in 0..N {
        let u = k as f32 / (N - 1) as f32;
        let mut lv = level_at(levels, u) * (0.62 + 0.38 * (PI * u).sin()); // the middle stands taller
        if angular {
            lv = (lv * 6.0).ceil() / 6.0;
        }
        let h = (lv * up).max(w);
        let x = k as f32 * (w + gap);
        let r = if angular { 0.0 } else { w / 2.0 };
        layer(cv, 0.28, |cv| cv.fill_rrect(rect(x - 0.7, MIRROR_LINE - h - 0.8, w + 1.4, h + 0.8), if angular { 0.0 } else { r + 0.7 }, &glow));
        cv.fill_rrect(rect(x, MIRROR_LINE + 0.6, w, (h / up * down * 0.9).max(0.6)), r, &fade);
        cv.fill_rrect(rect(x, MIRROR_LINE - h, w, h), r, &bar);
    }
}

/// Five fine strands, each a slow wave of its own, gathered at the ends and spreading with the sound, so they
/// weave round each other like silk; a faint sheen between the outermost ones.
fn silk(cv: &mut Canvas, ink: &Ink, levels: &[f32; 5], phase: f32, angular: bool) {
    const STRANDS: usize = 5;
    let n = if angular { 11 } else { 30 };
    let (mid, room) = (H / 2.0, H / 2.0 - 1.2);
    let mut lines = [[pt(0., 0.); 30]; STRANDS];
    let [mut top, mut bottom] = [[pt(0., 0.); 30]; 2];
    for k in 0..n {
        let u = k as f32 / (n - 1) as f32;
        let x = 0.6 + u * (W - 1.2);
        let mut amp = level_at(levels, u) * (PI * u).sin().max(0.0).powf(1.3);
        if angular {
            amp = (amp * 5.0).round() / 5.0;
        }
        let (mut hi, mut lo) = (mid, mid);
        for (s, strand) in lines.iter_mut().enumerate() {
            let t = s as f32 / (STRANDS - 1) as f32 - 0.5;
            let y = mid - amp * room * (0.55 + 0.45 * (t * 2.2).cos()) * (TAU * u * (1.15 + 0.18 * t) - phase * (0.8 + 0.25 * t) + t * 2.6).sin();
            strand[k] = pt(x, y);
            hi = hi.min(y);
            lo = lo.max(y);
        }
        top[k] = pt(x, hi);
        bottom[k] = pt(x, lo);
    }
    layer(cv, 0.16, |cv| band(cv, &top[..n], &bottom[..n], &ink.along(0.565, 0.0)));
    // the brighter strands in front (the middle and both outer ones), the two others softer behind
    let (soft, bright) = (ink.along(1.0, 0.0), ink.along(1.0, 0.2));
    for s in [1, 3] {
        layer(cv, 0.5, |cv| line(cv, &lines[s][..n], &soft, &pen(0.55 * ink.fine, angular)));
    }
    for s in [0, 2, 4] {
        line(cv, &lines[s][..n], &bright, &pen(0.75 * ink.fine, angular));
    }
}

/// Thin needles, mirrored round a line through the middle: each as tall as the sound there, flickering with its
/// detail. A soft glow behind the tallest.
fn spikes(cv: &mut Canvas, ink: &Ink, levels: &[f32; 5], phase: f32, angular: bool) {
    const N: usize = 15;
    let (mid, room, pitch, w) = (H / 2.0, H / 2.0 - 0.5, (W - 1.4) / (N - 1) as f32, 1.15);
    layer(cv, 0.55, |cv| cv.line(pt(0.0, mid), pt(W, mid), ink.along(0.75, 0.6), &pen(0.5, angular)));
    let (glow, needle) = (ink.along(0.63, 0.4), ink.along(1.0, 0.78));
    for pass in 0..2 {
        for k in 0..N {
            let u = k as f32 / (N - 1) as f32;
            let x = 0.7 + k as f32 * pitch;
            // the detail: two slow waves of its own per needle, so the shape keeps changing but never jumps
            let detail = 0.5 + 0.5 * (phase * 1.7 + k as f32 * 1.91).sin() * (phase * 0.93 + k as f32 * 0.77).sin();
            let mut lv = level_at(levels, u) * (0.35 + 0.65 * detail) * (0.55 + 0.45 * (PI * u).sin());
            if angular {
                lv = (lv * 6.0).round() / 6.0;
            }
            let h = (lv * room).max(0.5);
            if pass == 0 {
                if h > room * 0.45 {
                    let gw = w * 2.4;
                    layer(cv, 0.3, |cv| poly(cv, &[pt(x - gw / 2.0, mid), pt(x, mid - h - 0.6), pt(x + gw / 2.0, mid), pt(x, mid + h + 0.6)], &glow));
                }
            } else {
                poly(cv, &[pt(x - w / 2.0, mid), pt(x, mid - h), pt(x + w / 2.0, mid), pt(x, mid + h)], &needle);
            }
        }
    }
}

/// A little dot matrix: ten columns, lit from the dotted middle line outward (mirrored) as far as the sound goes
/// there, the last dot shrinking in between; the unlit dots barely there behind.
fn dots(cv: &mut Canvas, ink: &Ink, levels: &[f32; 5], angular: bool) {
    const COLS: usize = 10;
    const ROWS: usize = 3;
    let (size, pitch_y, mid) = (1.55, 2.3, H / 2.0);
    let (ends, heart) = (ink.a.mix(Color::WHITE, 0.1), ink.b.mix(Color::WHITE, 0.2));
    // the first colour at the ends, the second (warmer, brighter) in the middle
    let lit = Paint::Linear { from: pt(0.0, mid), to: pt(W, mid), stops: vec![stop(0.0, ends), stop(0.5, heart), stop(1.0, ends)], absolute: true };
    let unlit = ink.along(1.0, 0.3);
    let dot = |cv: &mut Canvas, x: f32, y: f32, s: f32, p: &Paint| {
        if angular {
            cv.fill_rect(rect(x - s / 2.0, y - s / 2.0, s, s), p)
        } else {
            cv.fill_circle(pt(x, y), s / 2.0, p)
        }
    };
    for k in 0..COLS {
        let u = k as f32 / (COLS - 1) as f32;
        let x = size / 2.0 + k as f32 * (W - size) / (COLS - 1) as f32;
        layer(cv, 0.5, |cv| dot(cv, x, mid, size * 0.8, &lit));
        let lv = level_at(levels, u) * (0.6 + 0.4 * (PI * u).sin());
        let mut up = ((lv - 0.1) / 0.9).clamp(0.0, 1.0) * ROWS as f32; // how many dots up (and down), with a fraction
        if angular {
            up = up.round();
        }
        for r in 1..=ROWS {
            let fill = (up - (r - 1) as f32).clamp(0.0, 1.0);
            for side in [-1.0, 1.0] {
                let y = mid + side * r as f32 * pitch_y;
                if fill < 1.0 {
                    layer(cv, 0.08, |cv| dot(cv, x, y, size, &unlit));
                }
                if fill >= 0.25 {
                    dot(cv, x, y, size * (0.55 + 0.45 * fill), &lit);
                }
            }
        }
    }
}
