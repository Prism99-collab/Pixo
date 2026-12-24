//! Explicit reminder requests stay local, including when there is no API key.
use super::*;
use crate::reminders::{display, schedule, store};
use pixo_core::time::{local_now, unix_from_local};
use pixo_search::intent::{self, Do};
use pixo_tools::reminders::Reminder;
use std::time::Instant;

pub(super) struct Review {
    pub text: String,
    started: Instant,
    items: Vec<Reminder>,
}

pub(super) enum Undo {
    Reminders { before: Vec<Reminder>, after: Vec<Reminder> },
    Model { provider: String, before: String, after: String, changed: Instant },
}
impl ChatPanel {
    pub(super) fn undo_last(&mut self,cx:&mut Cx){
        if let Some(change)=self.memory_undo.take(){
            self.local_note(t(if cx.settings.ai_memory && change.undo() {"Memory change undone."}
                else {"Memory is off, changed or expired. Nothing was undone."}));
        } else if matches!(self.reminder_undo, Some(Undo::Model { .. })) {
            let Some(Undo::Model { provider, before, after, changed }) = self.reminder_undo.take() else { return };
            let model = if provider == "openrouter" {
                &mut cx.settings.ai_model
            } else {
                &mut cx.settings.ai_gemini_model
            };
            let valid = provider == cx.settings.ai_provider && *model == after && changed.elapsed().as_secs() < 600;
            if valid {
                *model = before;
                cx.cmds.push(Cmd::SettingsChanged);
            }
            self.local_note(t(if valid { "Model change undone." } else { "Model changed or expired. Nothing was undone." }));
        } else {
            self.undo_reminders();
        }
    }
    pub(super) fn undo_reminders(&mut self) {
        let message = match self.reminder_undo.take() {
            None => "No recent change to undo.",
            Some(Undo::Reminders { before, after }) if store().restore_reviewed(&after, &before, now_unix()) => "Reminder change undone.",
            Some(_) => "Reminders changed or expired. Nothing was undone.",
        };
        self.local_note(t(message));
    }

    pub(super) fn handle_reminder(&mut self, text: &str, cx: &Cx, retry: bool) -> bool {
        let previous = self.reminder_review.take();
        let lower = text.to_ascii_lowercase();
        if text.starts_with('/')
            || !["remind", "alarm", "remember "]
                .iter()
                .any(|w| lower.contains(w))
        {
            return false;
        }
        let tasks = intent::parse(text, &local_now());
        let [task] = tasks.as_slice() else {
            return false;
        };
        if !matches!(task.kind, Do::Remind | Do::Reminders | Do::CancelReminders)
            || (lower.starts_with("remember ") && task.at.is_none())
        {
            return false;
        }
        let s = &cx.settings;
        if !s.ai_chat || !s.ai_tools {
            self.error = t("Enable AI chat and tools in Preferences.");
            return true;
        }
        if retry && task.kind != Do::Reminders {
            self.error = t("Send a new request to change reminders.");
            return true;
        }
        let snapshot = store().snapshot();
        if snapshot.unreadable {
            self.error = t("Cannot read reminders");
            return true;
        }
        let items = snapshot.items;
        let reviewed = previous.is_some_and(|r| {
            r.text == text && r.started.elapsed().as_secs() < 15 && r.items == items
        });
        let mut reversible = false;
        let body = match task.kind {
            Do::Remind => {
                let what = task.text.as_deref().unwrap_or("").trim();
                let Some(at) = task
                    .at
                    .as_ref()
                    .map(unix_from_local)
                    .filter(|at| *at > now_unix() && !what.is_empty())
                else {
                    self.error = t(
                        "Include a task and future time, e.g. remind me to stretch in 20 minutes.",
                    );
                    return true;
                };
                if s.ai_confirm && s.ai_ask == "changes" && !reviewed {
                    self.reminder_review = Some(Review {
                        text: text.into(),
                        started: Instant::now(),
                        items,
                    });
                    self.error = format!(
                        "{} · {} · {}",
                        what,
                        display(at),
                        t("Press Enter again to confirm")
                    );
                    return true;
                }
                let Cmd::Notice { title, .. } = schedule(what, at) else {
                    return true;
                };
                if !items.iter().any(|r| r.text == what && r.at == at) {
                    let mut after = items.clone();
                    after.push(Reminder {text: what.into(), at});
                    after.sort_by_key(|r| r.at);
                    if store().snapshot().items == after {
                        reversible = true;
                        self.memory_undo=None;
                        self.reminder_undo = Some(Undo::Reminders {before: items, after});
                    }
                }
                format!("{title} · {}\n{what}", display(at))
            }
            _ if items.is_empty() => t("No reminders"),
            Do::CancelReminders => {
                if !reviewed {
                    self.error = format!(
                        "{} ({})? {}",
                        t("Cancel all reminders"),
                        items.len(),
                        t("Press Enter again to confirm")
                    );
                    self.reminder_review = Some(Review {
                        text: text.into(),
                        started: Instant::now(),
                        items,
                    });
                    return true;
                }
                match store().clear_reviewed(&items) {
                    Some(count) => {
                        reversible = true;
                        self.memory_undo=None;
                        self.reminder_undo = Some(Undo::Reminders {before: items, after: Vec::new()});
                        format!("{} · {count}", t("Reminders cancelled"))
                    },
                    None => t("Reminders changed. Review again."),
                }
            }
            _ => items
                .iter()
                .map(|r| format!("{}   {}", display(r.at), r.text))
                .collect::<Vec<_>>()
                .join("\n"),
        };
        self.pending = Some(Pending {
            progress: None,
            ready: Some(Ok(Reply::Local(Local {
                text: body,
                reversible,
                ..Default::default()
            }))),
            submitted: Some(self.prompt.clone()),
            cancel: Arc::new(AtomicBool::new(false)),
            rx: mpsc::channel().1,
            pieces: mpsc::channel().1,
        });
        true
    }
}

#[test]
#[ignore = "requires a fresh isolated PIXO_DATA directory"]
fn local_chat_reminder_confirmation() {
    assert!(pixo_core::paths::is_test_copy());
    assert!(store().snapshot().items.is_empty());
    let mut panel = ChatPanel::default();
    panel.wake = Some(pixo_core::no_wake());
    let mut settings = pixo_core::settings::Settings::default();
    settings.ai_chat = true;
    settings.ai_tools = true;
    settings.ai_confirm = true;
    settings.ai_ask = "changes".into();
    let mut cmds = vec![];
    let mut menu = Default::default();
    let th = pixo_kit::Theme::for_key("mono", 12);
    let cx = Cx {
        th: &th,
        settings: &mut settings,
        cmds: &mut cmds,
        menu: &mut menu,
        current: true,
    };
    panel.prompt = "remind me to stretch in 20 minutes".into();
    panel.ask(&cx);
    assert!(panel.reminder_review.is_some() && store().snapshot().items.is_empty());
    panel.ask(&cx);
    assert_eq!(store().snapshot().items.len(), 1);
    panel.pending = None;
    panel.prompt = "show my reminders".into();
    panel.ask(&cx);
    assert!(
        matches!(panel.pending.take().unwrap().ready.as_ref(),Some(Ok(Reply::Local(r))) if r.text.contains("Stretch"))
    );
    panel.prompt = "cancel all my reminders".into();
    panel.ask(&cx);
    store().add("water", now_unix() + 600);
    panel.ask(&cx);
    assert_eq!(store().snapshot().items.len(), 2);
    panel.ask(&cx);
    assert!(store().snapshot().items.is_empty());
    panel.undo_reminders();
    assert_eq!(store().snapshot().items.len(), 2);
    panel.pending = None;
    panel.prompt = "cancel all my reminders".into();
    panel.ask(&cx);
    panel.ask(&cx);
    assert!(store().snapshot().items.is_empty());
    store().add("new task",now_unix()+300);
    panel.undo_reminders();
    assert_eq!(store().snapshot().items.len(), 1);
    assert_eq!(store().snapshot().items[0].text,"new task");
    store().clear();
    crate::reminders::flush();
}
