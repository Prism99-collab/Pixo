//! Quick actions in the open notch. Only query Explorer on entry and after a toggle.
use pixo_core::{loc::t, settings::Settings};
use pixo_kit::{circle_button, fill_shape, theme, Cmd, Theme};
use pixo_notify::shell;
use pixo_ui::{id, rect, Rect, Ui};

#[derive(Default)]
pub struct QuickBar {
    desktop: Option<bool>,
    checked: Option<f64>,
    unfold_until: f64,
}

impl QuickBar {
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        th: &Theme,
        status: Rect,
        battery: f32,
        home: bool,
        s: &mut Settings,
        cmds: &mut Vec<Cmd>,
        taken: bool,
    ) -> f32 {
        let right = status.right() - battery - if battery > 0. { 8. } else { 0. };
        let now = ui.st.time;
        let trigger = if s.search_button { 50. } else { 27. };
        if ui.contains_mouse(rect(right - trigger, status.y, trigger, status.h)) {
            self.unfold_until = now + 0.45;
        }
        let expanded = home || self.unfold_until > now;
        if expanded && self.checked.is_none_or(|at| now - at > 2.) {
            self.desktop = shell::desktop_icons_shown();
            self.checked = Some(now);
        }
        let mut buttons = Vec::with_capacity(5);
        let next = theme::next_key(if s.neon { "neon" } else { &s.theme });
        if expanded {
            if let Some(shown) = self.desktop {
                buttons.push((
                    "desktop",
                    if shown { "\u{E890}" } else { "\u{ED1A}" },
                    t(if shown {
                        "Hide desktop icons"
                    } else {
                        "Show desktop icons"
                    }),
                ));
            }
            buttons.push((
                "theme",
                "\u{E790}",
                format!("{} · {}", t("Next theme"), theme::name_of(next)),
            ));
            buttons.push((
                "lock",
                "\u{E72E}",
                t("Lock the notch · unlock from the tray icon"),
            ));
        }
        // Keep these buttons anchored as the extra actions unfold to their left.
        buttons.push(("header.preferences", "\u{E713}", t("Settings…")));
        if s.search_button {
            buttons.push((
                "search",
                "\u{E721}",
                t(if taken {
                    "Shortcut in use · Open search"
                } else {
                    "Open search"
                }),
            ));
        }
        let width = buttons.len() as f32 * 23. + 4.;
        let plate = rect(right - width, status.cy() - 12., width, 24.);
        if !home && expanded {
            if ui.contains_mouse(plate.inset(-2.)) {
                self.unfold_until = now + 0.45;
            }
            ui.wake_in((self.unfold_until - now).max(0.01));
        }
        fill_shape(ui, th, plate, 12., th.ink.a(0.065));
        for (i, (key, glyph, hint)) in buttons.into_iter().enumerate() {
            let b = rect(plate.x + 2. + 23. * i as f32, plate.y + 1., 22., 22.);
            let res = circle_button(ui, th, id(key), b, glyph, 11.5);
            ui.tip(&res, b, &hint);
            if res.clicked {
                match key {
                    "desktop" => {
                        if shell::toggle_desktop_icons() {
                            self.desktop = self.desktop.map(|v| !v);
                            self.checked = Some(now - 1.65);
                            ui.wake_in(0.4);
                        }
                    }
                    "theme" => {
                        s.theme = next.into();
                        s.neon = next == "neon";
                        cmds.push(Cmd::SettingsChanged);
                    }
                    "lock" => cmds.push(Cmd::LockNotch),
                    "header.preferences" => cmds.push(Cmd::OpenPrefs(String::new())),
                    "search" => cmds.push(Cmd::OpenLauncher),
                    _ => {}
                }
            }
        }
        status.right() - right - battery + width
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixo_ui::{pt, win, Gfx, Input, UiState};

    #[test]
    fn gear_opens_preferences_even_as_controls_unfold() {
        win::init_com();
        let gfx = Gfx::new(true).unwrap();
        let surface = gfx.offscreen(396, 32, 1.).unwrap();
        let th = Theme::for_key("neon", 12);
        for home in [false, true] {
            for search in [false, true] {
                let mut bar = QuickBar { checked: Some(0.), desktop: Some(true), ..Default::default() };
                let mut settings = Settings { search_button: search, ..Default::default() };
                let mut cmds = Vec::new();
                let mut input = Input::default();
                let mut state = UiState::default();
                input.mouse_in = true;
                input.focused = true;
                let status = rect(24., 0., 348., 32.);
                let x = status.right() - 60. - 8. - 14. - if search { 23. } else { 0. };
                for frame in 0..4 {
                    input.mouse = pt(if frame == 0 { 30. } else { x }, 16.);
                    input.pressed[0] = frame == 2;
                    input.down[0] = frame == 2;
                    input.released[0] = frame == 3;
                    let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, frame as f64 * 0.05);
                    let used = bar.draw(&mut ui, &th, status, 60., home, &mut settings, &mut cmds, false);
                    assert!(status.w - 60. - used >= 160.);
                    surface.end(&gfx, ui.end()).unwrap();
                    input.end_frame();
                }
                assert!(matches!(cmds.as_slice(), [Cmd::OpenPrefs(name)] if name.is_empty()));
            }
        }
    }
}
