//! Destination choice stays explicit and tied to one call and draft.
use super::*;
use pixo_notify::reply::{self, Conversation};
#[derive(Default)]
pub(super) struct Chat {
    targets: Vec<Conversation>,
    scan: Option<Receiver<Vec<Conversation>>>,
    selection: usize,
    suggested: bool,
    pub(super) pending_draft: Option<String>,
    copied: bool,
    pub(super) confirm: Option<(String, usize, u64)>,
}

impl Chat {
    pub(super) fn complete(&mut self, result: &'static str, draft: &mut String) -> &'static str {
        let sent = matches!(
            result,
            "Submitted · check delivery in app" | "Submitted · check the chat"
        );
        if self
            .pending_draft
            .take()
            .is_some_and(|s| sent && s == *draft)
        {
            draft.clear();
        }
        if std::mem::take(&mut self.copied)
            && matches!(result, "Check conversation in app" | "Back to call")
        {
            return "Copied · paste in the app to send";
        }
        result
    }
    fn ready(&mut self, body: &str, now: u64) -> bool {
        if self
            .confirm
            .take()
            .is_some_and(|(text, i, until)| text == body && i == self.selection && now < until)
        {
            true
        } else {
            self.confirm = Some((body.to_owned(), self.selection, now + 8000));
            false
        }
    }
}

impl CallsPage {
    pub(super) fn refresh_chats(&mut self) {
        if self.chat.scan.is_some() || self.job.is_some() {
            return;
        }
        let Some((key, _, _)) = self.active.clone() else {
            return;
        };
        let Some(v) = &self.svc else {
            return;
        };
        let wake = v.wake.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.chat = Chat {
            scan: Some(rx),
            ..Default::default()
        };
        self.until = 0;
        std::thread::spawn(move || {
            let _ = tx.send(reply::conversations(&key));
            wake();
        });
    }
    fn chosen_chat(&mut self, target: Conversation, body: Option<String>) {
        let Some((key, _, started)) = self.active.clone() else {
            return;
        };
        let Some(v) = &self.svc else {
            return;
        };
        let Some(n) = v.notify.clone() else {
            return;
        };
        let wake = v.wake.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        self.job = Some(rx);
        std::thread::spawn(move || {
            let active = || {
                n.calls(|c, _| {
                    c.call()
                        .is_some_and(|call| call.key == key && call.started_ms == started)
                })
            };
            let result = if !active() {
                "Call changed"
            } else if let Some(text) = body {
                target.submit(&text, &active)
            } else {
                target.open()
            };
            let _ = tx.send(result);
            wake();
        });
    }
    pub(super) fn chat_body(&mut self, ui: &mut Ui, cx: &mut Cx, x: f32, y: f32) -> (usize, usize) {
        let th = cx.th;
        let now = time::tick_ms();
        if let Some(rx) = &self.chat.scan {
            match rx.try_recv() {
                Ok(list) => {
                    // Suggest the single Discord conversation only when the reply is
                    // still blank. A suggestion always requires a separate confirmation.
                    if self.message.is_empty()
                        && self
                            .active
                            .as_ref()
                            .is_some_and(|a| program(&a.0).eq_ignore_ascii_case("discord"))
                        && list.len() == 1
                        && list[0].supported()
                    {
                        self.chat.selection = 1;
                        self.chat.suggested = true;
                    }
                    self.chat.targets = list;
                    self.chat.scan = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.chat.scan = None,
                _ => ui.wake_in(0.2),
            }
        }
        let busy = self.job.is_some() || self.chat.scan.is_some();
        let app = self
            .active
            .as_ref()
            .map(|v| program(&v.0))
            .unwrap_or("Call");
        let shortcut = cx.settings.call_shortcuts
            && calls::shortcut(calls::app_of(app, ""), Act::Chat).is_some();
        let target = self
            .chat
            .selection
            .checked_sub(1)
            .and_then(|i| self.chat.targets.get(i));
        let title = target.map(|w| w.title().to_string()).unwrap_or_else(|| {
            format!(
                "{} · {}",
                app,
                t(if shortcut {
                    "Everyone in the meeting"
                } else {
                    "Call window"
                })
            )
        });
        let allowed = target.map_or(shortcut, Conversation::supported);
        let b = rect(x, y, 264., 27.);
        let res = pixo_kit::row_button(ui, th, id("calls.target"), b);
        fill_shape(ui, th, b, 7., th.ink.a(0.075));
        let count = self.chat.targets.len() + 1;
        ui.cv.text(
            &format!("{}/{}", self.chat.selection + 1, count),
            b.margin(5., 0., 223., 0.),
            &th.number(10.5).color(th.accent).middle().center(),
        );
        ui.cv.text(
            &title,
            b.margin(44., 0., 22., 0.),
            &th.text(11.5).semibold().middle().trim(),
        );
        if count > 1 {
            ui.cv.text(
                "\u{E76C}",
                b.margin(242., 0., 4., 0.),
                &pixo_ui::TextStyle::icon(10., th.dim),
            );
            ui.tip(
                &res,
                b,
                &format!("{}\n{}", title, t("Click to switch conversation")),
            );
        } else {
            ui.tip(&res, b, &title);
        }
        if !busy && count > 1 && (res.clicked || res.right_clicked) {
            self.chat.selection =
                (self.chat.selection + if res.clicked { 1 } else { count - 1 }) % count;
            self.chat.confirm = None;
            self.chat.suggested = false;
            ui.set_focus(id("calls.message"));
            cx.cmds.push(Cmd::WantKeyboard(true));
            self.until = 0;
            return (cx.settings.call_replies.len(), 4);
        }
        let open = button(
            ui,
            th,
            id("calls.show"),
            rect(x + 269., y, 65., 27.),
            "\u{E8A7}",
            &t("Open"),
            false,
        )
        .clicked;
        let refresh = button(
            ui,
            th,
            id("calls.refresh"),
            rect(x + 339., y, 65., 27.),
            "\u{E72C}",
            &t("Sync"),
            false,
        )
        .clicked;
        if !busy && (open || refresh) {
            self.chat.confirm = None;
            if refresh {
                self.refresh_chats();
            } else if let Some(target) = target.cloned() {
                self.chosen_chat(target, None);
            } else if shortcut {
                self.action(Act::Chat, true);
            } else {
                self.run_action(None, false, None);
            }
            return (cx.settings.call_replies.len(), 4);
        }
        // Keep the full fallback label visible even in the compact layout.
        let compose_width = if allowed { 88. } else { 115. };
        let edit = id("calls.message");
        let fresh_enter = ui
            .input
            .keys
            .iter()
            .any(|k| k.vk == pixo_ui::vk::ENTER && !k.repeat && !k.alt && !k.shift && !k.ctrl);
        let result = field(
            ui,
            th,
            edit,
            rect(x, y + 34., 359. - compose_width, 30.),
            &mut self.message,
            &t("Write a reply"),
        );
        if result.gained_focus {
            cx.cmds.push(Cmd::WantKeyboard(true));
        }
        let body = self.message.trim();
        if self
            .chat
            .confirm
            .as_ref()
            .is_some_and(|(text, _, until)| text != body || now >= *until)
        {
            self.chat.confirm = None;
        }
        let confirm = self.chat.confirm.is_some();
        let copy_box = rect(x + 364. - compose_width, y + 34., 35., 30.);
        let copy_hit = pixo_kit::row_button(ui, th, id("calls.copy"), copy_box);
        fill_shape(ui, th, copy_box, 8., th.ink.a(0.065));
        icon(ui, th, copy_box, "\u{E8C8}", 14., false);
        ui.tip(&copy_hit, copy_box, &t("Copy reply"));
        let copy = copy_hit.clicked;
        let send = button(
            ui,
            th,
            id("calls.compose"),
            rect(x + 404. - compose_width, y + 34., compose_width, 30.),
            if confirm {
                "\u{E73E}"
            } else if allowed {
                "\u{E724}"
            } else {
                "\u{E8A7}"
            },
            &t(if confirm {
                "Confirm"
            } else if allowed && (target.is_none() || self.chat.suggested) {
                "Review"
            } else if allowed {
                "Send"
            } else {
                "Copy + open"
            }),
            allowed && !body.is_empty() && !busy,
        )
        .clicked;
        let selected = target.is_some();
        let target = target.cloned();
        if !busy && copy && !body.is_empty() {
            self.chat.confirm = None;
            let copied = pixo_ui::win::set_clipboard_text(body);
            self.note(if copied { "Copied" } else { "Copy failed" });
        } else if !busy && (send || (result.submitted && fresh_enter)) {
            if !allowed {
                if body.is_empty() {
                    self.note("Write a reply first");
                } else if !pixo_ui::win::set_clipboard_text(body) {
                    self.note("Copy failed");
                } else {
                    if let Some(target) = target {
                        self.chosen_chat(target, None);
                    } else {
                        self.run_action(None, false, None);
                    }
                    self.chat.copied = self.job.is_some();
                    self.note("Copied · paste in the app to send");
                }
            } else if body.is_empty()
                || body.chars().any(char::is_control)
                || body.encode_utf16().count() > 2000
            {
                self.note("Check your reply");
            } else if (target.is_some() && !self.chat.suggested) || self.chat.ready(body, now) {
                // A manually selected conversation is explicit. Broadcasts still
                // need a second distinct Enter or click, never a held key.
                let text = body.to_owned();
                if let Some(target) = target {
                    self.chosen_chat(target, Some(text));
                } else {
                    self.dispatch(Act::Chat, true, Some(text));
                }
                if self.job.is_some() {
                    self.chat.pending_draft = Some(self.message.clone());
                    ui.set_focus(0);
                    cx.cmds.push(Cmd::WantKeyboard(false));
                } else {
                    self.note("Call unavailable · draft kept");
                }
            }
        }
        if self.offset >= cx.settings.call_replies.len() {
            self.offset = 0;
        }
        for (i, text) in cx
            .settings
            .call_replies
            .iter()
            .skip(self.offset)
            .take(4)
            .enumerate()
        {
            let b = rect(
                x + 205. * (i % 2) as f32,
                y + 71. + 30. * (i / 2) as f32,
                199.,
                26.,
            );
            let hit = pixo_kit::row_button(ui, th, mix(id("calls.reply"), i as u64), b);
            let selected = self.message == *text;
            fill_shape(
                ui,
                th,
                b,
                7.,
                if selected {
                    th.accent.a(0.15)
                } else {
                    th.ink.a(0.055)
                },
            );
            icon(
                ui,
                th,
                rect(b.x + 7., b.y, 16., b.h),
                if selected { "\u{E73E}" } else { "\u{E8BD}" },
                12.,
                selected,
            );
            ui.cv.text(
                text,
                b.margin(30., 0., 6., 0.),
                &th.text(11.5).middle().trim(),
            );
            ui.tip(&hit, b, text);
            if hit.clicked && !busy {
                self.message = text.clone();
                self.chat.confirm = None;
                self.until = 0;
                *ui.edit_state(edit) = Default::default();
                ui.edit_state(edit).to_end(&self.message);
                ui.set_focus(edit);
                cx.cmds.push(Cmd::WantKeyboard(true));
            }
        }
        let status = if busy {
            t("Checking conversation…")
        } else if self.chat.confirm.is_some() {
            format!("{} {}", t("Press Enter again to send to"), title)
        } else if self.until > now {
            self.note.clone()
        } else if selected && self.chat.suggested {
            t("Enter to review · click destination to switch")
        } else if selected && allowed {
            t("Enter to send · click destination to switch")
        } else if allowed {
            t("Enter to review a message to everyone")
        } else if count > 1 && self.chat.selection == 0 {
            t("Select a chat above to send directly")
        } else if selected {
            t("Enter copies and opens · paste in the app to send")
        } else {
            t("Open a chat in the app, then click Sync")
        };
        let line = rect(x, y + 134., 337., 26.);
        ui.cv.text(&status, line, &th.text_dim(11.).middle().trim());
        let hint = ui.interact(id("calls.status"), line);
        ui.tip(&hint, line, &status);
        if button(
            ui,
            th,
            id("calls.edit"),
            rect(x + 344., y + 134., 60., 26.),
            "\u{E70F}",
            &t("Edit"),
            false,
        )
        .clicked
        {
            self.chat.confirm = None;
            cx.cmds.push(Cmd::OpenPrefs("Calls".into()));
        }
        (cx.settings.call_replies.len(), 4)
    }
}

#[test]
fn only_clear_the_submitted_draft_when_the_app_accepted_it() {
    for (result, body, after) in [
        ("Submitted · check delivery in app", "hello", ""),
        ("Submitted · check the chat", "different", "different"),
        ("Check draft in app", "hello", "hello"),
        ("Existing draft kept", "hello", "hello"),
    ] {
        let mut chat = Chat {
            pending_draft: Some("hello".into()),
            ..Default::default()
        };
        let mut draft = body.to_string();
        chat.complete(result, &mut draft);
        assert_eq!(draft, after);
        assert!(chat.pending_draft.is_none());
    }
}

#[test]
fn enter_reviews_broadcast_then_dispatches_without_autorepeat() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let surface = g.offscreen(440, 216, 1.).unwrap();
    let th = pixo_kit::Theme::for_key("mono", 12);
    let mut settings = Settings::default();
    settings.call_shortcuts = true;
    let mut cx = Cx {
        th: &th,
        settings: &mut settings,
        cmds: &mut Vec::new(),
        menu: &mut Default::default(),
        current: true,
    };
    let mut page = CallsPage::sample();
    page.active = Some(("zoom.exe".into(), "Zoom".into(), 10));
    page.message = "Can you hear me?".into();
    let mut state = pixo_ui::UiState::default();
    for (i, repeat) in [false, true, false].into_iter().enumerate() {
        let mut input = pixo_ui::Input::default();
        input.focused = true;
        input.keys.push(pixo_ui::KeyPress {
            vk: pixo_ui::vk::ENTER,
            ctrl: false,
            alt: false,
            shift: false,
            repeat,
        });
        let mut ui = Ui::begin(surface.begin(&g), &mut input, &mut state, i as f64);
        ui.set_focus(id("calls.message"));
        page.chat_body(&mut ui, &mut cx, 18., 41.);
        surface.end(&g, ui.end()).unwrap();
        assert_eq!(page.chat.confirm.is_some(), i < 2);
        assert_eq!(page.message, "Can you hear me?");
    }
    assert_eq!(page.note, t("Call unavailable · draft kept"));
}

#[test]
fn confirmations_belong_to_one_destination_and_one_draft() {
    let mut c = Chat::default();
    assert!(!c.ready("first", 1));
    c.selection = 1;
    assert!(!c.ready("first", 2));
    assert!(!c.ready("edited", 3));
    assert!(!c.ready("edited", 9000));
    assert!(c.ready("edited", 9001));
    assert!(!c.ready("edited", 9002));
}
