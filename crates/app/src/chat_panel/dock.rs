mod usage;
use super::*;
use pixo_kit::{fill_shape, MenuItem, Theme};
use pixo_ui::{pt, rgb, Cursor, TextStyle};

#[derive(Default, PartialEq, Copy, Clone)]
pub(super) enum Sheet {
    #[default]
    None,
    History,
    Ideas,
    Usage,
    Tools,
    Export,
}
#[derive(Default)]
pub(super) struct Dock {
    pub sheet: Sheet,
    pub filter: String,
    pub rename: Option<(String, String)>,
    pub selected: usize,
    pub restore_focus: bool,
    pub armed: Option<(String, f64)>,
    pub pinned: bool,
    pub(super) face_down: Option<f64>,
    catalog: crate::chat_models::Catalog,
    usage: usage::Dashboard,
}
fn button(ui: &mut Ui, th: &Theme, b: Rect, glyph: &str, label: &str, selected: bool) -> bool {
    let k = id(label);
    let resp = ui.interact(k, b);
    if resp.hovered {
        ui.cursor(Cursor::Hand);
    }
    let hot = ui.feedback(k, &resp, 0.78);
    if selected || hot > 0. {
        fill_shape(
            ui,
            th,
            b,
            6.,
            if selected {
                th.accent.a(0.19)
            } else {
                th.ink.a(hot * 0.11)
            },
        );
    }
    let lift = if ui.st.reduce_motion {
        0.
    } else if resp.held {
        -0.6
    } else {
        hot * 1.5
    };
    ui.cv.text(
        glyph,
        b.offset(0., -lift),
        &TextStyle::icon(
            13.,
            if selected {
                th.accent
            } else {
                th.ink.a(0.82 + 0.18 * hot)
            },
        ),
    );
    ui.tip(&resp, b, &t(label));
    resp.clicked
}
impl ChatPanel {
    pub fn working(&mut self) -> bool {
        self.pending.as_mut().is_some_and(|job| job.running())
            || self.voice.busy()
            || self.voice.speaking()
    }

    pub fn emergency_stop(&mut self) {
        self.pending = None; // Drop signals the worker before its response is discarded.
        self.voice.stop();
        self.partial.clear();
        self.dock.restore_focus = true;
    }

    pub fn back(&mut self) -> bool {
        if self.setup.take().is_some() {
            self.dock.restore_focus = true;
            return true;
        }
        if self.voice.busy() || self.voice.speaking() {
            self.voice.stop();
            return true;
        }
        if self.dock.sheet == Sheet::History && self.dock.rename.take().is_some() {
            return true;
        }
        if self.pending.is_some() {
            self.pending = None;
            self.partial.clear();
            self.dock.restore_focus = true;
        } else if self.dock.sheet != Sheet::None {
            self.dock.sheet = Sheet::None;
            self.dock.restore_focus = true;
        } else if !self.error.is_empty() {
            self.error.clear();
        } else if self.local.is_some() {
            self.local = None;
        } else if self.attachment.active() {
            self.attachment = Default::default();
            self.dock.restore_focus = true;
        } else if !self.prompt.is_empty() {
            self.prompt.clear();
            self.dock.restore_focus = true;
        } else {
            return false;
        }
        true
    }
    pub(super) fn toggle(&mut self, s: Sheet, cx: &Cx) {
        self.dock.sheet = if self.dock.sheet == s { Sheet::None } else { s };
        self.error.clear();
        if s == Sheet::History {
            self.dock.rename = None;
            self.dock.selected = 0;
            self.dock.filter.clear();
            self.dock.armed = None;
            self.history_search.reset();
            if !cx.settings.ai_history {
                self.recent.clear();
            }
        }
        if self.dock.sheet == Sheet::Usage { self.dock.usage.reopen(); }
    }
    pub(super) fn draw_dock(&mut self, ui: &mut Ui, cx: &mut Cx, b: Rect) {
        let th = cx.th;
        // The large welcome face already opens Ideas. Keep the toolbar
        // shortcut available while reading replies and when the face is off.
        let face_shortcut = cx.settings.notch_face && self.chat.is_none()
            && self.local.is_none() && self.pending.is_none() && self.dock.sheet == Sheet::None
            && self.error.is_empty() && self.prompt.is_empty() && !self.voice.busy();
        let slots = if face_shortcut { 7. } else { 8. };
        let pitch = ((b.w - 130.) / slots).clamp(26., 33.);
        let brand = rect(b.x + 5., b.y + 3., (b.w - slots * pitch - 26.).max(28.), 26.);
        ui.cv.fill_rect(rect(b.x + 5., b.y, b.w - 10., 1.), th.ink.a(0.11));
        let model_key = id("chat.model");
        let provider = cx.settings.ai_provider.as_str();
        let google = provider != "openrouter";
        let model = if google {
            &cx.settings.ai_gemini_model
        } else {
            &cx.settings.ai_model
        };
        let catalog = &mut self.dock.catalog;
        let picked = cx.menu.picked(model_key);
        if picked.is_none() && !cx.menu.is_open_for(model_key) {
            catalog.sync();
        }
        let title = catalog.title(model, google);
        ui.cv
            .fill_circle(pt(brand.x + 10., brand.cy()), 7., th.accent.a(0.18));
        ui.cv
            .fill_circle(pt(brand.x + 10., brand.cy()), 3.8, th.accent);
        ui.cv.text(
            &title,
            rect(brand.x + 23., brand.y, brand.w - 26., 26.),
            &th.text(11.).semibold().middle().trim(),
        );
        let pick = row_button(ui, th, model_key, brand);
        ui.tip(&pick, brand, &t("Change model"));
        let from_command = std::mem::take(&mut self.open_models);
        if pick.clicked || from_command {
            catalog.populate(model, google);
            let mut items: Vec<_> = catalog.choices
                .iter()
                .map(|(k, name)| MenuItem::new(name).checked(k == model))
                .collect();
            items.push(MenuItem::new(&t("Connect API keys")).divider());
            items.push(MenuItem::new(&t("Provider & model settings")));
            cx.menu.open(ui, model_key, brand, items);
        }
        if let Some(i) = picked {
            if let Some((key, _)) = catalog.choices.get(i) {
                if google {
                    cx.settings.ai_gemini_model = key.clone();
                } else {
                    cx.settings.ai_model = key.clone();
                }
                cx.cmds.push(Cmd::SettingsChanged);
            } else if i == catalog.choices.len() {
                self.open_setup(cx);
            } else {
                cx.cmds.push(Cmd::OpenPrefs("ai".into()));
            }
        }
        let x = brand.right() + 8.;
        for offset in [-5., (slots - 4.) * pitch + 4.] {
            ui.cv
                .fill_rect(rect(x + offset, b.cy() - 7., 1., 14.), th.ink.a(0.15));
        }
        if let Some(i) = cx.menu.picked(id("chat.speak_mode")) {
            if let Some(mode) = ["never", "voice", "always"].get(i) {
                cx.settings.ai_speak = mode.to_string();
                cx.cmds.push(Cmd::SettingsChanged);
            } else {
                self.read_reply(cx);
            }
        }
        let list = [
            ("\u{E81C}", "Your chats · Ctrl+H", Sheet::History),
            ("\u{E710}", "New chat · Ctrl+N", Sheet::None),
            ("\u{E82F}", "Ideas", Sheet::Ideas),
            ("\u{E9D9}", "Today's AI usage", Sheet::Usage),
            (
                if self.voice.speaking() {
                    "\u{E71A}"
                } else if cx.settings.ai_speak == "never" {
                    "\u{E74F}"
                } else {
                    "\u{E767}"
                },
                if self.voice.speaking() {
                    "Stop speaking"
                } else {
                    "Read aloud · change mode"
                },
                Sheet::None,
            ),
            ("\u{E712}", "Tools & export", Sheet::Tools),
            ("\u{E718}", "Keep chat open", Sheet::None),
            (
                if self.popped { "\u{E73F}" } else { "\u{E8A7}" },
                if self.popped {
                    "Return to notch"
                } else {
                    "Open chat in a separate window"
                },
                Sheet::None,
            ),
        ];
        for (i, (glyph, label, s)) in list.into_iter().enumerate() {
            if i == 2 && face_shortcut { continue; }
            let slot = i - usize::from(face_shortcut && i > 2);
            let r = rect(
                x + pitch * slot as f32 + if i >= 4 { 10. } else { 0. },
                b.y + 3.,
                pitch - 1.,
                26.,
            );
            let click = button(
                ui,
                th,
                r,
                glyph,
                label,
                if i == 6 {
                    if self.popped {
                        cx.settings.ai_pop_topmost
                    } else {
                        self.dock.pinned
                    }
                } else {
                    s != Sheet::None && self.dock.sheet == s
                },
            );
            let shortcut = cx.current && i == 0 && ui.take_key(72, true, false);
            if !click && !shortcut {
                continue;
            }
            if self.voice.busy() || self.pending.is_some() && i < 6 {
                continue;
            }
            match i {
                1 => self.new_chat(ui, cx),
                4 if self.voice.speaking() => self.voice.stop(),
                4 => {
                    let choices = ["never", "voice", "always"];
                    let key = id("chat.speak_mode");
                    cx.menu.open(
                        ui,
                        key,
                        r,
                        ["Never", "After voice input", "Always", "Read last reply"]
                            .iter()
                            .enumerate()
                            .map(|(i, label)| {
                                MenuItem::new(&t(label))
                                    .checked(
                                        choices.get(i).is_some_and(|v| *v == cx.settings.ai_speak),
                                    )
                                    .disabled(i == 3 && self.last_answer().is_none())
                            })
                            .collect(),
                    );
                }
                6 if self.popped => {
                    cx.settings.ai_pop_topmost = !cx.settings.ai_pop_topmost;
                    cx.cmds.push(Cmd::SettingsChanged);
                }
                6 => {
                    self.dock.pinned = !self.dock.pinned;
                    cx.cmds.push(Cmd::HoldOpen(
                        self.dock.pinned || ui.has_focus(id("chat.prompt")),
                    ));
                }
                7 => cx.cmds.push(if self.popped {
                    Cmd::DockChat
                } else {
                    Cmd::PopChat
                }),
                _ => {
                    self.toggle(s, cx);
                    if s == Sheet::History {
                        ui.set_focus(
                            if self.dock.sheet == Sheet::History && cx.settings.ai_history {
                                id("chat.history.find")
                            } else {
                                id("chat.prompt")
                            },
                        );
                    }
                }
            }
            ui.animate();
        }
    }
    pub(super) fn sheet(&mut self, ui: &mut Ui, cx: &mut Cx, b: Rect) -> bool {
        let th = cx.th;
        match self.dock.sheet {
            Sheet::None | Sheet::Export => return false,
            Sheet::History => self.history(ui, cx, b),
            Sheet::Usage => {
                if self.dock.usage.draw(ui, th, b) { self.open_setup(cx); }
            }
            Sheet::Ideas | Sheet::Tools => {
                let tools = self.dock.sheet == Sheet::Tools;
                let items = if tools {
                    [
                        ("\u{E723}", "Attach file or picture"),
                        ("\u{E774}", "Web search"),
                        ("\u{E8B7}", "Find files"),
                        ("\u{ECAA}", "Open app"),
                        ("\u{E718}", "Remember"),
                        ("\u{E8F1}", "My memory"),
                        ("\u{E8A5}", "Save rule"),
                        ("\u{E74E}", "Export reply"),
                        ("\u{E713}", "AI settings"),
                        ("\u{E8C8}", "Copy last reply"),
                        ("\u{E7F4}", "Ask about my screen"),
                        ("\u{E77F}", "Paste picture"),
                    ]
                    .to_vec()
                } else {
                    welcome::IDEAS.to_vec()
                };
                let key = id(if tools { "chat.tools" } else { "chat.ideas" });
                let rows = items.len().div_ceil(2) as f32;
                let pitch = (b.h / rows).clamp(30., 36.);
                ui.scroll_begin(key, b);
                for (i, (glyph, label)) in items.iter().enumerate() {
                    let row = rect(
                        b.x + (i % 2) as f32 * (b.w - 6.) * 0.5,
                        b.y + pitch * (i / 2) as f32,
                        b.w * 0.5 - 9.,
                        pitch - 3.,
                    );
                    let hit = row_button(ui, th, key + i as u64 + 1, row);
                    ui.cv.text(
                        glyph,
                        rect(row.x + 2., row.y, 28., row.h),
                        &TextStyle::icon(14., th.accent),
                    );
                    ui.cv.text(
                        &t(label),
                        rect(row.x + 33., row.y, row.w - 35., row.h),
                        &th.text(11.5).middle().trim(),
                    );
                    if hit.clicked {
                        let enabled = if tools {
                            match i {
                                0 => {
                                    self.pick_attachment(cx, attachment::Source::File);
                                    continue;
                                }
                                10 | 11 => {
                                    self.pick_attachment(cx, if i == 10 { attachment::Source::Screen } else { attachment::Source::Paste });
                                    continue;
                                }
                                9 => {
                                    if let Some(text) = self.last_answer() {
                                        pixo_ui::win::set_clipboard_text(text);
                                    } else {
                                        self.error = t("No reply to copy yet.");
                                    }
                                    self.dock.sheet = Sheet::None;
                                    continue;
                                }
                                1 => cx.settings.ai_web,
                                2 | 3 | 7 => cx.settings.ai_tools,
                                4..=6 => cx.settings.ai_memory,
                                _ => false,
                            }
                        } else {
                            true
                        };
                        if !enabled {
                            cx.cmds.push(Cmd::OpenPrefs("ai".into()));
                            continue;
                        }
                        self.dock.sheet = Sheet::None;
                        if tools && i == 7 {
                            if self.last_answer().is_some() {
                                self.dock.sheet = Sheet::Export;
                            } else {
                                self.error = t("No reply to export yet.");
                            }
                            continue;
                        }
                        if tools {
                            if self.attachment.active() {
                                self.error = t("Remove the attached file before using a local or web command.");
                                continue;
                            }
                            let prefix = [
                                "/web ",
                                "/find ",
                                "/app ",
                                "/remember ",
                                "/memory",
                                "/rule ",
                            ][i - 1];
                            if i == 5 {
                                let draft = std::mem::replace(&mut self.prompt, prefix.into());
                                self.submit_prompt(ui, cx);
                                self.prompt = draft;
                                if let Some(job) = &mut self.pending {
                                    job.submitted = None;
                                }
                                continue;
                            } else {
                                self.prompt.insert_str(0, prefix);
                            }
                        } else {
                            if !self.prompt.is_empty() {
                                self.dock.sheet = Sheet::None;
                                self.action_note = Some(("Keep or clear your draft before using this action", ui.st.time + 1.9));
                                self.dock.restore_focus = true;
                                ui.animate();
                                continue;
                            }
                            self.prompt = t(label);
                        }
                        ui.edit_state(id("chat.prompt")).to_end(&self.prompt);
                        ui.set_focus(id("chat.prompt"));
                        ui.animate();
                    }
                }
                ui.scroll_end(key, b, rows * pitch, &th.dim.into());
            }
        }
        true
    }
}
