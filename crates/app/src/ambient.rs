//! The panel and settings preview each keep one small clock for all particles.
use pixo_core::settings::Particles;
use pixo_kit::{pages, Theme};
use pixo_ui::{id, pt, rect, rgb, stop, Color, Ease, Paint, Rect, Stroke, TextStyle, Ui};

mod circuit;
use circuit::circuit;

pub(super) fn page_ink(th: &Theme, page: usize) -> Option<Color> {
    if !th.is_neon() { return None; }
    circuit(page).map(|signal| th.pills.unwrap_or(signal.ink))
}

fn palette(th: &Theme) -> Option<(Color, Color, usize)> {
    Some(match th.key {
        "original" => (th.signature, rgb(0xd2deff), 22),
        "minimal" => (th.accent, th.rim, 18),
        "liquid" => (rgb(0x99dcff), rgb(0xffabdb), 22),
        "crystal" => (th.accent, rgb(0xffd6fa), 32),
        "abyss" => (rgb(0x39efce), rgb(0x80caff), 38),
        "g6" => (th.signature, rgb(0xffae67), 31),
        "coffee" => (th.accent, rgb(0xffcf95), 26),
        "neon" => (rgb(0x00ebff), rgb(0xff2782), 16),
        _ => return None,
    })
}

fn haze(color: Color, alpha: f32) -> Paint {
    Paint::radial(&[stop(0., color.a(alpha)), stop(1., color.a(0.))])
}

// Staggered, repeatable cycles keep adjacent columns independent.
// Wrap away from the visible panel, including space for the tail.
fn cycle(t: f64, i: usize, speed: f64) -> f32 {
    (t * speed + (i * 71 + i * i * 3 + 13) as f64 / 103.).fract() as f32
}

pub const SHAPES: &[&str] = &[
    "Shuffle",
    "Default",
    "Stars",
    "Bubbles",
    "Petals",
    "Diamonds",
    "Fireflies",
    "Comets",
    "Chinese",
    "Cyrillic",
];
pub const COLORS: &[&str] = &[
    "Theme", "Aurora", "Sunset", "Ocean", "Orchid", "Gold", "Ice", "Rainbow",
];

fn tint_pair(name: &str, a: Color, b: Color) -> (Color, Color) {
    let (x, y) = match name {
        "Aurora" => (0x54ffce, 0xaf86ff),
        "Sunset" => (0xff7390, 0xffc474),
        "Ocean" => (0x73c3ff, 0x34ead6),
        "Orchid" => (0xff8bde, 0xbfa6ff),
        "Gold" => (0xffce5c, 0xffecb2),
        "Ice" => (0xe7fbff, 0x97e6ff),
        _ => return (a, b),
    };
    (rgb(x), rgb(y))
}

// Change the motif only after its flight is complete, outside the clip.
// The sequence is independent of frame rate and never allocates.
fn flight(i: usize, lap: usize) -> usize {
    i.wrapping_mul(73).wrapping_add(lap.wrapping_mul(31)) ^ (i * i + 97)
}

fn choose_motif(mode: &str, seed: usize, u: f32) -> &str {
    if mode != "Shuffle" {
        return mode;
    }
    // Choose once per flight. Keep random lettering away from labels.
    match SHAPES[1 + seed % (SHAPES.len() - 1)] {
        "Chinese" | "Cyrillic" if (0.05..=0.95).contains(&u) => "Default",
        shape => shape,
    }
}

#[test]
fn shuffle_reserves_letters_for_the_margins() {
    for seed in 0..SHAPES.len() {
        assert!(!matches!(choose_motif("Shuffle", seed, 0.5), "Chinese" | "Cyrillic"));
    }
    for shape in ["Chinese", "Cyrillic"] {
        assert_eq!(choose_motif(shape, 1, 0.5), shape);
        assert!((0..SHAPES.len()).any(|seed| choose_motif("Shuffle", seed, 0.02) == shape));
    }
}

pub const LIGHTING: &[&str] = &["Off", "Still", "Aurora", "Tide", "Orbit"];

// Integrate velocities, not positions. Changing a slider after hours of uptime
// must not teleport the particles. No per-particle state or catch-up frames.
#[derive(Default)]
pub struct Motion {
    last: Option<f64>,
    x: f64,
    y: f64,
    z: f64,
    angle: f64,
    light: f64,
    rain: f64,
}

impl Motion {
    fn advance(&mut self, now: f64, p: &Particles, drift: f64, moving: bool) {
        let dt = (now - self.last.replace(now).unwrap_or(now)).clamp(0., 0.1);
        if !moving { return; }
        let seconds = dt * f64::from(p.speed.min(200)) / 100.;
        let step = seconds * drift / 100.;
        self.x += step * f64::from(p.horizontal.clamp(-100, 100));
        self.y += step * f64::from(p.vertical.clamp(-100, 100));
        self.z += step * f64::from(p.depth.clamp(-100, 100));
        self.angle = (self.angle + dt * f64::from(p.spin.clamp(-180, 180))).rem_euclid(360.);
        self.light += dt * f64::from(p.tempo.min(200)) * 0.0025;
        self.rain += seconds;
    }
}

pub fn draw(
    ui: &mut Ui,
    th: &Theme,
    options: &Particles,
    motion: &mut Motion,
    r: Rect,
    replay: bool,
    page: usize,
    running: bool,
) {
    let neon = th.is_neon();
    let (a, b, base_count) = palette(th).unwrap_or((th.accent, th.ink, 20));
    let count = if options.enabled {
        (base_count * options.density.min(150) as usize + 50) / 100
    } else { 0 };
    let light = options.lighting.as_str();
    let lit = light != "Off" && options.brightness > 0;
    let animate_light = lit && options.tempo > 0 && matches!(light, "Aurora" | "Tide" | "Orbit");
    let rain_on = neon && options.rain && count > 0;
    let travel = options.horizontal != 0 || options.vertical != 0 || options.depth != 0;
    let animate_dust = count > 0 && (options.spin != 0 || options.speed > 0 && (travel || rain_on));
    let moving = running && !ui.st.reduce_motion && (animate_light || animate_dust);
    let drift = match th.key {
        "minimal" | "coffee" => 0.62,
        "liquid" | "abyss" => 0.82,
        _ => 1.,
    };
    motion.advance(ui.st.time, options, drift, moving);
    if !lit && count == 0 { return; }
    let still = Motion::default();
    let motion = if ui.st.reduce_motion { &still } else { &*motion };
    if moving {
        // The OS timer coalesces with normal redraws. Don't spin the display
        // loop at the monitor refresh rate just for background details.
        ui.wake_in(if th.is_neon() { 1. / 30. } else { 1. / 22. });
        if replay {
            ui.tween_restart(id("panel.ambient"), 0.);
        }
    }
    let amount = if moving {
        ui.tween_from(id("panel.ambient"), 0., 1., 0.34, 0., Ease::OutCubic)
    } else {
        1.
    };
    // Keep movement behind timestamps and progress bars quiet without
    // changing the theme gradient or restarting particles between pages.
    let density = if matches!(page, pages::FLOW | pages::DOWNLOADS) { 0.38 } else { 1. };
    let amount = amount * if moving {
        ui.tween(id("panel.ambient.contrast"), density, 0.16, Ease::OutCubic)
    } else { density };
    // Two lights per panel. Place the bright parts away from the reading area.
    // Each light is (centre x, centre y, horizontal radius, vertical radius, opacity).
    let mut lights = match th.key {
        "original" => [(0.5, 1.12, 0.76, 0.61, 0.13), (0.95, 0., 0.42, 0.4, 0.045)],
        "minimal" => [(0., 0.82, 0.54, 0.9, 0.065), (1., 0.06, 0.48, 0.61, 0.038)],
        "liquid" => [(0.03, 0.95, 0.64, 0.84, 0.22), (0.97, 0.15, 0.54, 0.68, 0.2)],
        "crystal" => [(0.16, 0., 0.53, 0.45, 0.17), (0.96, 1., 0.46, 0.64, 0.14)],
        "abyss" => [(0.28, -0.09, 0.83, 0.63, 0.18), (1., 0.92, 0.44, 0.78, 0.15)],
        "g6" => [(0.03, 0.92, 0.67, 0.66, 0.21), (0.91, 1.1, 0.72, 0.66, 0.26)],
        "coffee" => [(0.94, 0.96, 0.7, 0.73, 0.15), (0., 0.12, 0.46, 0.55, 0.09)],
        _ => [(0.08, 1., 0.54, 0.77, 0.155), (1., 0.5, 0.44, 0.48, 0.155)],
    };
    if lit {
        if matches!(light, "Aurora" | "Tide" | "Orbit") {
            let (sin, cos) = (motion.light as f32).sin_cos();
            lights = match light {
                "Aurora" => [(0.22 + 0.2*sin, 0., 0.52, 0.88, 0.19), (0.78 + 0.19*cos, 1., 0.58, 0.91, 0.18)],
                "Tide" => [(0.5, 1. + 0.11*sin, 1.1, 0.54, 0.21), (0.5 + 0.42*cos, 0.95, 0.53, 0.31, 0.15)],
                _ => [(0.5 + 0.5*cos, 0.5 + 0.5*sin, 0.5, 0.66, 0.17), (0.5 - 0.5*cos, 0.5 - 0.5*sin, 0.5, 0.66, 0.16)],
            };
        }
        let gain = f32::from(options.brightness.min(150)) / 100.;
        // Reuse the existing two lamps. Let a little of the page's signal
        // colour fall on the lower corner, keeping custom light colours intact.
        let lamp = if light == "Still" && options.colors == "Theme" {
            page_ink(th, page).map_or(a, |ink| a.mix(ink, 0.38))
        } else { a };
        for ((x, y, rx, ry, opacity), color) in lights.into_iter().zip([lamp, b]) {
            ui.cv.fill_ellipse(
                pt(r.x + r.w * x, r.y + r.h * y),
                r.w * rx,
                r.h * ry,
                haze(color, opacity * gain),
            );
        }
    }
    let (a, b) = tint_pair(&options.colors, a, b);
    if rain_on {
        rain(ui, r, motion.rain, a, b, amount * (count as f32 / 16.).min(1.));
    }
    let mode = options.shape.as_str();
    for i in 0..count {
        let seed = (i * 37 + 4) % 101;
        let u = seed as f32 / 101.;
        let depth = ((i + i / 3) % 3) as f32;
        let rate = 0.045 + 0.019 * depth as f64;
        let vertical = motion.y * rate + (i * 71 + i * i * 3 + 13) as f64 / 103.;
        let phase = vertical.rem_euclid(1.) as f32;
        let wave = (phase * std::f32::consts::TAU + i as f32).sin();
        let lane = (u as f64 + motion.x * rate * 0.62).rem_euclid(1.) as f32;
        let edge = !(0.14..=0.86).contains(&lane);
        let x = r.x + lane * r.w + wave * (3. + 3. * depth);
        let y = r.bottom() + 10. - phase * (r.h + 20.);
        let p = pt(x, y);
        let lap = vertical.floor() as i64 as usize;
        let seed = flight(i, lap);
        let motif = choose_motif(mode, seed, u);
        let tint = if options.colors == "Rainbow" {
            rgb([
                0xff8b9a, 0xffbe7d, 0xffe898, 0x68f1bf, 0x70ddff, 0xb29aff, 0xff94fb,
            ][seed % 7])
        } else if i % 2 == 0 {
            a
        } else {
            b
        };
        let visibility = if neon {
            if edge { 0.77 } else { 0.24 }
        } else {
            // Fade continuously through the header and dock, even at high density.
            let border = (1. - 2. * lane).abs().powi(4);
            let fade = ((y - r.y).min(r.bottom() - y) / 40.).clamp(0., 1.);
            (0.16 + 0.57 * border) * fade
        };
        // Project each flight from the centre. Fade at both ends of the
        // depth interval so even a reversed flight wraps out of sight.
        let (zoom, fade) = if options.depth != 0 && !ui.st.reduce_motion {
            let z = (motion.z * rate + i as f64 * 0.618).rem_euclid(1.) as f32;
            (0.64 + 0.8 * z, (z.min(1. - z) * 7.).min(1.))
        } else { (1., 1.) };
        let side = if options.horizontal != 0 {
            (lane.min(1. - lane) * 25.).min(1.)
        } else { 1. };
        let alpha = amount * visibility * (0.78 + 0.22 * wave) * fade * side;
        let size = (0.85 + depth * 0.31) * if neon { 1. } else { 0.82 };
        if zoom != 1. { ui.cv.push_scale(zoom, zoom, pt(r.cx(), r.cy())); }
        if motion.angle != 0. { ui.cv.push_rotate(motion.angle as f32, p); }
        match motif {
            "Stars" => ui.cv.fill_path(
                "M4,0 L5,3 L8,4 L5,5 L4,8 L3,5 L0,4 L3,3 Z",
                pt(x - 4. * size, y - 4. * size),
                size,
                tint.a(alpha),
            ),
            "Bubbles" => {
                ui.cv
                    .stroke_circle(p, size * 3., tint.a(alpha * 0.85), &Stroke::round(0.85));
                ui.cv
                    .fill_circle(pt(x - size, y - size), 0.7, tint.a(alpha));
            }
            "Petals" => ui.cv.fill_path(
                "M0,7 C0,2 4,0 8,0 C8,4 6,7 0,7 Z",
                pt(x - 4. * size, y - 3. * size),
                size,
                tint.a(alpha * 0.8),
            ),
            "Diamonds" => ui.cv.fill_path(
                "M3,0 L6,4 L3,8 L0,4 Z",
                pt(x - 3. * size, y - 4. * size),
                size,
                tint.a(alpha),
            ),
            "Fireflies" => {
                ui.cv.fill_circle(p, 7. * size, haze(tint, alpha));
                ui.cv.fill_circle(p, size, tint.a(alpha));
            }
            "Comets" => {
                ui.cv.line(
                    pt(x - 3. * size, y + 6. * size),
                    p,
                    tint.a(alpha * 0.55),
                    &Stroke::round(1.),
                );
                ui.cv.fill_circle(p, size, tint.a(alpha));
            }
            "Chinese" | "Cyrillic" => {
                const HAN: [&str; 12] = [
                    "月", "星", "雨", "云", "花", "梦", "夜", "风", "雪", "光", "海", "心",
                ];
                const RU: [&str; 12] = ["Я", "Д", "Ж", "Ф", "Ю", "Й", "Щ", "Л", "Ы", "Ц", "Б", "Э"];
                let glyphs = if motif == "Chinese" { HAN } else { RU };
                ui.cv.text(
                    glyphs[(seed / 7) % glyphs.len()],
                    rect(x - 8., y - 8., 16., 16.),
                    &TextStyle::new(9. + depth, tint.a(alpha * 0.8))
                        .middle()
                        .center(),
                );
            }
            _ => match th.key {
                "minimal" => ui
                    .cv
                    .fill_rect(rect(x, y, 3. + depth, 0.9), tint.a(alpha * 0.7)),
                "crystal" if i % 2 == 0 => ui.cv.fill_path(
                    "M3,0 L3.6,2.4 L6,3 L3.6,3.6 L3,6 L2.4,3.6 L0,3 L2.4,2.4 Z",
                    p,
                    size,
                    tint.a(alpha),
                ),
                "abyss" if i % 4 == 0 => {
                    ui.cv
                        .stroke_circle(p, 2.5 * size, tint.a(alpha * 0.8), &Stroke::round(0.8));
                    ui.cv
                        .fill_circle(pt(x - size, y - size), 0.7, tint.a(alpha));
                }
                "liquid" => {
                    ui.cv.fill_circle(p, 7. * size, haze(tint, alpha * 0.68));
                    ui.cv.fill_circle(p, size, tint.a(alpha));
                }
                "coffee" if i % 3 == 0 => {
                    ui.cv.fill_path(
                        "M1,8 C-2,5 2,-1 5,0 C9,2 5,10 1,8 Z",
                        p,
                        size,
                        tint.a(alpha * 0.68),
                    );
                    ui.cv.line(
                        pt(x + size, y + 7. * size),
                        pt(x + 5. * size, y + size),
                        th.top.a(alpha),
                        &Stroke::round(0.8),
                    );
                }
                "g6" if i % 3 == 1 => {
                    ui.cv.fill_circle(p, 5. * size, haze(tint, alpha * 0.8));
                    ui.cv.line(
                        p,
                        pt(x - 1., y + size * 2.8),
                        tint.a(alpha),
                        &Stroke::round(1.35),
                    );
                }
                "neon" => match page {
                    pages::HOME => ui.cv.fill_circle(p, 8. * size, haze(tint, alpha * 0.57)),
                    pages::CALLS | pages::MUSIC | pages::PHONE => ui.cv.stroke_circle(
                        p,
                        (3. + 2. * wave) * size,
                        a.a(alpha * 0.69),
                        &Stroke::round(0.85),
                    ),
                    pages::HARDWARE | pages::WEATHER => ui.cv.line(
                        p,
                        pt(x - 1., y + size * 6.),
                        if i % 2 == 0 { b } else { th.accent }.a(alpha),
                        &Stroke::round(1.),
                    ),
                    pages::TOOLS | pages::TOOLBOX | pages::CONVERTER => {
                        for (dx, dy) in [(3., 0.), (0., 3.)] {
                            ui.cv.line(
                                pt(x - dx, y - dy),
                                pt(x + dx, y + dy),
                                a.a(alpha),
                                &Stroke::round(0.8),
                            );
                        }
                    }
                    pages::COLORS => ui
                        .cv
                        .fill_circle(p, size, [a, b, th.accent][i % 3].a(alpha)),
                    _ => ui.cv.fill_rect(
                        rect(x, y, 2. + depth, 1.6),
                        if i % 3 == 1 { th.accent } else { a }.a(alpha),
                    ),
                },
                _ => ui.cv.fill_circle(p, size, tint.a(alpha)),
            },
        }
        if motion.angle != 0. { ui.cv.pop(); }
        if zoom != 1. { ui.cv.pop(); }
    }
}

// The two traces sit in the gap below the status row, behind the content.
// Use the page spring directly: no idle timer, no sampling the screen and
// no movement of text or hit targets when a swipe is interrupted.
fn split_strength(progress: f32, reduced: bool) -> f32 {
    if reduced || progress <= 0.04 || progress >= 0.8 { return 0.; }
    let pulse = (1. - (progress - 0.42).abs() / 0.38).max(0.);
    pulse * pulse * (3. - 2. * pulse)
}

pub(super) fn neon_header(ui: &mut Ui, th: &Theme, bar: Rect, progress: f32) {
    page_header(ui, th, bar, progress, pages::HOME);
}

pub(super) fn page_header(ui: &mut Ui, th: &Theme, bar: Rect, progress: f32, page: usize) {
    if !th.is_neon() || bar.w < 120. { return; }
    let split = split_strength(progress, ui.st.reduce_motion);
    let y = bar.bottom() - 3.5;
    let length = (bar.w * 0.27).min(126.);
    let fine = Stroke::new(1.);
    let edge = th.rim;
    let warm = rgb(0xff398d);
    for (x, dir, tint, echo) in [(bar.x, 1., edge, warm), (bar.right(), -1., warm, edge)] {
        let at = |dx: f32, dy: f32| pt(x + dir * dx, y + dy);
        ui.cv.line(at(2., -3.), at(17., -3.), tint.a(0.58), &fine);
        ui.cv.line(at(17., -3.), at(20., 0.), tint.a(0.48), &fine);
        ui.cv.line(at(20., 0.), at(length, 0.), tint.a(0.28), &fine);
        if let Some(signal) = circuit(page).filter(|_| dir > 0. && bar.w > 260.) {
            let ink = th.pills.unwrap_or(signal.ink).mix(th.ink, 0.12);
            ui.cv.stroke_path(signal.path, at(length, 0.), 1., ink.a(0.67), &fine);
            ui.cv.fill_rect(rect(x + length + 28., y - 1.5, 3., 3.), ink.a(0.68));
            if split > 0.001 {
                ui.cv.line(at(length - 38. + 36. * split, 0.), at(length - 30. + 36. * split, 0.),
                    ink.a(0.86 * split), &Stroke::new(1.6));
            }
        } else {
            for (d, opacity) in [(4., 0.63), (8., 0.37), (12., 0.20)] {
                ui.cv.line(at(length + d, 1.), at(length + d + 2., -2.),
                    th.accent.a(opacity), &Stroke::new(1.7));
            }
        }
        if split > 0.001 {
            let dx = 5. * split;
            ui.cv.line(at(20. + dx, 1.5), at(46. + dx, 1.5), echo.a(0.52 * split), &fine);
            ui.cv.line(at(length - 24. - dx, -1.5), at(length - dx, -1.5),
                tint.a(0.7 * split), &fine);
        }
    }
}

#[test]
fn neon_split_stays_inside_the_transition_and_obeys_reduced_motion() {
    for p in [-0.1, 0., 0.04, 0.8, 1., 1.1] {
        assert_eq!(split_strength(p, false), 0.);
    }
    assert_eq!(split_strength(0.42, false), 1.);
    assert_eq!(split_strength(0.42, true), 0.);
}

fn rain(ui: &mut Ui, r: Rect, t: f64, cyan: Color, pink: Color, amount: f32) {
    // A fixed vocabulary keeps DirectWrite's layout cache bounded, with one
    // changing head per column and softer Japanese characters behind it.
    const GLYPHS: [&str; 28] = [
        "シ", "ン", "キ", "ロ", "ウ", "ネ", "オ", "ト", "ヤ", "ミ", "カ", "ゼ", "コ", "ド", "ア",
        "イ", "デ", "リ", "ツ", "ノ", "ユ", "メ", "0", "1", "7", "夜", "光", "雨",
    ];
    for i in 0..18 {
        let depth = ((i + i / 3) % 3) as f32;
        let edge = i == 0 || i == 17;
        let glyph_size = if edge { 11. } else { 8. + depth };
        let speed = 0.077 + depth as f64 * 0.036;
        let x = r.x + 8. + (r.w - 16.) * i as f32 / 17.;
        let head = r.y - 6. + cycle(t, i, speed) * (r.h + 106.);
        let tint = if i % 5 == 2 { pink } else { cyan };
        // Keep the rain luminous at the margins and quiet under the text.
        let margin = i <= 2 || i >= 15;
        let alpha = amount * if edge { 0.72 } else if margin { 0.25 } else { 0.10 + 0.026 * depth };
        for j in 0..(6 + i % 4) {
            let y = head - (glyph_size + 1.) * j as f32;
            if y < r.y - 7. || y > r.bottom() + 7. {
                continue;
            }
            let m = if j == 0 { (t * 3.) as usize } else { j * 5 };
            let glyph = GLYPHS[(i * 11 + m) % GLYPHS.len()];
            // Leave the clock and navigation glyphs clear as the rain passes.
            let clearance = (y - r.y).min(r.bottom() - y);
            let quiet = if edge { 1. } else { ((clearance - 19.) / 17.).clamp(0.14, 1.) };
            let fade = alpha * quiet * 0.76f32.powi(j as i32);
            if j == 0 {
                ui.cv.fill_circle(pt(x, y), 9., haze(tint, fade * 0.48));
            }
            let color = if j == 0 && i % 4 == 0 {
                rgb(0xffef4f)
            } else {
                tint
            };
            ui.cv.text(
                glyph,
                rect(x - 7., y - 8., 14., 16.),
                &TextStyle::new(glyph_size, color.a(fade))
                    .semibold()
                    .middle()
                    .center(),
            );
        }
    }
}

#[test]
fn every_palette_except_black_has_a_moving_layer() {
    for key in pixo_kit::theme::ORDER {
        assert_eq!(
            palette(&Theme::for_key(key, 12)).is_some(),
            key != "mono",
            "{key}"
        );
    }
    assert_ne!(cycle(3., 2, 0.07), cycle(4., 2, 0.07));
}

#[test]
fn redraw_only_while_motion_is_visible_and_enabled() {
    use pixo_ui::{Gfx, Input, UiState};
    pixo_ui::win::init_com();
    let gfx = Gfx::new(true).unwrap();
    let surface = gfx.offscreen(440, 268, 1.).unwrap();
    for key in pixo_kit::theme::ORDER {
        let theme = Theme::for_key(key, 12);
        for (running, reduced, disabled) in [
            (true, false, false), (true, true, false), (false, false, false), (true, false, true),
        ] {
            let mut st = UiState::default();
            st.reduce_motion = reduced;
            let mut input = Input::default();
            let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut st, 2.);
            draw(
                &mut ui,
                &theme,
                &if disabled {
                    Particles { enabled: false, ..Default::default() }
                } else if key == "mono" { Particles::mono() } else { Particles::default() },
                &mut Motion::default(),
                rect(0., 0., 440., 268.),
                false,
                pages::HOME,
                running,
            );
            surface.end(&gfx, ui.end()).unwrap();
            assert_eq!(
                st.wake_at.is_some(),
                running && !reduced && !disabled && key != "mono",
                "{key}"
            );
        }
    }
}

#[test]
fn motion_changes_direction_without_jumping_or_replaying_idle_time() {
    let mut m = Motion::default();
    let mut p = Particles { horizontal: 50, vertical: -100, depth: 30, spin: -90, ..Default::default() };
    m.advance(5400., &p, 1., true);
    m.advance(5400.1, &p, 1., true);
    assert!(m.x > 0. && m.y < 0. && m.z > 0. && (m.angle - 351.).abs() < 0.01);
    p.horizontal = -50;
    p.spin = 90;
    m.advance(9400., &p, 1., false);
    m.advance(12000., &p, 1., true);
    assert!(m.x.abs() < 0.001 && m.angle.abs() < 0.001);
}
