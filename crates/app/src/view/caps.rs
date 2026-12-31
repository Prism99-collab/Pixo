//! A short key-state cue. No message history, interactive target or alert sound.
use super::{ClosedStyle, Mode, View};
use pixo_kit::Theme;
use pixo_ui::{pt, rect, size, Rect, Size, Stroke, Ui};

#[derive(Clone, Copy)]
pub(crate) struct Cue {
    on: bool,
    start: f64,
    pub(crate) until: f64,
}

impl Cue {
    pub(super) fn size(self, style: ClosedStyle) -> Size {
        if style == ClosedStyle::Line {
            size(94., 26.)
        } else {
            size(106., 28.)
        }
    }

    pub(super) fn draw(self, ui: &mut Ui, th: &Theme, body: Rect) {
        let now = ui.st.time;
        let still = ui.st.reduce_motion || th.quiet;
        let age = (now - self.start).max(0.) as f32;
        let left = (self.until - now).max(0.) as f32;
        let fade = ((self.until - self.start) as f32 * 0.20).min(0.105);
        let alpha = if still {
            1.
        } else {
            (left / fade).clamp(0., 1.)
        };
        let reveal = ((body.h - 16.) / 8.)
            .min((body.w - 67.) / 15.)
            .clamp(0., 1.);
        if !still {
            if age < 0.2 || left < fade {
                ui.animate();
            } else {
                // The shell can sleep for the entire hold.
                ui.wake_in((left - fade) as f64);
            }
        }
        if reveal * alpha < 0.01 {
            return;
        }

        // A custom Caps key silhouette keeps the arrow and underline consistent
        // across fonts. The arrow lifts as it fills, then settles over its bar.
        let phase = if still { 1. } else { (age / 0.20).min(1.) };
        let lift = (phase * std::f32::consts::PI).sin() * if self.on { -2.0 } else { 1.25 };
        let ink = if self.on {
            th.accent.mix(th.ink, 0.42)
        } else {
            th.dim.mix(th.ink, 0.28)
        };
        let x = body.cx() - 34.;
        let y = body.cy();
        let arrow = "M1,6 L7,0 L13,6 L10,6 L10,10 L4,10 L4,6 Z";
        let origin = pt(x, y - 6.5 + lift);
        ui.push_alpha(reveal * alpha);
        if self.on {
            ui.cv.fill_path(arrow, origin, 1., ink);
        } else {
            ui.cv
                .stroke_path(arrow, origin, 1., ink, &Stroke::round(1.25));
        }
        ui.cv.fill_rrect(rect(x + 3.5, y + 5.5, 7., 1.6), 0.8, ink);
        ui.cv.text(
            "Caps",
            rect(x + 18., y - 9., 30., 18.),
            &th.text(11.).semibold().middle().center().trim(),
        );
        ui.cv.text(
            if self.on { "On" } else { "Off" },
            rect(x + 48., y - 9., 22., 18.),
            &th.title(11.).color(ink).middle().center().trim(),
        );
        ui.pop();
    }
}

impl View {
    pub(crate) fn can_show_caps(&self) -> bool {
        self.settings.system_alerts
            && !self.settings.locked
            && self.shown
            && !self.dodged
            && self.notice.is_none()
            && self.update_sheet.is_none()
            && self.game.is_none()
            && !self.launcher
            && !self.full_chat()
            && matches!(
                self.mode,
                Mode::Idle | Mode::Media | Mode::Slim | Mode::Activity | Mode::Expanded
            )
    }

    pub(crate) fn show_caps(&mut self, on: bool, now: f64) {
        // Even on the shortest notification setting the shell needs time to
        // unfold from a 2 px line before the state can be read.
        let seconds = self.settings.alert_duration(1.05).clamp(0.8, 1.25);
        self.caps = Some(Cue {
            on,
            start: now,
            until: now + seconds,
        });
        if self.mode.is_base() {
            self.set_mode(Mode::Activity);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shape::WINDOW;
    use pixo_core::settings::Settings;
    use pixo_ui::{Gfx, Input, UiState};

    #[test]
    fn caps_fits_all_three_shapes_and_reverses_in_place() {
        pixo_ui::win::init_com();
        let gfx = Gfx::new(true).unwrap();
        let out = gfx.offscreen(660, 540, 1.).unwrap();
        for (style, w, h) in [
            ("line", 24., 2.),
            ("line", 512., 16.),
            ("notch", 150., 26.),
            ("capsule", 110., 44.),
        ] {
            let mut view = View::new(Settings {
                closed_style: style.into(),
                line_length: w,
                line_thickness: h,
                notch_width: w,
                notch_height: h,
                ..Settings::default()
            });
            let mut state = UiState::default();
            let mut input = Input::default();
            assert!(view.caps.is_none() && view.can_show_caps());
            let base = view.mode;
            let before = view.body_target(WINDOW.w);
            for (time, on) in [(1., true), (1.2, false)] {
                view.show_caps(on, time);
                let mut ui = Ui::begin(out.begin(&gfx), &mut input, &mut state, time);
                ui.st.reduce_motion = true;
                view.draw(&mut ui, WINDOW);
                out.end(&gfx, ui.end()).unwrap();
                assert_eq!(view.mode, Mode::Activity);
                assert_eq!(view.caps.unwrap().on, on);
                assert!(view.notice.is_none());
                let body = view.body(WINDOW.w);
                assert_eq!(
                    (body.w, body.h),
                    if style == "line" {
                        (94., 26.)
                    } else {
                        (106., 28.)
                    }
                );
            }
            view.caps = None;
            view.set_mode(base);
            let restored = view.body_target(WINDOW.w);
            assert_eq!((restored.w, restored.h), (before.w, before.h));
        }
    }

    #[test]
    fn caps_previews_preserve_the_shell_including_the_open_header() {
        pixo_ui::win::init_com();
        let gfx = Gfx::new(true).unwrap();
        let out = gfx.offscreen(960, 380, 2.).unwrap();
        let mut state = UiState::default();
        let mut input = Input::default();
        let mut ui = Ui::begin(out.begin(&gfx), &mut input, &mut state, 1.);
        ui.st.reduce_motion = true;
        ui.cv.fill_rect(rect(0., 0., 480., 190.), pixo_ui::rgb(0x273245));
        for (i, style) in ["line", "capsule", "notch"].into_iter().enumerate() {
            let mut view = View::new(Settings {
                closed_style: style.into(),
                theme: ["neon", "original", "mono"][i].into(),
                ..Settings::default()
            });
            for (column, on) in [true, false].into_iter().enumerate() {
                view.show_caps(on, 1.);
                ui.push_offset(150. + column as f32 * 180. - WINDOW.w * 0.5, 4. + i as f32 * 46.);
                view.draw(&mut ui, WINDOW);
                ui.pop();
            }
        }
        let mut view = View::new(Settings::default());
        view.set_mode(Mode::Expanded);
        view.show_caps(true, 1.);
        ui.push_offset(240. - WINDOW.w * 0.5, 144.);
        view.draw(&mut ui, WINDOW);
        ui.pop();
        assert_eq!(view.mode, Mode::Expanded);
        out.end(&gfx, ui.end()).unwrap();
        if let Some(path) = std::env::var_os("PIXO_CAPS_PREVIEW") {
            out.save_png(&gfx, std::path::Path::new(&path)).unwrap();
        }
    }

    #[test]
    fn caps_respects_hidden_and_disabled_states_and_leaves_editors_open() {
        let mut view = View::new(Settings::default());
        view.settings.system_alerts = false;
        assert!(!view.can_show_caps());
        view.settings.system_alerts = true;
        view.shown = false;
        assert!(!view.can_show_caps());
        view.shown = true;
        view.set_mode(Mode::Expanded);
        view.settings.alert_seconds = 0.1;
        view.show_caps(true, 1.);
        assert_eq!(view.mode, Mode::Expanded);
        assert!((1.8..=2.25).contains(&view.caps.unwrap().until));
        view.notice = Some(super::super::Notice {
            app_icon: None,
            companion: false,
            glyph: String::new(),
            title: "Reminder".into(),
            sub: String::new(),
            until: 4.,
            toast: None,
            action: None,
            clicked: false,
        });
        assert!(!view.can_show_caps());
        view.notice = None;
        view.set_mode(Mode::Drop);
        assert!(!view.can_show_caps());
    }
}
