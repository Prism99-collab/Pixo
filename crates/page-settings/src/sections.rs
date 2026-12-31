//! In-notch destinations for the tray, Settings header and Calls shortcuts.
use pixo_core::{
    loc::{fmt, t},
    Wake,
};
use pixo_kit::{capsule, fill_shape, switch_row, Cmd, Cx, Tone};
use pixo_ui::{id, rect, EditStyle, Rect, Ui};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(super) enum Section {
    Main,
    Appearance,
    Calls,
    Updates,
}
impl Section {
    pub(super) fn from_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "updates" => Self::Updates,
            "calls" => Self::Calls,
            "appearance" => Self::Appearance,
            _ => Self::Main,
        }
    }
}

fn header(ui: &mut Ui, cx: &Cx, r: Rect, title: &str) -> bool {
    ui.cv.text(
        &t(title),
        rect(r.x + 72., r.y + 2., r.w - 144., 25.),
        &cx.th.title(13.).center().middle().trim(),
    );
    capsule(
        ui,
        cx.th,
        id("section.back"),
        rect(r.x, r.y + 2., 64., 25.),
        &t("Back"),
        Tone::Plain,
    )
    .clicked
}

// Both settings surfaces ask the shell to open the same update sheet.
static REQUEST: AtomicBool = AtomicBool::new(false);
pub fn request_update() { REQUEST.store(true, Ordering::Release); }
pub fn take_update_request() -> bool { REQUEST.swap(false, Ordering::AcqRel) }

#[derive(Default)]
pub(super) struct Updates;
impl Updates {
    pub(super) fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect, _wake: &Wake) -> bool {
        let back = header(ui, cx, r, "Updates");
        let th = cx.th;
        const INSTALLED: &str = env!("CARGO_PKG_VERSION");
        let panel = rect(r.x, r.y + 36., r.w, 100.);
        fill_shape(ui, th, panel, th.radius(12.), th.surface(0.1));
        let status = t("Check for a new version");
        ui.cv.text(
            &status,
            rect(panel.x + 12., panel.y + 7., panel.w - 24., 22.),
            &th.title(14.).middle().trim(),
        );
        ui.cv.text(
            &fmt("Installed version {0}", &[&INSTALLED]),
            rect(panel.x + 12., panel.y + 31., panel.w - 24., 17.),
            &th.text_dim(11.).middle().trim(),
        );
        let action = rect(
            panel.x + 12.,
            panel.bottom() - 40.,
            (panel.w - 32.) / 2.,
            28.,
        );
        let clicked = capsule(
            ui,
            th,
            id("updates.check"),
            action,
            &t("Check now"),
            Tone::Accent,
        )
        .clicked;
        if clicked { request_update(); }
        if capsule(
            ui,
            th,
            id("updates.notes"),
            rect(action.right() + 8., action.y, action.w, action.h),
            &t("Release notes"),
            Tone::Plain,
        )
        .clicked
        {
            use windows::{
                core::w,
                Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
            };
            unsafe {
                let _ = ShellExecuteW(
                    None,
                    w!("open"),
                    w!("https://github.com/Prism99-collab/Pixo/releases/latest"),
                    None,
                    None,
                    SW_SHOWNORMAL,
                );
            }
        }
        if switch_row(
            ui,
            th,
            id("updates.alerts"),
            rect(r.x + 4., panel.bottom() + 8., r.w - 8., 36.),
            &t("Update alerts"),
            &t("Version and release alerts"),
            cx.settings.check_updates,
        ) {
            cx.settings.check_updates = !cx.settings.check_updates;
            crate::changed(cx);
        }
        back
    }
}

fn replies(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .take(12)
        .map(str::to_owned)
        .collect()
}

pub(super) fn calls(
    ui: &mut Ui,
    cx: &mut Cx,
    r: Rect,
    text: &mut String,
    typing: &mut bool,
) -> bool {
    let back = header(ui, cx, r, "Calls");
    let th = cx.th;
    let area = r.margin(0., 34., 0., 0.);
    let scroll = id("settings.calls.scroll");
    let width = area.w - 9.;
    // The volume row is last. Use its last painted position so the scroll
    // container does not consume a wheel turn meant for the slider.
    let sid = id("calls.level");
    let level = cx.settings.call_quiet_level.clamp(0, 100);
    let sc = ui.st.scroll(scroll);
    let top = area.y + sc.content - sc.y - 33.;
    let wheel = if top >= area.y && top + 28. <= area.bottom() {
        pixo_kit::wheel_selection(ui, sid, rect(area.x + width - 212., top, 212., 28.), 101, (100 - level) as usize)
            .map(|i| 100 - i as i32)
    } else {
        None
    };
    ui.scroll_begin(scroll, area);
    ui.cv.text(
        &t("Quick replies"),
        rect(area.x, area.y, width, 18.),
        &th.title(12.).middle(),
    );
    ui.cv.text(
        &t("One per line. A click copies it and opens the call's chat."),
        rect(area.x, area.y + 19., width, 16.),
        &th.text_dim(10.5).middle().trim(),
    );
    let field = rect(area.x, area.y + 39., width, 110.);
    fill_shape(ui, th, field, th.radius(10.), th.surface(0.13));
    let ed = ui.edit(
        id("settings.replies"),
        field.inset(8.),
        text,
        &EditStyle::new(th.text(12.)).multiline(false),
    );
    if ed.wants_keyboard() != *typing && cx.current {
        *typing = ed.wants_keyboard();
        cx.cmds.push(Cmd::WantKeyboard(*typing));
        cx.cmds.push(Cmd::HoldOpen(*typing));
    }
    if ed.changed {
        cx.settings.call_replies = replies(text);
        crate::changed(cx);
    }
    let mut y = field.bottom() + 8.;
    let s = &mut *cx.settings;
    let mut dirty = false;
    for (key, label, on) in [
        ("open", "Open on the Calls page", &mut s.calls_open_on_call),
        (
            "buttons",
            "Answer and end calls from the notch",
            &mut s.call_buttons,
        ),
        ("shortcuts", "Call app shortcuts", &mut s.call_shortcuts),
        ("warn", "Warn when I talk muted", &mut s.muted_talk_warning),
        (
            "pause",
            "Pause music when a call starts",
            &mut s.call_pause_music,
        ),
        (
            "quiet",
            "Quiet other apps during calls",
            &mut s.call_quiet_others,
        ),
        ("focus", "Focus during calls", &mut s.call_focus),
        ("history", "Call history", &mut s.call_history),
    ] {
        if switch_row(
            ui,
            th,
            id(key),
            rect(area.x, y, width, 30.),
            &t(label),
            "",
            *on,
        ) {
            *on = !*on;
            dirty = true;
        }
        y += 32.;
    }
    ui.cv.text(
        &t("Quiet others to"),
        rect(area.x, y, width - 218., 28.),
        &th.text(11.5).middle().trim(),
    );
    let x = area.x + width - 212.;
    let mut level = wheel.unwrap_or(level);
    let mut value = level as f32 / 100.;
    let slide = pixo_kit::slider(
        ui, th, sid, rect(x + 30., y + 6., 108., 16.), &mut value,
        &th.accent.into(), pixo_kit::SliderLook::Pill, false,
    );
    if slide.changed {
        level = (value * 100.).round() as i32;
    }
    for (key, left, label, delta) in [("calls.quieter", x, "−", -1), ("calls.louder", x + 144., "+", 1)] {
        if capsule(ui, th, id(key), rect(left, y+1., 25., 26.), label, Tone::Plain).clicked {
            level = (level + delta).clamp(0, 100);
        }
    }
    ui.cv.text(&format!("{level}%"), rect(x+170., y, 42., 28.), &th.text(11.).middle().right());
    if s.call_quiet_level != level {
        s.call_quiet_level = level;
        dirty = true;
    }
    if dirty {
        crate::changed(cx);
    }
    ui.scroll_end(scroll, area, y - area.y + 33., &th.faint.into());
    back
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn first_click_in_quick_replies_requests_keyboard_and_keeps_the_page_open() {
        use pixo_ui::{win, Gfx, Input, UiState};
        win::init_com();
        let gfx = Gfx::new(true).unwrap();
        let surface = gfx.offscreen(440, 220, 1.).unwrap();
        let mut settings = pixo_core::settings::Settings::default();
        let th = pixo_kit::Theme::from_settings(&settings, 12);
        let mut state = UiState::default();
        let mut input = Input::default();
        let mut text = String::new();
        let mut typing = false;
        input.mouse_in = true;
        input.mouse = pixo_ui::pt(82., 100.);
        for frame in 0..4 {
            input.down[0] = frame == 1;
            input.pressed[0] = frame == 1;
            input.released[0] = frame == 2;
            if frame == 3 { input.text.push_str("Back soon"); }
            let mut cx = Cx { th: &th, settings: &mut settings, cmds: &mut vec![], menu: &mut Default::default(), current: true };
            let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, frame as f64 / 60.);
            calls(&mut ui, &mut cx, rect(20., 5., 400., 200.), &mut text, &mut typing);
            surface.end(&gfx, ui.end()).unwrap();
            if frame == 1 {
                assert!(cx.cmds.iter().any(|c| matches!(c, Cmd::WantKeyboard(true))));
                assert!(cx.cmds.iter().any(|c| matches!(c, Cmd::HoldOpen(true))));
                input.focused = true;
            }
            input.end_frame();
        }
        assert_eq!(settings.call_replies, vec!["Back soon"]);
    }
    #[test]
    fn custom_call_volume_changes_one_percent_without_scrolling() {
        use pixo_ui::{win, Gfx, Input, UiState};
        win::init_com();
        let gfx = Gfx::new(true).unwrap();
        let surface = gfx.offscreen(440, 220, 1.).unwrap();
        let mut s = pixo_core::settings::Settings { call_quiet_level: 37, ..Default::default() };
        let th = pixo_kit::Theme::for_key("mono", 12);
        let mut state = UiState::default();
        let mut input = Input::default();
        input.mouse_in = true;
        input.mouse = pixo_ui::pt(330., 193.);
        let scroll = id("settings.calls.scroll");
        for (i, (wheel, expected)) in [(0., 37), (1., 38), (-1., 37)].into_iter().enumerate() {
            input.wheel = wheel;
            let mut cx = Cx { th: &th, settings: &mut s, cmds: &mut vec![], menu: &mut Default::default(), current: true };
            let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, i as f64);
            calls(&mut ui, &mut cx, rect(20., 5., 400., 200.), &mut String::new(), &mut false);
            surface.end(&gfx, ui.end()).unwrap();
            assert_eq!(s.call_quiet_level, expected);
            let sc = state.scroll(scroll);
            let bottom = sc.content - sc.viewport;
            if i > 0 { assert_eq!(sc.target, bottom); }
            sc.jump(bottom);
            input.end_frame();
        }
    }

    #[test]
    fn replies_trim_and_obey_the_original_limit() {
        assert_eq!(replies(" Yes \r\n\n No "), ["Yes", "No"]);
        assert_eq!(replies(&"x\n".repeat(18)).len(), 12);
    }
}
