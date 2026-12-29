mod actions;
mod cards;
mod agent;
mod attachment;
mod assistant;
mod commands;
mod conversation;
mod dispatch;
mod dock;
mod hands;
mod history;
mod keyboard;
mod chart;
mod market;
mod rich;
mod trail;
mod reminders;
mod setup;
mod screen;
mod selection;
pub(crate) mod spotify;
mod steps;
mod launch;
mod pc;
pub(crate) use pc::Diagnostics;
mod proposals;
mod recipient;
#[cfg(test)]
mod tests;
mod voice;
mod welcome;
use crate::search_page::input;
use assistant::{Local, Request};
use dock::{Dock, Sheet};
use pixo_ai::{
    chat_store::{self, ChatSession},
    keys,
    openrouter::{self, Ask},
};
use pixo_core::{loc::t, time::now_unix, Wake};
use pixo_kit::{capsule, row_button, Cmd, Cx, Tone};
use pixo_ui::{id, rect, Paint, Rect, Ui};
use serde_json::json;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver},
    Arc,
};
enum Reply {
    Chat(ChatSession),
    Local(Local),
    /// The local parser couldn't place it: the AI's tool loop takes the same request.
    Agent,
}
struct Pending {
    progress: Option<cards::Card>,
    ready: Option<Result<Reply, String>>,
    submitted: Option<String>,
    cancel: Arc<AtomicBool>,
    rx: Receiver<Result<Reply, String>>,
    pieces: Receiver<String>,
}
impl Pending {
    // The global stop shortcut must expire even when neither chat surface paints.
    fn running(&mut self) -> bool {
        if self.ready.is_none() {
            self.ready = match self.rx.try_recv() {
                Ok(reply) => Some(reply),
                Err(mpsc::TryRecvError::Disconnected) => Some(Err(t("No reply"))),
                Err(mpsc::TryRecvError::Empty) => None,
            };
        }
        self.ready.is_none()
    }
}
impl Drop for Pending {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}
pub type SharedChat = std::rc::Rc<std::cell::RefCell<ChatPanel>>;
#[derive(Default)]
pub struct ChatPanel {
    pub popped: bool,
    pub(crate) notes: crate::note_panel::SharedNotes,
    note_result: Option<Receiver<Result<(), &'static str>>>,
    pub(crate) pc: Option<pc::Diagnostics>,
    pub(crate) notifications: Option<std::sync::Weak<pixo_notify::notify::Notifications>>,
    setup: Option<Box<setup::Setup>>,
    voice: voice::Voice,
    wake: Option<Wake>,
    engine: Option<Arc<pixo_search::engine::SearchEngine>>,
    attachment: attachment::Attachment,
    selection: selection::Selection,
    pub(crate) web_link: Option<pixo_media::WebLink>,
    prompt: String,
    partial: String,
    rich: rich::Replies,
    /// The replies whose steps are unfolded.
    trail_open: std::collections::HashSet<u64>,
    local: Option<Local>,
    dock: Dock,
    pub leave: bool,
    appeared: Option<f64>,
    face: crate::face::Reactions,
    orbit: f32,
    orbit_at: f64,
    jump_to_reply: bool,
    chat: Option<ChatSession>,
    recent: Vec<chat_store::Info>,
    recent_rx: Option<std::sync::mpsc::Receiver<Vec<chat_store::Info>>>,
    resume_requested: bool,
    resume_rx: Option<std::sync::mpsc::Receiver<Option<ChatSession>>>,
    layout: conversation::Layout,
    stream: conversation::Stream,
    card_icons: pixo_page_clipboard::icons::Cache,
    history_search: history::History,
    pending: Option<Pending>,
    link: agent::Link,
    confirm_play: Option<String>,
    reminder_review: Option<reminders::Review>,
    memory_undo:Option<pixo_ai::memory::Change>,
    reminder_undo: Option<reminders::Undo>,
    command_index: usize,
    open_models: bool,
    action_note: Option<(&'static str, f64)>,
    error: String,
}
/// Settings invokes this callback on its worker, keeping disk and network off the UI thread.
pub fn settings_asker() -> pixo_page_settings::Asker {
    use pixo_page_settings::AskError;
    Arc::new(|system, question| {
        let settings = pixo_core::settings::Settings::load();
        let provider = keys::choose(&settings.ai_provider);
        if !keys::has_key() {
            return Err(AskError::NoKey);
        }
        let ask = Ask {
            model: if provider == "gemini" {
                settings.ai_gemini_model
            } else {
                settings.ai_model
            },
            messages: vec![
                json!({"role":"system","content":system}),
                json!({"role":"user","content":question}),
            ],
            ..Default::default()
        };
        let turn = openrouter::stream_for_provider(
            provider,
            &ask,
            Arc::new(|_| {}),
            Arc::new(|| {}),
            &Arc::new(AtomicBool::new(false)),
        );
        if turn.error.is_some() || turn.text.trim().is_empty() {
            Err(AskError::Failed)
        } else {
            Ok(turn.text)
        }
    })
}
impl ChatPanel {
    /// Stage a user-reviewed prompt. Never submit or overwrite work in progress.
    pub fn prepare_draft(&mut self, draft: String) -> bool {
        if draft.trim().is_empty()
            || self.attachment.active()
            || !self.prompt.is_empty()
            || self.pending.is_some()
            || self.voice.busy()
            || self.local.is_some()
            || !self.error.is_empty()
        {
            return false;
        }
        self.voice.stop();
        self.voice.dictated = false;
        self.cancel_resume();
        self.prompt = draft;
        self.dock.sheet = Sheet::None;
        self.dock.restore_focus = true;
        true
    }

    fn playing_request(&self) -> bool {
        self.pending
            .as_ref()
            .and_then(|job| job.submitted.as_deref())
            .map(dispatch::direct)
            .and_then(spotify::query)
            .is_some()
    }

    pub fn pinned(&self) -> bool {
        (self.dock.pinned || self.playing_request() || self.asking()) && !self.popped
    }

    pub fn unpin(&mut self) {
        self.dock.pinned = false;
    }

    fn continue_search(&mut self, enabled: bool, now: i64) {
        let recent = enabled && self.chat.as_ref().is_some_and(|c| {
            (0..=1800).contains(&now.saturating_sub(c.updated)) && c.user_turns() > 0
        });
        if !recent {
            self.replace_transcript(None);
            self.jump_to_reply = false;
        }
    }

    pub fn ask_search(&mut self, query: &str, ui: &mut Ui, cx: &mut Cx) {
        if self.prepare_draft(query.trim().to_owned()) {
            if !commands::command(query) {
                self.continue_search(cx.settings.ai_continue, now_unix());
            }
            self.submit_prompt(ui,cx);
        }
    }

    pub fn set_engine(&mut self, engine: Arc<pixo_search::engine::SearchEngine>) {
        self.engine = Some(engine);
    }
    fn cancel_resume(&mut self) {
        self.resume_requested = false;
        self.resume_rx = None;
    }

    pub fn resume(&mut self) {
        self.resume_requested = true;
        self.poll_recent(true);
    }

    fn request_recent(&mut self, enabled: bool) {
        self.cancel_resume();
        self.recent_rx = None;
        if !enabled {
            self.recent.clear();
            return;
        }
        let Some(wake) = self.wake.clone() else { return };
        let (tx, rx) = std::sync::mpsc::channel();
        if std::thread::Builder::new().name("pixo-recent-chats".into()).spawn(move || {
            if tx.send(chat_store::recent(32)).is_ok() { wake(); }
        }).is_ok() {
            self.recent_rx = Some(rx);
        }
    }

    fn poll_recent(&mut self, enabled: bool) {
        use std::sync::mpsc::TryRecvError::Empty;
        if !enabled {
            self.request_recent(false);
            return;
        }
        if self.chat.is_some() || self.pending.is_some() || !self.prompt.is_empty() || self.attachment.active() {
            self.cancel_resume();
        }
        if let Some(rx) = &self.recent_rx {
            match rx.try_recv() {
                Err(Empty) => return,
                result => self.recent = result.unwrap_or_default(),
            }
            self.recent_rx = None;
        }
        if std::mem::take(&mut self.resume_requested) {
            if let (Some(info), Some(wake)) = (self.recent.first(), self.wake.clone()) {
                let key = info.id.clone();
                let (tx, rx) = std::sync::mpsc::channel();
                if std::thread::Builder::new().name("pixo-resume-chat".into()).spawn(move || {
                    if tx.send(chat_store::load(&key)).is_ok() { wake(); }
                }).is_ok() {
                    self.resume_rx = Some(rx);
                }
            }
        }
        if let Some(rx) = &self.resume_rx {
            match rx.try_recv() {
                Err(Empty) => return,
                Ok(Some(chat)) => {
                    self.replace_transcript(Some(chat));
                    self.jump_to_reply = true;
                }
                _ => {}
            }
            self.resume_rx = None;
        }
    }

    pub fn enter(&mut self, w: Wake, history: bool) {
        self.wake = Some(w);
        self.appeared = None;
        self.leave = false;
        if !history || self.recent_rx.is_none() {
            self.request_recent(history);
        }
    }
    fn ask(&mut self, cx: &Cx) {
        self.ask_with_context(cx, None);
    }
    fn ask_with_context(&mut self, cx: &Cx, retry: Option<usize>) {
        self.cancel_resume();
        if self.attachment.active() || self.pending.is_some() || self.prompt.trim().is_empty() {
            return;
        }
        let Some(wake) = self.wake.clone() else {
            return;
        };
        self.voice.stop();
        self.voice.spoken_turn = std::mem::take(&mut self.voice.dictated);
        self.selection = Default::default();
        let text = self.prompt.trim().to_owned();
        if commands::command(&text) {
            self.error=t("Type the command in the chat box.");
            return;
        }
        if self.connection_command(&text) {
            return;
        }
        if self.personal(cx, &text, retry.is_some()) { return; }
        if retry.is_none() && self.pc_request(cx, &text, wake.clone()) { return; }
        if self.plan_steps(cx,&text,retry.is_some()) {return;}
        if self.dispatch_request(cx, &text, retry.is_some()) {return;}
        self.local = None;
        self.dock.sheet = Sheet::None;
        self.error.clear();
        let settings = cx.settings.clone();

        if matches!(
            text.as_str(),
            "/find" | "/app" | "/web" | "/rule" | "/note" | "/remember"
        ) {
            self.error = t("Add details after the command.");
            return;
        }
        if self.handle_reminder(&text, cx, retry.is_some()) {
            wake();
            return;
        }
        let request = assistant::request(&text);
        if let Request::Spotify(track) = request {
            if retry.is_some() {
                self.error = t("Enter the command again to play music.");
                return;
            }
            if !settings.ai_chat || !settings.ai_tools {
                self.error = t("Enable AI chat and tools in Preferences.");
                return;
            }
            if settings.ai_confirm
                && settings.ai_ask == "changes"
                && self.confirm_play.take().as_deref() != Some(&text)
            {
                self.confirm_play = Some(text.clone());
                self.error =
                    format!("Open Spotify and play “{track}”? Press Enter again to confirm.");
                return;
            }
        }
        if !matches!(request, Request::Chat | Request::Web(_)) {
            let engine = self.engine.clone();
            let agent = self.agent_allowed(cx);
            let fresh = retry.is_none();
            let (tx, rx) = mpsc::channel();
            let cancel = Arc::new(AtomicBool::new(false));
            let flag = cancel.clone();
            self.partial.clear();
            self.pending = Some(Pending {
                progress: None,
                ready: None,
                submitted: Some(self.prompt.clone()),
                cancel,
                rx,
                pieces: mpsc::channel().1,
            });
            std::thread::spawn(move || {
                if flag.load(Ordering::Acquire) {
                    return;
                }
                let mut result = Local::default();
                match assistant::request(&text) {
                    Request::Spotify(query) => {
                        let reply = spotify::play(query, &flag).map(|text| {
                            Reply::Local(Local {
                                text,
                                ..Default::default()
                            })
                        });
                        let _ = tx.send(reply);
                        wake();
                        return;
                    }
                    Request::Find(q, app) if settings.ai_tools => {
                        if let Some(e) = engine.filter(|_| !q.is_empty()) {
                            result = steps::lookup(&e, q, app, fresh);
                            result.app = app;
                            // "open the newest Rihanna song" is no app name: the AI takes it.
                            if app && agent && result.entries.is_empty() && result.action.is_none()
                                && !e.apps_loading() && keys::has_key() {
                                let _ = tx.send(Ok(Reply::Agent));
                                wake();
                                return;
                            }
                        } else {
                            result.text = t("Enter a name and check the Search index.");
                        }
                    }
                    Request::Find(..) => result.text = t("Enable AI tools in Preferences."),
                    Request::Memory if settings.ai_memory => {
                        result.memories = pixo_ai::memory::all().into_iter().rev().collect();
                        if result.memories.is_empty() {
                            result.text = t("No memories saved yet.");
                        }
                    }
                    Request::Remember(item, kind) if settings.ai_memory => {
                        (result.text,result.memory_change)=pixo_ai::memory::remember_reviewed(item,kind);
                    }
                    _ => result.text = t("Enable memory in AI preferences."),
                }
                let _ = tx.send(Ok(Reply::Local(result)));
                wake();
            });
            return;
        }
        self.provider_turn(cx, wake, retry, None);
    }

    /// The tool loop can take a request the local parser couldn't place.
    fn agent_allowed(&self, cx: &Cx) -> bool {
        cx.settings.ai_chat && cx.settings.ai_tools && !self.attachment.active()
    }

    fn provider_turn(
        &mut self,
        cx: &Cx,
        wake: Wake,
        retry: Option<usize>,
        follow: Option<(usize, &str)>,
    ) {
        if dispatch::private_request(self.prompt.trim()) {
            self.error = t(if self.attachment.active() {
                "Remove keys or local commands before asking about an attachment."
            } else {
                "Keys and local commands stay on this PC. Check the command and try again."
            });
            return;
        }
        let settings = cx.settings.clone();
        let provider = keys::choose(&cx.settings.ai_provider);
        if !keys::has_key() {
            self.open_setup(cx);
            return;
        }
        if self.attachment.picture()
            && provider == "gemini"
            && (settings.ai_gemini_model.starts_with("groq:") || !keys::has_gemini_key())
        {
            self.error = t("Select a Gemini or OpenRouter vision model for this picture. Your draft is still here.");
            return;
        }
        let mut chat = self.chat.clone().unwrap_or_else(ChatSession::new);
        if let Some(index) = retry {
            // Replace only the copied context. Keep the original reply on Stop or failure.
            chat.messages.truncate(index);
        }
        let prompt = follow.map_or(self.prompt.trim(), |(_, text)| text).to_owned();
        if chat.messages.is_empty() {
            chat.title = prompt.chars().take(60).collect();
        }
        chat.messages.push(json!({"role":"user","content":prompt.as_str()}));
        chat.model = if provider == "gemini" {
            cx.settings.ai_gemini_model.clone()
        } else {
            cx.settings.ai_model.clone()
        };
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        self.error.clear();
        let (chunks, pieces) = mpsc::channel();
        self.partial.clear();
        self.jump_to_reply = true;
        self.pending = Some(Pending {
            progress: None,
            ready: None,
            submitted: Some(if follow.is_some() {
                prompt.clone()
            } else {
                self.prompt.clone()
            }),
            cancel,
            rx,
            pieces,
        });
        let file = self.attachment.payload();
        // The C# tool loop: a fresh request may act. A retry or a follow-up only talks, so an action never repeats.
        let acting = settings.ai_chat && (settings.ai_tools || settings.ai_web || settings.ai_memory)
            && file.is_none() && retry.is_none() && follow.is_none();
        let job = acting.then(|| agent::Job {
            notes: Some((self.notes.clone(), wake.clone())),
            settings: settings.clone(),
            provider,
            engine: self.engine.clone(),
            notifications: self.notifications.clone(),
            web_link: self.web_link.clone(),
            user: prompt.clone(),
            seen: chat.messages.iter().filter(|m| m["role"] == "user").filter_map(|m| m["content"].as_str()).collect::<Vec<_>>().join("\n"),
            tx: self.connect_agent(),
            cancel: flag.clone(),
            hands: Default::default(),
        });
        let proposal = (!acting && settings.ai_chat && settings.ai_tools && file.is_none()
            && retry.is_none() && follow.is_none() && proposals::eligible(&prompt))
            .then(|| (prompt.clone(), self.engine.clone()));
        if file.is_some() {
            if let Some(last) = chat.messages.last_mut() {
                last["had_attachment"] = json!(true);
            }
        }
        let follow_index = follow.map(|(index, _)| index);
        let history = cx.settings.ai_history;
        chat_store::set_keep_days(cx.settings.ai_keep_days);
        std::thread::spawn(move || {
            let started = std::time::Instant::now();
            let mut messages = chat.messages.clone();
            if let Some(index) = follow_index {
                // Scope a follow-up to this reply without erasing newer turns from history.
                if let Some(last) = messages.pop() {
                    messages.truncate(index + 1);
                    messages.push(last);
                }
            }
            let ask = match assistant::ask_with(&settings, chat.model.clone(), messages, &flag, job.is_some()).and_then(|mut ask| {
                if let Some(file) = file {
                    attachment::apply(&file, &mut ask)?;
                } else if let Some((text, _)) = &proposal {
                    proposals::offer(&mut ask, text);
                }
                Ok(ask)
            }) {
                Ok(a) => a,
                Err(e) => {
                    let _ = tx.send(Err(e));
                    wake();
                    return;
                }
            };
            if flag.load(Ordering::Acquire) {
                return;
            }
            let notify = wake.clone();
            if let Some(mut job) = job {
                let on_text: openrouter::OnText = Arc::new(move |piece| {
                    if chunks.send(piece.to_owned()).is_ok() {
                        notify();
                    }
                });
                let result = agent::run(&mut job, ask, on_text);
                drop(job); // its line to the chat closes: nothing more waits for a click
                if flag.load(Ordering::Acquire) {
                    return;
                }
                let result = result.map(|(text, steps, model, sources)| {
                    // The steps stay in the reply, so the next turn knows what was really done.
                    let content = if steps.is_empty() {
                        text
                    } else {
                        // (two spaces: each step keeps its own line in the reply)
                        format!("{}\n\n{text}", steps.iter().map(|s| format!("▸ {s}")).collect::<Vec<_>>().join("  \n"))
                    };
                    let mut sources = sources;
                    let mut seen = std::collections::HashSet::new();
                    sources.retain(|(_, url)| seen.insert(url.clone()));
                    sources.truncate(12);
                    chat.messages.push(json!({"role":"assistant","content":content,"model":model,"ms":started.elapsed().as_millis() as u64,"sources":sources}));
                    chat.updated = now_unix();
                    if history {
                        chat_store::save(&chat);
                    }
                    Reply::Chat(chat)
                });
                let _ = tx.send(result);
                wake();
                return;
            }
            let turn = openrouter::stream_for_provider(
                provider,
                &ask,
                Arc::new(move |piece| {
                    if chunks.send(piece.to_owned()).is_ok() {
                        notify();
                    }
                }),
                Arc::new(|| {}),
                &flag,
            );
            if flag.load(Ordering::Acquire) {
                return;
            }
            let result = if let Some(err) = turn.error {
                Err(err)
            } else if !turn.calls.is_empty() {
                match proposal {
                    Some((text, engine)) => proposals::review(&text, &turn.calls, engine.as_deref(),
                        settings.ai_web, &settings.ai_search_engine).map(Reply::Local),
                    None => Err(t("Unexpected action. Nothing was run.")),
                }
            } else if turn.text.is_empty() {
                Err(t("No reply"))
            } else {
                chat.messages
                    .push(json!({"role":"assistant","content":turn.text,"model":turn.model,"ms":started.elapsed().as_millis() as u64}));
                chat.updated = now_unix();
                if history {
                    chat_store::save(&chat);
                }
                Ok(Reply::Chat(chat))
            };
            let _ = tx.send(result);
            wake();
        });
    }
    pub fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        if let Some(rx) = &self.note_result {
            let status = match rx.try_recv() {
                Ok(Ok(())) => Some("Saved to Notes"),
                Ok(Err(e)) => Some(e),
                Err(mpsc::TryRecvError::Disconnected) => Some("Could not save note"),
                Err(mpsc::TryRecvError::Empty) => None,
            };
            if let Some(message) = status {
                self.note_result = None;
                self.action_note = Some((message, ui.st.time + 2.5));
            }
        }
        self.poll_recent(cx.settings.ai_history);
        let th = cx.th;
        if self.dock.sheet != Sheet::History || !cx.settings.ai_history {
            self.history_search.reset();
        }
        let x = r.x;

        if self.error.is_empty() || self.reminder_review.as_ref().is_some_and(|r| r.text != self.prompt.trim()) {
            self.reminder_review = None;
        }
        if self.error.is_empty() || self.confirm_play.as_deref() != Some(self.prompt.trim()) {
            self.confirm_play = None;
        }
        if self.playing_request() && !cx.settings.ai_tools {
            self.pending = None;
            self.error = t("AI tools are off.");
        }
        if !cx.settings.ai_chat {
            self.voice.stop();
            self.setup = None;
            self.pending = None;
            self.partial.clear();
            if capsule(
                ui,
                th,
                id("chat.enable"),
                rect(r.cx() - 72., r.cy() + 14., 144., 28.),
                &t("AI settings"),
                Tone::Accent,
            )
            .clicked
            {
                cx.cmds.push(Cmd::OpenPrefs("AI chat".into()));
            }
            ui.cv.text(
                &t("Enable AI chat in Settings"),
                r,
                &th.text(12.).middle().center(),
            );
            return;
        }
        if self.setup.is_some() {
            self.draw_setup(ui, cx, r);
            return;
        }
        self.poll_agent(cx);
        if let Some(job) = &mut self.pending {
            let clear_prompt = job.submitted.as_ref() == Some(&self.prompt);
            for piece in job.pieces.try_iter() {
                self.partial.push_str(&piece);
            }
            job.running();
            match job.ready.take() {
                Some(Ok(Reply::Local(mut result))) => {
                    if let Some(change)=result.memory_change.take(){
                        self.reminder_undo=None;
                        self.memory_undo=Some(change);
                        result.reversible = true;
                        result.text.push_str("\n\n/undo · 10 min");
                    }
                    self.local = Some(result);
                    if clear_prompt {
                        self.prompt.clear();
                        *ui.edit_state(id("chat.prompt")) = Default::default();
                    }
                    self.pending = None;
                    ui.st.scroll(id("chat.local")).jump(0.);
                    self.run_safe_steps(cx);
                    self.open_browser_now(cx);
                }
                Some(Ok(Reply::Chat(c))) => {
                    self.attachment = Default::default();
                    if clear_prompt {
                        self.prompt.clear();
                        *ui.edit_state(id("chat.prompt")) = Default::default();
                    }
                    self.replace_transcript(Some(c));
                    if cx.settings.ai_speak == "always"
                        || cx.settings.ai_speak == "voice" && self.voice.spoken_turn
                    {
                        self.read_reply(cx);
                    }
                    self.jump_to_reply = self.jump_to_reply
                        || (ui.input.wheel == 0. && ui.st.scroll(id("chat.transcript")).at_bottom());
                    self.partial.clear();
                    self.pending = None;
                }
                Some(Ok(Reply::Agent)) => {
                    self.pending = None;
                    match self.wake.clone() {
                        Some(wake) if clear_prompt => self.provider_turn(cx, wake, None, None),
                        _ => {}
                    }
                }
                Some(Err(e)) => {
                    self.error = e;
                    self.pending = None;
                }
                _ => {}
            }
        }
        if cx.current && self.pending.is_none() && ui.take_key(78, true, false) {
            self.new_chat(ui, cx);
        }
        if cx.current && !cx.menu.is_open() {
            self.shortcuts(ui, cx);
        }
        let body = self.prompt_row(ui, cx, r);
        self.poll_attachment(cx);
        let body = self.file_row(ui, cx, body);
        self.draw_dock(ui, cx, rect(r.x, r.bottom() - 32., r.w, 32.));
        if self.voice_view(ui, cx, body) {
            return;
        }
        if self.pending.is_some() {
            if let Some(card) = self.pending.as_ref().and_then(|p| p.progress.as_ref()) {
                card.draw(ui, cx.th, body, &mut self.card_icons, self.wake.as_ref(), true);
                return;
            }
            let body = self.approval(ui, cx, body);
            self.transcript(ui, cx, body);
            self.dock_face(ui, cx, body);
            return;
        }
        if !self.error.is_empty() {
            ui.cv.text(
                &self.error,
                rect(x, body.y, body.w, body.h - 31.),
                &th.text(12.).wrap(),
            );
            if capsule(
                ui,
                th,
                id("chat.dismiss"),
                rect(x, body.bottom() - 28., 86., 25.),
                &t("Dismiss"),
                Tone::Plain,
            )
            .clicked
            {
                self.error.clear();
            }
            if capsule(
                ui,
                th,
                id("chat.setup"),
                rect(x + 92., body.bottom() - 28., 100., 25.),
                &t("AI settings"),
                Tone::Plain,
            )
            .clicked
            {
                cx.cmds.push(Cmd::OpenPrefs("AI chat".into()));
            }
            return;
        }
        if self.command_list_visible() {
            self.draw_commands(ui,cx,body);
            return;
        }
        if self.sheet(ui, cx, body) {
            return;
        }
        if self.dock.sheet == Sheet::Export {
            let y = body.y;
            let msg = self.last_answer().unwrap_or("").to_owned();
            if cx.settings.ai_tools {
                ui.cv.text(
                    &t("Save the last reply to Downloads"),
                    rect(x, y + 2., body.w, 26.),
                    &th.text(12.).middle(),
                );
                for (i, (name, ext)) in [
                    ("Word", "docx"),
                    ("Excel", "xlsx"),
                    ("PDF", "pdf"),
                    ("Slides", "pptx"),
                ]
                .into_iter()
                .enumerate()
                {
                    if capsule(
                        ui,
                        th,
                        id("chat.format") + i as u64,
                        rect(x + (body.w + 4.) * i as f32 / 4., y + 35., (body.w - 12.) / 4., 30.),
                        &t(name),
                        Tone::Plain,
                    )
                    .clicked
                    {
                        self.dock.sheet = Sheet::None;
                        let Some(wake) = self.wake.clone() else {
                            return;
                        };
                        let data = msg.to_owned();
                        let (tx, rx) = mpsc::channel();
                        let flag = Arc::new(AtomicBool::new(false));
                        self.partial.clear();
                        self.pending = Some(Pending {
                            progress: None,
                            ready: None,
                            submitted: None,
                            cancel: flag.clone(),
                            rx,
                            pieces: mpsc::channel().1,
                        });
                        std::thread::spawn(move || {
                            let file = pixo_core::paths::downloads_dir()
                                .join(format!("Pixo-{}.{ext}", ChatSession::new().id));
                            let text =
                                match pixo_docs::writer::write_with(&file, &data, false, &flag) {
                                    Ok(()) => format!("Saved to {}", file.display()),
                                    Err(e) => e,
                                };
                            let _ = tx.send(Ok(Reply::Local(Local {
                                text,
                                ..Default::default()
                            })));
                            wake();
                        });
                        return;
                    }
                }
            }
            return;
        }
        if self.action_view(ui,cx,body) {return;}
        if let Some(result) = &mut self.local {
            if capsule(
                ui,
                th,
                id("chat.local.back"),
                rect(body.right() - 70., body.y, 70., 23.),
                &t("Back"),
                Tone::Plain,
            )
            .clicked
            {
                self.local = None;
                return;
            }
            if cx.settings.ai_tools {
                if let Some(action) = &result.pc_action {
                    if capsule(ui, th, id("chat.pc.action"), rect(body.right()-200.,body.y,124.,23.), &t(action.label()), Tone::Accent).clicked {
                        cx.cmds.push(action.command());
                        self.local = None;
                        return;
                    }
                }
            }
            if result.reversible && (self.memory_undo.is_some() || self.reminder_undo.is_some())
                && capsule(ui, th, id("chat.local.undo"), rect(body.right()-152.,body.y,76.,23.), &t("Undo"), Tone::Accent).clicked
                && cx.current {
                self.undo_last(cx);
                return;
            }
            let mut b = rect(x, body.y + 27., body.w, body.h - 27.);
            if let Some(card) = &result.receipt {
                if b.h >= 115. {
                    card.draw(ui, th, rect(b.x, b.y, b.w, 70.), &mut self.card_icons, self.wake.as_ref(), false);
                    b.y += 77.;
                    b.h -= 77.;
                }
            }
            let key = id("chat.local");
            let mut fill_prompt = None;
            if let Some(rows) = result.routines.as_ref() {
                let add = capsule(ui, th, id("routine.new"), rect(body.right()-172.,body.y,96.,23.), &t("New routine"), Tone::Selected);
                if add.clicked {
                    let mut name = "Work".to_string();
                    for i in 2..=rows.len()+2 {
                        if !rows.iter().any(|(key,_)| key.eq_ignore_ascii_case(&name)) { break; }
                        name = format!("Work {i}");
                    }
                    fill_prompt=Some(format!("/routine {name} = volume 30 then open Pixo Hardware"));
                }
            }
            ui.cv.text(
                &t(if result.routines.is_some() {"Personal routines"}else{"On this PC"}),
                rect(x, body.y, body.w - if result.routines.is_some() {178.} else if result.pc_action.is_some() { 205. } else if result.reversible { 158. } else { 78. }, 23.),
                &th.text(12.).semibold().middle().trim().color(th.accent),
            );
            ui.scroll_begin(key, b);
            let style = th.text(12.).wrap();
            let mut top = if result.reversible {
                let h = ui.cv.measure(&result.text, &style, b.w - 36.).h + 24.;
                ui.cv.fill_rrect(rect(x, b.y, b.w-12., h), 11., th.ink.a(0.055));
                ui.cv.fill_rrect(rect(x, b.y+12., 3., h-24.), 1.5, th.accent);
                ui.cv.text(&result.text, rect(x+12., b.y+12., b.w-36., h-24.), &style);
                h
            } else {
                let h = ui.cv.measure(&result.text, &style, b.w - 12.).h;
                ui.cv.text(&result.text, rect(x, b.y, b.w - 12., h), &style);
                h
            };
            if let Some(rows)=result.routines.as_ref() {
                top+=9.;
                for (i,(name,steps)) in rows.iter().enumerate(){
                    let r=rect(x,b.y+top,b.w-12.,46.);
                    if ui.visible(r){
                        let hit=row_button(ui,th,id("routine.row")+i as u64,rect(r.x,r.y,r.w-125.,r.h));
                        if hit.clicked{fill_prompt=Some(format!("/routine {name} = {steps}"));}
                        ui.tip(&hit,r,&t("Edit routine"));
                        ui.cv.text(name,rect(r.x+4.,r.y,r.w-132.,22.),&th.text(13.).semibold().middle().trim());
                        ui.cv.text(steps,rect(r.x+4.,r.y+22.,r.w-132.,19.),&th.text_dim(11.).middle().trim());
                        for (verb,label,dx) in [("/run","Review",124.),("/forget","Remove",62.)] {
                            if capsule(ui,th,id(verb)+i as u64,rect(r.right()-dx,r.y+10.,60.,26.),&t(label),Tone::Plain).clicked{
                                fill_prompt=Some(format!("{verb} {name}"));
                            }
                        }
                    }
                    top+=50.;
                }

            }
            let mut remove = None;
            if !cx.settings.ai_memory {
                result.memories.clear();
            }
            for (i, m) in result.memories.iter().enumerate() {
                let h = ui.cv.measure(m, &style, b.w - 100.).h.max(29.);
                ui.cv.text(m, rect(x, b.y + top, b.w - 100., h), &style);
                let armed = result.confirm == Some(i);
                if capsule(
                    ui,
                    th,
                    id("chat.forget") + i as u64,
                    rect(b.right() - 90., b.y + top, 78., 25.),
                    &t(if armed { "Confirm" } else { "Forget" }),
                    Tone::Plain,
                )
                .clicked
                {
                    if armed {
                        remove = Some(i);
                    } else {
                        result.confirm = Some(i);
                    }
                }
                top += h + 8.;
            }
            if let Some(i) = remove {
                self.memory_undo=None;
                pixo_ai::memory::remove(&result.memories.remove(i));
                result.confirm = None;
                if result.memories.is_empty() {
                    result.text = t("No memories saved yet.");
                }
                ui.animate();
            }
            for (i, (name, path)) in result.entries.iter().enumerate() {
                let item = rect(x, b.y + top + 4., b.w - 12., 40.);
                if row_button(ui, th, id("chat.match") + i as u64, item).clicked
                    && cx.settings.ai_tools
                {
                    let target = if result.app {
                        Some(path.as_str())
                    } else {
                        std::path::Path::new(path).parent().and_then(|p| p.to_str())
                    };
                    if !target.is_some_and(crate::search_page::launch) {
                        self.error = t("Unable to open this location.");
                    } else if result.app && cx.settings.ai_memory && cx.settings.search_learn {
                        if let (Some(engine), Some(query)) = (&self.engine, &result.app_query) {
                            engine.remember_app_pick(query, path);
                        }
                    }
                }
                ui.cv.text(
                    name,
                    rect(x + 6., item.y, item.w - 12., 20.),
                    &th.text(12.).semibold().middle().trim(),
                );
                ui.cv.text(
                    path,
                    rect(x + 6., item.y + 20., item.w - 12., 18.),
                    &th.text_dim(11.).middle().trim(),
                );
                top += 45.;
            }
            ui.scroll_end(key, b, top, &Paint::from(th.dim));
            if fill_prompt.is_some() && !self.prompt.is_empty() { self.error=t("Clear your draft first."); }
            if let Some(text)=fill_prompt.filter(|_|cx.current&&self.prompt.is_empty()){
                self.prompt=text;
                ui.set_focus(id("chat.prompt"));
                ui.edit_state(id("chat.prompt")).to_end(&self.prompt);
                if self.prompt.starts_with("/run "){self.ask(cx);}
                ui.animate();
            }
            return;
        }

        if cx.current && self.selection_view(ui, cx, body) { return; }
        if self.chat.is_some() {
            self.transcript(ui, cx, body);
            self.dock_face(ui, cx, body);
        } else {
            self.welcome(ui, cx, body);
        }
    }
}
