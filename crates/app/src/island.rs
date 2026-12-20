//! Alternate resting silhouettes. The enclosing rectangle remains the pointer target.
use crate::shape::{Bend, Mode, Target};
use pixo_kit::Theme;
use pixo_ui::{pt, rect, stop, Color, Paint, Rect, Stroke, Ui};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Classic,
    Horizon,
    Mercury,
    Eclipse,
}
impl Style {
    pub fn of(key: &str, mode: Mode) -> Self {
        if !matches!(mode, Mode::Slim | Mode::Media | Mode::Idle) {
            return Self::Classic;
        }
        match key {
            "horizon" => Self::Horizon,
            "mercury" => Self::Mercury,
            "eclipse" => Self::Eclipse,
            _ => Self::Classic,
        }
    }
    pub fn footprint(self, mode: Mode, b: &Bend, normal: Target) -> Target {
        let (mut w, mut h): (f32, f32) = match (self, mode) {
            (Self::Horizon, Mode::Slim) => (96., 8.),
            (Self::Horizon, Mode::Media) => (204., 38.),
            (Self::Horizon, Mode::Idle) => (120., 28.),
            (Self::Mercury, Mode::Slim) => (32., 12.),
            (Self::Mercury, Mode::Idle) => (54., 35.),
            (Self::Mercury, Mode::Media) => (134., 48.),
            (Self::Eclipse, Mode::Slim) => (30., 10.),
            (Self::Eclipse, Mode::Idle) => (52., 23.),
            (Self::Eclipse, Mode::Media) => (92., 44.),
            _ => return normal,
        };
        if mode == Mode::Idle && b.parts_w > 0. {
            w = b.parts_w.max(w);
            h = h.max(28_f32);
        }
        if b.peek {
            w += 8.;
            h += 3.;
        }
        Target {
            w,
            h,
            r: (h / 2.).min(22.),
        }
    }

    pub fn draw(
        self,
        ui: &mut Ui,
        th: &Theme,
        b: Rect,
        mode: Mode,
        accent: Color,
        level: f32,
        active: bool,
    ) {
        let slim = mode == Mode::Slim;
        let media = mode == Mode::Media;
        let energy = if active {
            level.clamp(0., 1.).sqrt()
        } else {
            0.
        };
        let time = if ui.st.reduce_motion {
            0.
        } else {
            ui.st.time as f32
        };
        let cx = b.cx();
        let cy = b.cy();
        let h = b.h;
        let x = b.x;
        let y = b.y;
        let edge = Stroke::round(1.);
        if active {
            ui.wake_in(1. / 30.);
        }
        match self {
            Self::Classic => {}
            Self::Horizon => {
                let veil = Paint::vertical(&[
                    stop(0., th.top),
                    stop(0.66, th.top.a(0.92)),
                    stop(1., th.top.a(0.)),
                ]);
                ui.cv.fill_rrect4(b, [0., 0., h * 0.42, h * 0.42], veil);
                if !media {
                    let light = Paint::horizontal(&[
                        stop(0., accent.a(0.18)),
                        stop(0.5, accent),
                        stop(1., accent.a(0.18)),
                    ]);
                    ui.cv.fill_rect(rect(x, y, b.w, 1.5), light);
                    return;
                }
                let mut last = pt(x, y + 1.);
                for i in 1..=48 {
                    let f = i as f32 / 48.;
                    let envelope = (std::f32::consts::PI * f).sin().max(0.);
                    let amp = if media {
                        energy * (0.5 + 0.5 * (time * 6. + f * 32.).sin()) * 6.
                    } else {
                        0.
                    };
                    let next = pt(x + b.w * f, y + 1. + amp * envelope);
                    ui.cv
                        .line(last, next, accent.a(0.26 * envelope), &Stroke::round(4.));
                    ui.cv
                        .line(last, next, accent.a(0.35 + 0.65 * envelope), &edge);
                    last = next;
                }
                if media {
                    for side in [-1., 1.] {
                        let x = cx + side * (b.w * 0.5 - 23.);
                        ui.cv
                            .line(pt(x, y + 1.), pt(x, cy - 9.), accent.a(0.68), &edge);
                    }
                }
            }
            Self::Mercury => {
                let radius = h * if media { 0.425 } else { 0.5 };
                let width = if media || slim {
                    radius * 2.
                } else {
                    (b.w - 18.).max(2. * radius)
                };
                let center = rect(cx - width / 2., cy - radius, width, 2. * radius);
                if media {
                    let left = x + 23.;
                    let right = b.right() - 26.;
                    ui.cv
                        .fill_rrect(rect(left, cy - 3., right - left, 6.), 3., th.top);
                    for (at, r) in [(left, 12.), (right, 15.)] {
                        ui.cv.fill_circle(pt(at, cy), r, th.top);
                        ui.cv.arc(pt(at, cy), r, 25., 130., accent.a(0.65), &edge);
                    }
                }
                let neck = Paint::vertical(&[stop(0., th.top), stop(1., th.top.a(0.92))]);
                ui.cv.fill_rrect4(
                    rect(cx - width * 0.39, y, width * 0.78, h / 2.),
                    [0., 0., 6., 6.],
                    neck,
                );
                ui.cv.fill_rrect(center, radius, &th.body);
                ui.cv.arc(
                    pt(cx, cy),
                    radius - 1.,
                    52.,
                    76.,
                    accent.a(0.62 + 0.34 * energy),
                    &edge,
                );
            }
            Self::Eclipse => {
                let radius = (h - 2.).max(2.);
                let center = pt(cx, y);
                if b.w > 100. {
                    ui.cv.fill_rrect4(b, [0., 0., h * 0.55, h * 0.55], &th.body);
                }
                ui.cv.fill_circle(center, radius, th.top);
                ui.cv
                    .arc(center, radius, 0., 180., accent, &Stroke::round(1.4));
                if !slim {
                    ui.cv
                        .arc(center, radius - 3., 0., 180., accent.a(0.19), &edge);
                }
                if media {
                    for i in 0..25 {
                        let a = (i as f32 + 0.5) * std::f32::consts::PI / 25.;
                        let len = 1. + energy * (1. + (a * 11. + time * 5.).sin()) * 2.;
                        let point = |r: f32| pt(cx + a.cos() * r, y + a.sin() * r);
                        ui.cv.line(
                            point(radius - 4.),
                            point(radius - 4. - len),
                            accent.a(0.75),
                            &edge,
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn styles_keep_alerts_and_open_pages_intact() {
    let base = Target {
        w: 440.,
        h: 272.,
        r: 30.,
    };
    for key in ["classic", "horizon", "mercury", "eclipse", "unknown"] {
        for mode in [
            Mode::Expanded,
            Mode::Activity,
            Mode::Drop,
            Mode::Game,
            Mode::Osd,
        ] {
            assert_eq!(
                Style::of(key, mode).footprint(mode, &Bend::default(), base),
                base
            );
        }
    }
}
