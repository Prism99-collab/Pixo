//! Alerts share one content-sized layout. The outer shell retains the selected style.
use super::{alert_face_offset, LocalTime, Notice, View};
use crate::device_feedback::Action;
use crate::shape::NOTICE;
use pixo_ui::{id, rect, size, Cursor, Fit, Gfx, Rect, Size, TextStyle, Ui};

const MAX_WIDTH: f32 = 284.;
const ICON: f32 = 24.;
const TEXT_START: f32 = 40.;
const RIGHT: f32 = 10.;

impl Notice {
    fn caption(&self, locked: bool, order: &[usize]) -> Option<&'static str> {
        let action = self.action.as_ref().filter(|a| !locked && a.available(order))?;
        Some(pixo_core::loc::tr(match action {
            Action::DownloadIssue(_) => "Review",
            Action::Reply(_) => "Reply",
            Action::Snooze(_) => "Snooze",
            _ => "Open",
        }))
    }
}

struct Layout {
    icon: Rect,
    face: Option<Rect>,
    text: Rect,
    button: Rect,
}

impl Layout {
    fn button_width(caption: Option<&str>, gfx: &Gfx, style: &TextStyle) -> f32 {
        caption.map_or(0., |s| (gfx.measure(s, style, 160.).w.ceil() + 18.).clamp(48., 88.))
    }

    fn fit(text: f32, button: f32, companion: bool, single: bool) -> Size {
        let action = if button > 0. { button + 8. } else { 0. };
        let extra = if companion { 26. } else { 0. };
        let min = if button > 0. { NOTICE.w } else { 146. };
        let width = (TEXT_START + extra + text.ceil() + 4. + action + RIGHT).clamp(min, MAX_WIDTH);
        size(width, if single { 34. } else { NOTICE.h })
    }

    fn new(panel: Rect, face: Option<f32>, width: f32) -> Self {
        let button = rect(panel.right() - RIGHT - width, panel.cy() - 12., width, 24.);
        let start = panel.x + TEXT_START + face.unwrap_or_default();
        let end = button.x - if width > 0. { 8. } else { 0. };
        Self {
            icon: rect(panel.x + 9., panel.cy() - ICON / 2., ICON, ICON),
            face: face.map(|dx| rect(panel.x + 4. + dx, panel.cy() - 14., 34., 28.)),
            text: rect(start, panel.cy() - 16., (end - start).max(0.), 32.),
            button,
        }
    }
}

impl View {
    // Measure after the source has supplied the sender icon and action, before advancing
    // the springs. This also covers replacing a visible notice without changing modes.
    pub(super) fn fit_notice(&mut self, g: &Gfx) {
        let Some(n) = &self.notice else { return };
        let th = &self.th;
        let caption = n.caption(self.settings.locked, &self.order);
        let width = Layout::button_width(caption, g, &th.text(11.).semibold());
        let title = g.measure(&n.title, &th.title(12.), MAX_WIDTH).w;
        let sub = g.measure(&n.sub, &th.text_dim(11.), MAX_WIDTH).w;
        let next = Layout::fit(
            title.max(sub),
            width,
            n.companion && self.settings.closed_face(),
            n.sub.is_empty(),
        );
        if next != self.sizes.activity {
            self.sizes.activity = next;
            self.retarget();
        }
    }

    pub(super) fn draw_notice(&mut self, ui: &mut Ui, body: Rect, now: &LocalTime) {
        let Some(n) = &mut self.notice else { return };
        let th = &self.th;
        let target = self.sizes.activity;
        let face = if self.settings.closed_face() && self.shown {
            alert_face_offset(&n.glyph, n.app_icon.is_some(), n.companion, target.w)
        } else {
            None
        };
        let caption = n.caption(self.settings.locked, &self.order);
        let button_style = th.text(11.).semibold();
        let width = Layout::button_width(caption, ui.cv.g, &button_style);
        let revealing = body.h < target.h || body.w < target.w;
        if revealing {
            // Keep the row steady as the shell unfolds. Never squeeze text onto a 2 px line.
            let reveal = ((body.h - 19.) / (target.h - 21.))
                .min((body.w / target.w - 0.62) / 0.34)
                .clamp(0., 1.);
            if reveal <= 0. {
                return;
            }
            let radius = self.shape.r.value.min(body.h * 0.5).min(body.w * 0.5);
            ui.push_clip_rrect(body, radius);
            ui.push_alpha(reveal);
        }
        let panel = body.place(target.w, target.h, 0.5, 0.5);
        let layout = Layout::new(panel, face, width);
        if let Some(image) = &n.app_icon {
            ui.cv.image(image, layout.icon, 6., 1., Fit::Contain);
        } else if face != Some(0.) {
            let glyph = if n.glyph.is_empty() { "\u{EA8F}" } else { &n.glyph };
            ui.cv.fill_rrect(layout.icon, 8., th.accent.a(0.12));
            ui.cv
                .text(glyph, layout.icon, &TextStyle::icon(14., th.accent).center().middle());
        }
        if let Some(slot) = layout.face {
            let hat = crate::outfit::current(&self.settings.face_outfit, now.month, now.day);
            crate::face::draw(ui, th, slot, false, 0., hat, &self.face);
        }
        if let Some(caption) = caption {
            // A replacement between press and release can't inherit the click.
            let hit = ui.interact(id("alert.action") ^ n.until.to_bits(), body);
            if hit.hovered {
                ui.cursor(Cursor::Hand);
            }
            if hit.clicked {
                n.clicked = true;
            }
            let hover = ui.feedback(id("alert.action.hover"), &hit, 0.78);
            ui.cv.fill_rrect(layout.button, 10., th.accent.a(0.13 + 0.13 * hover));
            ui.cv
                .text(caption, layout.button, &button_style.center().middle().trim());
        }
        let label = layout.text;
        let title = if n.sub.is_empty() { label } else { label.with_h(16.) };
        ui.cv.text(&n.title, title, &th.title(12.).middle().trim());
        if !n.sub.is_empty() {
            ui.cv.text(
                &n.sub,
                rect(label.x, label.cy(), label.w, 16.),
                &th.text_dim(11.).middle().trim(),
            );
        }
        if revealing {
            ui.pop();
            ui.pop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device_feedback::Action;
    use crate::shape::{Mode, WINDOW};

    use pixo_core::settings::Settings;
    use pixo_ui::{pt, Gfx, Input, UiState};

    fn line_view(length: f64, thickness: f64) -> View {
        let mut s = Settings::default();
        s.closed_style = "line".into();
        s.notch_width = 24.;
        s.notch_height = 22.;
        s.line_length = length;
        s.line_thickness = thickness;
        View::new(s)
    }

    #[test]
    fn compact_alerts_follow_content_across_modes() {
        pixo_ui::win::init_com();
        let gfx = Gfx::new(true).unwrap();
        let surface = gfx.offscreen(1120, 576, 2.).unwrap();
        let mut input = Input::default();
        let mut state = UiState::default();
        let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, 0.);
        ui.st.reduce_motion = true;
        ui.cv.fill_rect(rect(0., 0., 560., 288.), pixo_ui::rgb(0x212837));
        for (i, style) in ["notch", "capsule", "line"].into_iter().enumerate() {
            let mut view = View::new(Settings {
                closed_style: style.into(),
                theme: ["mono", "abyss", "g6"][i].into(),
                notch_width: 512.,
                notch_height: 96.,
                ..Default::default()
            });
            view.set_mode(Mode::Activity);
            view.notice = Some(Notice {
                app_icon: None,
                companion: false,
                glyph: "\u{E8C8}".into(),
                title: "Copied".into(),
                sub: "Image".into(),
                until: 10.,
                toast: None,
                action: Some(Action::Page(pixo_kit::pages::CLIPBOARD)),
                clicked: false,
            });
            ui.push_offset(-156., i as f32 * 56.);
            view.draw(&mut ui, WINDOW);
            assert_eq!(view.sizes.activity, NOTICE);
            assert_eq!(view.body(WINDOW.w).w, NOTICE.w);
            ui.pop();
            ui.push_offset(106., i as f32 * 56.);
            let notice = view.notice.as_mut().unwrap();
            notice.glyph = "\u{E8BD}".into();
            notice.title = "Maya".into();
            notice.sub = "Are we still meeting at the café after work?".into();
            notice.action = Some(Action::Reply("test".into()));
            view.draw(&mut ui, WINDOW);
            assert_eq!(view.sizes.activity, size(MAX_WIDTH, NOTICE.h));
            ui.pop();
            view.notice.as_mut().unwrap().sub.clear();
            view.fit_notice(&gfx);
            assert_eq!(view.sizes.activity.h, 34.);
        }
        for (i, (w, h, progress)) in [
            (24., 2., None),
            (288., 6., None),
            (512., 2., Some(0.42)),
            (512., 16., Some(0.67)),
        ]
        .into_iter()
        .enumerate()
        {
            let mut view = line_view(w, h);
            view.th = pixo_kit::Theme::for_key(["mono", "g6", "neon", "abyss"][i], 12);
            view.line_progress = progress.map(|f| (f, 1.));
            ui.push_offset(0., 170. + i as f32 * 26.);
            view.draw(&mut ui, WINDOW);
            ui.pop();
            let resting = view.body_target(WINDOW.w);
            view.bend.peek = true;
            view.retarget();
            let hover = view.body_target(WINDOW.w);
            assert!(hover.w > resting.w && hover.w <= resting.w + 10.);
            assert_eq!(hover.h, resting.h + 1.5);
        }
        surface.end(&gfx, ui.end()).unwrap();
        if let Some(path) = std::env::var_os("PIXO_NOTICE_PREVIEW") {
            surface.save_png(&gfx, std::path::Path::new(&path)).unwrap();
        }
    }

    #[test]
    fn line_alert_recovers_exact_resting_dimensions() {
        for (width, height) in [(24., 2.), (512., 16.)] {
            let mut view = line_view(width, height);
            assert_eq!(view.mode, Mode::Slim);
            let before = view.body_target(WINDOW.w);
            view.set_mode(Mode::Activity);
            let banner = view.body_target(WINDOW.w);
            assert_eq!((banner.w, banner.h), (NOTICE.w, NOTICE.h));
            view.bend.peek = true;
            view.retarget();
            assert_eq!(view.body_target(WINDOW.w), banner);
            view.bend.peek = false;
            for _ in 0..6 {
                view.shape.step(1. / 60.);
            }
            assert!(view.shape.h.value >= 36. && view.shape.w.value > 160.);
            view.set_mode(Mode::Slim);
            for _ in 0..60 {
                view.shape.step(1. / 60.);
            }
            assert_eq!(view.body(WINDOW.w), before);
        }
    }

    #[test]
    fn long_action_leaves_room_for_sender_and_two_lines() {
        let body = rect(0., 0., MAX_WIDTH, NOTICE.h);
        let layout = Layout::new(body, Some(26.), 88.);
        assert!(layout.icon.right() <= layout.text.x);
        assert!(layout.text.w >= 110. && layout.text.h >= 32.);
        assert!(layout.text.right() + 8. <= layout.button.x);
        assert!(layout.button.right() <= body.right() - RIGHT);
        assert!(Layout::new(body, None, 0.).text.w >= 230.);
    }

    #[test]
    fn line_alert_open_and_reply_use_the_visible_banner_only() {
        pixo_ui::win::init_com();
        let gfx = Gfx::new(true).unwrap();
        let surface = gfx.offscreen(560, 88, 1.).unwrap();
        let mut st = UiState::default();
        let mut input = Input::default();
        let mut view = line_view(24., 2.);
        view.set_mode(Mode::Activity);

        let mut time = 0.;
        input.mouse_in = true;
        for reply in [false, true] {
            view.notice = Some(Notice {
                app_icon: None,
                companion: reply,
                glyph: if reply { "\u{E716}" } else { "\u{E8C8}" }.into(),
                title: if reply { "Maya · Discord" } else { "Copied" }.into(),
                sub: if reply { "See you at 6?" } else { "Image" }.into(),
                until: if reply { 11. } else { 10. },
                toast: None,
                action: Some(if reply {
                    Action::Reply("test".into())
                } else {
                    Action::Page(pixo_kit::pages::CLIPBOARD)
                }),
                clicked: false,
            });
            view.fit_notice(&gfx);
            let body = view.body_target(WINDOW.w);
            for x in [body.x - 1., body.right() - 36.] {
                input.mouse = pt(x, body.cy());
                for i in 0..3 {
                    input.pressed[0] = i == 1;
                    input.down[0] = i == 1;
                    input.released[0] = i == 2;
                    time += 0.02;
                    let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut st, time);
                    ui.st.reduce_motion = true;
                    view.draw(&mut ui, pixo_ui::size(560., 88.));
                    surface.end(&gfx, ui.end()).unwrap();
                    assert_eq!(view.notice.as_ref().unwrap().clicked, x > body.x && i == 2);
                    input.end_frame();
                }
            }
        }
    }
}
