use super::*;
use crate::reminders::{display, schedule, store};
use pixo_core::time::{now_unix, unix_from_local};
use pixo_search::intent::{Do, Intent};
use pixo_tools::reminders::Reminder;

#[derive(Clone, PartialEq)]
pub(super) enum Op {
    Add(String, i64),
    Remove(Reminder),
    Clear(Vec<Reminder>),
    Example(String),
    Disabled,
}

pub(super) fn rows(intent: &Intent, armed: Option<&Op>) -> Option<Vec<(String, String, Action)>> {
    use Op::*;
    let row = |label: String, info: String, op: Op| (label, info, Action::Reminder(op));
    if intent.kind == Do::Remind {
        let text = intent.text.as_deref().unwrap_or("").trim();
        if text.is_empty() {
            return Some(vec![row(
                t("What should I remind you about?"),
                t("Edit"),
                Example("remind me to ".into()),
            )]);
        }
        if let Some(at) = intent.at.as_ref().map(unix_from_local) {
            return Some(vec![row(
                format!("{} · {text}", t("Remind me")),
                display(at),
                Add(text.into(), at),
            )]);
        }
        let now = now_unix();
        return Some(
            [10, 30, 60]
                .into_iter()
                .map(|minutes| {
                    row(
                        format!("{} {minutes} min · {text}", t("In")),
                        display(now + 60 * minutes),
                        Add(text.into(), now + 60 * minutes),
                    )
                })
                .collect(),
        );
    }
    if !matches!(intent.kind, Do::Reminders | Do::CancelReminders) {
        return None;
    }
    let snapshot = store().snapshot();
    if snapshot.unreadable {
        return Some(vec![row(
            t("Cannot read reminders"),
            t("Unavailable"),
            Disabled,
        )]);
    }
    if snapshot.items.is_empty() {
        return Some(vec![row(
            t("No reminders · create one"),
            t("New"),
            Example("remind me in 20 minutes to ".into()),
        )]);
    }
    if intent.kind == Do::CancelReminders {
        let count = snapshot.items.len();
        let op = Clear(snapshot.items);
        let prompt = if armed == Some(&op) {
            "Confirm cancel all"
        } else {
            "Cancel all reminders"
        };
        return Some(vec![row(
            format!("{} ({count})", t(prompt)),
            t("Review"),
            op,
        )]);
    }
    Some(
        snapshot
            .items
            .into_iter()
            .map(|item| {
                let info = display(item.at);
                let label = item.text.clone();
                let op = Remove(item);
                let title = if armed == Some(&op) {
                    format!("{} · {label}", t("Confirm cancel"))
                } else {
                    label
                };
                row(title, info, op)
            })
            .collect(),
    )
}

impl SearchPage {
    pub(super) fn reminder_action(&mut self, ui: &mut Ui, cx: &mut Cx, op: Op) {
        use Op::*;
        let report = match op {
            Disabled => return,
            Example(query) => {
                self.query = query;
                self.first = 0;
                self.selected = 0;
                self.focus_next = true;
                ui.edit_state(id("search.query")).to_end(&self.query);
                if let Some(index) = &mut self.index {
                    index.request(&self.query, self.launcher, self.scope);
                }
                ui.animate();
                return;
            }
            Add(text, at) => schedule(&text, at),
            _ if self
                .armed_reminder
                .as_ref()
                .is_none_or(|(a, until)| a != &op || *until <= ui.st.time) =>
            {
                self.armed_reminder = Some((op, ui.st.time + 4.));
                ui.wake_in(4.);
                ui.animate();
                return;
            }
            Remove(item) => {
                let count = store().remove(&item.text, item.at);
                crate::reminders::confirmation(
                    if count > 0 {
                        "Cancelled"
                    } else {
                        "Already removed"
                    },
                    item.at,
                )
            }
            Clear(expected) => {
                let store = store();
                let Some(count) = store.clear_reviewed(&expected) else {
                    self.armed_reminder = None;
                    return;
                };
                Cmd::Notice {
                    glyph: "\u{E7ED}".into(),
                    title: t("Reminders cancelled"),
                    sub: count.to_string(),
                }
            }
        };
        self.armed_reminder = None;
        self.query.clear();
        self.selected = 0;
        self.first = 0;
        cx.cmds.extend([Cmd::Close, report]);
    }
}
