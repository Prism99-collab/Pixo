//! Build a shortcut without pressing an untested system-wide combination.
use super::*;
use crate::page_keys::{visible, Chord, KEYS, MODIFIERS};
use pixo_core::loc::{fmt, tr};

fn title(page: usize) -> &'static str {
    if page == pages::HOME {
        tr("Home")
    } else {
        tr(pages::NAMES[page])
    }
}

pub(super) struct Editor {
    page: usize,
    initialized: bool,
    chord: Chord,
    error: String,
}

impl Default for Editor {
    fn default() -> Self {
        Self {
            page: pages::HOME,
            initialized: false,
            chord: Chord {
                modifiers: 0,
                key: 7,
            },
            error: String::new(),
        }
    }
}

impl Editor {
    fn select(&mut self, s: &Settings, page: usize) {
        self.initialized = true;
        self.page = page;
        self.error.clear();
        if let Some(chord) = s
            .page_hotkeys
            .get(&page)
            .and_then(|text| Chord::parse(text))
        {
            self.chord = chord;
        } else {
            let first = if page == pages::HOME {
                b'H'
            } else {
                pages::NAMES[page].as_bytes()[0]
            };
            self.chord.key = Chord::key_index(first as u16).unwrap_or(0);
        }
    }

    fn assign(&mut self, s: &mut Settings, available: impl FnOnce(Chord) -> bool) -> bool {
        let text = self.chord.label();
        self.error = if !visible(s, self.page) {
            t("Page hidden")
        } else if self.chord.reserved() {
            t("Used by Desks")
        } else if let Some((&other, _)) = s
            .page_hotkeys
            .iter()
            .find(|(page, c)| **page != self.page && **page < pages::COUNT && **c == text)
        {
            fmt("Already assigned to {0}", &[&title(other)])
        } else if !available(self.chord) {
            t("Shortcut unavailable. Try another combination.")
        } else {
            s.page_hotkeys.insert(self.page, text);
            String::new()
        };
        self.error.is_empty()
    }
}

impl Form<'_, '_, '_> {
    pub(super) fn shortcuts(
        &mut self,
        s: &mut Settings,
        editor: &mut Editor,
        conflicts: u32,
        desks: u8,
    ) {
        if self.page != 14 && self.query.is_empty() {
            return;
        }
        if self.visible(14, "Open a page") || self.visible(14, "Page shortcuts") {
            self.group(14, "Open a page");
            self.page_editor(s, editor, conflicts);
        }
        self.group(14, "Anywhere in Windows");
        if self.visible(14, "Open or close the notch") {
            self.key_hint("Open or close the notch", "Win + Alt + N");
        }
        if self.page == 14 && self.query.is_empty() {
            self.choice(
                "Open search",
                &mut s.search_hotkey,
                &[
                    "alt-space",
                    "ctrl-space",
                    "ctrl-alt-space",
                    "win-alt-space",
                    "off",
                ],
            );
        }
        let hidden = !visible(s, pages::DESKS);
        if self.visible(14, "Desks shortcuts") {
            if hidden {
                self.info(
                    "Desks shortcuts",
                    "Show Desks in Pages to enable its shortcuts.",
                );
            } else {
                self.toggle(
                    "Desks shortcuts",
                    "Ctrl + Alt + Shift + 1 / 2 / 3",
                    &mut s.desks_hotkeys,
                );
                if s.desks_hotkeys && desks != 0 {
                    let busy = (0..3)
                        .filter(|i| desks & (1 << i) != 0)
                        .map(|i| (i + 1).to_string())
                        .collect::<Vec<_>>()
                        .join(", ");
                    self.info(
                        "Shortcuts already in use",
                        &format!("Ctrl + Alt + Shift + {busy}"),
                    );
                }
            }
        }
        self.group(14, "Inside Pixo");
        for (name, key) in [
            ("Ask AI", "Tab in empty search"),
            ("Switch search tabs", "Ctrl + Tab"),
            ("New chat or note", "Ctrl + N"),
            ("Restore a layout in Desks", "Ctrl + 1 / 2 / 3"),
            ("Find a preference", "Ctrl + F"),
            ("Save preferences", "Ctrl + S"),
            ("Undo / Redo", "Ctrl + Z / Ctrl + Y"),
            ("Change page", "Shift + wheel"),
            ("Return or close", "Esc"),
        ] {
            if self.visible(14, name) && !(hidden && name == "Restore a layout in Desks") {
                self.key_hint(name, key);
            }
        }
    }

    fn key_hint(&mut self, name: &str, key: &str) {
        let b = rect(self.area.x + 14., self.y, self.area.w - 36., 35.);
        self.y += 36.;
        let w = (b.w * 0.46).min(190.);
        self.ui.cv.text(
            tr(name),
            rect(b.x, b.y, b.w - w - 6., b.h),
            &self.th.text(12.5).middle().trim(),
        );
        self.ui.cv.text(
            tr(key),
            rect(b.right() - w, b.y, w, b.h),
            &self.th.text_dim(12.).semibold().right().middle().trim(),
        );
    }

    fn page_editor(&mut self, s: &mut Settings, e: &mut Editor, conflicts: u32) {
        let order = pages::order(&s.page_order);
        if !e.initialized || !visible(s, e.page) {
            e.select(s, pages::HOME);
        }
        let th = self.th;
        let w = self.area.w - 20.;
        let x = self.area.x + 5.;
        let narrow = w < 500.;
        let pw = if narrow { w } else { w - 343. };
        let p = rect(x, self.y, pw, 34.);
        let k = id("page.key.page");
        pixo_kit::faded_surface(self.ui, p, th.pills.unwrap_or(th.accent), 0.15, false);
        self.ui.cv.text(
            pages::GLYPHS[e.page],
            rect(x + 6., p.y, 28., p.h),
            &th.icon(15.).color(th.accent).center().middle(),
        );
        self.ui.cv.text(
            title(e.page),
            rect(x + 38., p.y, p.w - 66., p.h),
            &th.text(13.).semibold().middle().trim(),
        );
        self.ui.cv.text(
            "▾",
            rect(p.right() - 25., p.y, 20., p.h),
            &th.text_dim(12.).middle(),
        );
        if row_button(self.ui, th, k, p).clicked {
            self.menu.open(
                self.ui,
                k,
                p,
                order
                    .iter()
                    .map(|&n| {
                        MenuItem::new(title(n))
                            .glyph(pages::GLYPHS[n])
                            .checked(e.page == n)
                            .disabled(!visible(s, n))
                    })
                    .collect(),
            );
            self.ui.set_focus(0);
        }
        if let Some(page) = self.menu.picked(k).and_then(|i| order.get(i)) {
            e.select(s, *page);
            self.ui.animate();
        }
        let (left, y) = if narrow {
            (x, self.y + 40.)
        } else {
            (p.right() + 8., self.y)
        };
        let mods = rect(left, y, 150., 34.);
        let key = rect(mods.right() + 7., y, 60., 34.);
        let assign = rect(key.right() + 8., y, x + w - key.right() - 8., 34.);
        let mk = id("page.key.mods");
        let kk = id("page.key.key");
        if capsule(
            self.ui,
            th,
            mk,
            mods,
            &format!("{}  ▾", MODIFIERS[e.chord.modifiers]),
            Tone::Plain,
        )
        .clicked
        {
            self.menu.open(
                self.ui,
                mk,
                mods,
                MODIFIERS
                    .iter()
                    .enumerate()
                    .map(|(i, v)| MenuItem::new(v).checked(i == e.chord.modifiers))
                    .collect(),
            );
            self.ui.set_focus(0);
        }
        if let Some(i) = self.menu.picked(mk) {
            e.chord.modifiers = i;
            self.ui.animate();
            e.error.clear();
        }
        if capsule(
            self.ui,
            th,
            kk,
            key,
            &format!("{}  ▾", KEYS[e.chord.key]),
            Tone::Plain,
        )
        .clicked
        {
            self.menu.open(
                self.ui,
                kk,
                key,
                KEYS.iter()
                    .enumerate()
                    .map(|(i, v)| MenuItem::new(v).checked(i == e.chord.key))
                    .collect(),
            );
            self.ui.set_focus(0);
        }
        if self.menu.is_open_for(kk) {
            if let Some(i) = self
                .ui
                .input
                .keys
                .iter()
                .filter(|k| !k.ctrl && !k.shift && !k.alt && !k.repeat)
                .find_map(|k| Chord::key_index(k.vk))
            {
                self.menu.close();
                e.chord.key = i;
                self.ui.animate();
                e.error.clear();
            }
        }
        if let Some(i) = self.menu.picked(kk) {
            e.chord.key = i;
            self.ui.animate();
            e.error.clear();
        }
        let same = s.page_hotkeys.get(&e.page) == Some(&e.chord.label());
        let retry = same && conflicts & (1 << e.page) != 0;
        let button = if retry {
            "Try again"
        } else if same {
            "Assigned"
        } else {
            "Assign"
        };
        self.ui.push_disabled(same && !retry);
        if capsule(
            self.ui,
            th,
            id("page.key.assign"),
            assign,
            tr(button),
            Tone::Accent,
        )
        .clicked
        {
            self.changed |= e.assign(s, Chord::available);
        }
        self.ui.pop();
        let hint = if !e.error.is_empty() {
            &e.error
        } else if s.locked {
            tr("Page shortcuts pause while Pixo is locked.")
        } else if self.menu.is_open_for(kk) {
            tr("Type a letter, number or F1–F11, or choose from the list.")
        } else {
            tr("Choose a page and a shortcut, then select Assign.")
        };
        let hint_area = rect(x + 4., y + 38., w - 8., 36.);
        let height = self
            .ui
            .cv
            .text(
                hint,
                hint_area,
                &th.text_dim(11.5)
                    .color(if e.error.is_empty() {
                        th.dim
                    } else {
                        th.c(theme::sys::RED)
                    })
                    .wrap(),
            )
            .h;
        self.y = hint_area.y + height.max(18.) + 4.;
        for page in order {
            let Some(text) = s.page_hotkeys.get(&page) else {
                continue;
            };
            let b = rect(x, self.y, w, 36.);
            self.y += 38.;
            if !self.ui.visible(b) {
                continue;
            }
            let disabled = !visible(s, page);
            let warning = if disabled {
                "Page hidden"
            } else if conflicts & (1 << page) != 0 {
                "In use"
            } else {
                ""
            };
            let right = b.right() - 38.;
            let kw = (w * 0.48).min(184.);
            let line = rect(x, b.y, w - 38., b.h);
            let hit = row_button(self.ui, th, mix(id("page.key.edit"), page as u64), line);
            if hit.clicked && !disabled {
                e.select(s, page);
                self.ui.st.scroll(id("prefs.body")).jump(0.);
                self.ui.animate();
            }
            self.ui.cv.text(
                pages::GLYPHS[page],
                rect(x + 6., b.y, 28., b.h),
                &th.icon(14.).color(th.dim).center().middle(),
            );
            let name = rect(
                x + 38.,
                b.y,
                right - kw - x - 40.,
                if warning.is_empty() { b.h } else { 19. },
            );
            self.ui
                .cv
                .text(title(page), name, &th.text(12.5).middle().trim());
            if !warning.is_empty() {
                self.ui.cv.text(
                    tr(warning),
                    rect(name.x, b.y + 18., name.w, 16.),
                    &th.text(11.).color(th.c(theme::sys::RED)).middle().trim(),
                );
            }
            self.ui.cv.text(
                text,
                rect(right - kw, b.y, kw - 4., b.h),
                &th.text(12.).middle().right().trim(),
            );
            let clear = rect(right + 4., b.y + 2., 32., 32.);
            let hit = pixo_kit::circle_button(
                self.ui,
                th,
                mix(id("page.key.clear"), page as u64),
                clear,
                "\u{E711}",
                11.,
            );
            self.ui.tip(&hit, clear, tr("Remove shortcut"));
            if hit.clicked {
                s.page_hotkeys.remove(&page);
                e.error.clear();
                self.changed = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_shortcut_conflicts_preserve_the_previous_assignment() {
        let mut s = Settings::default();
        let mut e = Editor::default();
        e.select(&s, pages::HARDWARE);
        assert!(e.assign(&mut s, |_| true));
        e.select(&s, pages::HOME);
        assert!(!e.assign(&mut s, |_| panic!("duplicate shortcut")));
        assert!(!e.error.is_empty());
        e.chord = Chord::parse("Ctrl + Alt + Shift + 3").unwrap();
        assert!(!e.assign(&mut s, |_| panic!("reserved")));
        e.select(&s, pages::HARDWARE);
        e.chord = Chord::parse("Alt + Shift + F3").unwrap();
        assert!(!e.assign(&mut s, |_| false));
        assert_eq!(s.page_hotkeys[&pages::HARDWARE], "Ctrl + Alt + H");
        assert!(e.assign(&mut s, |_| true));
        assert_eq!(s.page_hotkeys[&pages::HARDWARE], "Alt + Shift + F3");
    }

    #[test]
    fn open_preferences_follow_shortcuts_and_colors_after_a_quick_switch() {
        use pixo_core::profiles;
        pixo_ui::win::init_com();
        let g = pixo_ui::Gfx::new(true).unwrap();
        let off = g.offscreen(906, 710, 1.).unwrap();
        let mut panel = Panel::default();
        panel.select("Shortcuts");
        let mut s = Settings::default();
        s.page_hotkeys.insert(pages::HOME, "Alt + Shift + F3".into());
        profiles::create(&mut s, "Work").unwrap();
        let mut input = pixo_ui::Input::default();
        let mut state = pixo_ui::UiState::default();
        for (i, expected) in ["Alt + Shift + F3", "Ctrl + Alt + H", "Alt + Shift + F3"].into_iter().enumerate() {
            if i > 0 {
                panel.overlay_colors[7] = Some("#FF".into());
                profiles::apply(&mut s, i - 1).unwrap();
            }
            let mut ui = Ui::begin(off.begin(&g), &mut input, &mut state, i as f64);
            assert!(!panel.draw(&mut ui, &mut s, 906., 710., false));
            off.end(&g, ui.end()).unwrap();
            assert_eq!(panel.shortcuts.chord.label(), expected);
            assert!(panel.overlay_colors[7].is_none());
            input.end_frame();
        }
    }

    #[test]
    fn page_shortcuts_can_change_a_key_and_clear_a_binding() {
        pixo_ui::win::init_com();
        let g = pixo_ui::Gfx::new(true).unwrap();
        let off = g.offscreen(906, 710, 1.).unwrap();
        let mut panel = Panel::default();
        panel.select("Shortcuts");
        let mut s = Settings::default();
        s.page_hotkeys.insert(pages::MUSIC, "Ctrl + Alt + M".into());
        let mut input = pixo_ui::Input::default();
        input.focused = true;
        input.mouse_in = true;
        let mut state = pixo_ui::UiState::default();
        for i in 0..9 {
            input.mouse = if i < 4 {
                pixo_ui::pt(723., 179.)
            } else {
                pixo_ui::pt(848., 243.)
            };
            input.pressed[0] = matches!(i, 1 | 6);
            input.down[0] = input.pressed[0];
            input.released[0] = matches!(i, 2 | 7);
            if i == 3 {
                input.keys.push(pixo_ui::KeyPress {
                    vk: 90,
                    ctrl: false,
                    shift: false,
                    alt: false,
                    repeat: false,
                });
            }
            let mut ui = Ui::begin(off.begin(&g), &mut input, &mut state, i as f64 * 0.25);
            let changed = panel.draw(&mut ui, &mut s, 906., 710., false);
            off.end(&g, ui.end()).unwrap();
            if i == 4 {
                if let Some(dir) = std::env::var_os("PIXO_PAGE_KEY_RENDER") {
                    off.save_png(
                        &g,
                        &std::path::PathBuf::from(dir).join("page-shortcuts.png"),
                    )
                    .unwrap();
                }
            }
            assert_eq!(changed, i == 7, "frame {i}");
            input.end_frame();
        }
        assert_eq!(panel.shortcuts.chord.label(), "Ctrl + Alt + Z");
        assert!(s.page_hotkeys.is_empty());
    }
}
