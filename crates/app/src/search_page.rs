mod actions;
mod desktop;
mod launcher;
mod preview;
mod results;
mod shelf;
mod sources;
mod reminders;
use crate::{chat_panel::SharedChat, note_panel::NotePanel};
use pixo_core::{loc::t, Wake};
use pixo_kit::{capsule, field, fill_shape, row_button, Cmd, Cx, Page, Tone};
use pixo_search::{
    engine::{EngineOptions, SearchEngine},
    file_index::FileIndex,
    launcher::{Entry, LauncherIndex},
};
use pixo_ui::{id, rect, Rect, Ui};
use std::sync::Arc;
struct Index {
    apps: LauncherIndex,
    files: FileIndex,
    engine: Arc<SearchEngine>,
    gen: u64,
    sources: (u64, u32, bool),
    refresh_after: u64,
    desktop_hidden: bool,
    starter_source: Option<u64>,
    starters: Vec<Entry>,
}
impl Index {
    fn record_open(&self, settings: &pixo_core::settings::Settings, query: &str, e: &Entry) {
        if track_usage(settings, e.kind) {
            self.apps.used(e);
        }
        if settings.search_learn {
            self.apps.picked(query, e);
        }
        if settings.search_recent {
            self.apps.searched(query);
        }
    }

    fn request(&mut self, text: &str, shortcut: bool, scope: launcher::Scope) {
        self.sources = (self.apps.revision(), self.files.revision(), self.files.ready());
        self.refresh_after = pixo_core::time::tick_ms() + 1000;
        self.gen = if shortcut {
            self.engine.query_kind(text, scope.kind())
        } else {
            self.engine.query(text)
        };
    }
}

fn track_usage(settings: &pixo_core::settings::Settings, kind: pixo_search::launcher::Kind) -> bool {
    // Frequent apps needs app counts only. Never log documents for that tile list.
    settings.search_learn || settings.search_frequent && kind == pixo_search::launcher::Kind::App
}

#[derive(Clone)]
enum Action {
    Command(Cmd),
    Reminder(reminders::Op),
    Recent,
    QuickNote(String),
    Note(String),
    Open(Entry),
    Clip(u64),
    Window(isize,u32),
    Copy(String),
    Web(String),
    Theme(&'static str),
    Desktop(bool),
    Preview(&'static str),
}
/// Alt+Space temporarily shares the renderer with the regular Search page.
/// Store its return position in memory only. Never persist queries or pending submits.
#[derive(Default)]
struct SearchVisit {
    query: String,
    desktop_active: bool,
    selected: usize,
    first: usize,
    full_chat: bool,
    actions: Option<actions::Actions>,
}

#[derive(Default)]
pub struct SearchPage {
    pub wake: Option<Wake>,
    pub launcher_index: Arc<std::sync::OnceLock<LauncherIndex>>,
    tab: usize,
    query: String,
    index: Option<Index>,
    sources: sources::Sources,
    selected: usize,
    first: usize,
    notes: NotePanel,
    pub chat: SharedChat,
    error: bool,
    launcher: bool,
    scope: launcher::Scope,
    parked: Option<SearchVisit>,
    desktop: desktop::Desktop,
    reset_editor: bool,
    full_chat: bool,
    focus_next: bool,
    icons: pixo_page_clipboard::icons::Cache,
    paused: bool,
    pending_submit: bool,
    armed_reminder: Option<(reminders::Op, f64)>,
    recall: Option<usize>,
    last_hidden: Option<String>,
    face: crate::face::Reactions,
    smile_on_open: bool,
    actions: Option<actions::Actions>,
    facts: actions::Details,
    preview: preview::Preview,
    last_preview: Option<pixo_ui::Id>,
    wide_preview: bool,
}
pub(crate) fn assistant_control(i:&pixo_search::intent::Intent)->Option<(String,Cmd)> {
    let (label,_,Action::Command(cmd))=command(i)? else {return None};
    Some((label,cmd))
}
fn command(i: &pixo_search::intent::Intent) -> Option<(String, String, Action)> {
    use pixo_search::intent::Do;
    let (label, cmd) = match i.kind {
        Do::Timer => {
            let seconds = i.for_secs.filter(|n| (1..=86400).contains(n))? as u64;
            (
                format!(
                    "{} · {}:{:02}",
                    t("Start timer"),
                    seconds / 60,
                    seconds % 60
                ),
                Cmd::StartTimer(seconds),
            )
        }
        Do::Focus if i.for_secs.is_none() => (
            t(match i.on {
                Some(true) => "Enable focus",
                Some(false) => "Disable focus",
                None => "Toggle focus",
            }),
            Cmd::Focus(i.on),
        ),
        Do::Volume if matches!(i.op, "mute" | "unmute") => (
            t(if i.op == "mute" { "Mute" } else { "Unmute" }),
            Cmd::SetMute(i.op == "mute"),
        ),
        Do::Volume if matches!(i.op, "set" | "up" | "down") => {
            let percent =
                (i.num?.round() as i32).clamp(0, 100) * if i.op == "down" { -1 } else { 1 };
            let relative = i.op != "set";
            (
                format!(
                    "{} {}{percent}%",
                    t("Volume"),
                    if relative && percent > 0 { "+" } else { "" }
                ),
                Cmd::ChangeVolume { relative, percent },
            )
        }
        Do::Media => (
            t(match i.op {
                "play" => "Play",
                "pause" => "Pause",
                "next" => "Next track",
                "prev" => "Previous track",
                "toggle" => "Play or pause",
                _ => return None,
            }),
            Cmd::Media(i.op),
        ),
        Do::Web => {
            return Some((
                i.label.clone()?,
                t("Web"),
                Action::Web(i.url.clone().filter(|s| s.starts_with("https://"))?),
            ))
        }
        _ => return None,
    };
    Some((label, t("Command"), Action::Command(cmd)))
}

fn theme_command(query: &str) -> Option<&'static str> {
    let folded = query.trim().to_lowercase();
    let key = folded.strip_prefix("theme ").unwrap_or(&folded).trim();
    pixo_kit::theme::ORDER.into_iter().find(|candidate| {
        *candidate == key || pixo_kit::theme::name_of(candidate).eq_ignore_ascii_case(key)
    })
}

pub(crate) fn web_url(engine: &str, text: &str) -> String {
    let prefix = match engine {
        "bing" => "https://www.bing.com/search?q=",
        "duckduckgo" => "https://duckduckgo.com/?q=",
        "brave" => "https://search.brave.com/search?q=",
        _ => "https://www.google.com/search?q=",
    };
    format!("{prefix}{}", pixo_core::http::url_encode(text))
}
pub(crate) fn launch(target: &str) -> bool {
    use windows::{
        core::PCWSTR,
        Win32::UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    };
    let wide: Vec<u16> = target.encode_utf16().chain([0]).collect();
    unsafe {
        ShellExecuteW(
            None,
            PCWSTR::null(),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        )
        .0 as isize
            > 32
    }
}
pub fn input(
    ui: &mut Ui,
    cx: &mut Cx,
    key: &str,
    r: Rect,
    text: &mut String,
    hint: &str,
) -> (bool, bool) {
    let result = field(ui, cx.th, id(key), r, text, &t(hint));
    if result.gained_focus {
        cx.cmds.push(Cmd::WantKeyboard(true));
        cx.cmds.push(Cmd::HoldOpen(true));
    }
    (result.changed, result.submitted)
}
impl SearchPage {
    pub fn notes_fixture() -> Self {
        let mut page = Self::new(pixo_core::no_wake());
        page.notes.load_fixture();
        page
    }
    pub fn new(wake: Wake) -> Self {
        let page = Self { wake: Some(wake), ..Default::default() };
        page.chat.borrow_mut().notes = page.notes.shared.clone();
        page
    }
    fn draw_icon(&mut self, ui: &mut Ui, th: &pixo_kit::Theme, action: &Action, b: Rect) {
        let glyph = match action {
            Action::Open(entry) => {
                let painted = if self.paused {
                    self.icons.draw_cached(ui, &entry.target, b, 0.)
                } else {
                    self.wake.as_ref().is_some_and(|wake| self.icons.draw(ui, wake, &entry.target, b, 0.))
                };
                if painted { return; }
                match entry.kind {
                    pixo_search::launcher::Kind::Setting => "\u{E713}",
                    pixo_search::launcher::Kind::Folder => "\u{E8B7}",
                    pixo_search::launcher::Kind::File => "\u{E8A5}",
                    _ => "\u{ECAA}",
                }
            }
            Action::Web(_) => "\u{E774}",
            Action::Window(..) => "\u{E737}",
            Action::Clip(_) => "\u{E77F}",
            Action::Copy(_) => "\u{E8C8}",
            Action::Theme(_) => "\u{E790}",
            Action::Desktop(_) => "\u{E890}",
            Action::Reminder(_) => "\u{E7ED}",
            Action::Command(_) => "\u{E756}",
            Action::Recent => "\u{E81C}",
            Action::QuickNote(_) | Action::Note(_) => "\u{E70B}",
            Action::Preview(glyph) => glyph,
        };
        let color = if self.launcher { launcher::icon_color(th, action, glyph) } else { th.accent };
        ui.cv.text(glyph, b, &pixo_ui::TextStyle::icon(b.w * 0.8, color));
    }
    fn begin_overlay(&mut self) {
        if !self.launcher {
            self.parked = Some(SearchVisit {
                query: std::mem::take(&mut self.query),
                desktop_active: self.desktop.active,
                selected: self.selected,
                first: self.first,
                full_chat: self.full_chat,
                actions: self.actions.take(),
            });
        }
        self.desktop.active = false;
        self.scope = launcher::Scope::All;
        self.launcher = true;
        self.wide_preview = false;
        self.last_preview = None;
        self.actions = None;
        self.reset_editor = true;
    }

    fn enter(&mut self, cx: &mut Cx) {
        self.paused = false;
        if !self.launcher
            && (cx.settings.search_page_notes != (self.tab == 2)
                || cx.settings.search_page_ai != (self.tab == 1))
        {
            cx.settings.search_page_notes = self.tab == 2;
            cx.settings.search_page_ai = self.tab == 1;
            cx.cmds.push(Cmd::SettingsChanged);
        }
        let Some(wake) = self.wake.clone() else {
            return;
        };
        self.first = 0;
        self.selected = 0;
        let s = &cx.settings;
        if self.tab <= 1 {
            self.notes.prepare(wake.clone());
            let idx = self.index.get_or_insert_with(|| {
                let apps = self.launcher_index.get_or_init(|| LauncherIndex::new(wake.clone())).clone();
                let files = FileIndex::new();
                let engine = SearchEngine::new(apps.clone(), files.clone(), wake.clone());
                Index {
                    apps,
                    files,
                    engine: Arc::new(engine),
                    gen: 0,
                    sources: (0, 0, false),
                    refresh_after: 0,
                    desktop_hidden: false,
                    starter_source: None,
                    starters: Vec::new(),
                }
            });
            self.sources.enter(s, wake.clone(), self.tab == 0);
            idx.apps.refresh(false);
            if s.search_whole_pc {
                idx.files.start(Arc::new(|| true));
            }
            idx.desktop_hidden = pixo_notify::shell::desktop_icons_shown() == Some(false);
            if !idx.desktop_hidden {
                self.desktop = Default::default();
            } else if self.tab == 0 {
                self.desktop.refresh(wake.clone());
            }
            idx.starter_source = None;
            idx.engine.set_options(EngineOptions {
                commands: s.search_commands,
                learn: s.search_learn,
                whole_pc: s.search_whole_pc,
                desktop_hidden: idx.desktop_hidden,
                dl_folder: s.dl_folder.clone(),
            });
            if self.tab == 1 {
                self.chat.borrow_mut().set_engine(idx.engine.clone());
                self.chat.borrow_mut().enter(wake, s.ai_history);
            } else if !self.query.is_empty() {
                idx.request(&self.query, self.launcher, self.scope);
            }
        } else {
            self.notes.enter(wake);
        }
    }
    fn rows(&mut self, ui: &mut Ui, cx: &Cx, changed: bool) -> Vec<(String, String, Action)> {
        let q = &self.query;
        let mut rows = Vec::new();
        let scoped = self.launcher && self.scope != launcher::Scope::All;
        let Some(idx) = &mut self.index else {
            #[cfg(test)]
            if q == "exc" {
                return ["alpha", "beta", "gamma", "delta"]
                    .map(|d| {
                        (
                            "exceptions.py".into(),
                            "File".into(),
                            Action::Open(Entry::new(
                                "exceptions.py",
                                format!(r"C:\src\{d}\exceptions.py"),
                                pixo_search::launcher::Kind::File,
                                None,
                            )),
                        )
                    })
                    .into();
            }
            return launcher::sample(q, self.scope);
        };
        if let Some(text) = pixo_tools::notes::quick_note_text(q).filter(|_| !scoped) {
            return vec![(
                t("Save as a note"),
                t("Notes"),
                Action::QuickNote(text.to_owned()),
            )];
        }
        if cx.current && !self.paused && !q.is_empty() {
            let (apps, files, ready) = idx.sources;
            if changed || apps != idx.apps.revision() || ready != idx.files.ready() {
                idx.request(q, self.launcher, self.scope);
            } else if cx.settings.search_whole_pc && files != idx.files.revision()
                && !matches!(self.scope, launcher::Scope::Apps)
            {
                // A bulk copy can generate thousands of events. Coalesce those
                // without delaying typing or abandoning an in-flight answer.
                let delay = idx.refresh_after.saturating_sub(pixo_core::time::tick_ms());
                if delay > 0 {
                    ui.wake_in(delay as f64 / 1000.);
                } else if idx.engine.plan().is_some_and(|p| p.gen == idx.gen && !p.pending_files) {
                    idx.request(q, self.launcher, self.scope);
                }
            }
        } else if cx.current && !self.paused && changed && idx.gen != 0 {
            idx.engine.end_session();
            idx.gen = 0;
        }
        if q.is_empty() {
            // Retain the handful of tiles, not the full old catalogue.
            let revision = idx.apps.revision();
            if idx.starter_source != Some(revision) {
                let source = idx.apps.entries();
                let hidden = &cx.settings.search_hidden_apps;
                let mut tiles = if scoped {
                    self.scope.starters(&source, hidden, cx.settings.search_recent)
                } else if cx.settings.search_frequent {
                    idx.apps.favourites(8, hidden)
                } else {
                    Vec::new()
                };
                if !scoped && tiles.len() < 8 && cx.settings.search_try {
                    for entry in source.iter().filter(|e| {
                        e.detail.as_deref() == Some("Place") && !hidden.contains(&e.target)
                    }) {
                        if !tiles.iter().any(|old| old.target == entry.target) {
                            tiles.push(entry.clone());
                        }
                        if tiles.len() >= 8 {
                            break;
                        }
                    }
                }
                idx.starters = tiles;
                idx.starter_source = Some(revision);
            }
            for e in &idx.starters {
                rows.push((e.name.clone(), t(e.kind.name()), Action::Open(e.clone())));
            }
            if !scoped && cx.settings.search_recent {
                for query in idx.apps.recent().into_iter().take(5) {
                    rows.push((query, t("Recent search"), Action::Recent));
                }
            }
        } else if idx.apps.loading_apps() {
            // A fast Enter on a cold start must not send an app name to the web.
            return rows;
        } else if let Some(plan) = idx
            .engine
            .plan()
            .filter(|p| p.gen == idx.gen && p.query == *q)
        {
            if plan.failed { return rows; }
            if scoped {
                launcher::matches(&plan, self.scope, &mut rows);
                if self.scope != launcher::Scope::Apps {
                    self.sources.append(&mut rows, &plan, cx.settings, idx.files.ready(), 0);
                    rows.retain(|(_, _, a)| matches!(a, Action::Open(e) if self.scope.accepts(e)));
                }
                return rows;
            }
            if cx.settings.search_commands {
                if let Some(key) = theme_command(q) {
                    rows.push((
                        pixo_kit::theme::name_of(key).to_string(),
                        t("Theme"),
                        Action::Theme(key),
                    ));
                }
                if let [intent] = plan.intents.as_slice() {
                    if let Some(reminders) =
                        reminders::rows(intent, self.armed_reminder.as_ref().map(|p| &p.0))
                    {
                        return reminders;
                    }
                    if let Some(row) = command(intent) {
                        rows.push(row);
                    }
                    if intent.kind == pixo_search::intent::Do::DesktopIcons {
                        if let Some(show) = intent.on {
                            rows.push((
                                t(if show {
                                    "Show desktop icons"
                                } else {
                                    "Hide desktop icons"
                                }),
                                t("Desktop"),
                                Action::Desktop(show),
                            ));
                        }
                    }
                }
            }
            if let Some(f) = &plan.fact {
                if let Some(url) = &f.url {
                    rows.push((f.title.clone(), t("Open"), Action::Web(url.clone())));
                } else if !f.secret {
                    rows.push((f.title.clone(), t("Copy"), Action::Copy(f.copy.clone())));
                }
            }
            // Both views must merge by score and deduplicate before the row cap.
            let leading = launcher::matches(&plan, launcher::Scope::All, &mut rows);
            if plan.pending_files {
                return rows;
            }
            self.sources.append(&mut rows, &plan, cx.settings, idx.files.ready(), leading);
            let position = rows.len().min(3.max(leading));
            let hits = self
                .notes
                .hits(q)
                .iter()
                .take(3)
                .map(|hit| (hit.title.clone(), t("Note"), Action::Note(hit.id.clone())));
            rows.splice(position..position, hits);
            // A delayed local window match must not turn an early Enter
            // into a web search for the user's window title.
            if rows.is_empty() && cx.settings.search_windows && self.sources.scanning_windows()
                && plan.filter.is_none() && plan.intents.is_empty() && plan.fact.is_none()
            {
                return rows;
            }
            rows.push((
                q.clone(),
                t("Web"),
                Action::Web(web_url(&cx.settings.search_engine, q)),
            ));
            // Keep Enter on the existing result. Browser AI requires an explicit selection.
            if plan.filter.is_none() && plan.fact.is_none() && plan.intents.is_empty() {
                if let Some(row) = pixo_search::intent::browser_assistant(
                    &cx.settings.search_assistant,
                    q,
                )
                .as_ref()
                .and_then(command)
                {
                    rows.push(row);
                }
            }
        }
        rows
    }
}
impl Page for SearchPage {
    fn file_search_pending(&self) -> bool {
        self.tab == 0 && !self.query.trim().is_empty() && !self.error
            && self.index.as_ref().is_some_and(|idx| {
                idx.engine.plan().is_none_or(|plan| {
                    plan.gen != idx.gen || plan.query != self.query || plan.pending_files
                })
            })
    }

    fn full_chat(&self) -> bool {
        self.tab == 1 && self.full_chat && !self.chat.borrow().popped
    }
    fn resume_chat(&mut self, cx: &mut Cx) {
        self.begin_overlay();
        self.full_chat = true;
        self.tab = 1;
        self.focus_next = true;
        self.enter(cx);
    }
    fn launch_search(&mut self, cx: &mut Cx) {
        self.find_file(String::new(), cx);
    }
    fn find_file(&mut self, name: String, cx: &mut Cx) {
        self.smile_on_open = true;
        self.begin_overlay();
        self.full_chat = false;
        if !name.is_empty() {
            self.scope = launcher::Scope::Files;
        }
        self.query = name;
        self.recall = None;
        self.error = false;
        self.tab = 0;
        self.focus_next = true;
        self.pending_submit = false;
        self.enter(cx);
    }
    fn release_graphics(&mut self) {
        self.preview = Default::default();
        self.icons = Default::default();
    }
    fn shown(&mut self, cx: &mut Cx) {
        if let Some(visit) = self.parked.take() {
            self.query = visit.query;
            self.desktop.active = visit.desktop_active;
            self.selected = visit.selected;
            self.first = visit.first;
            self.full_chat = visit.full_chat;
            self.actions = visit.actions;
            self.reset_editor = true;
            self.recall = None;
            self.error = false;
        }
        self.launcher = false;
        self.wide_preview = false;
        self.scope = launcher::Scope::All;
        self.tab = if cx.settings.search_page_notes {
            2
        } else if cx.settings.search_page_ai {
            1
        } else {
            0
        };
        self.focus_next =
            self.tab == 0 || self.tab == 1 && cx.settings.ai_chat && !self.chat.borrow().popped;
        self.full_chat &= self.tab == 1 && cx.settings.ai_chat && !self.chat.borrow().popped;
        let position = (self.selected, self.first);
        self.enter(cx);
        (self.selected, self.first) = position;
    }
    fn hidden(&mut self) {
        self.paused = true;
        self.sources.leave();
        self.armed_reminder = None;
        self.chat.borrow_mut().unpin();
        self.facts = Default::default();
        self.preview = Default::default();
        if !self.chat.borrow().popped {
            self.chat.borrow_mut().stop_voice();
        }
        self.pending_submit = false;
        self.focus_next = false;
        self.icons.pause();
        if let Some(i) = &self.index {
            i.engine.end_session();
        }
    }
    fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        if !self.paused && cx.current && self.tab == 0 && cx.settings.search_windows {
            self.sources.poll_windows();
        }
        let filtering = self.launcher && cx.menu.is_open_for(id("launcher.scope"));
        if filtering {
            // A click outside the menu should only dismiss it.
            ui.push_disabled(true);
            self.pending_submit = false;
            ui.input.keys.retain(|key| !matches!(key.vk, 9 | 13 | 33..=40 | 93 | 121));
        }
        self.draw_search(ui, cx, r);
        if filtering {
            ui.pop();
        }
    }
}

impl SearchPage {
    fn draw_search(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let x = r.x + 22.;
        let y = r.y + 5.;
        // The assistant's add_note goes through the same Notes store as the editor.
        if cx.current && std::mem::take(&mut self.reset_editor) {
            let editor = ui.edit_state(id("search.query"));
            *editor = Default::default();
            editor.to_end(&self.query);
        }
        if self.actions.is_some() {
            self.actions_view(ui, cx, rect(x, y, 396., 204.));
            if self.launcher {
                ui.cv.text(
                    &t("↑ ↓  Select       Enter  Run       ←  Back to results"),
                    rect(x, y + 214., 396., 28.),
                    &th.text_dim(10.5).center().middle(),
                );
            }
            return;
        }
        let mut escape = cx.current && !cx.menu.is_open() && ui.take_key(27, false, false);
        if self.launcher && self.tab == 0 {
            let close = rect(x + 346., y + 219., 50., 26.);
            let exit = row_button(ui, th, id("launcher.close"), close);
            ui.cv.text("Esc", close, &th.text_dim(11.).semibold().middle().center());
            ui.tip(&exit, close, pixo_core::loc::tr(if self.wide_preview {
                "Back to results"
            } else if self.query.is_empty() {
                "Close"
            } else {
                "Clear"
            }));
            escape |= exit.clicked;
        }
        if escape && self.wide_preview {
            self.wide_preview = false;
            ui.set_focus(id("search.query"));
            ui.animate();
        } else if escape {
            if self.tab==2 && self.notes.back(ui){return;}
            if self.full_chat && self.chat.borrow_mut().back() {
                ui.animate();
                return;
            }
            if self.tab == 1 || (self.tab != 0 && self.launcher) {
                self.full_chat = false;
                self.tab = 0;
                self.focus_next = true;
                self.enter(cx);
            } else if self.tab == 0 && !self.query.is_empty() {
                self.query.clear();
                if self.launcher {
                    self.recall = None;
                    *ui.edit_state(id("search.query")) = Default::default();
                }
                self.selected = 0;
                self.first = 0;
                self.error = false;
                self.pending_submit = false;
            } else {
                cx.cmds.push(Cmd::Close);
                return;
            }
        }
        if !self.full_chat && !self.chat.borrow().popped {
            self.chat.borrow_mut().unpin();
        }
        // Handle this before the overview's single-line editor consumes keys.
        // Its prompt is already the chat draft. Tab promotes it without sending.
        let can_open = cx.current && cx.settings.ai_chat && !cx.menu.is_open();
        let overview = can_open && self.tab == 1 && !self.full_chat;
        let from_search =
            can_open && self.tab == 0 && (self.launcher || ui.has_focus(id("search.query")));
        let ask = from_search && !self.query.trim().is_empty() && ui.take_key(13, false, true);
        let chat_shortcut = (from_search || overview)
            && ui.input.keys.iter().any(|key| {
                key.ctrl
                    && !key.shift
                    && !key.alt
                    && (key.vk == 78 || key.vk == 77 && cx.settings.ai_voice)
            });
        let to_ai = ask
            || chat_shortcut
            || (overview || (can_open && self.tab == 0 && self.query.is_empty() && self.scope == launcher::Scope::All))
                && ui.take_key(pixo_ui::vk::TAB, false, false);
        let cycle = cx.current && !cx.menu.is_open() && ui.take_key(9, true, false);
        if to_ai || cycle {
            if cycle && self.full_chat {
                self.chat.borrow_mut().stop_voice();
            }
            self.wide_preview = false;
            self.full_chat = to_ai;
            self.tab = if to_ai { 1 } else { (self.tab + 1) % 3 };
            self.pending_submit = false;
            self.error = false;
            self.focus_next = true;
            if !(overview && to_ai) {
                self.enter(cx);
            }
            ui.animate();
            if ask && !self.chat.borrow().popped {
                self.chat.borrow_mut().ask_search(&self.query, ui, cx);
            } else if to_ai && !chat_shortcut && cx.settings.ai_history && self.wake.is_some() {
                self.chat.borrow_mut().resume();
            }
        }
        if self.tab == 1 && self.chat.borrow().popped {
            if self.full_chat
                || capsule(
                    ui,
                    th,
                    id("chat.bring"),
                    rect(x + 98., y + 70., 200., 36.),
                    &t("Show chat window"),
                    Tone::Plain,
                )
                .clicked
            {
                self.full_chat = false;
                cx.cmds.push(Cmd::PopChat);
            }
            if !self.full_chat
                && pixo_kit::circle_button(
                    ui,
                    th,
                    id("chat.return"),
                    rect(x, y, 29., 29.),
                    "\u{E72B}",
                    13.,
                )
                .clicked
            {
                self.tab = 0;
                self.enter(cx);
            }
            return;
        }
        if self.tab == 1 && self.full_chat {
            if cx.current && std::mem::take(&mut self.focus_next) && cx.settings.ai_chat {
                ui.set_focus(id("chat.prompt"));
                cx.cmds.push(Cmd::WantKeyboard(true));
                cx.cmds.push(Cmd::HoldOpen(true));
            }
            let height = (r.h - 12.).max(205.);
            self.chat
                .borrow_mut()
                .draw(ui, cx, rect(x, y, 396., height));
            if std::mem::take(&mut self.chat.borrow_mut().leave) {
                self.tab = 0;
                self.full_chat = false;
                self.focus_next = true;
                self.enter(cx);
                ui.animate();
            }
            return;
        }
        if !self.launcher || self.tab != 0 {
            const KEYS: [(&str, &str); 5] = [
                ("alt-space", "Alt+Space"),
                ("ctrl-space", "Ctrl+Space"),
                ("ctrl-alt-space", "Ctrl+Alt+Space"),
                ("win-alt-space", "Win+Alt+Space"),
                ("off", "Off"),
            ];
            let hotkey = id("search.hotkey");
            let gear = rect(x + 366., y, 28., 28.);
            let shortcut = pixo_kit::circle_button(ui, th, hotkey, gear, "\u{E765}", 14.);
            let current = KEYS
                .iter()
                .position(|(key, _)| *key == cx.settings.search_hotkey)
                .unwrap_or(0);
            ui.tip(
                &shortcut,
                gear,
                &format!("{} · {}", t("Search shortcut"), KEYS[current].1),
            );
            if shortcut.clicked {
                cx.menu.open(
                    ui,
                    hotkey,
                    gear,
                    KEYS.iter()
                        .enumerate()
                        .map(|(i, (_, label))| pixo_kit::MenuItem::new(&t(label)).checked(i == current))
                        .collect(),
                );
            }
            if let Some((key, _)) = cx.menu.picked(hotkey).and_then(|i| KEYS.get(i)) {
                cx.settings.search_hotkey = (*key).into();
                cx.cmds.push(Cmd::SettingsChanged);
            }
            let clicked = shelf::modes(ui, th, rect(x, y, 358., 28.), self.tab);
            if let Some(tab) = clicked {
                self.tab = tab;
                self.focus_next = true;
                self.pending_submit = false;
                self.error = false;
                self.enter(cx);
                if tab == 1 {
                    ui.animate();
                    return;
                }
            }
        }
        if cx.current && std::mem::take(&mut self.focus_next) {
            let field = match self.tab {
                1 => "chat.prompt",
                2 => self.notes.focus_field(),
                _ => "search.query",
            };
            if field == "search.query" && self.query.is_empty() {
                *ui.edit_state(id(field)) = Default::default();
            }
            ui.set_focus(id(field));
            cx.cmds.push(Cmd::WantKeyboard(true));
            cx.cmds.push(Cmd::HoldOpen(true));
        }
        let undo_hide = cx.current
            && self.tab == 0
            && self.query.is_empty()
            && !cx.menu.is_open()
            && self.last_hidden.is_some()
            && ui.has_focus(id("search.query"));
        if undo_hide && ui.take_key(90, true, false) {
            if let Some(target) = self.last_hidden.take() {
                cx.settings.search_hidden_apps.retain(|app| app != &target);
                if let Some(index) = &mut self.index {
                    index.starter_source = None;
                }
                cx.cmds.push(Cmd::SettingsChanged);
                ui.animate();
            }
        }
        if self.launcher && self.tab != 0 {
            let help = match self.tab {
                1 => "Tab  Full chat       Enter  Send       Ctrl+Tab  Notes",
                2 => "Ctrl+N  New note       Ctrl+Tab  Search       Esc  Search",
                _ => "↑ ↓  Select       Enter  Open       Esc  Close",
            };
            ui.cv.text(
                &t(help),
                rect(x, y + 214., 396., 28.),
                &th.text_dim(10.5).center().middle().trim(),
            );
        }
        let panel = rect(x, y + 36., 396., 168.);
        if self.tab == 1 {
            if self.chat.borrow_mut().overview(ui, cx, panel) {
                self.full_chat = true;
                self.focus_next = true;
                ui.animate();
            }
            return;
        }
        if self.tab == 2 {
            return self.notes.draw(ui, cx, panel);
        }
        // The offscreen sample has no Windows index. Show the optional Desktop
        // switch there without looking up any files on the host PC.
        let has_desktop = self.index.as_ref()
            .map_or(self.wake.is_none(), |idx| idx.desktop_hidden);
        if cx.settings.search_recent
            && self.scope == launcher::Scope::All
            && !(has_desktop && self.desktop.active && self.query.is_empty())
            && self.selected < 4
            && ui.has_focus(id("search.query"))
            && (self.query.is_empty() || self.recall.is_some() && self.selected == 0)
        {
            if let Some(idx) = self.index.as_mut() {
                if ui
                    .input
                    .keys
                    .iter()
                    .any(|k| k.vk == 38 && !k.ctrl && !k.shift && !k.alt)
                {
                    let recent = idx.apps.recent();
                    if !recent.is_empty() && ui.take_key(38, false, false) {
                        let pos = self.recall.map_or(0, |p| p + 1);
                        if let Some(q) = recent.get(pos) {
                            self.query.clone_from(q);
                            self.recall = Some(pos);
                            self.first = 0;
                            self.selected = 0;
                            self.error = false;
                            self.pending_submit = false;
                            idx.request(&self.query, self.launcher, self.scope);
                            ui.edit_state(id("search.query")).to_end(&self.query);
                            ui.animate();
                        }
                    }
                }
            }
        }
        let grid_active = self.scope == launcher::Scope::All && self.query.is_empty() && ui.has_focus(id("search.query"));
        let next_tile = grid_active && ui.take_key(39, false, false);
        let prev_tile = grid_active && ui.take_key(37, false, false);
        let end = self.query.len();
        let more = (grid_active && (ui.take_key(121,false,true) || ui.take_key(93,false,false))) || ui.has_focus(id("search.query"))
            && (end > 0 || !grid_active)
            && ui.edit_state(id("search.query")).selection() == (end, end)
            && ui.take_key(39, false, false);
        let reveal = ui.has_focus(id("search.query")) && ui.take_key(13, true, false);
        let (changed, submit) = if self.launcher {
            ui.cv.fill_rect(rect(x + 3., y + 214., 390., 1.), th.ink.a(0.10));
            self.launcher_header(ui, cx, rect(x, y, 396., 44.))
        } else {
            self.search_bar(ui, cx, rect(x, y + 33., 396., 36.))
        };
        if submit && !changed && !self.query.is_empty() {
            if let Some(idx) = &mut self.index {
                if idx.engine.plan().is_some_and(|p| p.failed && p.gen == idx.gen && p.query == self.query) {
                    idx.request(&self.query, self.launcher, self.scope);
                }
            }
        }
        if changed {
            self.wide_preview = false;
            ui.tween_restart(id(if self.launcher { "launcher.selection" } else { "search.selection" }), 0.);
            self.recall = None;
            self.pending_submit = false;
            self.first = 0;
            self.selected = 0;
            self.error = false;
        }
        let mut body = if self.launcher {
            rect(x, y + 48., 396., 165.)
        } else {
            rect(x, y + 75., 396., 132.)
        };
        let grid = self.query.is_empty() && self.scope == launcher::Scope::All;
        let split_grid = has_desktop && grid;
        if split_grid {
            self.desktop_strip(ui, cx, &mut body);
        } else if grid && !self.launcher {
            shelf::quick_heading(ui, th, &mut body);
        }
        if changed
            || self
                .armed_reminder
                .as_ref()
                .is_some_and(|(_, until)| *until <= ui.st.time)
        {
            self.armed_reminder = None;
        }
        let desktop = split_grid && self.desktop.active;
        let shared;
        let results;
        let rows = if desktop {
            shared = self.desktop.rows.clone();
            shared.as_slice()
        } else {
            results = self.rows(ui, cx, changed);
            results.as_slice()
        };
        let (waiting, failed) = self.index.as_ref()
            .filter(|_| !self.query.is_empty() && rows.is_empty())
            .map(|idx| {
                let plan = idx.engine.plan().filter(|p| p.gen == idx.gen && p.query == self.query);
                let failed = plan.as_ref().is_some_and(|p| p.failed);
                let scanning = self.scope == launcher::Scope::All && cx.settings.search_windows
                    && self.sources.scanning_windows();
                (!failed && (idx.apps.loading_apps() || plan.is_none() || scanning), failed)
            })
            .unwrap_or_default();
        if rows.is_empty() && !waiting {
            self.pending_submit = false;
        } else if rows.is_empty() && submit && !self.query.trim().is_empty() {
            self.pending_submit = true;
        }
        if grid || rows.is_empty() || self.error { self.wide_preview = false; }
        if rows.is_empty() || self.error {
            ui.cv.text(
                &t(if failed {
                    "Search failed. Try again."
                } else if self.error {
                    "Could not open"
                } else if desktop {
                    self.desktop.empty()
                } else if waiting {
                    "Searching…"
                } else if self.launcher && self.scope != launcher::Scope::All {
                    "No results"
                } else {
                    "Search apps and files"
                }),
                body,
                &th.text_dim(12.).middle().center(),
            );
            return;
        }
        let submit = (std::mem::take(&mut self.pending_submit) || submit)
            && cx.current && !self.paused && !cx.menu.is_open();
        let max = rows.len() - 1;
        let step = if !grid { 1 } else if self.launcher { 4 } else { shelf::COLUMNS };
        self.selected = self.selected.min(max);
        if ui.has_focus(id("search.query")) {
            if ui.take_key(34, false, false) {
                self.selected = (self.selected + if grid { 8 } else { 4 }).min(max);
            }
            if ui.take_key(33, false, false) {
                self.selected = self.selected.saturating_sub(if grid { 8 } else { 4 });
            }
            if ui.take_key(40, false, false) {
                self.selected = if !grid && self.selected == max {
                    0
                } else {
                    (self.selected + step).min(max)
                };
            }
            if ui.take_key(38, false, false) {
                self.selected = if !grid && self.selected == 0 {
                    max
                } else {
                    self.selected.saturating_sub(step)
                };
            }
        }
        if grid {
            if next_tile {
                self.selected = (self.selected + 1).min(max);
            }
            if prev_tile {
                self.selected = self.selected.saturating_sub(1);
            }
        } else if ui.has_focus(id("search.query")) && ui.take_key(9, false, false) {
            self.wide_preview = false;
            self.query.clone_from(&rows[self.selected].0);
            ui.edit_state(id("search.query")).to_end(&self.query);
            if let Some(idx) = &mut self.index {
                idx.request(&self.query, self.launcher, self.scope);
            }
            self.first = 0;
            self.selected = 0;
            ui.animate();
            return;
        }
        self.first = self
            .first
            .min(self.selected)
            .max(self.selected.saturating_sub(3));
        let page_wheel = grid && (split_grid || self.launcher);
        let wheel = if page_wheel {
            ui.wheel_over(body)
        } else {
            pixo_kit::wheel_step(ui, id(if grid { "search.shortcuts.wheel" } else { "search.results.wheel" }), body)
        };
        if page_wheel && wheel != 0. {
            self.selected = self.desktop.page_wheel(ui, wheel, self.selected, max);
        } else if grid && wheel != 0. {
            self.selected = self
                .selected
                .saturating_add_signed(-wheel.signum() as isize * step as isize)
                .min(max);
        } else if self.launcher && wheel != 0. {
            self.selected = self.selected.saturating_add_signed(-wheel.signum() as isize).min(max);
            self.first = self.first.min(self.selected).max(self.selected.saturating_sub(3));
        } else if wheel != 0. {
            self.first = self
                .first
                .saturating_add_signed(-wheel.signum() as isize)
                .min(rows.len().saturating_sub(4));
            self.selected = self.first;
        }
        if reveal {
            if let Action::Open(e) = &rows[self.selected].2 {
                if e.local_path().as_deref().is_some_and(actions::reveal) {
                    cx.cmds.push(Cmd::Close);
                }
            }
            return;
        }
        let mut pick = submit.then_some(self.selected);
        let mut options = (more && !changed).then_some(self.selected);
        if !grid && cx.current && !self.paused {
            if let Some(idx) = &self.index {
                self.facts.update(
                    rows.iter()
                        .skip(self.first)
                        .take(4)
                        .filter_map(|(_, _, a)| {
                            if let Action::Open(e) = a {
                                if self.launcher && e.detail.as_deref() == Some("Recent") {
                                    return None;
                                }
                                Some(e)
                            } else {
                                None
                            }
                        }),
                    idx.engine.clone(),
                    self.wake.clone(),
                );
            }
        }
        if self.launcher && grid {
            self.launcher_grid(ui, cx, body, rows, &mut pick, &mut options, split_grid, undo_hide);
        } else if grid {
            self.shortcuts(ui, th, body, rows, &mut pick, &mut options, split_grid);
        } else {
            if self.launcher && !cx.menu.is_open() && ui.take_key(80, true, false) {
                self.wide_preview = !self.wide_preview;
                ui.animate();
            }
            self.results(ui, th, body, &rows, &mut pick, &mut options);
        }
        if self.launcher && cx.menu.is_open() {
            return;
        }
        if let Some(i) = options {
            if let Action::Open(e) = &rows[i].2 {
                if actions::supported(e) {
                    self.selected = i;
                    self.actions = Some(actions::Actions::new(
                        e,
                        cx.settings.search_hidden_apps.contains(&e.target),
                    ));
                    ui.animate();
                    return;
                }
            }
        }
        if let Some(i) = pick {
            let (selected_label, _, action) = rows[i].clone();
            let ok = match action {
                Action::Command(cmd) => {
                    cx.cmds.push(Cmd::Close);
                    cx.cmds.push(cmd);
                    return;
                }
                Action::Reminder(op) => return self.reminder_action(ui, cx, op),
                Action::QuickNote(text) => {
                    if self.notes.quick(&text) {
                        pixo_sound::play("Pin");
                        self.query.clear();
                        cx.cmds.push(Cmd::Close);
                        cx.cmds.push(Cmd::Notice {
                            glyph: "\u{E70B}".into(),
                            title: t("Saved to Notes"),
                            sub: String::new(),
                        });
                    } else {
                        cx.cmds.push(Cmd::Notice {
                            glyph: String::new(),
                            title: t("Note not saved"),
                            sub: t("Check Notes and try again."),
                        });
                    }
                    return;
                }
                Action::Note(key) => {
                    if self.notes.open(&key, ui) {
                        self.tab = 2;
                        self.focus_next = true;
                        self.enter(cx);
                        ui.animate();
                    }
                    return;
                }
                Action::Recent => {
                    self.query = selected_label;
                    self.selected = 0;
                    self.first = 0;
                    ui.edit_state(id("search.query")).to_end(&self.query);
                    self.focus_next = true;
                    if let Some(idx) = &mut self.index {
                        idx.request(&self.query, self.launcher, self.scope);
                    }
                    ui.animate();
                    return;
                }
                Action::Open(e) => {
                    let opened = launch(&e.target);
                    if opened {
                        if let Some(idx) = &self.index {
                            idx.record_open(cx.settings, &self.query, &e);
                        }
                    }
                    opened
                }
                Action::Web(url) => launch(&url),
                Action::Window(h,pid) => sources::activate(h,pid),
                Action::Clip(key) => self.sources.recopy(key),
                Action::Copy(v) => pixo_ui::win::set_clipboard_text(&v),
                Action::Theme(key) => {
                    cx.settings.theme = key.into();
                    cx.settings.neon = key == "neon";
                    cx.cmds.push(Cmd::SettingsChanged);
                    true
                }
                Action::Desktop(show) => {
                    pixo_notify::shell::desktop_icons_shown().is_some_and(|current| {
                        current == show || pixo_notify::shell::toggle_desktop_icons()
                    })
                }
                Action::Preview(_) => return,
            };
            if ok {
                cx.cmds.push(Cmd::Close)
            } else {
                self.error = true;
                ui.st.control_cue = Some("Oops");
                if self.launcher && cx.settings.notch_face {
                    self.face.react("Oops", ui.st.time);
                }
                ui.animate();
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disabled_learning_only_counts_apps_for_frequent_tiles() {
        use pixo_search::launcher::Kind;
        let mut s = pixo_core::settings::Settings::default();
        s.search_learn = false;
        s.search_frequent = true;
        assert!(track_usage(&s, Kind::App));
        for kind in [Kind::File, Kind::Folder, Kind::Setting] {
            assert!(!track_usage(&s, kind));
        }
        s.search_frequent = false;
        assert!(!track_usage(&s, Kind::App));
        s.search_learn = true;
        assert!(track_usage(&s, Kind::File));
    }
    #[test]
    fn browser_assistant_is_optional_and_encodes_the_query() {
        use pixo_search::intent::browser_assistant;
        for key in ["off", "google", ""] {
            assert!(browser_assistant(key, "hello").is_none());
        }
        assert!(browser_assistant("claude", "ab ").is_none());
        for key in ["chatgpt", "claude", "perplexity", "copilot"] {
            let item = browser_assistant(key, "red & blue").unwrap();
            let (_, _, Action::Web(url)) = command(&item).unwrap() else { panic!() };
            assert!(url.ends_with("red%20%26%20blue"));
        }
    }

    #[test]
    fn theme_shortcuts_require_a_whole_theme_name() {
        assert_eq!(theme_command("Theme Crystal"), Some("crystal"));
        assert_eq!(theme_command("neon"), Some("neon"));
        assert_eq!(theme_command("coffee shops"), None);
    }

    #[test]
    fn local_commands_are_explicit_and_bounded() {
        let now = pixo_core::time::local_now();
        for (text, expected) in [
            ("mute", Cmd::SetMute(true)),
            (
                "volume 30",
                Cmd::ChangeVolume {
                    relative: false,
                    percent: 30,
                },
            ),
            ("pause", Cmd::Media("pause")),
            ("timer 25", Cmd::StartTimer(1500)),
        ] {
            let list = pixo_search::intent::parse(text, &now);
            assert!(
                matches!(command(&list[0]),Some((_,_,Action::Command(cmd))) if cmd==expected),
                "{text}"
            );
        }
    }
    #[test]
    fn normal_search_position_and_full_chat_survive_launcher_visits() {
        let mut page = SearchPage::default();
        let mut settings = pixo_core::settings::Settings::default();
        settings.ai_chat = true;
        let th = pixo_kit::Theme::for_key("mono", 16);
        let mut cx = Cx {
            settings: &mut settings,
            th: &th,
            menu: &mut Default::default(),
            cmds: &mut vec![],
            current: true,
        };
        page.shown(&mut cx);
        page.query = "saved query".into();
        page.selected = 7;
        page.first = 4;
        page.launch_search(&mut cx);
        assert!(page.query.is_empty());
        page.query = "temporary".into();
        page.hidden();
        page.shown(&mut cx);
        assert_eq!(page.query, "saved query");
        assert_eq!((page.first, page.selected), (4, 7));
        page.find_file("Brief.pdf".into(), &mut cx);
        assert_eq!(page.query, "Brief.pdf");
        assert!(page.scope == launcher::Scope::Files && !page.pending_submit);
        page.hidden();
        page.shown(&mut cx);
        assert_eq!(page.query, "saved query");
        page.tab = 1;
        page.full_chat = true;
        page.enter(&mut cx);
        page.hidden();
        page.shown(&mut cx);
        assert!(page.full_chat());
        page.launch_search(&mut cx);
        page.hidden();
        page.shown(&mut cx);
        assert!(page.full_chat());
        assert_eq!(page.query, "saved query");
    }

    #[test]
    fn web_queries_are_encoded() {
        assert_eq!(
            web_url("bing", "a & b"),
            "https://www.bing.com/search?q=a%20%26%20b"
        );
    }
}
