//! Inline connection setup. Chat drafts never double as credential input.
use super::*;
use crate::preferences::KeyField;
use keys::Provider;

#[derive(Default)]
pub(super) struct Setup {
    fields: [KeyField; 3],
    tab: usize,
    clear_prompt_history: bool,
}

impl ChatPanel {
    pub(super) fn connection_command(&mut self, text: &str) -> bool {
        let supplied = keys::kind_of(text);
        let tab = match supplied.unwrap_or(text) {
            "groq" if supplied.is_some() => 1,
            "gemini" if supplied.is_some() => 0,
            "openrouter" if supplied.is_some() => 2,
            "/groq" => 1,
            "/key" | "/gemini" => 0,
            "/openrouter" => 2,
            _ => return false,
        };
        let mut setup = Setup {
            tab,
            ..Default::default()
        };
        if supplied.is_some() {
            setup.fields[tab].prefill(text);
            setup.clear_prompt_history = true;
        }
        self.setup = Some(Box::new(setup));
        self.prompt.clear();
        self.dock.sheet = Sheet::None;
        true
    }

    pub(super) fn open_setup(&mut self, cx: &Cx) {
        self.setup = Some(Box::new(Setup {
            tab: match cx.settings.ai_provider.as_str() {
                "openrouter" => 2,
                "groq" => 1,
                _ if keys::has_groq_key() && !keys::has_gemini_key() => 1,
                _ => 0,
            },
            ..Default::default()
        }));
        self.dock.sheet = Sheet::None;
    }

    pub(super) fn draw_setup(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let setup = self.setup.as_mut().unwrap();
        if std::mem::take(&mut setup.clear_prompt_history) {
            *ui.edit_state(id("chat.prompt")) = Default::default();
        }
        let th = cx.th;
        let width = r.w.min(446.);
        let x = r.cx() - width * 0.5;
        let y = r.cy() - 98.;
        ui.cv.text(
            &t("Connect AI"),
            rect(x, y, width, 24.),
            &th.text(16.).semibold().middle(),
        );
        if let Some(i) = pixo_kit::tab_segment(
            ui,
            th,
            id("chat.provider"),
            rect(x, y + 29., width, 26.),
            &["Gemini", "Groq", "OpenRouter"],
            setup.tab,
        ) {
            setup.tab = i;
            ui.animate();
        }
        let provider = [Provider::Gemini, Provider::Groq, Provider::OpenRouter][setup.tab];
        let field = &mut setup.fields[setup.tab];
        field.card(ui, th, rect(x, y + 61., width, 98.), provider);
        let verified = field.verified();
        let mut leave = capsule(
            ui,
            th,
            id("chat.setup.back"),
            rect(x, y + 167., 86., 28.),
            &t("Back"),
            Tone::Plain,
        )
        .clicked;
        if verified {
            let via = if provider == Provider::OpenRouter {
                "openrouter"
            } else {
                "gemini"
            };
            let label = if provider == Provider::Groq && !keys::has_gemini_key() {
                "Use Groq"
            } else if provider == Provider::Groq
                || provider == Provider::Gemini && keys::has_groq_key()
            {
                "Use Gemini + Groq"
            } else if provider == Provider::Gemini {
                "Use Gemini"
            } else {
                "Use OpenRouter"
            };
            if capsule(
                ui,
                th,
                id("chat.setup.use"),
                rect(x + width - 162., y + 167., 162., 28.),
                &t(label),
                Tone::Accent,
            )
            .clicked
            {
                cx.settings.ai_provider = via.into();
                if via == "gemini" {
                    cx.settings.ai_gemini_model = openrouter::DEFAULT_MODEL.into();
                }
                keys::choose(via);
                cx.cmds.push(Cmd::SettingsChanged);
                leave = true;
            }
        } else {
            ui.cv.text(
                &t("Only the key is sent for verification."),
                rect(x + 96., y + 167., width - 96., 28.),
                &th.text_dim(11.).middle().trim(),
            );
        }
        if leave {
            self.setup = None;
            self.dock.restore_focus = true;
            ui.animate();
        }
    }
}

#[test]
fn groq_command_and_key_go_to_setup_without_a_provider_request() {
    let mut panel = ChatPanel::default();
    for text in ["/groq", "gsk_abcdefghijklmnopqrstuv"] {
        panel.prompt = text.into();
        assert!(panel.connection_command(text));
        assert!(panel.prompt.is_empty());
        assert_eq!(panel.setup.as_ref().unwrap().tab, 1);
        assert!(panel.pending.is_none() && panel.chat.is_none());
    }
    assert!(!panel.connection_command("groq"));
}
