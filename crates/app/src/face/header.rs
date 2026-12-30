//! The header borrows the visible page's snapshot after draw. The short
//! entrance is the only new motion. Audio uses the meter the page already read.
use super::*;
use pixo_kit::{page::FaceSignal, pages::*};
use pixo_ui::Point;

#[derive(Copy, Clone, PartialEq, Eq, Debug)]
pub(crate) struct Scene {
    pub page: usize,
    pub signal: FaceSignal,
}

impl Scene {
    fn pose(self) -> &'static str {
        use FaceSignal::*;
        match (self.page, self.signal) {
            (WEATHER, Chilly) => "brr",
            (WEATHER, Storm) => "concerned",
            (WEATHER, Rain) => "raincoat",
            (WEATHER, Overcast) => "cozy",
            (WEATHER, Moon) | (SALAT, _) => "peaceful",
            (WEATHER, Hot) | (HARDWARE, Warm) => "toasty",
            (WEATHER, Sun) | (HARDWARE, Comfortable) => "content",
            (HARDWARE, Strained) => "concerned",
            (FLOW, Unread) => "inbox",
            (GAMING, Playing) => "locked-in",
            (AUDIO, Playing) => "content",
            (CALLS | PHONE, Linked) => "ready",
            (_, Busy) => "working",
            (HOME | MUSIC, _) => "idle",
            (SEARCH | WEATHER, _) => "sleuth",
            (FLOW | CALLS | PHONE, _) => "attentive",
            (SETTINGS | TOOLS | HARDWARE, _) => "focused",
            (TERMINAL | AI_USAGE | CONVERTER, _) => "calculating",
            (CLIPBOARD | DESKS, _) => "reading",
            (CLEANUP | COLORS, _) => "content",
            (DOWNLOADS | TOOLBOX, _) => "ready",
            (GAMING, _) => "focused",
            (AUDIO, _) => "attentive",
            _ => "idle",
        }
    }
}

impl Reactions {
    pub(crate) fn header(
        &mut self,
        ui: &mut Ui,
        th: &Theme,
        slot: Rect,
        playing: bool,
        level: f32,
        hat: &str,
        scene: Option<Scene>,
    ) {
        let time = ui.st.time;
        if self.scene != scene {
            self.scene = scene;
            self.entered = Stamp(time);
        }
        render(ui, th, slot, playing, level, hat, self, None, scene);
    }

    pub(super) fn page_pose(
        &self,
        ui: &mut Ui,
        scene: Scene,
        reduced: bool,
    ) -> (&'static str, f32) {
        let elapsed = ui.st.time - self.entered.0;
        // The first half of a swipe is owned by the directional glance.
        let t = ((elapsed - 0.36) / 0.62).clamp(0., 1.) as f32;
        let pose = scene.pose();
        if reduced || t >= 1. || pose == "idle" || self.profile.frequency == 0 {
            return (pose, 1.);
        }
        if elapsed < 0.36 {
            ui.wake_in(0.36 - elapsed);
        } else {
            ui.animate();
        }
        (pose, t)
    }
}

// All coordinates are relative to the little head. Keep the hat and hands
// clear and leave a gap before the title, even with the narrowest font.
pub(super) fn detail(ui: &mut Ui, th: &Theme, c: Point, scene: Scene, movement: f32) {
    use FaceSignal::*;
    let at = |x, y| pt(c.x + x, c.y + y);
    let ice = rgb(0x88dcff);
    let gold = rgb(0xffc65b);
    let sky = rgb(0xc8e4fc);
    let thin = Stroke::round(1.);
    let lift = 0.95 * movement;
    match (scene.page, scene.signal) {
        (WEATHER, Chilly | Overcast | Rain | Storm) => {
            let coat = match scene.signal {
                Rain | Storm => gold,
                Chilly => ice,
                _ => rgb(0xad9af8),
            };
            // Rolled collar, seam and scarf tail.
            ui.cv
                .stroke_path("M-7 4.5 Q0 8 7 4.5", c, 1., coat, &Stroke::round(2.8));
            ui.cv.stroke_path(
                "M-7 4 Q0 7.5 7 4",
                c,
                1.,
                coat.mix(rgb(0xffffff), 0.64),
                &Stroke::round(0.8),
            );
            if scene.signal == Chilly {
                ui.cv
                    .line(at(-4., 6.), at(-6. - lift, 7.4), coat, &Stroke::round(2.4));
                for side in [-1., 1.] {
                    ui.cv
                        .fill_ellipse(at(5.6 * side, 2.9), 1.55, 0.86, rgb(0xff7296));
                }
            } else {
                let y = -5. - lift;
                ui.cv.fill_circle(at(-10., y - 1.), 1.9, sky);
                ui.cv
                    .fill_rrect(rect(c.x - 13., c.y + y - 1., 6.4, 2.5), 1.25, sky);
                if scene.signal == Storm {
                    ui.cv.fill_path(
                        "M-1 0 L1 0 L0 1.7 L1.4 1.7 L-1 4 L-.3 2 L-2 2 Z",
                        at(-10., y + 1.),
                        1.,
                        gold,
                    );
                } else if scene.signal == Rain {
                    for x in [-11., -9.] {
                        ui.cv
                            .line(at(x, y + 2.4), at(x - 0.5, y + 3.65), ice, &thin);
                    }
                }
            }
        }
        (WEATHER, Sun | Hot) => {
            let sun = at(-10., -5. - lift);
            ui.cv.fill_circle(sun, 1.85, gold);
            for (x, y) in [(1., 0.), (-1., 0.), (0., 1.), (0., -1.)] {
                ui.cv.line(
                    pt(sun.x + x * 2.8, sun.y + y * 2.8),
                    pt(sun.x + x * 3.3, sun.y + y * 3.3),
                    gold,
                    &thin,
                );
            }
        }
        (WEATHER, Moon) | (SALAT, _) => {
            ui.cv.fill_path(
                "M1 -3 C-1 0 0 2 3 2 C-2 5 -5 -2 1 -3 Z",
                at(-10., -5. - lift),
                1.,
                gold,
            );
        }
        (HARDWARE, Warm | Strained) => {
            ui.cv
                .fill_path("M0 -2 Q-3 2 0 2 Q3 2 0 -2 Z", at(9., -2. - lift), 1.13, ice);
        }
        (FLOW, Unread) => {
            ui.cv.fill_path(
                "M-3 -2 L3 -2 L3 2 L0 2 L-2 4 L-2 2 L-3 2 Z",
                at(9., -4. - lift),
                1.,
                th.accent,
            );
            for x in [8., 10.] {
                ui.cv.fill_circle(at(x, -4. - lift), 0.65, th.ink);
            }
        }
        (SEARCH, _) => {
            let p = at(-6., 1. - lift);
            ui.cv
                .stroke_circle(p, 3.25, th.accent, &Stroke::round(1.25));
            ui.cv.line(
                at(-8.4, 3.4 - lift),
                at(-11., 6. - lift),
                th.accent,
                &Stroke::round(1.85),
            );
        }
        (COLORS, _) => {
            for (x, tint) in [(-4., 0xff7786), (0., 0xffc264), (4., 0x58dcbc)] {
                ui.cv
                    .fill_circle(at(x, 5. - x.abs() * 0.17), 1.25, rgb(tint));
            }
        }
        (CALLS | PHONE, Linked) => ui.cv.fill_circle(at(9., -4. - lift), 1.95, rgb(0x54e8aa)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_header_settles_and_reduced_motion_is_stationary() {
        pixo_ui::win::init_com();
        let gfx = pixo_ui::Gfx::new(true).unwrap();
        let surface = gfx.offscreen(128, 96, 1.).unwrap();
        let th = Theme::for_key("mono", 12);
        let render = |signal, time, reduced| {
            let mut state = pixo_ui::UiState::default();
            state.reduce_motion = reduced;
            let mut input = pixo_ui::Input::default();
            let scene = Some(Scene {
                page: WEATHER,
                signal,
            });
            let mut face = Reactions {
                scene,
                entered: Stamp(0.),
                ..Default::default()
            };
            let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, time);
            ui.push_zoom(3., pt(64., 48.));
            face.header(
                &mut ui,
                &th,
                rect(43., 36., 42., 24.),
                false,
                0.,
                "none",
                scene,
            );
            ui.pop();
            surface.end(&gfx, ui.end()).unwrap();
            (surface.pixels(&gfx).unwrap(), state.animating)
        };
        use FaceSignal::*;
        let (clouds, moving) = render(Overcast, 1.5, false);
        assert!(!moving);
        for signal in [Rain, Chilly, Sun, Hot, Moon, Storm] {
            assert_ne!(clouds, render(signal, 1.5, false).0);
            assert_eq!(render(signal, 0.52, true), render(signal, 0.74, true));
        }
    }

    #[test]
    fn readings_select_distinct_reactions() {
        use FaceSignal::*;
        let pose = |page, signal| Scene { page, signal }.pose();
        for page in 0..COUNT {
            if !matches!(page, HOME | MUSIC) {
                assert_ne!(pose(page, Quiet), "idle");
            }
        }
        for (page, signals) in [
            (
                WEATHER,
                &[Chilly, Rain, Overcast, Storm, Sun, Moon, Hot][..],
            ),
            (HARDWARE, &[Comfortable, Warm, Strained]),
            (FLOW, &[Unread]),
            (GAMING, &[Playing]),
        ] {
            for signal in signals {
                assert_ne!(pose(page, *signal), pose(page, Quiet));
            }
        }
    }
}
