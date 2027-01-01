//! Keep small, field-level edits. A slider drag counts as one edit.
use super::*;
use pixo_core::profiles::Profiles;
use serde_json::Value;
use std::collections::VecDeque;

struct Field {
    key: String,
    before: Option<Value>,
    after: Option<Value>,
}

struct Edit {
    fields: Vec<Field>,
    profiles: Option<(Profiles, Profiles)>,
    owner: Option<pixo_core::profiles::Profile>,
}

impl Edit {
    fn belongs_to(&self, s: &Settings) -> bool {
        self.owner.as_ref().is_none_or(|p| p.same_snapshot(&s.profiles.items()[s.profiles.active()]))
            && self.profiles.as_ref().is_none_or(|(_, after)| after == &s.profiles)
    }
}

// Never expand the entire saved profile gallery into JSON on a slider edit.
// Gallery edits share their immutable snapshots with the current settings.
fn fields(s: &Settings) -> Result<Value, serde_json::Error> {
    let mut live = s.clone();
    live.profiles = Profiles::default();
    serde_json::to_value(live)
}

#[derive(Default)]
pub(super) struct History {
    stack: VecDeque<Edit>,
    redo: Vec<Edit>,
    start: Option<Box<Settings>>,
    edited: bool,
    feedback_until: f64,
    saved: bool,
    pending: Option<std::sync::mpsc::Receiver<bool>>,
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
            self.pending = None;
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
            (fields(before), fields(after))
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
        let profiles = (before.profiles != after.profiles)
            .then(|| (before.profiles.clone(), after.profiles.clone()));
        if fields.is_empty() && profiles.is_none() {
            return;
        }
        self.redo.clear();
        if self.stack.len() >= 16 {
            self.stack.pop_front();
        }
        // Matching values alone are insufficient when two profiles share a
        // color, shortcut or timing and the quick bar switched between them.
        let owner = profiles.is_none().then(|| after.profiles.items()[after.profiles.active()].clone());
        self.stack.push_back(Edit { fields, profiles, owner });
    }
    fn undo(&mut self, s: &mut Settings) -> bool {
        self.apply(s, false)
    }
    fn apply(&mut self, s: &mut Settings, redo: bool) -> bool {
        let Ok(Value::Object(mut current)) = fields(s) else {
            return false;
        };
        loop {
            // A quick switch must not consume the previous profile's undo
            // stack or fall through to a much older, unrelated action.
            let last = if redo { self.redo.last() } else { self.stack.back() };
            if !last.is_some_and(|edit| edit.belongs_to(s)) { return false; }
            let Some(mut edit) = (if redo { self.redo.pop() } else { self.stack.pop_back() }) else { return false };
            // Never overwrite a newer change from the notch or a background service.
            if edit.fields.iter().any(|f| current.get(&f.key) != f.after.as_ref()) {
                continue;
            }
            for field in &mut edit.fields {
                std::mem::swap(&mut field.before, &mut field.after);
                if let Some(v) = &field.after {
                    current.insert(field.key.clone(), v.clone());
                } else {
                    current.remove(&field.key);
                }
            }
            if let Ok(mut restored) = serde_json::from_value::<Settings>(Value::Object(current)) {
                restored.profiles = match edit.profiles.as_mut() {
                    Some((before, after)) => {
                        std::mem::swap(before, after);
                        after.clone()
                    }
                    None => std::mem::take(&mut s.profiles),
                };
                *s = restored;
                if redo { self.stack.push_back(edit); } else { self.redo.push(edit); }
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
    ) -> (bool, bool) {
        let save = rect(right - 84., 17., 84., 32.);
        let mut action = None;
        for (redo, key, label, glyph, offset, enabled) in [
            (false, "prefs.undo", "Undo", "\u{E7A7}", 154., self.stack.back().is_some_and(|e| e.belongs_to(s))),
            (true, "prefs.redo", "Redo", "\u{E7A6}", 120., self.redo.last().is_some_and(|e| e.belongs_to(s))),
        ] {
            let r = rect(right - offset, 17., 34., 32.);
            ui.push_disabled(!enabled);
            if !enabled { ui.push_alpha(0.36); }
            let hit = pixo_kit::circle_button(ui, th, id(key), r, glyph, 15.);
            if !enabled { ui.pop(); }
            ui.pop();
            if hit.hovered {
                ui.tip(&hit, r, &format!("{}  Ctrl + {}", t(label), if redo { "Y" } else { "Z" }));
            }
            if hit.clicked { action = Some(redo); }
        }
        if let Some(rx) = &self.pending {
            use std::sync::mpsc::TryRecvError;
            match rx.try_recv() {
                Err(TryRecvError::Empty) => ui.wake_in(0.05),
                result => {
                    self.saved = result.unwrap_or(false);
                    self.feedback_until = ui.st.time + 1.6;
                    self.pending = None;
                }
            }
        }
        let show = ui.st.time < self.feedback_until;
        let pulse = ui.fade(id("prefs.save.confirm"), show, 0.18);
        if show {
            ui.wake_in(self.feedback_until - ui.st.time);
        }
        let label = if self.pending.is_some() {
            "Saving…"
        } else if !show {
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
            return (false, false);
        }
        let requested = (confirm.clicked || ui.take_key(83, true, false)) && self.pending.is_none();
        if confirm.hovered {
            ui.tip(&confirm, save, &format!("{}  Ctrl + S", t("Save")));
        }
        // Editors own their typing history. A slider or switch can still
        // undo the last setting after focus has moved off a text box.
        if ui.st.engaged_editor == 0 && ui.st.visible_editor == 0 && ui.st.active == 0 {
            if ui.take_key(90, true, false) {
                action = Some(false);
            } else if ui.take_key(89, true, false) || ui.take_key(90, true, true) {
                action = Some(true);
            }
        }
        if let Some(redo) = action {
            self.feedback_until = 0.;
            self.pending = None;
            ui.set_focus(0);
            return (if redo { self.apply(s, true) } else { self.undo(s) }, false);
        }
        (false, requested)
    }

    pub(super) fn save(&mut self, ui: &mut Ui, s: &Settings) {
        self.pending = Some(s.save_tracked());
        self.feedback_until = 0.;
        ui.animate();
    }
}

#[test]
fn undo_does_not_change_another_profile_with_the_same_value() {
    let mut edits = History::default();
    let mut s = Settings::default();
    s.ui_volume = 15;
    pixo_core::profiles::create(&mut s, "Evening").unwrap();
    pixo_core::profiles::apply(&mut s, 0).unwrap();
    s.ui_volume = 55;
    let before = s.clone();
    s.ui_volume = 15;
    edits.record(&before, &s);
    pixo_core::profiles::apply(&mut s, 1).unwrap();
    assert!(!edits.undo(&mut s));
    assert_eq!(s.ui_volume, 15);
    pixo_core::profiles::apply(&mut s, 0).unwrap();
    s.ui_volume = 15;
    assert!(edits.undo(&mut s));
    assert_eq!(s.ui_volume, 55);
}

#[test]
fn redo_respects_external_changes_and_is_cleared_after_a_new_edit() {
    let mut edits = History::default();
    let a = Settings::default();
    let mut s = a.clone();
    s.notch_width = 312.;
    edits.record(&a, &s);
    assert!(edits.undo(&mut s));
    s.theme = "mono".into();
    assert!(edits.apply(&mut s, true));
    assert_eq!((s.notch_width, s.theme.as_str()), (312., "mono"));
    assert!(edits.undo(&mut s));
    s.notch_width = 400.;
    assert!(!edits.apply(&mut s, true));
    assert_eq!(s.notch_width, 400.);
    edits.record(&a, &s);
    assert!(edits.undo(&mut s));
    s.notch_height = 22.;
    edits.record(&a, &s);
    assert!(!edits.apply(&mut s, true));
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
