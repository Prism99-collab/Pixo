//! The launcher's greeting is separate from the Search page's two-column overview.
use super::*;
use pixo_kit::fill_shape;
use pixo_ui::{pt, Stroke, TextStyle};

// Keep the input and shortcut stationary as Open chat changes to Send.
// Distinct hit IDs prevent a held click from sending a newly arrived draft.
fn overview_action(ui: &mut Ui, th: &pixo_kit::Theme, r: Rect, send: bool) -> bool {
    use pixo_core::loc::{is_rtl, tr};
    let key = if send { id("chat.go") } else { id("overview.open") };
    let (hit, scale) = pixo_kit::draw_capsule(ui, th, key, r, Tone::Accent);
    let label = tr(if send { "Send" } else { "Open chat" });
    let style = th.text(12.).semibold().color(th.on_accent).center().middle().trim();
    let measured = ui.cv.measure(label, &style, f32::INFINITY).w.ceil().max(1.);
    let width = measured.min(r.w - 32.);
    let style = style.size((12. * width / measured).max(10.));
    let dir = if is_rtl() { -1. } else { 1. };
    let glyph = if send { "\u{E724}" } else if is_rtl() { "\u{E72B}" } else { "\u{E72A}" };
    let nudge = ui.fade(pixo_ui::mix(key, 5), hit.hovered && !hit.held, 0.12);
    ui.push_zoom(scale, r.center());
    ui.cv.text(label, rect(r.cx() - dir * 10. - width * 0.5, r.y, width, r.h), &style);
    let arrow = r.cx() + dir * (width * 0.5 + 4. + 2. * nudge);
    ui.cv.text(glyph, rect(arrow - 8., r.y, 16., r.h), &TextStyle::icon(13., th.on_accent));
    ui.pop();
    hit.clicked
}

fn greeting(hour: u32) -> &'static str {
    match hour {
        0..=4 => "Up late?",
        5..=11 => "Good morning",
        12..=17 => "Good afternoon",
        _ => "Good evening",
    }
}

pub(super) const IDEAS: [(&str, &str); 6] = [
    ("\u{E8A5}", "Summarise a document"),
    ("\u{E774}", "Today's top news"),
    ("\u{E8B7}", "Find a file"),
    ("\u{ECAA}", "Open an app"),
    ("\u{E715}", "Write a short reply email"),
    ("\u{E8F1}", "Explain this simply"),
];

#[derive(Clone, Copy, Debug, PartialEq)]
enum Suggestion {
    File,
    Screen,
    Find,
    Check,
    Ideas,
    Web,
    Draft,
    Explain,
}

impl Suggestion {
    fn label(self) -> (&'static str, &'static str) {
        use Suggestion::*;
        match self {
            File => ("\u{E723}", "Ask about a file"),
            Screen => ("\u{E7F4}", "Explain my screen"),
            Find => IDEAS[2],
            Check => ("\u{E9D9}", "Why is my PC slow?"),
            Ideas => ("\u{E82F}", "Ideas"),
            Web => ("\u{E774}", "Web search"),
            Draft => IDEAS[4],
            Explain => IDEAS[5],
        }
    }
}

fn suggestions(tools: bool, web: bool, attached: bool, hour: u32) -> [Suggestion; 4] {
    use Suggestion::*;
    if attached {
        return [Explain, Draft, File, Screen];
    }
    let first = if tools {
        Find
    } else if web {
        Web
    } else {
        Ideas
    };
    let second = if tools { Check } else { Draft };
    [
        first,
        second,
        if !tools && web && (5..12).contains(&hour) {
            Ideas
        } else {
            File
        },
        Screen,
    ]
}

fn hold_action(elapsed: f64, voice: bool) -> bool {
    voice && elapsed >= 0.48
}

impl ChatPanel {
    pub(super) fn dock_face(&mut self, ui: &mut Ui, cx: &Cx, body: Rect) {
        if cx.current && cx.settings.notch_face && self.face.arriving() {
            let now = pixo_core::time::local_now();
            let hat = crate::outfit::current(&cx.settings.face_outfit, now.month, now.day);
            self.face.arrive(ui, cx.th, body, hat);
        }
    }

    fn start_suggestion(&mut self, ui: &mut Ui, cx: &mut Cx, action: Suggestion) {
        use Suggestion::*;
        self.cancel_resume();
        match action {
            File => self.pick_attachment(cx, attachment::Source::File),
            Screen => {
                self.pick_attachment(cx, attachment::Source::Screen);
                if self.attachment.active() && self.prompt.is_empty() {
                    self.prompt = t(Explain.label().1);
                }
            }
            Ideas => self.toggle(Sheet::Ideas, cx),
            Find => self.prompt = "/find ".into(),
            Check => self.prompt = "Why is my PC slow?".into(),
            Web => self.prompt = "/web ".into(),
            Draft | Explain => self.prompt = t(action.label().1),
        }
        if !self.prompt.is_empty() {
            ui.edit_state(id("chat.prompt")).to_end(&self.prompt);
            ui.set_focus(id("chat.prompt"));
            cx.cmds
                .extend([Cmd::WantKeyboard(true), Cmd::HoldOpen(true)]);
        }
        ui.animate();
    }

    pub(super) fn welcome(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let now = pixo_core::time::local_now();
        let th = cx.th;
        let entered = *self.appeared.get_or_insert(ui.st.time);
        let elapsed = (ui.st.time - entered).max(0.) as f32;
        let reduced = ui.st.reduce_motion || !cx.current || cx.settings.ai_expression == 0
            || cx.settings.face_movement == 0 || cx.settings.face_expression == 0;
        let typing = !self.prompt.is_empty();
        let attached = self.attachment.active();
        let resume = !typing
            && !attached
            && cx.settings.ai_history
            && self.recent_rx.is_none()
            && !self.recent.is_empty();
        let show_actions = !typing && r.h >= 126. && r.w >= 260.;
        let tall = r.h >= 244.;
        let pitch = if tall { 38. } else { 30. };
        let rows = if show_actions {
            2 + usize::from(resume && r.h >= 148.)
        } else {
            0
        };
        let actions_h = pitch * rows as f32;
        let hero = rect(r.x, r.y, r.w, r.h - actions_h);
        let stacked = tall && hero.h >= 145.;
        let target_scale = if stacked {
            ((hero.h - 50.) / 124.).clamp(0.55, 1.12)
        } else {
            (hero.h / 124.).clamp(0.18, 0.89)
        };
        let target_center = if stacked {
            pt(r.cx(), hero.cy() - 23.)
        } else {
            pt(r.x + r.w * 0.21, hero.cy())
        };
        // Animate local coordinates so the face follows the panel as a unit
        // during a page swipe. History can arrive after the first frame.
        let scale = ui.tween(
            id("chat.start.scale"),
            target_scale,
            0.18,
            pixo_ui::Ease::OutCubic,
        );
        let center = pt(
            r.x + ui.tween(
                id("chat.start.x"),
                target_center.x - r.x,
                0.18,
                pixo_ui::Ease::OutCubic,
            ),
            r.y + ui.tween(
                id("chat.start.y"),
                target_center.y - r.y,
                0.18,
                pixo_ui::Ease::OutCubic,
            ),
        );
        let b = rect(
            center.x - 46. * scale,
            center.y - 45. * scale,
            92. * scale,
            90. * scale,
        );
        let hit = ui.interact(id("chat.face"), b);
        let voice = cx.settings.ai_voice && self.wake.is_some() && !attached;
        if hit.hovered {
            ui.cursor(pixo_ui::Cursor::Hand);
            ui.tip(
                &hit,
                b,
                &t(if voice {
                    "Click for ideas · Hold to dictate"
                } else {
                    "Show ideas"
                }),
            );
        }
        if hit.pressed {
            self.dock.face_down = Some(ui.st.time);
        }
        let held = self
            .dock
            .face_down
            .map_or(0., |start| (ui.st.time - start).max(0.));
        if hit.clicked && self.dock.face_down.is_some() && cx.current {
            self.cancel_resume();
            if hold_action(held, voice) {
                self.begin_voice(cx, false);
            } else {
                self.toggle(Sheet::Ideas, cx);
            }
            ui.animate();
        }
        if !hit.held || !hit.hovered {
            self.dock.face_down = None;
        }
        let dictating = hit.held && self.dock.face_down.is_some() && hit.hovered && voice;
        let request = if typing && !attached {
            assistant::request(self.prompt.trim())
        } else {
            Request::Chat
        };
        let (hint, color) = if dictating {
            ("Dictate · Ctrl+M", th.accent)
        } else if attached {
            ("Ask anything", th.accent)
        } else {
            match request {
                Request::Web(_) => ("Search the web", pixo_ui::rgb(0x51c8fa)),
                Request::Chat if !typing => ("What would you like to do?", th.accent),
                Request::Chat => ("Ask Pixo", th.accent),
                _ => ("On this PC", pixo_ui::rgb(0x62d7ad)),
            }
        };
        if cx.settings.notch_face {
            self.face.configure_chat(cx.settings);
            self.face.speech_level(None);
            self.face.interact(ui, &hit);
            self.face.welcome(ui, entered, typing);
            self.face.track_input(
                self.prompt.chars().take(40).count(),
                matches!(request, Request::Web(_)),
            );
        }
        ui.push_zoom(scale, center);
        let hot = ui.feedback(id("chat.face.hover"), &hit, 0.8);
        ui.cv.fill_circle(
            center,
            62.,
            Paint::radial(&[
                pixo_ui::stop(0., color.a(0.19 + hot * 0.08)),
                pixo_ui::stop(1., color.a(0.)),
            ]),
        );
        if !reduced {
            let dt = (ui.st.time - self.orbit_at).clamp(0., 0.08) as f32;
            self.orbit = (self.orbit + dt * if typing { 80. } else { 18. }) % 360.;
            self.orbit_at = ui.st.time;
            ui.wake_in(1. / 30.);
        }
        let angle = self.orbit - 125.;
        let rim = if th.is_neon() {
            th.rim
        } else {
            color.mix(th.ink, 0.28)
        };
        for (a, len, tint) in [
            (angle, 78., color),
            (angle + 118., 42., rim),
            (angle + 210., 28., color),
        ] {
            ui.cv.arc(
                center,
                52.,
                a + 90. - len,
                len,
                tint.a(0.44 + 0.28 * hot),
                &Stroke::round(1.3),
            );
            let (sn, cs) = a.to_radians().sin_cos();
            ui.cv
                .fill_circle(pt(center.x + 52. * cs, center.y + 52. * sn), 2., tint);
        }
        if dictating {
            let progress = (held / 0.48).clamp(0., 1.) as f32;
            ui.cv.arc(
                center,
                57.,
                0.,
                progress * 359.9,
                color,
                &Stroke::round(2.),
            );
            if progress < 1. {
                ui.wake_in(if reduced { 0.48 - held } else { 1. / 30. });
            }
        }
        let hat = crate::outfit::current(&cx.settings.face_outfit, now.month, now.day);
        let size = if reduced {
            1.
        } else {
            1. - (1. - elapsed / 0.32).clamp(0., 1.).powi(3) * 0.25
        };
        ui.push_zoom(3.4 * size, center);
        if cx.settings.notch_face {
            if !reduced {
                self.face.remember_hero(ui, r, center, scale * 3.4 * size);
            }
            crate::face::draw(
                ui,
                th,
                rect(center.x - 55., center.y - 23., 110., 46.),
                false,
                0.,
                hat,
                &self.face,
            );
        } else {
            ui.cv.text(
                "\u{E945}",
                rect(center.x - 10., center.y - 10., 20., 20.),
                &th.icon(15.).center().middle().color(th.accent),
            );
        }
        ui.pop();
        ui.pop();
        let x = if stacked { r.x } else { r.x + 0.4 * r.w };
        let y = if stacked {
            target_center.y + 56. * target_scale
        } else {
            target_center.y - 20.
        };
        if hero.h >= 42. {
            ui.cv.text(
                &t(greeting(now.hour)),
                rect(x, y, r.right() - x, 22.),
                &th.title(if tall { 18. } else { 15. })
                    .middle()
                    .center()
                    .trim(),
            );
            ui.cv.text(
                &t(hint),
                rect(x, y + 22., r.right() - x, 18.),
                &th.text(11.5)
                    .color(if typing {
                        color.mix(th.ink, 0.3)
                    } else {
                        th.dim
                    })
                    .center()
                    .middle()
                    .trim(),
            );
        }
        if !show_actions {
            return;
        }
        let width = (r.w - 8.) * 0.5;
        let choices = suggestions(cx.settings.ai_tools, cx.settings.ai_web, attached, now.hour);
        let mut action = None;
        for (i, choice) in choices.into_iter().enumerate() {
            let cell = rect(
                r.x + (width + 8.) * (i % 2) as f32,
                hero.bottom() + pitch * (i / 2) as f32,
                width,
                pitch - 4.,
            );
            let (glyph, name) = choice.label();
            let tint = pixo_kit::tab_tint(th, i);
            fill_shape(ui, th, cell, 8., th.ink.a(0.055));
            let hit = row_button(ui, th, id("chat.start") + i as u64, cell);
            ui.cv.text(
                glyph,
                rect(cell.x + 3., cell.y, 28., cell.h),
                &TextStyle::icon(13., tint.mix(th.ink, 0.24)),
            );
            ui.cv.text(
                &t(name),
                rect(cell.x + 33., cell.y, cell.w - 38., cell.h),
                &th.text(11.5).middle().trim(),
            );
            if hit.clicked && cx.current {
                action = Some(choice);
            }
        }
        if rows == 3 {
            let area = rect(r.x, hero.bottom() + pitch * 2., r.w, pitch - 3.);
            let hit = row_button(ui, th, id("chat.resume"), area);
            let label = t("Continue chat");
            let style = th.text_dim(11.).middle().trim();
            let w = ui.cv.measure(&label, &style, r.w).w.min(area.w * 0.4) + 8.;
            ui.cv.text(
                "\u{E81C}",
                rect(area.x + 3., area.y, 28., area.h),
                &TextStyle::icon(12., th.dim),
            );
            ui.cv
                .text(&label, rect(area.x + 33., area.y, w, area.h), &style);
            ui.cv.text(
                &self.recent[0].title,
                rect(area.x + 34. + w, area.y, (area.w - w - 60.).max(1.), area.h),
                &th.text(11.5).middle().trim(),
            );
            ui.cv.text(
                "\u{E76C}",
                rect(area.right() - 21., area.y, 18., area.h),
                &TextStyle::icon(11., th.dim),
            );
            if hit.clicked && cx.current && self.resume_rx.is_none() && self.recent_rx.is_none() {
                self.resume();
                ui.animate();
            }
        }
        if let Some(choice) = action {
            self.start_suggestion(ui, cx, choice);
        }
    }

    pub fn overview(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) -> bool {
        self.poll_recent(cx.settings.ai_history);
        let th = cx.th;
        let mut open = false;
        if !cx.settings.ai_chat {
            if capsule(
                ui,
                th,
                id("chat.enable"),
                rect(r.cx() - 85., r.cy() - 16., 170., 32.),
                &t("AI chat settings"),
                Tone::Plain,
            )
            .clicked
            {
                cx.cmds.push(Cmd::OpenPrefs("ai".into()));
            }
            return false;
        }
        let action = rect(r.right() - 106., r.y, 106., 34.);
        let tab = rect(action.x - 40., r.y + 5., 34., 24.);
        let enter = input(
            ui,
            cx,
            "chat.prompt",
            rect(r.x, r.y, tab.x - r.x - 6., 34.),
            &mut self.prompt,
            "Ask anything",
        )
        .1;
        let promote = row_button(ui, th, id("overview.tab"), tab);
        fill_shape(
            ui,
            th,
            tab,
            5.,
            th.ink.a(if promote.hovered { 0.13 } else { 0.065 }),
        );
        ui.cv.text("Tab", tab, &th.text(11.).middle().center());
        ui.tip(&promote, tab, &t("Open full chat without sending"));
        let send = !self.prompt.trim().is_empty();
        let primary = overview_action(ui, th, action, send) || enter;
        if promote.clicked || (primary && !send) {
            if cx.settings.ai_history {
                self.resume();
            }
            open = true;
        } else if primary {
            open = true;
            self.submit_prompt(ui, cx);
        }
        for (i, label) in ["Recent chats", "Ideas"].iter().enumerate() {
            ui.cv.text(
                &t(label),
                rect(r.x + 203. * i as f32, r.y + 39., 180., 22.),
                &th.text_dim(11.).semibold().middle(),
            );
        }
        if cx.settings.ai_history && !self.recent.is_empty() {
            for (i, info) in self.recent.iter().take(2).enumerate() {
                let b = rect(r.x, r.y + 64. + 50. * i as f32, 193., 45.);
                fill_shape(ui, th, b, 8., th.ink.a(0.05));
                if row_button(ui, th, id("overview.recent") + i as u64, b).clicked
                    && self.pending.is_none()
                {
                    self.attachment = Default::default();
                    self.layout = Default::default();
                    self.rich.truncate(0);
                    self.trail_open.clear();
                    self.chat = chat_store::load(&info.id);
                    self.jump_to_reply = true;
                    self.local = None;
                    open = true;
                }
                ui.cv.text(
                    "\u{E8BD}",
                    rect(b.x + 4., b.y, 25., b.h),
                    &TextStyle::icon(14., th.accent),
                );
                ui.cv.text(
                    &info.title,
                    rect(b.x + 31., b.y, 154., b.h),
                    &th.text(12.).middle().trim(),
                );
            }
        } else if capsule(
            ui,
            th,
            id("overview.new"),
            rect(r.x, r.y + 64., 193., 45.),
            &t("Start a conversation"),
            Tone::Plain,
        )
        .clicked
        {
            open = true;
        }
        for (i, &(icon, label)) in IDEAS
            .iter()
            .skip(if cx.settings.ai_tools { 2 } else { 4 })
            .take(2)
            .enumerate()
        {
            let b = rect(r.x + 203., r.y + 64. + 50. * i as f32, 193., 45.);
            if row_button(ui, th, id("overview.idea") + i as u64, b).clicked {
                self.prompt = t(label);
                ui.edit_state(id("chat.prompt")).to_end(&self.prompt);
                open = true;
            }
            ui.cv.text(
                icon,
                rect(b.x, b.y, 26., b.h),
                &TextStyle::icon(14., th.accent),
            );
            ui.cv.text(
                &t(label),
                rect(b.x + 29., b.y, 162., b.h),
                &th.text(12.).middle().trim(),
            );
        }
        open
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn welcome_respects_privacy_and_voice_settings() {
        use Suggestion::*;
        for hour in [0, 8, 13, 23] {
            let limited = suggestions(false, false, false, hour);
            assert!(!limited.iter().any(|c| matches!(c, Find | Check | Web)));
            assert!(suggestions(true, true, false, hour).contains(&Check));
            let file = suggestions(true, true, true, hour);
            assert!(!file.iter().any(|c| matches!(c, Find | Check | Web)));
        }
        assert!(!hold_action(0.47, true));
        assert!(!hold_action(2., false));
        assert!(hold_action(0.48, true));
    }
}

#[test]
fn welcome_actions_stage_the_command_and_do_not_send_it() {
    pixo_ui::win::init_com();
    let gfx = pixo_ui::Gfx::new(true).unwrap();
    let off = gfx.offscreen(400, 160, 1.).unwrap();
    let mut settings = pixo_core::settings::Settings::default();
    settings.ai_tools = true;
    settings.face_sounds = false;
    settings.notch_face = true;
    settings.ai_history = false;
    let th = pixo_kit::Theme::for_key("neon", 12);
    let mut cx = Cx {
        th: &th,
        settings: &mut settings,
        menu: &mut pixo_kit::Menu::default(),
        cmds: &mut Vec::new(),
        current: true,
    };
    for (mouse, expected) in [
        (pt(55., 110.), "/find "),
        (pt(290., 110.), "Why is my PC slow?"),
        (pt(84., 50.), ""),
    ] {
        let mut st = pixo_ui::UiState::default();
        st.reduce_motion = true;
        let mut input = pixo_ui::Input::default();
        let mut panel = ChatPanel::default();
        input.mouse_in = true;
        input.focused = true;
        input.mouse = mouse;
        for frame in 0..3 {
            input.pressed[0] = frame == 1;
            input.down[0] = frame == 1;
            input.released[0] = frame == 2;
            let mut ui = Ui::begin(off.begin(&gfx), &mut input, &mut st, frame as f64 * 0.04);
            panel.welcome(&mut ui, &mut cx, rect(0., 0., 400., 160.));
            off.end(&gfx, ui.end()).unwrap();
            input.end_frame();
        }
        assert_eq!(panel.prompt, expected);
        assert_eq!(panel.dock.sheet == Sheet::Ideas, expected.is_empty());
        assert!(panel.pending.is_none());
    }
}
