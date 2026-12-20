//! AI suggestions are transient. A provider sees this note only after an explicit
//! request. The worker cannot change notes or add to chat history.
use super::*;
use pixo_ai::{
    keys,
    openrouter::{self, Ask},
};
use serde_json::json;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, TryRecvError},
};

#[derive(Default)]
pub(super) struct Rewrite {
    review: Option<Review>,
    undo: Option<(Note, Note)>,
}
struct Review {
    before: Note,
    kind: &'static str,
    provider: &'static str,
    model: String,
    stage: Stage,
}
enum Stage {
    Confirm,
    Waiting(Job),
    Preview(Note),
    Error(&'static str),
}
struct Job {
    cancel: Arc<AtomicBool>,
    rx: Receiver<Result<String, &'static str>>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

fn same_text(a: &Note, b: &Note) -> bool {
    a.id == b.id && a.title == b.title && a.body == b.body && a.auto_titled == b.auto_titled
}

fn proposal(before: &Note, kind: &str, text: &str) -> Option<Note> {
    let text = text.trim();
    if text.is_empty() || text.contains('\0') || text.len() > 128_000 {
        return None;
    }
    let mut next = before.clone();
    match kind {
        "title" => {
            next.title = notes::clean_ai_title(text)?;
            next.auto_titled = true;
        }
        "sum" => next.body = format!("✦ {}\n\n{}", text.replace(['\r', '\n'], " "), before.body),
        "tidy" | "list" => next.body = text.to_owned(),
        _ => return None,
    }
    Some(next)
}

fn ask(note: &Note, kind: &str, model: &str) -> Ask {
    Ask {
        model: model.into(),
        messages: vec![
            json!({"role":"system","content":notes::ai_system_prompt(kind)}),
            json!({"role":"user","content":notes::ai_user_prompt(&note.title,&note.body)}),
        ],
        temperature: Some(if kind == "title" { 0.4 } else { 0.3 }),
        effort: Some("low".into()),
        ..Default::default()
    }
}

fn begin(review: &Review, wake: Wake) -> Stage {
    let provider = review.provider;
    let request = ask(&review.before, review.kind, &review.model);
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let (tx, rx) = mpsc::channel();
    let worker = std::thread::Builder::new()
        .name("note-suggestion".into())
        .spawn(move || {
            if cfg!(test) || flag.load(Ordering::Acquire) {
                return;
            }
            let turn = openrouter::stream_for_provider(
                provider,
                &request,
                Arc::new(|_| {}),
                Arc::new(|| {}),
                &flag,
            );
            if flag.load(Ordering::Acquire) {
                return;
            }
            let result = if turn.error.is_none() && !turn.text.trim().is_empty() {
                Ok(turn.text)
            } else {
                Err("Could not generate a suggestion. Check AI settings.")
            };
            if tx.send(result).is_ok() {
                wake();
            }
        });
    if worker.is_err() {
        return Stage::Error("Could not start the AI worker.");
    }
    Stage::Waiting(Job { cancel, rx })
}

fn replace(store: &Arc<Notes>, note: &mut Note, from: &Note, to: &Note, ui: &mut Ui) -> bool {
    if !same_text(note, from) {
        return false;
    }
    let Some(saved) = store.replace_reviewed(from, to, now_unix()) else {
        return false;
    };
    *note = saved;
    for (field, value) in [("note.title", &note.title), ("note.body", &note.body)] {
        let edit = ui.edit_state(id(field));
        *edit = Default::default();
        edit.to_end(value);
    }
    ui.set_focus(id("note.body"));
    ui.animate();
    true
}

impl Rewrite {
    pub(super) fn toolbar(
        &mut self,
        ui: &mut Ui,
        cx: &Cx,
        r: Rect,
        store: &Arc<Notes>,
        note: &mut Note,
    ) {
        let th = cx.th;
        if self
            .undo
            .as_ref()
            .is_some_and(|(_, after)| !same_text(note, after))
        {
            self.undo = None;
        }
        let available = if self.undo.is_some() { r.w - 58. } else { r.w };
        let width = available / 4.;
        for (i, (kind, label)) in [
            ("tidy", "Tidy up"),
            ("sum", "Summarize"),
            ("list", "Make a list"),
            ("title", "Title"),
        ]
        .into_iter()
        .enumerate()
        {
            let b = rect(r.x + i as f32 * width, r.y, width - 3., r.h);
            let hit = row_button(ui, th, id("note.ai") + i as u64, b);
            let color = if kind == "title" && notes::wants_auto_title(note) {
                th.accent
            } else {
                th.dim
            };
            ui.cv.text(
                &t(label),
                b,
                &th.text(11.).color(color).center().middle().trim(),
            );
            ui.tip(&hit, b, &t("Preview an AI suggestion"));
            if hit.clicked {
                let provider = keys::choose(&cx.settings.ai_provider);
                let model = if provider == "gemini" {
                    &cx.settings.ai_gemini_model
                } else {
                    &cx.settings.ai_model
                };
                let stage = if note.body.len() + note.title.len() > 32_000 {
                    Stage::Error("Note too long. Shorten the note first.")
                } else if !keys::has_key() {
                    Stage::Error("Connect an AI provider in Settings first.")
                } else {
                    Stage::Confirm
                };
                self.review = Some(Review {
                    before: note.clone(),
                    kind,
                    provider,
                    model: model.clone(),
                    stage,
                });
                ui.animate();
            }
        }
        if let Some((before, after)) = &self.undo {
            if capsule(
                ui,
                th,
                id("note.ai.undo"),
                rect(r.right() - 56., r.y, 56., r.h),
                &t("Undo"),
                Tone::Plain,
            )
            .clicked
            {
                let _ = replace(store, note, after, before, ui);
                self.undo = None;
            }
        }
    }
    pub(super) fn review(
        &mut self,
        ui: &mut Ui,
        cx: &mut Cx,
        r: Rect,
        store: &Arc<Notes>,
        note: &mut Note,
        wake: Option<&Wake>,
    ) -> bool {
        let Some(review) = &mut self.review else {
            return false;
        };
        if !cx.settings.ai_chat || !same_text(&review.before, note) {
            self.review = None;
            return false;
        }
        let th = cx.th;
        if let Stage::Waiting(job) = &review.stage {
            let next = match job.rx.try_recv() {
                Ok(Ok(answer)) => Some(match proposal(&review.before, review.kind, &answer) {
                    Some(value) => Stage::Preview(value),
                    None => Stage::Error("Invalid AI response. Your note was left unchanged."),
                }),
                Ok(Err(error)) => Some(Stage::Error(error)),
                Err(TryRecvError::Disconnected) => Some(Stage::Error("The AI worker stopped.")),
                Err(TryRecvError::Empty) => None,
            };
            if let Some(stage) = next {
                review.stage = stage;
                ui.st.scroll(id("note.ai.preview")).jump(0.);
            }
        }
        let provider = if review.provider == "gemini" {
            "Gemini / Groq"
        } else {
            "OpenRouter"
        };
        let (heading,body,action)=match &review.stage{
            Stage::Confirm=>("AI suggestions",format!("Send this note’s title and text to {provider}? You can review the result before applying changes."),"Generate"),
            Stage::Waiting(_)=>("AI suggestions",t("Preparing a suggestion…"),""),
            Stage::Preview(after)=>if review.kind=="title"{("Suggested title",after.title.clone(),"Apply")}else{("Preview",after.body.clone(),"Apply")},
            Stage::Error(error)=>("AI suggestions",t(error),"Settings"),
        };
        ui.cv.text(
            &t(heading),
            rect(r.x, r.y, r.w, 24.),
            &th.title(13.).middle(),
        );
        let viewport = rect(r.x, r.y + 29., r.w, r.h - 62.);
        let key = id("note.ai.preview");
        ui.scroll_begin(key, viewport);
        let style = th.text(12.).wrap();
        let h = ui.cv.measure(&body, &style, r.w - 14.).h.ceil() + 3.;
        ui.cv
            .text(&body, rect(r.x, viewport.y, r.w - 14., h), &style);
        ui.scroll_end(key, viewport, h, &th.dim.into());
        let y = r.bottom() - 27.;
        if capsule(
            ui,
            th,
            id("note.ai.cancel"),
            rect(r.x, y, 88., 27.),
            &t("Cancel"),
            Tone::Plain,
        )
        .clicked
        {
            self.review = None;
            ui.set_focus(id("note.body"));
            ui.animate();
            return true;
        }
        if !action.is_empty()
            && capsule(
                ui,
                th,
                id("note.ai.action"),
                rect(r.right() - 94., y, 94., 27.),
                &t(action),
                Tone::Accent,
            )
            .clicked
        {
            match &review.stage {
                Stage::Confirm => {
                    if keys::choose(&cx.settings.ai_provider) != review.provider || !keys::has_key()
                    {
                        review.stage = Stage::Error("Provider changed. Review AI settings first.");
                    } else if let Some(w) = wake {
                        review.stage = begin(review, w.clone());
                    } else {
                        review.stage = Stage::Error("Notes are still loading.");
                    }
                }
                Stage::Preview(after) => {
                    if replace(store, note, &review.before, after, ui) {
                        self.undo = Some((review.before.clone(), note.clone()));
                        self.review = None;
                    } else {
                        review.stage =
                            Stage::Error("The note changed. Open it again before applying.");
                    }
                }
                Stage::Error(_) => {
                    cx.cmds.push(Cmd::OpenPrefs("AI chat".into()));
                    self.review = None;
                }
                _ => {}
            }
            ui.animate();
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn proposals_preserve_the_original_and_keep_notes_out_of_chat() {
        let mut note = Note::new(0);
        note.body = "Meet at 7".into();
        let title = proposal(&note, "title", "\"Team dinner.\"").unwrap();
        assert_eq!(title.title, "Team dinner");
        assert_eq!(title.body, note.body);
        assert!(!note.auto_titled && title.auto_titled);
        assert_eq!(
            proposal(&note, "sum", "Short\nsummary").unwrap().body,
            "✦ Short summary\n\nMeet at 7"
        );
        assert_eq!(
            proposal(&note, "list", "- Dinner").unwrap().body,
            "- Dinner"
        );
        assert!(proposal(&note, "tidy", " ").is_none());
        assert!(proposal(&note, "title", &"a".repeat(61)).is_none());
        let request = ask(&note, "tidy", "m");
        assert!(request.tools.is_empty());
        assert_eq!(request.messages.len(), 2);
        assert_eq!(request.messages[1]["content"], "Meet at 7");
        assert_eq!(note.body, "Meet at 7");
    }
    #[test]
    fn cancel_drops_job_and_blocks_provider_switch() {
        let cancel = Arc::new(AtomicBool::new(false));
        let job = Job {
            cancel: cancel.clone(),
            rx: mpsc::channel().1,
        };
        drop(job);
        assert!(cancel.load(Ordering::Acquire));
        for provider in ["gemini", "openrouter"] {
            let turn = openrouter::stream_for_provider(
                provider,
                &Ask::default(),
                Arc::new(|_| {}),
                Arc::new(|| {}),
                &cancel,
            );
            assert_eq!(turn.error.as_deref(), Some("Cancelled"));
        }
        let turn = openrouter::stream_for_provider(
            "invalid",
            &Ask::default(),
            Arc::new(|_| {}),
            Arc::new(|| {}),
            &Arc::new(AtomicBool::new(false)),
        );
        assert_eq!(turn.error.as_deref(), Some("Unsupported AI provider"));
    }

    #[test]
    #[ignore = "requires an empty isolated PIXO_DATA folder"]
    fn reviewed_apply_undo_rejects_stale_notes() {
        assert!(pixo_core::paths::is_test_copy());
        assert!(!pixo_core::paths::data("notes.json").exists());
        let store = Notes::load(pixo_core::no_wake());
        let key = store.new_note(now_unix());
        store.edit(&key, "", "First draft", now_unix());
        let before = store.get(&key).unwrap();
        let after = proposal(&before, "tidy", "After review").unwrap();
        store.toggle_pin(&key);
        assert!(
            store
                .replace_reviewed(&before, &after, now_unix())
                .unwrap()
                .pinned
        );
        assert_eq!(
            store
                .replace_reviewed(&after, &before, now_unix())
                .unwrap()
                .body,
            "First draft"
        );
        store.edit(&key, "Manual title", "First draft", now_unix());
        assert!(store
            .replace_reviewed(&before, &after, now_unix())
            .is_none());
        store.edit(&key, "", "Newer draft", now_unix());
        assert!(store
            .replace_reviewed(&before, &after, now_unix())
            .is_none());
        assert_eq!(store.get(&key).unwrap().body, "Newer draft");
        store.flush();
    }
}
