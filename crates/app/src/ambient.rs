//! Ambient motion behind the open page only. Derive positions from time so
//! animation never queues work or catches up with skipped frames.
use pixo_core::settings::Particles;
use pixo_kit::{pages, Theme};
use pixo_ui::{id, pt, rect, rgb, stop, Color, Ease, Paint, Rect, Stroke, TextStyle, Ui};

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

pub fn draw(
    ui: &mut Ui,
    th: &Theme,
    options: &Particles,
    r: Rect,
    replay: bool,
    page: usize,
    running: bool,
) {
    let Some((a, b, count)) = palette(th) else {
        return;
    };
    let neon = th.is_neon();
    let speed = if neon {
        1.
    } else {
        options.speed.min(200) as f64 / 100.
    };
    let count = if neon {
        count
    } else {
        (count * options.density.min(150) as usize + 50) / 100
    };
    let moving = running && !ui.st.reduce_motion && speed > 0. && count > 0;
    let t = if ui.st.reduce_motion {
        0.
    } else {
        ui.st.time * speed
    };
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
    let strength = match th.key {
        "original" | "minimal" => 0.055,
        "liquid" | "g6" => 0.19,
        "neon" => 0.155,
        _ => 0.14,
    };
    ui.cv.fill_ellipse(
        pt(r.x + r.w * 0.08, r.bottom()),
        r.w * 0.54,
        r.h * 0.77,
        haze(a, strength),
    );
    ui.cv.fill_ellipse(
        pt(r.right(), r.y + r.h * 0.5),
        r.w * 0.44,
        r.h * 0.48,
        haze(b, strength),
    );
    if th.is_neon() {
        rain(ui, r, t, a, b, amount);
    }
    let (a, b) = if neon {
        (a, b)
    } else {
        tint_pair(&options.colors, a, b)
    };
    let mode = if neon {
        "Default"
    } else {
        options.shape.as_str()
    };
    for i in 0..count {
        let seed = (i * 37 + 4) % 101;
        let u = seed as f32 / 101.;
        let edge = !(0.14..=0.86).contains(&u);
        let depth = ((i + i / 3) % 3) as f32;
        let phase = cycle(t, i, 0.045 + 0.019 * depth as f64);
        let wave = (phase * std::f32::consts::TAU + i as f32).sin();
        let x = r.x + u * r.w + wave * (3. + 3. * depth);
        let y = r.bottom() + 10. - phase * (r.h + 20.);
        let p = pt(x, y);
        let lap =
            (t * (0.045 + 0.019 * depth as f64) + (i * 71 + i * i * 3 + 13) as f64 / 103.) as usize;
        let seed = flight(i, lap);
        let motif = if mode == "Shuffle" {
            SHAPES[1 + seed % (SHAPES.len() - 1)]
        } else {
            mode
        };
        let tint = if !neon && options.colors == "Rainbow" {
            rgb([
                0xff8b9a, 0xffbe7d, 0xffe898, 0x68f1bf, 0x70ddff, 0xb29aff, 0xff94fb,
            ][seed % 7])
        } else if i % 2 == 0 {
            a
        } else {
            b
        };
        let alpha = amount * (if edge { 0.77 } else if neon { 0.24 } else { 0.40 })
            * (0.78 + 0.22 * wave);
        let size = 0.85 + depth * 0.31;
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
        for (d, opacity) in [(4., 0.63), (8., 0.37), (12., 0.20)] {
            ui.cv.line(at(length + d, 1.), at(length + d + 2., -2.),
                th.accent.a(opacity), &Stroke::new(1.7));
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
        let alpha = amount * if edge { 0.72 } else if margin { 0.36 } else { 0.14 + 0.04 * depth };
        for j in 0..(6 + i % 4) {
            let y = head - (glyph_size + 1.) * j as f32;
            if y < r.y - 7. || y > r.bottom() + 7. {
                continue;
            }
            let m = if j == 0 { (t * 3.) as usize } else { j * 5 };
            let glyph = GLYPHS[(i * 11 + m) % GLYPHS.len()];
            let fade = alpha * 0.76f32.powi(j as i32);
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
        for (running, reduced) in [(true, false), (true, true), (false, false)] {
            let mut st = UiState::default();
            st.reduce_motion = reduced;
            let mut input = Input::default();
            let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut st, 2.);
            draw(
                &mut ui,
                &theme,
                &Particles::default(),
                rect(0., 0., 440., 268.),
                false,
                pages::HOME,
                running,
            );
            surface.end(&gfx, ui.end()).unwrap();
            assert_eq!(
                st.wake_at.is_some(),
                running && !reduced && key != "mono",
                "{key}"
            );
        }
    }
}
