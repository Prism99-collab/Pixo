use super::*;
use pixo_ai::keys::{Connection, Provider};
use std::sync::mpsc::{self, Receiver, TryRecvError};

#[derive(Default)]
pub(crate) struct KeyField {
    draft: String,
    revision: u64,
    models: crate::chat_models::Catalog,
    status: Option<Connection>,
    saved: bool,
    busy: Option<Receiver<Connection>>,
    confirm_until: f64,
}

impl KeyField {
    pub(crate) fn prefill(&mut self, key: &str) {
        self.draft = key.to_owned();
    }

    fn poll(&mut self, ui: &mut Ui) {
        let Some(rx) = &self.busy else { return };
        match rx.try_recv() {
            Ok(state) => {
                self.revision = pixo_ai::keys::revision();
                self.status = Some(state);
                self.saved |= state == Connection::Verified;
                self.busy = None;
                pixo_sound::play(if state == Connection::Verified {
                    "Done"
                } else {
                    "Oops"
                });
            }
            Err(TryRecvError::Empty) => ui.wake_in(0.12),
            Err(TryRecvError::Disconnected) => {
                self.busy = None;
                self.status = Some(Connection::Unavailable);
            }
        }
    }

    fn start(&mut self, provider: Provider) {
        let input = std::mem::take(&mut self.draft);
        self.confirm_until = 0.;
        if !input.trim().is_empty() && !provider.accepts(&input)
            || input.trim().is_empty() && !self.saved
        {
            self.status = Some(Connection::WrongType);
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.busy = Some(rx);
        let _ = std::thread::Builder::new()
            .name("pixo-key-check".into())
            .spawn(move || {
                let _ = tx.send(provider.check(&input));
            });
    }

    fn message(&self) -> &'static str {
        use Connection::*;
        if self.busy.is_some() {
            return "Checking with provider…";
        }
        match self.status.unwrap_or(Missing) {
            Missing => "No key added",
            Verified => "Connected · key accepted",
            Saved => "Saved on this PC · check to verify",
            Rejected if self.saved => "Key rejected · saved key unchanged",
            Rejected => "Key rejected by provider",
            WrongType => "Paste the complete key for this provider",
            StorageError => "Could not access the key on this PC",
            Unavailable => "Check unavailable · no changes saved",
        }
    }

    fn draw(&mut self, f: &mut Form, provider: Provider) {
        let b = rect(f.area.x + 2., f.y + 4., f.area.w - 14., 98.);
        f.y += 106.;
        self.card(f.ui, f.th, b, provider);
    }

    pub(crate) fn verified(&self) -> bool {
        self.status == Some(Connection::Verified) && self.busy.is_none()
    }

    pub(crate) fn card(&mut self, ui: &mut Ui, th: &Theme, b: Rect, provider: Provider) {
        let (name, hint, url, usage) = match provider {
            Provider::Gemini => (
                "Gemini",
                "AIza… or AQ.…",
                "https://aistudio.google.com/apikey",
                "https://aistudio.google.com/usage",
            ),
            Provider::Groq => (
                "Groq",
                "gsk_…",
                "https://console.groq.com/keys",
                "https://console.groq.com/settings/limits",
            ),
            Provider::OpenRouter => (
                "OpenRouter",
                "sk-or-v1-…",
                "https://openrouter.ai/keys",
                "https://openrouter.ai/settings/credits",
            ),
        };
        if self.status.is_none() || self.revision != pixo_ai::keys::revision() {
            self.revision = pixo_ai::keys::revision();
            let state = provider.status();
            self.status = Some(state);
            self.saved = state != Connection::Missing;
        }
        self.poll(ui);
        let key = id(name);
        let busy = self.busy.is_some();
        fill_shape(ui, th, b, 10., th.ink.a(0.042));
        let top = rect(b.x + 12., b.y + 6., b.w - 24., 24.);
        let color = match self.status {
            _ if busy => th.accent,
            Some(Connection::Verified) => rgb(0x52d59b),
            Some(
                Connection::Rejected
                | Connection::WrongType
                | Connection::StorageError
                | Connection::Unavailable,
            ) => rgb(0xffad72),
            _ => th.ink.a(0.56),
        };
        ui.cv
            .fill_circle(pixo_ui::pt(top.x + 4., top.cy()), 3., color);
        ui.cv.text(
            name,
            rect(top.x + 14., top.y, 94., 24.),
            &th.text(13.).semibold().middle(),
        );
        let link_width = if b.w >= 485. { 74. } else { 61. };
        for (i, (label, target)) in [("Get key", url), ("Usage", usage)].into_iter().enumerate() {
            let link = rect(
                top.right() - (2 - i) as f32 * link_width,
                top.y,
                link_width,
                24.,
            );
            let hit = row_button(ui, th, mix(key, 10 + i as u64), link);
            ui.cv
                .text(&t(label), link, &th.text_dim(11.).center().middle().trim());
            if hit.clicked {
                crate::search_page::launch(target);
            }
        }
        let status = rect(top.x, b.y + 28., b.w - 24., 18.);
        ui.cv.text(
            &t(self.message()),
            status,
            &th.text(11.).color(color).middle().trim(),
        );
        let remove = self.saved && !busy;
        let input = rect(
            top.x,
            b.y + 54.,
            top.w - 122. - if remove { 84. } else { 0. },
            32.,
        );
        let editor = mix(key, 1);
        fill_shape(ui, th, input, 6., th.ink.a(0.068));
        let mut submit = false;
        if busy {
            ui.cv.text(
                &t("Checking…"),
                input.inset_xy(8., 0.),
                &th.text_dim(12.).middle(),
            );
        } else {
            let mut style = EditStyle::new(th.text(12.))
                .secret()
                .placeholder(if self.saved {
                    "Paste a replacement key"
                } else {
                    hint
                });
            style.max_chars = 512;
            let edit = ui.edit(editor, input.inset_xy(8., 0.), &mut self.draft, &style);
            submit = edit.submitted;
            if edit.changed {
                self.confirm_until = 0.;
            }
        }
        let button = rect(input.right() + 6., input.y, 116., 32.);
        if !busy
            && (capsule(
                ui,
                th,
                mix(key, 2),
                button,
                &t(if self.saved && self.draft.trim().is_empty() {
                    "Check key"
                } else {
                    "Check & save"
                }),
                Tone::Accent,
            )
            .clicked
                || submit)
        {
            self.start(provider);
            *ui.edit_state(editor) = Default::default();
            ui.animate();
        }
        if remove {
            let confirmed = ui.st.time < self.confirm_until;
            if confirmed {
                ui.wake_in(self.confirm_until - ui.st.time);
            }
            if capsule(
                ui,
                th,
                mix(key, 3),
                rect(button.right() + 6., input.y, 78., 32.),
                &t(if confirmed { "Confirm" } else { "Remove" }),
                Tone::Plain,
            )
            .clicked
            {
                if confirmed {
                    self.status = Some(provider.remove());
                    self.saved = self.status != Some(Connection::Missing);
                    self.confirm_until = 0.;
                    self.draft.clear();
                    *ui.edit_state(editor) = Default::default();
                } else {
                    self.confirm_until = ui.st.time + 4.;
                }
                ui.animate();
            }
        }
    }
}

impl Form<'_, '_, '_> {
    pub(super) fn connections(&mut self, s: &mut Settings, keys: &mut [KeyField; 3]) {
        let google = s.ai_provider != "openrouter";
        for (i, (provider, search)) in [
            (Provider::Gemini, "Google Gemini API key connection"),
            (Provider::Groq, "Groq API key connection"),
            (Provider::OpenRouter, "OpenRouter API key connection"),
        ]
        .into_iter()
        .enumerate()
        {
            let active = google != (provider == Provider::OpenRouter);
            if self.visible(7, search) && (active || !self.query.is_empty()) {
                keys[i].draw(self, provider);
            } else {
                keys[i].poll(self.ui);
            }
        }
        if google && self.visible(7, "Gemini Groq model") {
            let catalog = &mut keys[0].models;
            let key = id("preferences.ai.model");
            let b = self.next();
            let button = rect(b.right() - 198., b.y + 9., 186., 32.);
            self.label(b, "Chat model", "", 204.);
            if let Some(i) = self.menu.picked(key) {
                if let Some((selected, _)) = catalog.choices.get(i) {
                    s.ai_gemini_model = selected.clone();
                    self.changed = true;
                }
            }
            catalog.sync();
            let model = &s.ai_gemini_model;
            let label = if model == pixo_ai::openrouter::DEFAULT_MODEL {
                t("Automatic")
            } else {
                catalog.title(model, true).into_owned()
            };
            if capsule(
                self.ui,
                self.th,
                key,
                button,
                &format!("{label}  ▾"),
                Tone::Plain,
            )
            .clicked
            {
                catalog.populate(model, true);
                self.menu.open(
                    self.ui,
                    key,
                    button,
                    catalog
                        .choices
                        .iter()
                        .map(|(k, name)| MenuItem::new(name).checked(k == model))
                        .collect(),
                );
            }
        } else if !google && self.visible(7, "OpenRouter model") {
            self.text("OpenRouter model", &mut s.ai_model);
        }
    }
}

#[test]
fn both_provider_fields_accept_input_and_reject_wrong_keys_locally() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let off = g.offscreen(906, 710, 1.).unwrap();
    let mut panel = Panel::default();
    panel.select("ai");
    let mut settings = Settings::default();
    let mut input = pixo_ui::Input::default();
    input.focused = true;
    input.mouse_in = true;
    let mut state = pixo_ui::UiState::default();
    for (idx, y) in [310., 416.].into_iter().enumerate() {
        for i in 0..6 {
            input.mouse = pixo_ui::pt(360., y);
            input.pressed[0] = i == 1;
            input.down[0] = i == 1;
            input.released[0] = i == 2;
            if i == 3 {
                input.text = "invalid-test-input".into();
            }
            if i == 4 {
                input.keys.push(pixo_ui::KeyPress {
                    vk: 13,
                    ctrl: false,
                    shift: false,
                    alt: false,
                    repeat: false,
                });
            }
            let mut ui = Ui::begin(off.begin(&g), &mut input, &mut state, (idx * 6 + i) as f64);
            panel.draw(&mut ui, &mut settings, 906., 710., false);
            off.end(&g, ui.end()).unwrap();
            if i == 3 {
                assert_eq!(panel.providers[idx].draft, "invalid-test-input");
            }
            input.end_frame();
        }
        assert_eq!(panel.providers[idx].status, Some(Connection::WrongType));
        assert!(panel.providers[idx].busy.is_none());
        assert!(panel.providers[idx].draft.is_empty());
    }
}
