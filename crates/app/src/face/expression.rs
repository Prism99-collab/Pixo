//! Facial features in the original 15 DIP coordinate system. One normalized
//! event timeline drives eyes, mouth and accents, with no per-particle timers.
use super::*;
use pixo_ui::{Color, Point};

const HEART: &str = "M0 2 L-2 0 C-3 -2 -1 -3 0 -1 C1 -3 3 -2 2 0 Z";
const STAR:&str="M0 -2.5 L.73 -.76 L2.55 -.6 L1.15 .55 L1.55 2.25 L0 1.3 L-1.55 2.25 L-1.15 .55 L-2.55 -.6 L-.73 -.76 Z";
const SPIRAL:&str="M0 0 C0 -.85 1.15 -.63 1.15 .1 C1.15 1.86 -1.58 1.75 -1.58 -.1 C-1.58 -2.55 2.03 -2.65 2.03 .12 C2.03 1.04 1.73 1.75 1.12 2.05";
const QUESTION: &str = "M-1 -1 Q-1 -2.1 0 -2.1 C1.4 -2.1 1.6 -.6 .5 -.1 Q0 .12 0 .75";
const GLINT: &str = "M0 -2 Q.22 -.22 2 0 Q.22 .22 0 2 Q-.22 .22 -2 0 Q-.22 -.22 0 -2 Z";
fn ease(x: f32) -> f32 {
    let x = x.clamp(0., 1.);
    x * x * (3. - 2. * x)
}
fn envelope(u: f32) -> f32 {
    ease(u * 6.) * ease((1. - u) * 6.)
}

pub(super) fn paint(
    ui: &mut Ui,
    th: &Theme,
    c: Point,
    ink: Color,
    mood: &str,
    u: f32,
    open: f32,
    yaw: f32,
    playing: bool,
    beat: f32,
    speech: Option<f32>,
    motion: bool,
) {
    let t = if motion { ui.st.time as f32 } else { 0. };
    let e = envelope(u);
    let bright = if th.is_neon() {
        th.accent
    } else {
        ink.mix(th.accent, 0.17)
    };
    let warm = if th.is_neon() {
        th.accent
    } else {
        rgb(0xd83c67)
    };
    let pulse = (u * std::f32::consts::PI).sin();
    // Canvas arcs start at twelve o’clock. Center smiles at 180° and brows at 0°.
    let smile = matches!(
        mood,
        "satisfied" | "hello" | "wave" | "happy" | "smile" | "nod" | "done" | "excited" | "spin" | "gulp"
    ) || playing && mood == "idle";
    for side in [-1., 1.] {
        let angle = side * 0.36 + yaw;
        let x = c.x + angle.sin() * 9.25;
        let y = c.y
            + match mood {
                "think" => -0.5,
                "curious" => 0.45 + side * pulse,
                "listen" => 0.65 + 0.2 * (t * 3.).sin() * side,
                _ => 0.75,
            };
        if matches!(mood, "love" | "happy" | "proud" | "done" | "wave" | "satisfied") {
            ui.cv
                .fill_ellipse(pt(c.x + side * 5.3, c.y + 3.), 1.45, 0.78, warm.a(0.38 * e));
        }
        let eye = pt(x, y);
        match mood {
            "concerned" => {
                ui.cv.fill_ellipse(eye, 1.22, 1.54 * open.max(0.28), ink);
                ui.cv.line(pt(x - side * 1.35, y - 2.95), pt(x + side * 1.28, y - 2.12),
                    ink, &Stroke::round(0.86));
            }
            "confused" => {
                let lift = if side < 0. { pulse } else { 0. };
                ui.cv.fill_ellipse(eye, 1.3, (1.25 + lift * 0.63) * open.max(0.24), ink);
                ui.cv.line(pt(x - 1.3, y - 2.2 - lift * 1.35), pt(x + 1.35, y - 2.6 - lift),
                    ink, &Stroke::round(0.9));
            }
            "scan" => ui.cv.fill_ellipse(eye, 1.42, (1.76 + side * yaw) * open.max(0.25), ink),
            "dizzy" | "overload" => {
                ui.cv.push_rotate(u * 690. * side, eye);
                ui.cv
                    .stroke_path(SPIRAL, eye, 1., ink, &Stroke::round(0.84));
                ui.cv.pop();
            }
            "love" => ui.cv.fill_path(HEART, eye, 1.0 + 0.12 * pulse, warm),
            "proud" => ui.cv.fill_path(STAR, eye, 1., bright),
            "sad" => ui
                .cv
                .arc(pt(x, y - 0.75), 1.65, 110., 140., ink, &Stroke::round(1.3)),
            "poke" => {
                ui.cv.line(
                    pt(x + 1.5 * side, y - 1.3),
                    pt(x - 0.85 * side, y),
                    ink,
                    &Stroke::round(1.16),
                );
                ui.cv.line(
                    pt(x - 0.85 * side, y),
                    pt(x + 1.5 * side, y + 1.3),
                    ink,
                    &Stroke::round(1.16),
                );
            }
            "hush" | "blink" => {
                ui.cv
                    .line(pt(x - 1.35, y), pt(x + 1.35, y), ink, &Stroke::round(1.12))
            }
            "flash" if u < 0.18 => {
                ui.cv
                    .line(pt(x - 1.35, y), pt(x + 1.35, y), ink, &Stroke::round(1.12))
            }
            "listen" => ui.cv.fill_circle(eye, 1.53 + 0.78 * speech.unwrap_or(0.5), ink),
            "flash" | "alert" => ui.cv.fill_circle(eye, 1.95, ink),
            "surprised" | "curious" => ui.cv.fill_circle(eye, 1.25 + 0.22 * pulse, ink),
            _ if smile || mood == "wink" && side > 0. => {
                ui.cv
                    .arc(pt(x, y + 0.8), 1.65, 290., 140., ink, &Stroke::round(1.45));
            }
            _ => {
                let w = 3.3 * angle.cos().max(0.18);
                let h = (if mood == "tired" { 2.1 } else { 4.2 } * open).max(0.99);
                ui.cv
                    .fill_rrect(rect(x - w / 2., y - h / 2., w, h), w.min(h) / 2., ink);
            }
        }
    }
    let mouth = pt(c.x, c.y + 3.35);
    match mood {
        "confused" => ui.cv.line(pt(mouth.x - 1.1, mouth.y + 0.35),
            pt(mouth.x + 1., mouth.y - 0.1), ink, &Stroke::round(0.84)),
        "sad" | "overload" | "concerned" => ui.cv.arc(
            pt(c.x, c.y + 4.3),
            1.4,
            296.,
            128.,
            ink,
            &Stroke::round(0.84),
        ),
        "gulp" if u < 0.36 => ui
            .cv
            .fill_ellipse(mouth, 1.68, 1.84 * ease((0.36 - u) * 8.), ink),
        "excited" | "spin" => ui.cv.fill_ellipse(mouth, 1.45, 1.2 + 0.38 * pulse, ink),
        "hush" | "alert" | "surprised" | "flash" => {
            ui.cv.fill_circle(mouth, 0.86 + pulse * 0.28, ink)
        }
        "talk" => ui
            .cv
            .fill_ellipse(mouth, 1.44, 0.42 + speech.unwrap_or_else(|| (t * 12.).sin().abs()), ink),
        _ if playing && mood == "idle" && beat > 0.24 => {
            ui.cv.fill_ellipse(mouth, 1.36, 0.45 + beat, ink)
        }
        _ if smile || matches!(mood, "wink" | "love" | "proud") => ui.cv.arc(
            pt(c.x, c.y + 2.5),
            1.35,
            112.,
            136.,
            ink,
            &Stroke::round(0.82),
        ),
        _ => {}
    }
    if mood == "wave" {
        for side in [-1., 1.] {
            let wave = if side > 0. && motion {
                (u * std::f32::consts::TAU * 4.).sin() * e
            } else {
                0.
            };
            let p = pt(
                c.x + side * (8.6 + 3.1 * e + wave * 0.86),
                c.y + 3.2
                    - if side > 0. {
                        (6.4 + 1.45 * wave) * e
                    } else {
                        0.
                    },
            );
            if e > 0.01 {
                ui.cv.fill_ellipse(
                    p,
                    1.86 * e,
                    2.26 * e,
                    if th.is_neon() {
                        th.accent
                    } else {
                        rgb(0xf4f5f9)
                    },
                );
                ui.cv
                    .stroke_circle(p, 1.81 * e, ink.a(0.3), &Stroke::round(0.34));
            }
        }
    }
    if !motion || e == 0. {
        return;
    }
    match mood {
        "curious" | "confused" | "alert" => {
            let p = pt(c.x + 11., c.y - 5. - 2.1 * pulse);
            if mood != "alert" {
                ui.cv
                    .stroke_path(QUESTION, p, 1., th.accent.a(e), &Stroke::round(0.84));
            } else {
                ui.cv.line(
                    pt(p.x, p.y - 2.1),
                    pt(p.x, p.y + 0.55),
                    th.accent.a(e),
                    &Stroke::round(0.98),
                );
            }
            ui.cv.fill_circle(pt(p.x, p.y + 2.16), 0.5, th.accent.a(e));
        }
        "tired" | "overload" | "sad" | "concerned" => {
            let p = if mood == "sad" {
                pt(c.x + 4.8, c.y + 1.9 + 4.1 * u * u)
            } else {
                pt(c.x + 9.9, c.y - 5. + 7. * u)
            };
            ui.cv.fill_ellipse(
                p,
                0.78,
                1.32,
                if th.is_neon() {
                    th.accent
                } else {
                    rgb(0x3299ee)
                }
                .a(e),
            );
        }
        "proud" | "love" | "hello" | "wave" | "flash" | "spin" | "excited" | "done" => {
            let shape = match mood {
                "love" => HEART,
                "proud" => STAR,
                _ => GLINT,
            };
            for i in 0..4 {
                let phase = (u * 1.25 - i as f32 * 0.08).clamp(0., 1.);
                let size = envelope(phase);
                if size < 0.01 {
                    continue;
                }
                let side = if i % 2 == 0 { -1. } else { 1. };
                let p = pt(
                    c.x + side * (8.6 + 3.9 * phase),
                    c.y + if i < 2 { -3. } else { 5.7 } - phase * 6.,
                );
                let color = if mood == "love" { warm } else { th.accent };
                ui.cv.fill_path(shape, p, 0.63 * size, color.a(size));
            }
        }
        _ => {}
    }
}

#[test]
fn accent_timing_is_bounded() {
    assert_eq!(envelope(0.), 0.);
    assert_eq!(envelope(1.), 0.);
    for i in 0..=100 {
        assert!((0.0..=1.).contains(&envelope(i as f32 / 100.)));
    }
}
