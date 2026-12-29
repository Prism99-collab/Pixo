//! Draw in the face's own coordinates. All motion comes from an existing
//! gesture or head spring. No clock, particle queue, or idle frame requests.
use pixo_kit::Theme;
use pixo_ui::{pt, rect, rgb, Color, Point, Rect, Stroke, Ui};
use std::f32::consts::TAU;

fn ease(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

// The gaze leads the skull. Their displacement is a short-lived measure of
// angular velocity, so a steady glance produces no continual tilt. A bounce
// compresses the crown, with a smaller rebound after the face settles.
fn response(mood: &str, u: f32, yaw: f32, turn: f32) -> (f32, f32) {
    let lag = turn - (yaw / 0.4).clamp(-1., 1.);
    let (sway, flex) = match mood {
        "hello" | "wave" | "excited" | "happy" | "done" | "proud" | "satisfied" | "alert"
        | "message" | "catch" | "nod" | "poke" | "wink" => {
            let wave = matches!(mood, "hello" | "wave");
            let envelope = ease(u * 6.) * ease((1. - u) * 5.);
            let sway = if wave {
                let cycles = if mood == "hello" { 2. } else { 1.5 };
                -(u * TAU * cycles).cos() * envelope
            } else {
                (u * TAU).sin() * envelope * 0.42
            };
            let weight = if matches!(mood, "nod" | "wink" | "satisfied") {
                0.42
            } else {
                1.
            };
            let impact = (u * 1.6).min(1.);
            let flex = (impact * TAU).sin() * (1. - impact) * weight;
            (sway, flex)
        }
        _ => (0., 0.),
    };
    ((lag + sway).clamp(-1., 1.), flex)
}

pub(super) fn hat(
    ui: &mut Ui,
    c: Point,
    accent: Color,
    hat: &str,
    mood: &str,
    u: f32,
    yaw: f32,
    turn: f32,
    intensity: f32,
) {
    if hat == "none" {
        return;
    }
    let strength = intensity.clamp(0., 1.);
    let (sway, flex) = if strength > 0. && !ui.st.reduce_motion {
        response(mood, u, yaw, turn)
    } else {
        (0., 0.)
    };
    let swing = sway * strength;
    let flex = flex * strength;
    // Keep the brim anchored. A stiff crown has less give than a knit cap.
    let pivot = pt(c.x, c.y - 5.);
    let stiffness = match hat {
        "crown" => 0.42,
        "cap" => 0.68,
        _ => 1.,
    };
    if swing.abs() > 0.001 {
        ui.cv.push_rotate(swing * 4. * stiffness, pivot);
    }
    if flex.abs() > 0.001 {
        ui.cv.push_scale(
            1. + flex * 0.022 * stiffness,
            1. - flex * 0.08 * stiffness,
            pivot,
        );
    }
    crate::outfit::draw(ui, c, accent, hat, swing, flex);
    if flex.abs() > 0.001 {
        ui.cv.pop();
    }
    if swing.abs() > 0.001 {
        ui.cv.pop();
    }
}

// The thumb faces inward. Two ellipses and a soft outline stay legible at
// header scale, while the larger chat face gets a small highlight as well.
fn mitten(ui: &mut Ui, th: &Theme, at: Point, angle: f32, side: f32, scale: f32, large: bool) {
    if scale < 0.04 {
        return;
    }
    let neon = th.is_neon();
    let palm = if neon {
        th.accent
    } else {
        rgb(0xf7f7fc).mix(th.accent, 0.065)
    };
    let thumb = pt(at.x - side * 1.63 * scale, at.y + 0.28 * scale);
    let shadow = rgb(0x141622).a(0.52);
    ui.cv.push_rotate(angle, at);
    ui.cv.fill_ellipse(at, 1.90 * scale, 2.50 * scale, shadow);
    ui.cv.fill_circle(thumb, 1.17 * scale, shadow);
    ui.cv.fill_ellipse(at, 1.55 * scale, 2.18 * scale, palm);
    ui.cv.fill_circle(thumb, 0.86 * scale, palm);
    if large {
        ui.cv.fill_ellipse(
            pt(at.x + side * 0.33 * scale, at.y - 0.84 * scale),
            0.83 * scale,
            0.45 * scale,
            Color::WHITE.a(if neon { 0.35 } else { 0.9 }),
        );
    }
    ui.cv.pop();
}

pub(super) fn hands(
    ui: &mut Ui,
    th: &Theme,
    center: Point,
    body: Rect,
    mood: &str,
    u: f32,
    yaw: f32,
    pitch: f32,
    intensity: f32,
) {
    if ui.st.reduce_motion || intensity <= 0. {
        return;
    }
    let visibility = match mood {
        "tracking" => 1.,
        // The palms are already out when the user releases a dragged file.
        "catch" => ease((1. - u) * 3.6),
        "hello" | "wave" | "proud" | "done" | "satisfied" | "excited" | "message" | "alert"
        | "anticipate" => ease(u * 5.5) * ease((1. - u) * 4.6),
        _ => return,
    };
    if visibility < 0.01 {
        return;
    }
    let k = intensity.min(1.);
    let large = body.h >= 36. && body.w >= 52.;
    let size = if body.w <= 27. || body.h < 21. {
        0.84
    } else {
        1.
    };
    let max_x = if large {
        11.8
    } else if body.w <= 27. {
        8.85
    } else {
        10.
    };
    let scale = size * (0.83 + 0.17 * k) * visibility;
    let c = center;
    ui.cv.push_alpha(visibility * (k * 2.).min(1.));
    match mood {
        "hello" | "wave" => {
            // Two wrist-led arcs. Keep the return stroke lower than the greeting.
            let wave = ((u - 0.16) * TAU * 2.6).sin() * k;
            let x = max_x - 0.50 + wave * 0.5;
            let y = 3.2 - visibility * (4.25 + 0.35 * wave) * (0.65 + k * 0.35);
            mitten(
                ui,
                th,
                pt(c.x + x, c.y + y),
                17. + 27. * wave,
                1.,
                scale,
                large,
            );
            if mood == "wave" {
                mitten(
                    ui,
                    th,
                    pt(c.x - 8., c.y + 4.),
                    -53.,
                    -1.,
                    0.82 * scale,
                    large,
                );
            }
        }
        "tracking" | "catch" => {
            let close = if mood == "catch" { ease(u * 3.8) } else { 0. };
            let aim = (yaw / 0.43).clamp(-1., 1.) * (1. - close) * k;
            let settle = (close * std::f32::consts::PI).sin() * k;
            let y =
                3.3 + pitch.clamp(-1.25, 1.25) * k * (1. - close) + close * 1.45 + settle * 0.36;
            let reach = 8.4 - close * 4.4;
            for side in [-1., 1.] {
                let x = (side * reach + aim * 1.65).clamp(-max_x, max_x);
                mitten(
                    ui,
                    th,
                    pt(c.x + x, c.y + y),
                    side * (60. - 34. * close),
                    side,
                    scale,
                    large,
                );
            }
        }
        "message" | "alert" => {
            // Hold the envelope to the left of the eyes, below the alert mark.
            let x = c.x - max_x + 0.8;
            let y = c.y + 4.4 - 1.3 * visibility * k;
            if mood == "message" {
                let b = rect(x - 2.65 * scale, y - 4.5 * scale, 5.3 * scale, 3.85 * scale);
                let paper = th.accent.mix(Color::WHITE, 0.28);
                ui.cv.fill_rrect(b, 0.72 * scale, paper);
                for side in [-1., 1.] {
                    ui.cv.line(
                        pt(x + side * 2.1 * scale, b.y + 0.7 * scale),
                        pt(x, b.cy() + 0.3 * scale),
                        rgb(0x171829),
                        &Stroke::round(0.58 * scale),
                    );
                }
            }
            mitten(ui, th, pt(x, y), -66., -1., scale, large);
        }
        _ => {
            let (reach, lift) = match mood {
                "anticipate" => (5.4, 0.6),
                "satisfied" => (7.2, 1.25),
                "excited" => (max_x, 5.3),
                _ => (max_x, 3.6),
            };
            let jump = (u * TAU).sin().max(0.);
            for side in [-1., 1.] {
                let y = 4.55 - (0.72 + 0.28 * jump) * lift * visibility * k;
                let x = 6.5 + (reach - 6.5) * visibility;
                mitten(
                    ui,
                    th,
                    pt(c.x + side * x, c.y + y),
                    side * (58. - lift * 6.),
                    side,
                    scale,
                    large,
                );
            }
        }
    }
    ui.cv.pop();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gestures_stay_in_the_face_slot_and_do_not_request_frames() {
        pixo_ui::win::init_com();
        let g = pixo_ui::Gfx::new(true).unwrap();
        let surface = g.offscreen(128, 96, 1.).unwrap();
        let th = Theme::for_key("neon", 16);
        let center = pt(64., 48.);
        let render = |mood: &str, u: f32, reduced: bool, width: f32| {
            let mut state = pixo_ui::UiState::default();
            let mut input = pixo_ui::Input::default();
            state.reduce_motion = reduced;
            let mut ui = Ui::begin(surface.begin(&g), &mut input, &mut state, 0.);
            ui.push_zoom(4., center);
            let body = Rect::centered(center, width, if width == 24. { 18. } else { 24. });
            hands(&mut ui, &th, center, body, mood, u, 0.43, 1.25, 1.);
            ui.pop();
            surface.end(&g, ui.end()).unwrap();
            assert!(!state.animating && state.wake_at.is_none());
            surface.pixels(&g).unwrap()
        };
        for w in [24., 42.] {
            let idle = render("idle", 0., false, w);
            assert_eq!(render("wave", 0.4, true, w), idle);
            assert_eq!(render("wave", 1., false, w), idle);
            assert_eq!(
                render("tracking", 0., false, w),
                render("catch", 0., false, w)
            );
            for mood in ["wave", "message", "tracking", "catch", "proud", "alert"] {
                let pixels = render(mood, 0.29, false, w);
                assert_ne!(pixels, idle, "{mood}");
                let half = if w == 24. { 48 } else { 52 };
                for (index, pixel) in pixels.chunks_exact(4).enumerate() {
                    if pixel[3] > 24 {
                        assert!((64 - half..64 + half).contains(&(index % 128)), "{mood} x");
                        assert!((12..84).contains(&(index / 128)), "{mood} y");
                    }
                }
            }
        }
    }

    #[test]
    fn hats_follow_then_settle_without_idle_wobble() {
        for mood in ["hello", "wave", "catch", "nod", "alert", "idle"] {
            assert_eq!(response(mood, 0., 0., 0.), (0., 0.));
            assert_eq!(response(mood, 1., 0., 0.), (0., 0.));
            for i in 0..=100 {
                let (swing, flex) = response(mood, i as f32 * 0.01, 0.4, -1.);
                assert!(swing.abs() <= 1. && flex.abs() <= 1.);
            }
        }
        assert!(response("idle", 0., 0.4, 0.).0 < 0.);
        assert_eq!(response("idle", 0., 0.4, 1.), (0., 0.));
        assert!(response("catch", 0.12, 0., 0.).1 > 0.);
        assert!(response("catch", 0.42, 0., 0.).1 < 0.);
    }
}
