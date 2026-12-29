//! Launcher commands are local. Never include them in a chat request or history.
use super::*;

fn parse(text: &str) -> Option<(String, &str)> {
    let text = text.trim().strip_prefix('/')?;
    let (name, arg) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    let name = name.to_ascii_lowercase();
    matches!(
        name.as_str(),
        "new"
            | "clear"
            | "stop"
            | "history"
            | "chats"
            | "actions"
            | "diagnostics"
            | "undo"
            | "model"
            | "key"
            | "groq"
            | "gemini"
            | "openrouter"
    )
    .then_some((name, arg.trim()))
}

pub(super) fn command(text: &str) -> bool {
    parse(text).is_some()
}

impl ChatPanel {
    pub(super) fn local_note(&mut self, text: String) {
        self.local = Some(Local {
            text,
            ..Default::default()
        });
        self.error.clear();
    }

    fn model_command(&mut self, cx: &mut Cx, arg: &str) {
        let paired = cx.settings.ai_provider != "openrouter";
        let model = if paired {
            &mut cx.settings.ai_gemini_model
        } else {
            &mut cx.settings.ai_model
        };
        let mut changed = false;
        if !arg.is_empty() {
            if arg.len() > 192
                || keys::kind_of(arg).is_some()
                || !arg
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.:/@+".contains(&b))
                || !arg.starts_with(|c: char| c.is_ascii_alphanumeric())
            {
                self.error = t("Enter a model ID or /model auto. Use /key to connect an API key.");
                return;
            }
            let after = if arg.eq_ignore_ascii_case("free") || arg.eq_ignore_ascii_case("auto") {
                openrouter::DEFAULT_MODEL.to_owned()
            } else {
                arg.to_owned()
            };
            if *model != after {
                let before = std::mem::replace(model, after.clone());
                self.memory_undo = None;
                self.reminder_undo = Some(reminders::Undo::Model {
                    provider: cx.settings.ai_provider.clone(), before, after,
                    changed: std::time::Instant::now(),
                });
                changed = true;
                cx.cmds.push(Cmd::SettingsChanged);
            }
        }
        let label = if model.is_empty() || model == openrouter::DEFAULT_MODEL {
            t("Automatic")
        } else {
            model.clone()
        };
        self.local_note(format!(
            "{} · {label}{}\n\n{}",
            t("Model"),
            if changed { "   /undo · 10 min" } else { "" },
            t("Type /model followed by a model ID, or /model auto for automatic selection.")
        ));
        if let Some(result) = &mut self.local { result.reversible = changed; }
    }

    pub(super) fn submit_prompt(&mut self, ui: &mut Ui, cx: &mut Cx) {
        self.cancel_resume();
        if self.attachment.active() {
            return;
        }
        let text = self.prompt.trim().to_string();
        if text == "/" {
            self.activate_command(ui, cx, self.command_index);
            return;
        }
        let Some((name, arg)) = parse(&text) else {
            self.ask(cx);
            return;
        };
        if self.pending.is_some() && name != "stop" {
            return;
        }
        self.prompt.clear();
        self.error.clear();
        self.local = None;
        self.dock.sheet = Sheet::None;
        self.confirm_play = None;
        self.reminder_review = None;
        self.voice.stop();
        self.voice.dictated = false;
        *ui.edit_state(id("chat.prompt")) = Default::default();
        match name.as_str() {
            "new" | "clear" => self.new_chat(ui, cx),
            "stop" => self.emergency_stop(),
            "history" | "chats" => {
                self.toggle(Sheet::History, cx);
                if cx.settings.ai_history {
                    ui.set_focus(id("chat.history.find"));
                }
            }
            "actions" | "diagnostics" => cx.cmds.push(Cmd::OpenPrefs("Diagnostics".into())),
            "undo" => self.undo_last(cx),
            "key" => self.open_setup(cx),
            "groq" | "gemini" | "openrouter" => {
                self.connection_command(&format!("/{name}"));
            }
            "model" => self.model_command(cx, arg),
            _ => unreachable!(),
        }
        ui.animate();
    }
}

const COMMANDS: [(&str, &str, &str); 14] = [
    ("\u{E710}", "/new", "New chat"),
    ("\u{E81C}", "/chats", "History"),
    ("\u{E9D9}", "/actions", "Diagnostics"),
    ("\u{E7A7}", "/undo", "Undo change"),
    ("\u{E950}", "/model", "Change model"),
    ("\u{E8D7}", "/key", "Connect AI"),
    ("\u{E8BD}", "/dm", "Message"),
    ("\u{ECAA}", "/app", "Launch app"),
    ("\u{E774}", "/search", "Online search"),
    ("\u{E8C1}", "/translate", "Translate"),
    ("\u{E945}", "/groq", "Groq setup"),
    ("\u{E823}", "", "My day so far"),
    ("\u{E823}", "/routine", "Routines"),
    ("\u{ECAA}", "/apps", "Open apps"),
];

impl ChatPanel {
    pub(super) fn command_list_visible(&self) -> bool {
        self.prompt == "/"
            && self.pending.is_none()
            && !self.attachment.active()
            && self.dock.sheet == Sheet::None
            && !self.voice.busy()
            && self.error.is_empty()
    }
    fn activate_command(&mut self, ui: &mut Ui, cx: &mut Cx, i: usize) {
        let Some(&(_, cmd, _)) = COMMANDS.get(i) else {
            return;
        };
        let k = id("chat.prompt");
        self.command_index = 0;
        *ui.edit_state(k) = Default::default();
        ui.set_focus(k);
        match cmd {
            "/model" => {
                self.prompt.clear();
                self.open_models = true;
            }
            "/dm" | "/app" | "/search" | "/translate" => {
                self.prompt = format!("{cmd} ");
                ui.edit_state(k).to_end(&self.prompt);
            }
            "" => {
                self.prompt = t("Give me a short summary of my day so far.");
                ui.edit_state(k).to_end(&self.prompt);
            }
            _ => {
                self.prompt = cmd.into();
                self.submit_prompt(ui, cx);
            }
        }
        ui.animate();
    }
    pub(super) fn command_keys(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let delta = if ui.take_key(38, false, false) {
            -2
        } else if ui.take_key(40, false, false) {
            2
        } else if ui.take_key(37, false, false) {
            -1
        } else if ui.take_key(39, false, false) {
            1
        } else if ui.take_key(13, false, false) {
            self.activate_command(ui, cx, self.command_index);
            return;
        } else {
            return;
        };
        self.command_index =
            (self.command_index as i32 + delta).rem_euclid(COMMANDS.len() as i32) as usize;
        ui.animate();
    }
    pub(super) fn draw_commands(&mut self, ui: &mut Ui, cx: &mut Cx, b: Rect) {
        let th = cx.th;
        let step = (b.h / (COMMANDS.len()/2) as f32).min(43.);
        for (i, &(glyph, cmd, desc)) in COMMANDS.iter().enumerate() {
            let r = rect(
                b.x + (i % 2) as f32 * (b.w + 6.) * 0.5,
                b.y + (i / 2) as f32 * step,
                (b.w - 6.) * 0.5,
                step - 3.,
            );
            if i == self.command_index {
                pixo_kit::segment_track(ui, th, r, r.inset(1.));
            }
            let hit = row_button(ui, th, id("chat.slash") + i as u64, r);
            ui.cv.text(
                glyph,
                rect(r.x + 3., r.y, 26., r.h),
                &th.icon(13.).middle().center().color(th.label),
            );
            if !cmd.is_empty() {
                ui.cv.text(
                    cmd,
                    rect(r.x + 30., r.y, 54., r.h),
                    &th.text(11.5).semibold().middle().trim(),
                );
            }
            let pad = if cmd.is_empty() { 30. } else { 85. };
            ui.cv.text(
                &t(desc),
                rect(r.x + pad, r.y, r.w - pad - 4., r.h),
                &th.text_dim(10.5).middle().trim(),
            );
            if hit.clicked {
                self.activate_command(ui, cx, i);
                break;
            }
        }
    }
}

#[test]
fn commands_match_whole_words_only() {
    assert_eq!(
        parse(" /MoDeL  groq:org/name:2 "),
        Some(("model".into(), "groq:org/name:2"))
    );
    for s in [
        "/find text",
        "/models",
        "/web /history",
        "show /new",
        "/keychain",
    ] {
        assert!(!command(s));
    }
}

#[test]
fn enter_keeps_launcher_commands_local_in_both_windows() {
    use pixo_ui::{Input, KeyPress, UiState};
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let off = g.offscreen(540, 470, 1.).unwrap();
    for popped in [false, true] {
        let mut settings = pixo_core::settings::Settings::default();
        settings.ai_chat = true;
        settings.ai_history = false;
        settings.ai_provider = "gemini".into();
        let router = settings.ai_model.clone();
        let mut panel = ChatPanel::default();
        panel.popped = popped;
        let th = pixo_kit::Theme::for_key("neon", 12);
        let mut cx = Cx {
            settings: &mut settings,
            th: &th,
            cmds: &mut vec![],
            menu: &mut Default::default(),
            current: true,
        };
        let mut state = UiState::default();
        for (i, cmd) in [
            "/model groq:org/test",
            "/MODEL free",
            "/diagnostics",
            "/new",
            "/",
            "/",
            "/history",
        ]
        .iter()
        .enumerate()
        {
            let mut input = Input::default();
            input.focused = true;
            input.keys.push(KeyPress {
                vk: if i == 4 { 40 } else { 13 },
                ctrl: false,
                shift: false,
                alt: false,
                repeat: false,
            });
            panel.prompt = cmd.to_string();
            let mut ui = Ui::begin(off.begin(&g), &mut input, &mut state, i as f64);
            ui.cv.fill_rect(rect(0., 0., 540., 470.), &th.body);
            ui.set_focus(id("chat.prompt"));
            ui.edit_state(id("chat.prompt")).to_end(&panel.prompt);
            panel.draw(
                &mut ui,
                &mut cx,
                if popped {
                    rect(12., 10., 515., 450.)
                } else {
                    rect(20., 10., 396., 240.)
                },
            );
            off.end(&g, ui.end()).unwrap();
            if i == 4 {
                assert_eq!(panel.command_index, 2);
                assert!(panel.command_list_visible());
                cx.cmds.clear();
                if !popped {
                    if let Some(path) = std::env::var_os("PIXO_COMMAND_RENDER") {
                        off.save_png(&g, std::path::Path::new(&path)).unwrap();
                    }
                }
                continue;
            }
            assert!(panel.pending.is_none() && panel.prompt.is_empty(), "{cmd}");
            assert_eq!(cx.settings.ai_model, router);
            match i {
                0 => assert_eq!(cx.settings.ai_gemini_model, "groq:org/test"),
                1 => assert_eq!(cx.settings.ai_gemini_model, openrouter::DEFAULT_MODEL),
                2 | 5 => assert!(cx
                    .cmds
                    .iter()
                    .any(|c| matches!(c,Cmd::OpenPrefs(n) if n=="Diagnostics"))),
                3 => assert!(panel.chat.is_none() && panel.local.is_none()),
                _ => assert!(panel.dock.sheet == Sheet::History),
            }
        }
    }
}

#[test]
fn model_undo_respects_subsequent_edits() {
    let mut panel = ChatPanel::default();
    let mut settings = pixo_core::settings::Settings::default();
    settings.ai_provider = "openrouter".into();
    settings.ai_model = "original".into();
    let mut cx = Cx {
        settings: &mut settings,
        th: &pixo_kit::Theme::for_key("mono", 12),
        cmds: &mut vec![],
        menu: &mut Default::default(),
        current: true,
    };
    panel.model_command(&mut cx, "new");
    assert_eq!(cx.settings.ai_model, "new");
    panel.undo_last(&mut cx);
    assert_eq!(cx.settings.ai_model, "original");
    panel.model_command(&mut cx, "new");
    cx.settings.ai_model = "other".into();
    panel.undo_last(&mut cx);
    assert_eq!(cx.settings.ai_model, "other");
}
