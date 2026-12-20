//! Home's own drawings: the level sliders (bars for volume, a sun for brightness, dots for one app), the
//! quick toggles' line icons, the "working on it" dots.

use pixo_kit::theme::{NEON_CYAN, NEON_YELLOW};
use pixo_kit::{Slide, Theme};
use pixo_ui::{mix, pt, rect, stop, Color, Cursor, Ease, Id, Paint, Rect, Stroke, Ui};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// A rising wedge of bars, lit up to the level: volume.
    Bars,
    /// A warm ramp of light ending in a knob (Neon: a sun whose rays reach further the brighter it is).
    Sun,
    /// A row of dots lighting up: one app's own volume.
    Dots,
}

fn hsl(c: Color) -> (f32, f32, f32) {
    let (max, min) = (c.r.max(c.g).max(c.b), c.r.min(c.g).min(c.b));
    let d = max - min;
    let l = (max + min) / 2.0;
    if d < 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-6);
    let h = if max == c.r {
        60.0 * (((c.g - c.b) / d) % 6.0)
    } else if max == c.g {
        60.0 * ((c.b - c.r) / d + 2.0)
    } else {
        60.0 * ((c.r - c.g) / d + 4.0)
    };
    (if h < 0.0 { h + 360.0 } else { h }, s.min(1.0), l)
}

fn from_hsl(h: f32, s: f32, l: f32) -> Color {
    let h = h.rem_euclid(360.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    Color::rgba((r + m).clamp(0.0, 1.0), (g + m).clamp(0.0, 1.0), (b + m).clamp(0.0, 1.0), 1.0)
}

/// The drawn looks' colour along the track: one hue (the accent's), deeper at the low end and lighter at the high
/// end. A colourless accent: brightness keeps a warm light (it is light), the bars and dots go silver.
pub fn ramp(accent: Color, t: f32, light: bool) -> Color {
    let (mut h, mut sat, _) = hsl(accent);
    let grey = sat < 0.18;
    if light {
        if grey {
            h = 35.0;
            sat = 0.8;
        }
        let c = from_hsl(h, (sat.max(0.5) - 0.2 * t).clamp(0.0, 0.8), 0.38 + 0.36 * t);
        return if t > 0.75 { c.mix(Color::WHITE, (t - 0.75) / 0.25 * 0.4) } else { c };
    }
    if grey {
        return from_hsl(h, 0.0, 0.55 + 0.3 * t);
    }
    from_hsl(h, sat.max(0.5).min(0.78), 0.42 + 0.22 * t)
}

/// A slider over 0..1 in one of Home's looks. `r` is the box it may use; `track`: the Sun's track height.
pub fn level_slider(ui: &mut Ui, th: &Theme, sid: Id, r: Rect, value: &mut f32, look: Look, track: f32) -> Slide {
    let resp = ui.drag_interact(sid, r);
    let mut out = Slide { dragging: resp.held, hovered: resp.hovered, ..Slide::default() };
    if resp.hovered || resp.held {
        ui.cursor(Cursor::Hand);
    }
    if resp.held && r.w > 0.0 {
        let v = ((ui.mouse().x - r.x) / r.w).clamp(0.0, 1.0);
        if (v - *value).abs() > f32::EPSILON {
            *value = v;
            out.changed = true;
        }
    }
    if resp.released {
        out.committed = true;
    }
    let wheel = ui.wheel_over(r);
    if wheel != 0.0 {
        *value = (*value + wheel * 0.04).clamp(0.0, 1.0);
        out.changed = true;
        out.committed = true;
    }
    let v = value.clamp(0.0, 1.0);
    let hot = resp.hovered || resp.held;
    let grow = ui.tween(mix(sid, 1), if resp.held { 3.0 } else if resp.hovered { 1.5 } else { 0.0 }, 0.22, Ease::OutCubic);
    let sq = th.is_neon();
    let dim = if sq { NEON_CYAN.a(0.28) } else { th.track };
    let (w, h, mid) = (r.w, r.h, r.cy());
    if w <= 4.0 || h <= 2.0 {
        return out;
    }
    match look {
        Look::Bars => {
            const BW: f32 = 3.0;
            const GAP: f32 = 2.2;
            let n = (((w + GAP) / (BW + GAP)) as usize).max(4);
            let step = (w - BW) / (n - 1) as f32;
            let area = h.min(14.0 + grow * 1.2);
            let bottom = mid + area / 2.0;
            for i in 0..n {
                let (x, t) = (i as f32 * step, i as f32 / (n - 1) as f32);
                let bh = area * (0.38 + 0.62 * t);
                let lit = ((v * w - x) / BW).clamp(0.0, 1.0); // the bar under the edge lights partly
                let on = if sq { th.accent.mix(Color::WHITE, 0.3 + 0.25 * t) } else { ramp(th.accent, t, false) };
                let mut c = dim.mix(on, lit);
                if lit > 0.0 && hot {
                    c = c.mix(Color::WHITE, 0.18);
                }
                ui.cv.fill_rrect(rect(r.x + x, bottom - bh, BW, bh), if sq { 0.0 } else { BW / 2.0 }, c);
            }
        }
        Look::Sun => {
            let tr = track + grow * 0.65;
            let rr = if sq { 0.0 } else { tr / 2.0 };
            let core = if sq { (if hot { 4.8 } else { 4.1 }) + grow * 0.2 } else { tr / 2.0 + (if hot { 3.9 } else { 3.4 }) + grow * 0.15 };
            let ray = 1.4 + 3.2 * v;
            let reach = if sq { core + 2.0 + ray } else { core + 1.0 };
            let fx = (v * w).clamp(reach, reach.max(w - reach));
            ui.cv.fill_rrect(rect(r.x, mid - tr / 2.0, w, tr), rr, dim);
            // the ramp spans the whole track, so the lit part shows its first share of it
            let stops: Vec<_> = if sq {
                vec![stop(0.0, th.accent.mix(pixo_ui::rgb(0xFFA845), 0.45)), stop(1.0, th.accent.mix(Color::WHITE, 0.55))]
            } else {
                (0..=4).map(|k| stop(k as f32 / 4.0, ramp(th.accent, k as f32 / 4.0, true))).collect()
            };
            let lit_w = tr.max(fx);
            let paint = Paint::Linear { from: pt(r.x, mid), to: pt(r.x + w, mid), stops, absolute: true };
            ui.cv.fill_rrect(rect(r.x, mid - tr / 2.0, lit_w, tr), rr, paint);
            let to = if sq { th.accent.mix(Color::WHITE, 0.55) } else { ramp(th.accent, v, true) };
            let c = pt(r.x + fx, mid);
            if !sq {
                // a soft knob: a quiet halo of the light's colour, a breath of shadow, a white disc, the light at its heart
                let halo = core + 5.0;
                ui.cv.fill_oval(Rect::centered(c, halo * 2.0, halo * 2.0), Paint::glow(to.a(0.08 + 0.2 * v)));
                ui.cv.fill_circle(pt(c.x, c.y + 0.7), core + 0.6, Color::BLACK.a(0.28));
                ui.cv.fill_oval(Rect::centered(c, core * 2.0, core * 2.0), Paint::vertical(&[stop(0.0, Color::WHITE), stop(1.0, pixo_ui::rgb(0xE6E6EC))]));
                ui.cv.fill_circle(c, core * 0.34, to.mix(Color::BLACK, 0.08));
            } else {
                let g = reach + 4.0;
                ui.cv.fill_oval(Rect::centered(c, g * 2.0, g * 2.0), Paint::glow(to.a(0.22 + 0.33 * v)));
                for i in 0..4 {
                    let a = i as f32 * std::f32::consts::FRAC_PI_2 + std::f32::consts::FRAC_PI_4;
                    let (dx, dy) = (a.cos(), a.sin());
                    ui.cv.line(pt(c.x + dx * (core + 2.0), c.y + dy * (core + 2.0)), pt(c.x + dx * reach, c.y + dy * reach), NEON_YELLOW, &Stroke::round(1.4));
                }
                let d = format!("M{},{} L{},{} L{},{} L{},{} Z", c.x, c.y - core, c.x + core, c.y, c.x, c.y + core, c.x - core, c.y);
                ui.cv.fill_path(&d, pt(0.0, 0.0), 1.0, NEON_YELLOW);
            }
        }
        Look::Dots => {
            let d = (if hot { 6.0 } else { 5.0 }) + grow * 0.3;
            let n = ((w / 8.5) as usize).clamp(5, 14);
            let step = (w - d) / (n - 1) as f32;
            for i in 0..n {
                let (x, t) = (i as f32 * step, i as f32 / (n - 1) as f32);
                let lit = ((v * w - x) / d).clamp(0.0, 1.0);
                let on = if sq { th.accent } else { ramp(th.accent, t, false) };
                let c = dim.mix(on, lit);
                let size = if lit > 0.0 { d } else { d * 0.8 };
                let b = Rect::centered(pt(r.x + x + d / 2.0, mid), size, size);
                if sq {
                    ui.cv.fill_rect(b, c);
                } else {
                    ui.cv.fill_oval(b, c);
                }
            }
        }
    }
    out
}

/// A quick toggle's icon as lines in a 22 × 22 box (the same code points the C# tiles are keyed by).
pub fn mark(glyph: &str) -> &'static str {
    match glyph {
        "\u{E702}" => "M5.5,5.5 L16.2,15.5 10.5,20 10.5,2 16.2,6.5 5.5,16.5",
        "\u{E709}" => "M2.4,9.9 L9,6.6 9.6,3.5 Q11,.1 12.4,3.5 L13,6.6 19.6,9.9 19.6,12.1 13,10.7 12.6,16.1 15,18 15,19.4 11,18.6 7,19.4 7,18 9.4,16.1 9,10.7 2.4,12.1 Z",
        "\u{E708}" => "M19.5,12.9 A8.7,8.7 0 1 1 9.1,2.5 A7.9,7.9 0 0 0 19.5,12.9 Z",
        "\u{E720}" => "M8,5.5 A3,3 0 0 1 14,5.5 V10 A3,3 0 0 1 8,10 Z M4.6,10 A6.4,6.4 0 0 0 17.4,10 M11,16.4 V19.5 M8,19.5 H14",
        "\u{EC54}" => "M8,5.4 A3,3 0 0 1 14,5.4 V9 M8,8 V10 A3,3 0 0 0 12.8,12.4 M4.6,10 A6.4,6.4 0 0 0 15.3,14.8 M17.1,12 Q17.4,11 17.4,10 M11,16.4 V19.5 M8,19.5 H14 M3,3 L19,19",
        "\u{EC48}" => "M3.6,17.2 A8.8,8.8 0 1 1 18.4,17.2 M4.4,7.6 L5.4,8.4 M11,4.3 V5.6 M17.6,7.6 L16.6,8.4 M11,14.5 L6.4,10.8 M10.6,14.5 H11.4",
        "\u{EC49}" => "M3.6,17.2 A8.8,8.8 0 1 1 18.4,17.2 M4.4,7.6 L5.4,8.4 M11,4.3 V5.6 M17.6,7.6 L16.6,8.4 M11,14.5 L11,8.9 M10.6,14.5 H11.4",
        "\u{EC4A}" => "M3.6,17.2 A8.8,8.8 0 1 1 18.4,17.2 M4.4,7.6 L5.4,8.4 M11,4.3 V5.6 M17.6,7.6 L16.6,8.4 M11,14.5 L15.6,10.8 M10.6,14.5 H11.4",
        // Wi-Fi, and anything unknown
        _ => "M2,8 Q11,0.4 20,8 M5,11.2 Q11,6.1 17,11.2 M8,14.4 Q11,11.8 14,14.4 M10.55,17.5 L11.45,17.5",
    }
}

/// Three dots taking turns: working on it. 17 wide, drawn from `at` (left, vertical middle).
pub fn dots(ui: &mut Ui, th: &Theme, at: pixo_ui::Point, color: Color) {
    ui.animate();
    let t = (ui.st.time % 0.9) as f32;
    for i in 0..3 {
        // each: up over 0.3 s, down over 0.3 s, rest; 0.15 s after the one before
        let p = (t - i as f32 * 0.15).rem_euclid(0.9);
        let o = if p < 0.3 { 0.3 + 0.7 * p / 0.3 } else if p < 0.6 { 1.0 - 0.7 * (p - 0.3) / 0.3 } else { 0.3 };
        let b = rect(at.x + 1.5 + i as f32 * 7.0, at.y - 2.0, 4.0, 4.0);
        ui.cv.fill_rrect(b, if th.is_neon() { 0.0 } else { 2.0 }, color.a(color.a * o));
    }
}

/// The small battery drawing (25 × 12): a case, its level, a cap. Neon: the game's health bar, six segments.
pub fn battery_icon(ui: &mut Ui, th: &Theme, r: Rect, level: f32, charging: bool, saver: bool) {
    let level = level.clamp(0.0, 1.0);
    if th.is_neon() {
        let lit = (level * 6.0 - 0.001).ceil().max(0.0) as usize;
        let on = if saver { pixo_ui::rgb(0xFFCC20) } else if charging { pixo_ui::rgb(0x39C4B6) } else { pixo_kit::theme::NEON_RED };
        for i in 0..6 {
            ui.cv.fill_rect(rect(r.x + 1.0 + i as f32 * 4.0, r.cy() - 4.5, 3.0, 9.0), if i < lit { on } else { th.ink.a(0.22) });
        }
        return;
    }
    let case = rect(r.x, r.y, 22.5, r.h);
    let outline = if saver { pixo_ui::rgb(0xFFCC20).a(0.8) } else { th.ink.a(0.45) };
    ui.cv.stroke_rrect(case, 3.5, outline, 1.0);
    ui.cv.fill_rrect4(rect(r.x + 23.4, r.cy() - 2.25, 1.6, 4.5), [0.0, 1.0, 1.0, 0.0], outline);
    if level > 0.0 {
        let c = if saver {
            pixo_ui::rgb(0xFFCC20)
        } else if charging {
            th.c(pixo_kit::sys::GREEN)
        } else if level <= 0.2 {
            th.c(pixo_kit::sys::RED)
        } else {
            th.ink
        };
        ui.cv.fill_rrect(rect(case.x + 2.5, case.y + 2.5, (17.5 * level).max(1.0), case.h - 5.0), 2.0, c);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixo_ui::rgb;

    #[test]
    fn hsl_round_trips() {
        for c in [rgb(0x0A84FF), rgb(0xFF453A), rgb(0x30D158), rgb(0x808080)] {
            let (h, s, l) = hsl(c);
            let back = from_hsl(h, s, l);
            assert!((back.r - c.r).abs() < 0.01 && (back.g - c.g).abs() < 0.01 && (back.b - c.b).abs() < 0.01, "{c:?} -> {back:?}");
        }
    }

    #[test]
    fn the_ramp_gets_lighter_and_grey_stays_grey() {
        let blue = rgb(0x0A84FF);
        assert!(ramp(blue, 1.0, false).luma() > ramp(blue, 0.0, false).luma());
        let g = ramp(Color::WHITE, 0.5, false);
        assert!((g.r - g.g).abs() < 0.01 && (g.g - g.b).abs() < 0.01, "a colourless accent gives silver bars");
        let warm = ramp(Color::WHITE, 0.3, true);
        assert!(warm.r > warm.b, "and a warm light for brightness");
    }

    #[test]
    fn every_tile_has_a_mark() {
        for g in ["\u{E701}", "\u{E702}", "\u{E709}", "\u{E708}", "\u{E720}", "\u{EC54}", "\u{EC48}", "\u{EC49}", "\u{EC4A}"] {
            assert!(mark(g).starts_with('M'));
        }
    }
}
