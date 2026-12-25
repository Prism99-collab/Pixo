//! Keep small, field-level edits. A slider drag counts as one edit.
use super::*;
use serde_json::Value;
use std::collections::VecDeque;

struct Field {
    key: String,
    before: Option<Value>,
    after: Option<Value>,
}

#[derive(Default)]
pub(super) struct History {
    stack: VecDeque<Vec<Field>>,
    start: Option<Box<Settings>>,
    edited: bool,
    feedback_until: f64,
    saved: bool,
}

impl History {
    pub(super) fn begin(&mut self, ui: &Ui, s: &Settings) {
        let input = &ui.input;
        if input.pressed[0]
            || (self.start.is_none()
                && (input.released[0]
                    || !input.keys.is_empty()
                    || !input.text.is_empty()
                    || input.wheel != 0.
                    || input.pressed[1]))
        {
            self.start = Some(Box::new(s.clone()));
            self.edited = false;
        }
    }
    pub(super) fn end(&mut self, ui: &mut Ui, s: &Settings, changed: bool) {
        if changed {
            self.feedback_until = 0.;
            self.edited = true;
        }
        if ui.input.down[0] {
            return;
        }
        if let Some(before) = self.start.take() {
            if self.edited {
                self.record(&before, s);
                ui.animate();
            }
        }
    }
    fn record(&mut self, before: &Settings, after: &Settings) {
        let (Ok(Value::Object(a)), Ok(Value::Object(b))) =
            (serde_json::to_value(before), serde_json::to_value(after))
        else {
            return;
        };
        let mut fields = Vec::new();
        for key in a.keys().chain(b.keys().filter(|key| !a.contains_key(*key))) {
            if a.get(key) != b.get(key) && !matches!(key.as_str(), "PhoneToken" | "LastPage") {
                fields.push(Field {
                    key: key.clone(),
                    before: a.get(key).cloned(),
                    after: b.get(key).cloned(),
                });
            }
        }
        if fields.is_empty() {
            return;
        }
        if self.stack.len() >= 16 {
            self.stack.pop_front();
        }
        self.stack.push_back(fields);
    }
    fn undo(&mut self, s: &mut Settings) -> bool {
        let Ok(Value::Object(mut current)) = serde_json::to_value(&*s) else {
            return false;
        };
        while let Some(edit) = self.stack.pop_back() {
            // Never overwrite a newer change from the notch or a background service.
            if edit.iter().any(|f| current.get(&f.key) != f.after.as_ref()) {
                continue;
            }
            for field in edit {
                if let Some(v) = field.before {
                    current.insert(field.key, v);
                } else {
                    current.remove(&field.key);
                }
            }
            if let Ok(restored) = serde_json::from_value(Value::Object(current)) {
                *s = restored;
                return true;
            }
            break;
        }
        false
    }
    pub(super) fn header(
        &mut self,
        ui: &mut Ui,
        th: &Theme,
        s: &mut Settings,
        right: f32,
        menu: bool,
    ) -> bool {
        let undo = rect(right - 156., 17., 66., 32.);
        let save = rect(right - 84., 17., 84., 32.);
        let enabled = !self.stack.is_empty();
        if !enabled {
            ui.push_alpha(0.4);
        }
        let back = capsule(ui, th, id("prefs.undo"), undo, &t("Undo"), Tone::Plain);
        if !enabled {
            ui.pop();
        }
        let show = ui.st.time < self.feedback_until;
        let pulse = ui.fade(id("prefs.save.confirm"), show, 0.18);
        if show {
            ui.wake_in(self.feedback_until - ui.st.time);
        }
        let label = if !show {
            "Save"
        } else if self.saved {
            "Saved"
        } else {
            "Retry"
        };
        let confirm = capsule(ui, th, id("prefs.save"), save, &t(label), Tone::Accent);
        if pulse > 0. && self.saved {
            ui.cv.fill_rrect(
                rect(save.cx() - 20. * pulse, save.bottom() - 4., 40. * pulse, 2.),
                1.,
                th.ink.a(pulse),
            );
        }
        if menu {
            return false;
        }
        if confirm.clicked || ui.take_key(83, true, false) {
            self.saved = s.save_now();
            self.feedback_until = ui.st.time + 1.6;
            ui.animate();
        }
        if enabled && back.clicked {
            self.feedback_until = 0.;
            ui.set_focus(0);
            return self.undo(s);
        }
        false
    }
}

#[test]
fn undo_preserves_unrelated_updates_and_handles_defaults() {
    let mut edits = History::default();
    let a = Settings::default();
    let mut b = a.clone();
    b.idle_icon_size = 22;
    b.notch_width = 312.;
    edits.record(&a, &b);
    b.theme = "mono".into();
    assert!(edits.undo(&mut b));
    assert_eq!(
        (b.idle_icon_size, b.notch_width, b.theme.as_str()),
        (17, 0., "mono")
    );
    assert!(!edits.undo(&mut b));
}
