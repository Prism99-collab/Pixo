//! Handle conversation keys before the multiline editor consumes them.
use super::*;

impl ChatPanel {
    pub(super) fn last_question(&self) -> Option<(usize, &str, bool)> {
        self.chat
            .as_ref()?
            .messages
            .iter()
            .enumerate()
            .rev()
            .find_map(|(i, m)| {
                if m["role"] != "user" || !m["auto"].is_null() {
                    return None;
                }
                let text = assistant::visible_text(m)?;
                let retryable = m["dispatch"].is_null()
                    && m["had_attachment"] != true
                    && pixo_search::command_scope::parse(text).is_none()
                    && matches!(assistant::request(text), Request::Chat | Request::Web(_));
                Some((i, text, retryable))
            })
    }
    pub(super) fn shortcuts(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let key = id("chat.prompt");
        if std::mem::take(&mut self.dock.restore_focus) {
            ui.set_focus(key);
            ui.edit_state(key).to_end(&self.prompt);
        }
        if self.voice.busy() || self.dock.sheet != Sheet::None {
            return;
        }
        if self.command_list_visible() && ui.has_focus(key) {
            self.command_keys(ui, cx);
            return;
        }
        if self.pending.is_none() && self.prompt.is_empty() && ui.has_focus(key) && ui.take_key(90,true,false) {
            self.undo_last(cx);
            return;
        }
        if self.pending.is_none() && ui.has_focus(key)
            && ui.input.keys.iter().any(|k| k.vk == 86 && k.ctrl && !k.shift && !k.alt && !k.repeat)
            && pixo_tools::clipboard::has_pasted_image() && ui.take_key(86, true, false)
        {
            self.pick_attachment(cx, attachment::Source::Paste);
            return;
        }
        let scroll_key = if self.local.is_some() {
            id("chat.local")
        } else {
            id("chat.transcript")
        };
        let step = if ui.take_key(33, false, false) {
            Some(-0.85 * ui.st.scroll(scroll_key).viewport)
        } else if ui.take_key(34, false, false) {
            Some(0.85 * ui.st.scroll(scroll_key).viewport)
        } else if ui.take_key(38, true, false) {
            Some(-48.)
        } else if ui.take_key(40, true, false) {
            Some(48.)
        } else if ui.take_key(36, true, false) {
            Some(-f32::MAX)
        } else if ui.take_key(35, true, false) {
            Some(f32::MAX)
        } else {
            None
        };
        if let Some(step) = step {
            let scroll = ui.st.scroll(scroll_key);
            scroll.go(scroll.target + step);
            self.jump_to_reply = false;
            ui.animate();
        }
        if ui.take_key(67, true, true)
            || (!ui.edit_state(key).has_selection() && ui.take_key(67, true, false))
        {
            if let Some(answer) = self
                .local
                .as_ref()
                .map(|v| v.text.as_str())
                .or_else(|| self.last_answer())
            {
                pixo_sound::play(if pixo_ui::win::set_clipboard_text(answer) {
                    "Copy"
                } else {
                    "Oops"
                });
            }
        }
        if self.pending.is_some() {
            return;
        }
        let retry = ui.take_key(82, true, false);
        if retry || (self.prompt.is_empty() && ui.take_key(38, false, false)) {
            let Some((index, question, safe)) = self.last_question() else {
                return;
            };
            // Avoid discarding an unrelated draft. Recall side-effecting prompts
            // for review only, never repeat an ambiguous submission.
            if !self.prompt.is_empty() && self.prompt.trim() != question {
                return;
            }
            self.prompt = question.into();
            ui.edit_state(key).to_end(&self.prompt);
            ui.set_focus(key);
            if retry && safe {
                self.ask_with_context(cx, Some(index));
            }
            ui.animate();
        }
    }
}
