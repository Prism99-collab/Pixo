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

// Keep just the preceding expression, never a list of unfinished animations.
// The short handover also works for a drag interrupted by a notification.
#[derive(Default, Clone, Copy)]
pub(super) struct Blend {
    last: &'static str,
    from: &'static str,
    last_u: f32,
    from_u: f32,
    since: f64,
}

impl Blend {
    pub fn releasing(&self, now: f64) -> bool {
        self.last == "tracking" || self.from == "tracking" && now - self.since < 0.112
    }

    pub fn advance(
        &mut self,
        now: f64,
        word: &'static str,
        u: f32,
        still: bool,
    ) -> Option<(&'static str, f32, f32)> {
        if word != self.last {
            if self.from.is_empty() || now - self.since > 0.05 {
                self.from = self.last;
                self.from_u = self.last_u;
            }
            self.last = word;
            self.since = now;
        }
        self.last_u = u;
        if still || now - self.since >= 0.112 || self.from == word {
            self.from = "";
        }
        if self.from.is_empty() {
            return None;
        }
        Some((
            self.from,
            self.from_u,
            ease(((now - self.since) / 0.112) as f32),
        ))
    }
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
    strength: f32,
    cyber: bool,
) {
    let t = if motion { ui.st.time as f32 } else { 0. };
    let e = envelope(u) * strength;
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
        "satisfied"
            | "catch"
            | "hello"
            | "wave"
            | "happy"
            | "smile"
            | "nod"
            | "done"
            | "excited"
            | "spin"
            | "gulp"
    ) || playing && mood == "idle";
    for side in [-1., 1.] {
        let angle = side * 0.36 + yaw;
        let x = c.x + angle.sin() * 9.25;
        let y = c.y
            + match mood {
                "think" => -0.68,
                "anticipate" => 0.7 - pulse * 0.6,
                "message" => 0.75 + side * 0.38 * pulse,
                "curious" => 0.45 + side * pulse,
                "listen" => 0.65 + 0.2 * (t * 3.).sin() * side,
                _ => 0.75,
            };
        if matches!(
            mood,
            "love" | "happy" | "proud" | "done" | "wave" | "satisfied"
        ) {
            ui.cv
                .fill_ellipse(pt(c.x + side * 5.3, c.y + 3.), 1.45, 0.78, warm.a(0.38 * e));
        }
        let eye = pt(x, y);
        match mood {
            "sleep" => ui
                .cv
                .arc(pt(x, y - 0.95), 1.55, 118., 124., ink, &Stroke::round(0.96)),
            "anticipate" | "message" => {
                let stretch = if mood == "anticipate" {
                    0.64
                } else {
                    0.36 + 0.25 * side
                };
                ui.cv
                    .fill_ellipse(eye, 1.53, (1.84 + stretch * pulse) * open.max(0.3), ink);
                if strength > 0.4 {
                    ui.cv.fill_circle(
                        pt(x + 0.46, y - 0.72),
                        0.40,
                        if th.is_neon() {
                            rgb(0x141c27)
                        } else {
                            rgb(0xffffff)
                        },
                    );
                }
            }
            "peaceful" | "cozy" => ui.cv.arc(eye, 1.45, 110., 140., ink, &Stroke::round(1.25)),
            "inbox" | "sleuth" | "attentive" | "ready" => {
                let r = match mood {
                    "sleuth" if side < 0. => 1.35,
                    "inbox" => 1.85,
                    "attentive" => 1.48,
                    _ => 1.65,
                };
                ui.cv
                    .fill_ellipse(eye, r, (r + 0.35 + pulse * 0.32) * open.max(0.25), ink);
                if mood == "inbox" && open > 0.6 {
                    ui.cv.fill_circle(
                        pt(x + 0.55, y - 0.65),
                        0.56,
                        if th.is_neon() {
                            rgb(0x091022)
                        } else {
                            rgb(0xf5f6ff)
                        },
                    );
                }
            }
            "focused" | "locked-in" | "reading" | "calculating" | "working" => {
                let h = (if mood == "reading" { 2.3 } else { 3.2 } * open).max(0.95);
                ui.cv
                    .fill_rrect(rect(x - 1.48, y - h * 0.5, 2.96, h), 0.82, ink);
                if mood == "locked-in" || (side > 0. && mood == "calculating") {
                    ui.cv.line(
                        pt(x - side * 1.4, y - 2.3),
                        pt(x + side * 1.35, y - 3.1),
                        ink,
                        &Stroke::round(0.88),
                    );
                }
            }
            "brr" | "toasty" | "concerned" => {
                ui.cv.fill_ellipse(eye, 1.22, 1.54 * open.max(0.28), ink);
                ui.cv.line(
                    pt(x - side * 1.35, y - 2.95),
                    pt(x + side * 1.28, y - 2.12),
                    ink,
                    &Stroke::round(0.86),
                );
            }
            "confused" => {
                let lift = if side < 0. { pulse } else { 0. };
                ui.cv
                    .fill_ellipse(eye, 1.3, (1.25 + lift * 0.63) * open.max(0.24), ink);
                ui.cv.line(
                    pt(x - 1.3, y - 2.2 - lift * 1.35),
                    pt(x + 1.35, y - 2.6 - lift),
                    ink,
                    &Stroke::round(0.9),
                );
            }
            "scan" => ui
                .cv
                .fill_ellipse(eye, 1.42, (1.76 + side * yaw) * open.max(0.25), ink),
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
            "listen" => ui
                .cv
                .fill_circle(eye, 1.53 + 0.78 * speech.unwrap_or(0.5), ink),
            "flash" | "alert" => ui.cv.fill_circle(eye, 1.95, ink),
            "surprised" | "curious" => ui.cv.fill_circle(eye, 1.25 + 0.22 * pulse, ink),
            _ if smile || mood == "wink" && side > 0. => {
                ui.cv
                    .arc(pt(x, y + 0.8), 1.65, 290., 140., ink, &Stroke::round(1.45));
            }
            _ => {
                let w = 3.3 * angle.cos().max(0.18);
                let h = (if matches!(mood, "tired" | "low") {
                    2.1
                } else {
                    4.2
                } * open)
                    .max(0.99);
                let h = h * (1. - side * yaw * 0.14 * strength);
                ui.cv.fill_rrect(
                    rect(x - w / 2., y - h / 2., w, h),
                    w.min(h) * if cyber { 0.22 } else { 0.5 },
                    ink,
                );
            }
        }
    }
    let mouth = pt(c.x, c.y + 3.35);
    match mood {
        "confused" => ui.cv.line(
            pt(mouth.x - 1.1, mouth.y + 0.35),
            pt(mouth.x + 1., mouth.y - 0.1),
            ink,
            &Stroke::round(0.84),
        ),
        "brr" => ui.cv.stroke_path(
            "M-1.65 0 L-.8 -.7 L0 0 L.85 -.7 L1.65 0",
            mouth,
            1.,
            ink,
            &Stroke::round(0.85),
        ),
        "inbox" | "toasty" | "raincoat" => ui.cv.fill_circle(mouth, 0.85, ink),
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
        "talk" => ui.cv.fill_ellipse(
            mouth,
            1.44,
            0.42 + speech.unwrap_or_else(|| (t * 12.).sin().abs()),
            ink,
        ),
        _ if playing && mood == "idle" && beat > 0.24 => {
            ui.cv.fill_ellipse(mouth, 1.36, 0.45 + beat, ink)
        }
        _ if smile
            || matches!(
                mood,
                "wink"
                    | "love"
                    | "proud"
                    | "content"
                    | "attentive"
                    | "cozy"
                    | "ready"
                    | "sleuth"
                    | "peaceful"
            ) =>
        {
            ui.cv.arc(
                pt(c.x, c.y + 2.5),
                1.35,
                112.,
                136.,
                ink,
                &Stroke::round(0.82),
            )
        }
        _ => {}
    }
    if !motion || e == 0. {
        return;
    }
    match mood {
        "curious" | "confused" | "alert" => {
            // Leave the right side clear for a cap brim or Santa pom-pom.
            let p = pt(c.x - 11.2, c.y - 5. - 2.1 * pulse);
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
            // Keep the warning on the face, away from adjacent status text.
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
            let count = if th.quiet || strength < 0.72 { 1 } else { 2 };
            for i in 0..count {
                let phase = (u * 1.25 - i as f32 * 0.08).clamp(0., 1.);
                let size = envelope(phase);
                if size < 0.01 {
                    continue;
                }
                let side = if i % 2 == 0 { -1. } else { 1. };
                let p = pt(c.x + side * (9.75 + 2.75 * phase), c.y - 3. - phase * 6.);
                let color = if mood == "love" { warm } else { th.accent };
                ui.cv
                    .fill_path(shape, p, 0.63 * size, color.a(size * strength));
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
