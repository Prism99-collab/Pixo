//! Quick actions in the open notch. Only query Explorer on entry and after a toggle.
use pixo_core::{loc::tr, profiles, settings::Settings};
use pixo_kit::{circle_button_in, fill_shape, theme, Cmd, Menu, MenuItem, Theme};
use pixo_notify::shell;
use pixo_ui::{id, rect, Rect, Spring, Ui};

const STEP: f32 = 22.;
// Save the row after the last possible "Manage profiles" choice for pencils.
const EDIT: usize = profiles::MAX_PROFILES + 1;

#[derive(Default)]
pub struct QuickBar {
    desktop: Option<bool>,
    checked: Option<f64>,
    // Width in extra button slots, measured leftwards from Settings.
    reveal: Option<Spring>,
    profile_choices: Vec<profiles::Profile>,
}

impl QuickBar {
    fn advance(&mut self, ui: &mut Ui, home: bool, expanded: bool) -> f32 {
        let count = if self.desktop.is_some() { 4. } else { 3. };
        let target = if expanded { count } else { 0. };
        let spring = self.reveal.get_or_insert_with(|| Spring::new(if home { count } else { 0. }));
        if ui.st.reduce_motion || (spring.value == target && spring.velocity == 0.) {
            spring.snap(target);
        } else {
            let changed = spring.target != target;
            if changed {
                spring.configure(if expanded { 0.215 } else { 0.165 }, 1.);
                // Reverse from the current width without coasting away from the pointer.
                spring.velocity = 0.;
            }
            spring.target = target;
            if !spring.step_fine(pixo_ui::ui::interaction_delta(ui.st.dt, changed)) {
                ui.animate();
            }
        }
        spring.value
    }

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
        menu: &mut Menu,
    ) -> f32 {
        let right = status.right() - battery - if battery > 0. { 8. } else { 0. };
        let now = ui.st.time;
        let trigger = STEP * (1 + usize::from(s.search_button)) as f32 + 4.;
        // Let the pointer cross the opening strip faster than the reveal.
        // On the way back, only the remaining visible strip can reopen it.
        let step = ((right - status.x - trigger - 160.) / 4.).clamp(17., STEP);
        let reach = trigger + step * self.reveal.map_or(0., |s| s.value.max(s.target));
        let expanded = home || menu.is_open_for(id("header.profiles"))
            || ui.contains_mouse(rect(right - reach, status.y, reach, status.h));
        if expanded && self.checked.is_none_or(|at| now - at > 2.) {
            self.desktop = shell::desktop_icons_shown();
            self.checked = Some(now);
        }
        // Keep the trailing actions anchored. No button list or translated
        // hint strings need to be allocated on each frame of a page slide.
        let shown = self.desktop.unwrap_or(false);
        let buttons = [
            ("desktop", if shown { "\u{E890}" } else { "\u{ED1A}" },
                if shown { "Hide desktop icons" } else { "Show desktop icons" }),
            ("theme", "\u{E790}", "Next theme"),
            ("header.profiles", "\u{E77B}", "Profiles"),
            ("lock", "\u{E72E}", "Lock the notch · unlock from the tray icon"),
            ("header.preferences", "\u{E713}", "Settings…"),
            ("search", "\u{E721}", if taken { "Shortcut in use · Open search" } else { "Open search" }),
        ];
        let slots = self.advance(ui, home, expanded);
        let width = trigger + slots * step;
        let plate = rect(right - width, status.cy() - 12., width, 24.);
        fill_shape(ui, th, plate, 12., th.ink.a(0.065));
        let end = 5 + usize::from(s.search_button);
        for (i, (key, glyph, hint)) in buttons[..end].iter().copied().enumerate() {
            let slot = 4. - i as f32;
            let phase = (1. + (slots - slot) / 0.85).clamp(0., 1.);
            if phase == 0. || (i == 0 && self.desktop.is_none()) { continue; }
            let b = rect(right - trigger + 2. - (if slot > 0. { step } else { STEP }) * slot,
                plate.y + 1., if slot > 0. { step - 1. } else { 22. }, 22.);
            // A short lift travels with the leading edge. Keep the glyphs at
            // their native size and the click targets at their final positions.
            let alpha = phase * phase * (3. - 2. * phase);
            if phase < 1. {
                ui.push_disabled(phase < 0.6);
                ui.cv.push_translate(10. * (1. - alpha), -6. * phase * (1. - phase));
            }
            let color = if key == "header.profiles" {
                let glow = ui.fade(id("quick.profiles.active"), menu.is_open_for(id(key)), 0.12);
                if glow > 0. {
                    ui.cv.fill_circle(b.center(), 10., th.accent.a(0.15 * glow));
                }
                th.ink.mix(th.accent, 0.55 * glow)
            } else { th.ink };
            let res = circle_button_in(ui, th, id(key), b, glyph, 11.5, color.fade(alpha));
            if phase < 1. {
                ui.cv.pop();
                ui.pop();
            }
            if res.hovered && !res.held {
                if key == "theme" {
                    let next = theme::next_key(if s.neon { "neon" } else { &s.theme });
                    ui.tip(&res, b, &format!("{} · {}", tr(hint), theme::name_of(next)));
                } else if key == "header.profiles" {
                    let current = &s.profiles.items()[s.profiles.active()];
                    ui.tip(&res, b, &format!("{} · {}", tr(hint), current.name));
                } else {
                    ui.tip(&res, b, tr(hint));
                }
            }
            if key == "header.profiles" && res.right_clicked {
                cmds.push(Cmd::OpenPrefs("Profiles".into()));
            }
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
                        s.theme = theme::next_key(if s.neon { "neon" } else { &s.theme }).into();
                        s.neon = s.theme == "neon";
                        cmds.push(Cmd::SettingsChanged);
                    }
                    "lock" => cmds.push(Cmd::LockNotch),
                    "header.profiles" => {
                        self.profile_choices = s.profiles.items().to_vec();
                        let mut items: Vec<_> = self.profile_choices.iter().enumerate().map(|(i, profile)| {
                            let current = i == s.profiles.active();
                            let edited = current && !profile.matches(s);
                            let mut item = MenuItem::new(&profile.name).checked(current && !edited);
                            if edited { item = item.glyph("\u{E915}"); }
                            item.edit_pick = Some(EDIT + i);
                            item
                        }).collect();
                        items.push(MenuItem::new(tr("Manage profiles")).glyph("\u{E713}").divider());
                        menu.open(ui, id(key), b, items);
                    }
                    "header.preferences" => cmds.push(Cmd::OpenPrefs(String::new())),
                    "search" => cmds.push(Cmd::OpenLauncher),
                    _ => {}
                }
            }
        }
        status.right() - right - battery + width
    }

    // Apply after page drawing so changing the visible pages never invalidates
    // an in-progress draw. Preferences can edit this list in a second window.
    pub fn finish(&mut self, menu: &mut Menu, s: &mut Settings, cmds: &mut Vec<Cmd>) {
        let key = id("header.profiles");
        if let Some(choice) = menu.picked(key) {
            let edit = choice.checked_sub(EDIT);
            let selected = self.profile_choices.get(edit.unwrap_or(choice)).and_then(|saved| {
                s.profiles.items().iter().position(|p| p.same_snapshot(saved))
            });
            if let Some(i) = selected {
                if edit.is_some() {
                    cmds.push(Cmd::EditProfile(i));
                } else if (s.profiles.active() != i || !s.profiles.items()[i].matches(s))
                    && profiles::apply(s, i).is_ok() {
                    cmds.push(Cmd::SettingsChanged);
                }
            } else {
                cmds.push(Cmd::OpenPrefs("Profiles".into()));
            }
        }
        if !menu.is_open_for(key) { self.profile_choices.clear(); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixo_ui::{pt, win, Gfx, Input, UiState};

    #[test]
    fn header_profiles_apply_directly_or_open_the_gallery() {
        win::init_com();
        let gfx = Gfx::new(true).unwrap();
        let surface = gfx.offscreen(440, 272, 1.).unwrap();
        let th = Theme::for_key("original", 12);
        let mut bar = QuickBar { checked: Some(0.), desktop: Some(true), ..Default::default() };
        let mut input = Input::default();
        input.mouse_in = true;
        let mut state = UiState::default();
        let mut menu = Menu::default();
        let mut settings = Settings { search_button: true, ..Default::default() };
        profiles::create(&mut settings, "Custom").unwrap();
        let mut cmds = vec![];
        let mut frame = 0;
        let mut click = |x, y| {
            for step in 0..4 {
                frame += 1;
                input.mouse = pt(x, y);
                input.pressed[0] = step == 2;
                input.down[0] = step == 2;
                input.released[0] = step == 3;
                let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, frame as f64 * 0.1);
                ui.cv.fill_rect(rect(0., 0., 440., 272.), &th.body);
                ui.push_disabled(menu.is_open());
                bar.draw(&mut ui, &th, rect(24., 0., 392., 32.), 60., true, &mut settings, &mut cmds, false, &mut menu);
                ui.pop();
                menu.draw(&mut ui, &th, rect(0., 0., 440., 272.));
                bar.finish(&mut menu, &mut settings, &mut cmds);
                surface.end(&gfx, ui.end()).unwrap();
                if frame == 14 {
                    if let Some(dir) = std::env::var_os("PIXO_PROFILES_RENDER") {
                        surface.save_png(&gfx, &std::path::PathBuf::from(dir).join("profiles-quick.png")).unwrap();
                    }
                }
                input.end_frame();
            }
            (menu.is_open(), settings.profiles.active())
        };
        assert_eq!(click(265., 16.), (true, 1));
        assert_eq!(click(284., 50.), (false, 0));
        assert_eq!(click(265., 16.), (true, 0));
        assert_eq!(click(372., 76.), (false, 0));
        assert_eq!(click(265., 16.), (true, 0));
        assert_eq!(click(284., 114.), (false, 0));
        assert!(matches!(cmds.as_slice(), [Cmd::SettingsChanged, Cmd::EditProfile(1), Cmd::OpenPrefs(name)] if name == "Profiles"));
    }

    #[test]
    fn hover_reverses_mid_reveal_and_sleeps_at_rest() {
        win::init_com();
        let gfx = Gfx::new(true).unwrap();
        let surface = gfx.offscreen(396, 32, 1.).unwrap();
        let th = Theme::for_key("neon", 12);
        let status = rect(24., 0., 348., 32.);
        let mut bar = QuickBar { checked: Some(0.), desktop: Some(true), ..Default::default() };
        let mut settings = Settings { search_button: true, ..Default::default() };
        let mut input = Input::default();
        input.mouse_in = true;
        let mut state = UiState::default();
        let mut time = 0.;
        let mut draw = |x, reduced| {
            time += 1. / 60.;
            state.reduce_motion = reduced;
            input.mouse = pt(x, 16.);
            let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, time);
            let width = bar.draw(&mut ui, &th, status, 60., false, &mut settings, &mut vec![], false, &mut Menu::default());
            surface.end(&gfx, ui.end()).unwrap();
            input.end_frame();
            (width, state.animating, state.wake_at)
        };

        let (outside, gear, desktop) = (80., 267., 198.);
        let compact = 56.; // Settings, Search and the gap before the battery
        let full = status.w - 60. - 160.;
        assert_eq!(draw(desktop, false).0, compact);
        let start = draw(gear, false).0;
        assert!(compact < start && start < full);
        let opening = draw(desktop, false).0; // pointer outruns the reveal
        assert!(start < opening && opening < full);
        let closing = draw(outside, false).0;
        assert!(compact < closing && closing < opening);
        assert!(draw(gear, false).0 > closing);
        for _ in 0..45 { draw(desktop, false); }
        assert_eq!(draw(desktop, false), (full, false, None));
        assert!(draw(outside, false).0 < full);
        for _ in 0..35 { draw(outside, false); }
        assert_eq!(draw(outside, false), (compact, false, None));
        assert_eq!(draw(gear, true).0, full);
        assert_eq!(draw(outside, true).0, compact);
    }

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
                let x = status.right() - 60. - 8. - 14. - if search { STEP } else { 0. };
                for frame in 0..4 {
                    input.mouse = pt(if frame == 0 { 30. } else { x }, 16.);
                    input.pressed[0] = frame == 2;
                    input.down[0] = frame == 2;
                    input.released[0] = frame == 3;
                    let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, frame as f64 * 0.05);
                    let used = bar.draw(&mut ui, &th, status, 60., home, &mut settings, &mut cmds, false, &mut Menu::default());
                    assert!(status.w - 60. - used >= 160.);
                    surface.end(&gfx, ui.end()).unwrap();
                    input.end_frame();
                }
                assert!(matches!(cmds.as_slice(), [Cmd::OpenPrefs(name)] if name.is_empty()));
            }
        }
    }
}
