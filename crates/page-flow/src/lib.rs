mod dashboard;
mod visual;
mod hints;
mod inbox;
mod live;
mod manage;
use manage::Manage;
mod log;
#[cfg(test)]
mod navigation_tests;
mod work;
pub fn accepts_link(text: &str) -> bool {
    work::link(text).is_some()
}
use log::{Item, Log};
use pixo_core::{
    loc::t,
    settings::Settings,
    time::{iso_utc, now_unix, parse_iso, tick_ms},
    Wake,
};
use pixo_kit::{circle_button, field, segment, Cmd, Cx, Page, Theme, Tone};
use pixo_notify::notif_history::{Entry, History};
use pixo_ui::{id, rect, vk, Rect, TextStyle, Ui};
use std::{path::PathBuf, sync::Arc};

#[derive(Default)]
struct RailWheel {
    delta: f32,
    last: f64,
    changed: Option<f64>,
}
impl RailWheel {
    fn turn(&mut self, tab: usize, wheel: f32, now: f64) -> Option<usize> {
        if wheel == 0. {
            return None;
        }
        if now - self.last > 0.4 || wheel.signum() != self.delta.signum() {
            self.delta = 0.;
        }
        self.last = now;
        self.delta += wheel;
        if self.delta.abs() < 100. / 120. || self.changed.is_some_and(|last| now - last < 0.22) {
            return None;
        }
        let next = tab
            .saturating_add_signed(if self.delta < 0. { 1 } else { -1 })
            .min(3);
        self.delta = 0.;
        if next == tab {
            return None;
        }
        self.changed = Some(now);
        Some(next)
    }
}
#[test]
fn rail_wheel_respects_touchpad_and_bounds() {
    let mut r = RailWheel::default();
    assert_eq!(r.turn(0, 1., 0.), None);
    assert_eq!(r.turn(0, -0.5, 0.1), None);
    assert_eq!(r.turn(0, -0.5, 0.2), Some(1));
    assert_eq!(r.turn(1, -1., 0.3), None);
    assert_eq!(r.turn(1, -1., 0.6), Some(2));
    assert_eq!(r.turn(2, -1., 1.), Some(3));
    assert_eq!(r.turn(3, -1., 1.3), None);
    assert_eq!(r.turn(3, 1., 1.6), Some(2));
}
#[derive(Default)]
pub struct FlowPage {
    history: Option<Arc<History>>,
    notifications: Option<Arc<pixo_notify::notify::Notifications>>,
    log: Log,
    loaded: bool,
    preview: bool,
    active: Option<Item>,
    question: String,
    dashboard: dashboard::Dashboard,
    next: u64,
    dirty: bool,
    last_flush: u64,
    saving: Option<std::thread::JoinHandle<bool>>,
    visible: bool,
    unread_heads: std::collections::HashSet<usize>,
    opened_chats: std::collections::HashMap<String, i64>,
    thread_indices: Vec<usize>,
    results: Vec<usize>,
    results_dirty: bool,
    tab: usize,
    rail: RailWheel,
    offset: usize,
    project: Option<usize>,
    manage: Option<Manage>,
    adding: Option<String>,
    detail: Option<String>,
    entries: Vec<Entry>,
    dm_revision: u64,
    dm_preview: inbox::DmPreview,
    /// The history as last read (`History::stamp`).
    history_stamp: Option<(u64, usize)>,
    saved_threads: Vec<(usize, String)>,
    body_id: String,
    chat_body: Option<inbox::ChatBody>,
    waiting: Vec<Entry>,
    session_start_ms: i64,
    filter: usize,
    query: String,
    reply: String,
    drafts: std::collections::HashMap<String, String>,
    focus_reply: bool,
    reopening: Option<std::sync::mpsc::Receiver<(usize, usize)>>,
    reply_key: Option<String>,
    wake: Option<Wake>,
    dispatch: Option<std::sync::mpsc::Receiver<(&'static str, String, String)>>,
    status: String,
}
impl FlowPage {
    pub fn new(wake: Wake) -> Self {
        {
            let mut page = Self::default();
            page.wake = Some(wake);
            // History is not an app read receipt. Only conversations arriving
            // this session (and live unread rows) are new to Flow.
            page.session_start_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as i64;
            page
        }
    }
    pub fn with_notifications(mut self, n: Arc<pixo_notify::notify::Notifications>) -> Self {
        self.history = Some(n.history().clone());
        self.notifications = Some(n);
        self
    }
    pub fn with_history(mut self, h: Arc<History>) -> Self {
        self.history = Some(h);
        self
    }
    pub fn sample() -> Self {
        let mut page = Self::default();
        page.preview = true;
        page.loaded = true;
        let p = page.log.create("Studio launch".into());
        for (name, app, kind, seconds) in [
            ("Launch budget.xlsx", "Excel", "sheet", 1020),
            ("Visual identity.pdf", "Acrobat", "pdf", 560),
            ("Studio launch brief.docx", "Word", "doc", 2680),
        ] {
            page.log.record(
                Item {
                    key: name.into(),
                    name: name.into(),
                    app: app.into(),
                    kind: kind.into(),
                    ..Default::default()
                },
                seconds,
                Some(p),
            )
        }
        page.log.preview_week();
        page
    }
    /// Synthetic content only, for the isolated offscreen renderer.
    pub fn sample_mode(mode: &str) -> Self {
        let mut page = Self::sample();
        let now = now_unix() * 1000;
        page.entries = [
            ("Maya Chen", "Teams", "Ready to review the brief?", 2),
            ("Sam Rivera", "Discord", "I added the new artwork.", 14),
            ("Jordan Lee", "WhatsApp", "See you on Friday!", 45),
        ].into_iter().map(|(name, app, text, age)| Entry {
            app: app.into(), title: name.into(), body: text.into(),
            id: format!("demo-{age}"), at_ms: now - age * 60_000,
        }).collect();
        page.thread_indices = vec![0, 1, 2];
        page.unread_heads.extend([0, 1]);
        match mode {
            "flow-chats" => page.switch(1),
            "flow-empty" => {
                page.entries.clear();
                page.thread_indices.clear();
                page.unread_heads.clear();
                page.switch(1);
            }
            "flow-project" => {
                page.switch(2);
                page.project = Some(0);
            }
            "flow-badge" | "flow-preview" => {
                let row = "discord-dm:123456789012345";
                page.entries[1].id = row.into();
                page.entries[1].body = "Unread direct message".into();
                page.switch(1);
                page.select_chat(row, false);
                if mode == "flow-preview" {
                    page.dm_preview = inbox::DmPreview::Visible("Sam Rivera · I added the new artwork. Want to take a look?".into());
                }
            }
            "flow-day" => {page.log.preview_hours();page.dashboard.timeline = true;},
            "flow-activity" => page.dashboard.activity = true,
            "flow-projects" => {
                page.log.projects[0].pinned = true;
                let next = page.log.create("Editorial calendar".into());
                page.log.projects[next].stage = 1;
                page.switch(2);
            }
            "flow-inbox" => page.switch(3),
            _ => {}
        }
        page
    }
    fn load(&mut self) {
        if !self.loaded {
            self.log = Log::load();
            self.loaded = true
        }
    }
    fn flush(&mut self) {
        if self.saving.as_ref().is_some_and(|h| !h.is_finished()) {
            return;
        }
        self.collect_save();
        if self.preview || !self.dirty || self.log.readonly {
            return;
        }
        let snapshot = self.log.clone();
        if let Ok(job) = std::thread::Builder::new()
            .name("flow-save".into())
            .spawn(move || snapshot.save())
        {
            self.saving = Some(job);
            self.dirty = false
        }
        self.last_flush = tick_ms()
    }
    fn collect_save(&mut self) {
        if let Some(job) = self.saving.take() {
            self.dirty |= !job.join().unwrap_or(false)
        }
    }
    fn leave_detail(&mut self) {
        self.dm_preview = Default::default();
        self.chat_body = None;
        self.body_id.clear();
        if let Some(thread) = self.reply_key.take() {
            if !self.reply.is_empty() {
                self.drafts.insert(thread, std::mem::take(&mut self.reply));
            }
        }
        self.detail = None;
        self.focus_reply = false;
        self.reply.clear();
        self.status.clear();
    }
    fn switch(&mut self, tab: usize) {
        self.manage = None;
        self.tab = tab;
        self.dashboard.reset();
        self.results_dirty = true;
        self.adding = None;
        self.project = None;
        self.leave_detail();
        self.offset = 0;
        self.query.clear();
        self.filter = 0
    }
    fn scroll(&mut self, ui: &mut Ui, r: Rect, n: usize, visible: usize) {
        let key = pixo_ui::mix(id("flow.list.scroll"), (self.tab * 2 + usize::from(self.project.is_some())) as u64);
        let wheel = pixo_kit::wheel_step(ui, key, r);
        if wheel < 0. {
            self.offset = self.offset.saturating_add(1)
        } else if wheel > 0. {
            self.offset = self.offset.saturating_sub(1)
        }
        self.offset = self.offset.min(n.saturating_sub(visible))
    }
    fn scroll_marker(&self, ui: &mut Ui, th: &Theme, list: Rect, count: usize, visible: usize) {
        if count <= visible { return; }
        let h = (list.h * visible as f32 / count as f32).max(12.).min(list.h);
        let y = list.y + (list.h - h) * self.offset as f32 / (count - visible) as f32;
        ui.cv.fill_rrect(rect(list.right() - 2., y, 2., h), 1., th.ink.a(0.38));
    }
    fn pick(&mut self, index: usize) {
        self.project = Some(index);
        self.offset = 0;
        if let Some(key) = self.adding.take() {
            self.log.move_item(index, &key);
            self.dirty = true;
        }
    }
    fn projects(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let at = |x, y, w, h| rect(r.x + x, r.y + y, w, h);
        if let Some(index) = self.project {
            if circle_button(
                ui,
                th,
                id("flow.back"),
                at(0., 0., 25., 25.),
                "\u{e72b}",
                12.,
            )
            .clicked
            {
                self.project = None;
                self.offset = 0;
                release_editor(ui, cx);
                return;
            }
            let p = &mut self.log.projects[index];
            self.dirty |= edit(ui, cx, at(31., 0., 201., 26.), "Project name", &mut p.name);
            if button(
                ui,
                th,
                at(236., 0., 54., 25.),
                if p.pinned { "Unpin" } else { "Pin" },
                Tone::Plain,
            ) {
                p.pinned = !p.pinned;
                self.dirty = true
            }
            let more = at(296., 0., 25., 25.);
            let hit = circle_button(ui, th, id("flow.manage"), more, "\u{E712}", 14.);
            ui.tip(&hit, more, &t("Hide, clear or delete project"));
            if hit.clicked && !self.log.readonly {
                self.manage = Some(Manage::Project);
                release_editor(ui, cx);
                return;
            }
            if let Some(n) = segment(
                ui,
                th,
                id("flow.stage"),
                at(0., 32., 323., 25.),
                &[&t("Working"), &t("Review"), &t("Done")],
                p.stage.min(2),
            ) {
                p.stage = n;
                self.dirty = true
            }
            self.dirty |= edit(ui, cx, at(0., 63., 181., 26.), "Add a note", &mut p.note);
            let keys = &p.keys;
            let list: Vec<_> = self
                .log
                .items
                .iter()
                .enumerate()
                .filter_map(|(i, v)| keys.contains(&v.key).then_some(i))
                .collect();
            if list.is_empty() {
                icon(ui, th, at(0., 102., 31., 25.), "\u{E896}");
                label(ui, th, at(36., 102., 284., 25.), "Drop files or links");
                if hints::link(
                    ui,
                    th,
                    at(0., 153., 323., 34.),
                    "\u{E916}",
                    "Browse recent work",
                ) {
                    self.switch(0);
                    ui.set_focus(0);
                    cx.cmds.push(Cmd::WantKeyboard(false));
                    cx.cmds.push(Cmd::HoldOpen(false));
                    ui.animate();
                }
                return;
            } else {
                if button(ui, th, at(186., 63., 53., 26.), "Ask", Tone::Plain) {
                    cx.cmds.push(Cmd::AskContext(work::draft(
                        Some(p),
                        list.iter().map(|&i| &self.log.items[i]),
                    )));
                }
                let title = if self.reopening.is_some() {
                    "Opening…"
                } else {
                    "Open all"
                };
                if button(ui, th, at(244., 63., 79., 26.), title, Tone::Selected)
                    && !self.preview
                    && self.reopening.is_none()
                {
                    if let Some(wake) = self.wake.clone() {
                        self.reopening = Some(work::reopen(
                            list.iter()
                                .take(14)
                                .map(|&i| self.log.items[i].clone())
                                .collect(),
                            wake,
                        ));
                    }
                }
            }
            let area = at(0., 93., 323., 91.);
            self.scroll(ui, area, list.len(), 2);
            self.scroll_marker(ui, th, area, list.len(), 2);
            for (j, i) in list.iter().skip(self.offset).take(2).enumerate() {
                let item = &self.log.items[*i];
                let y = 96. + j as f32 * 44.;
                if work_row(ui, th, at(0., y, 292., 39.), item).clicked && !self.preview {
                    release_editor(ui, cx);
                    open(cx, item)
                }
                if circle_button(
                    ui,
                    th,
                    pixo_ui::mix(id("flow.remove"), id(&item.key)),
                    at(296., y + 7., 25., 25.),
                    "\u{e711}",
                    11.,
                )
                .clicked
                {
                    let key = item.key.clone();
                    self.log.exclude(index, &key);
                    self.dirty = true
                }
            }
            return;
        }
        label(
            ui,
            th,
            at(0., 0., 146., 25.),
            if self.adding.is_some() {
                "Choose a project"
            } else {
                "Projects"
            },
        );
        if self.adding.is_none() && !self.log.projects.is_empty() && !self.log.readonly
            && visual::tool(ui, th, at(255., 0., 29., 27.), "flow.projects.manage", "\u{E712}", "Manage projects")
        {
            self.manage = Some(Manage::Projects);
            return;
        }
        let mut list: Vec<_> = self
            .log
            .projects
            .iter()
            .enumerate()
            .filter_map(|(i, p)| (!p.hidden).then_some(i))
            .collect();
        list.reverse();
        list.sort_by_key(|i| {
            let project = &self.log.projects[*i];
            (!project.pinned, project.stage == 2)
        });
        if !self.log.readonly && visual::tool(ui, th, at(292., 0., 31., 27.), "flow.projects.add", "\u{E710}", "Create a project") {
            self.create_project(ui);
            return;
        }
        if list.is_empty() {
            self.empty_work(ui, cx, r);
            return;
        }
        if list.len() <= 3
            && hints::link(
                ui,
                th,
                at(0., 153., 323., 34.),
                "\u{E916}",
                "Browse recent work",
            )
        {
            self.switch(0);
            ui.animate();
            return;
        }
        let area = at(0., 32., 323., 152.);
        self.scroll(ui, area, list.len(), 4);
        self.scroll_marker(ui, th, area, list.len(), 4);
        for (j, index) in list.iter().skip(self.offset).take(4).enumerate() {
            let p = &self.log.projects[*index];
            let y = 32. + j as f32 * 39.;
            let rr = at(0., y, 290., 35.);
            let key = id(&format!("flow.project.{}", p.id));
            let resp = pixo_kit::row_button(ui, th, key, rr);
            let tint = visual::accent(th);
            let stage = p.stage.min(2);
            let c = if p.pinned || resp.hovered { tint } else { th.dim };
            if p.pinned { ui.cv.fill_rrect(rr, 7., tint.a(0.07)); }
            visual::mark(ui, at(2., y, 30., 35.), "\u{E8B7}", c, 15.);
            let name = if p.name.is_empty() { t("Untitled") } else { p.name.clone() };
            ui.cv.text(&name, at(35., y, 166., 19.), &th.text(12.).semibold().middle().trim());
            let mut description = pixo_core::loc::fmt(
                if p.keys.len() == 1 { "{0} item" } else { "{0} items" }, &[&p.keys.len()],
            );
            if !p.note.is_empty() {
                description.push_str("  ·  ");
                description.push_str(&p.note);
            }
            ui.cv.text(&description, at(35., y + 18., 166., 16.), &th.text_dim(10.).middle().trim());
            ui.tip(&resp, rr, &format!("{name}\n{description}"));
            visual::mark(ui, at(204., y, 18., 35.),
                ["\u{E916}", "\u{E890}", "\u{E73E}"][stage], if stage == 2 { tint } else { th.dim }, 11.);
            ui.cv.text(&t(["Working", "Review", "Done"][stage]), at(224., y, 65., 35.),
                &th.text_dim(11.).middle().trim());
            let pin_area = at(294., y + 3., 29., 29.);
            let pin = circle_button(ui, th, pixo_ui::mix(key, 4), pin_area,
                if p.pinned { "\u{E77A}" } else { "\u{E718}" }, 12.);
            ui.tip(&pin, pin_area, &t(if p.pinned { "Unpin" } else { "Pin" }));
            if resp.clicked {
                self.pick(*index);
                break;
            }
            if (pin.clicked || resp.right_clicked) && !self.log.readonly {
                self.log.projects[*index].pinned = !p.pinned;
                self.dirty = true;
                self.offset = 0;
                ui.animate();
                return;
            }
        }
    }
}
impl Page for FlowPage {
    fn face_signal(&self) -> pixo_kit::page::FaceSignal {
        use pixo_kit::page::FaceSignal::*;
        if self.unread_heads.is_empty() { Quiet } else { Unread }
    }

    fn open_reply(&mut self, entry_id: &str) -> bool {
        self.switch(1);
        self.select_chat(entry_id, true)
    }
    fn shown(&mut self, cx: &mut Cx) {
        if let Some(n) = &self.notifications {
            if n.available() { n.look_now(pixo_notify::center::Cause::Changed); n.scan_dms(); }
        }
        self.load();
        // Incoming messages update the badge. Only the user's rail choice or
        // an explicit Reply action may change which Flow tab is open.
        if self
            .project
            .is_some_and(|i| self.log.projects.get(i).is_none_or(|p| p.hidden))
        {
            self.project = None;
            self.offset = 0;
        }
        self.refresh(cx.settings);
        if !self.preview && !cx.settings.work_paused && self.question.is_empty() {
            self.active = log::foreground();
        }
        self.visible = true;
    }
    fn hidden(&mut self) {
        self.manage = None;
        self.visible = false;
        self.dm_preview = Default::default();
        self.dashboard.confirming = false;
        self.dashboard.options = false;
        self.rail = RailWheel::default();
        self.focus_reply = false;
        self.thread_indices.clear();
        self.unread_heads.clear();
        self.results.clear();
        self.results_dirty = true;
        self.history_stamp = None;
        self.saved_threads.clear();
        self.entries.clear();
        self.chat_body = None;
        self.waiting.clear();
        self.flush()
    }
    fn background(&mut self, s: &mut Settings) {
        let ms = tick_ms();
        if self.preview || ms < self.next {
            return;
        }
        self.next = ms + 5000;
        if self.visible {
            // New messages are handled by revision in draw. Only expiry and
            // snoozes can change on their own while the inbox is idle.
            let cutoff = (now_unix() - 3 * 86400) * 1000;
            if self.tab == 3 && self.filter != 0 ||
                self.thread_indices.last().is_some_and(|&i| self.entries[i].at_ms < cutoff) {
                self.refresh(s);
            }
        }
        if !s.work_paused {
            let foreground = log::foreground();
            if self.visible && self.question.is_empty() && foreground.is_some() {
                self.active = foreground.clone();
            }
            if let Some(item) = foreground.filter(|i| i.kind != "app") {
                self.load();
                self.log.record(item, 5, None);
                self.dirty = true
            }
        }
        if self.saving.as_ref().is_some_and(|h| h.is_finished()) {
            self.collect_save()
        }
        if self.dirty && ms.saturating_sub(self.last_flush) >= 30000 {
            self.flush()
        }
    }
    fn drop_files(&mut self, files: Vec<PathBuf>, text: Option<String>) {
        let link = text.as_deref().and_then(work::bookmark);
        if self.preview || (files.is_empty() && link.is_none()) {
            return;
        }
        self.load();
        if self.log.readonly { return; }
        let index = self
            .project
            .filter(|&index| index < self.log.projects.len())
            .unwrap_or_else(|| self.log.create(t("New project")));
        if let Some(item) = link {
            self.log.record(item, 0, Some(index));
        }
        for file in files {
            let name = file
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let path = file.to_string_lossy().into_owned();
            self.log.record(
                Item {
                    key: format!("path:{}", path.to_lowercase()),
                    name,
                    path: Some(path),
                    kind: "file".into(),
                    app: t("File").into(),
                    ..Default::default()
                },
                0,
                Some(index),
            )
        }
        self.switch(2);
        self.project = Some(index);
        self.dirty = true;
        self.flush()
    }
    fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        if cx.current && ui.take_key(vk::ESCAPE, false, false) {
            if self.manage.take().is_some() {
                ui.animate();
            } else if self.adding.take().is_some() {
                self.switch(0)
            } else if self.detail.is_some() {
                self.leave_detail();
            } else if self.tab == 0 {
                self.dashboard.reset();
            } else if self.project.take().is_none() && !self.query.is_empty() {
                self.query.clear();
                self.results_dirty = true;
            }
            release_editor(ui, cx);
            self.offset = 0
        }
        let x = r.x + 13.;
        let y = r.y + 14.;
        if cx.current {
            let wheel = ui.wheel_over(rect(r.x, r.y, visual::RAIL_WIDTH, r.h));
            if let Some(target) = self.rail.turn(self.tab, wheel, ui.st.time) {
                self.switch(target);
                ui.set_focus(0);
                cx.cmds.push(Cmd::WantKeyboard(false));
                cx.cmds.push(Cmd::HoldOpen(false));
            }
            if self
                .history
                .as_ref()
                .is_some_and(|h| h.flow_changed(self.history_stamp).unwrap_or_else(|| { ui.wake_in(0.05); false }))
                || self.notifications.as_ref().is_some_and(|n|n.dm_revision()!=self.dm_revision)
            {
                self.refresh(cx.settings);
            }
            if let Some(rx) = &self.reopening {
                match rx.try_recv() {
                    Ok((opened, missing)) => {
                        self.reopening = None;
                        let title = if missing == 0 {
                            format!("Opened {opened}")
                        } else {
                            format!("Opened {opened} · {missing} unavailable")
                        };
                        cx.cmds.push(Cmd::Notice {
                            glyph: String::new(),
                            title,
                            sub: String::new(),
                        });
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => self.reopening = None,
                    _ => {}
                }
            }
            if let Some(rx) = &self.dispatch {
                match rx.try_recv() {
                    Ok((label, thread, body)) => {
                        if self.reply_key.as_ref() == Some(&thread) {
                            self.status = t(label);
                            if label.starts_with("Submitted") && self.reply == body {
                                self.reply.clear();
                            }
                        } else if label.starts_with("Submitted")
                            && self.drafts.get(&thread) == Some(&body)
                        {
                            self.drafts.remove(&thread);
                        }
                        self.dispatch = None;
                    }
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        self.dispatch = None;
                        self.status = t("Check chat in app");
                    }
                    _ => {}
                }
            }
        }
        if cx.settings.work_paused || cx.settings.work_recent_hidden || self.active.is_none() {
            self.dashboard.live = false;
        }
        self.rail_view(ui, cx, x, y);
        let content = rect(x + 87., y, 323., 188.);
        if self.manage.is_some() {
            self.manage_view(ui, cx, content);
            return;
        }
        match self.tab {
            0 if self.dashboard.live => self.live_card(ui, cx, content),
            0 => self.dashboard_view(ui, cx, content),
            2 => self.projects(ui, cx, content),
            _ => self.inbox(ui, cx, content),
        }
    }
}
impl Drop for FlowPage {
    fn drop(&mut self) {
        self.collect_save();
        if !self.preview && self.dirty {
            self.log.save();
        }
    }
}
fn open(cx: &mut Cx, i: &Item) {
    if !work::open(i) && !work::find_file(i, cx) {
        cx.cmds.push(Cmd::Notice {
            glyph: "\u{E7BA}".into(),
            title: t("Unavailable"),
            sub: i.name.clone(),
        });
    }
}
fn work_row(ui: &mut Ui, th: &Theme, r: Rect, i: &Item) -> pixo_ui::Response {
    recent_row(ui, th, r, i, i.seconds)
}
fn recent_row(ui: &mut Ui, th: &Theme, r: Rect, i: &Item, seconds:u32) -> pixo_ui::Response {
    let resp = ui.interact(id(&format!("flow.item{}", i.key)), r);
    if resp.hovered {
        let action = pixo_core::loc::tr(if i.window.is_some() {
            "Switch to window"
        } else {
            "Open"
        });
        ui.tip(&resp, r, &format!("{} · {} · {action}", i.name, i.app));
    }
    tile(ui, th, r, resp.hovered);
    if resp.hovered { ui.cursor(pixo_ui::Cursor::Hand); }
    let c = if resp.hovered { visual::accent(th) } else { th.dim };
    visual::file_mark(ui, th, rect(r.x, r.y, 26., r.h), i, resp.hovered);
    if r.h < 35. {
        let end = if seconds > 0 { 57. } else { 3. };
        ui.cv.text(
            &i.name,
            rect(r.x + 27., r.y, r.w - 27. - end, r.h),
            &th.text(11.5).medium().middle().trim(),
        );
        if seconds > 0 {
            ui.cv.text(
                &dashboard::duration(seconds),
                rect(r.right() - 56., r.y, 53., r.h),
                &th.number(10.5).color(th.dim).right().middle().trim(),
            );
        }
        return resp;
    }
    ui.cv.text(
        &i.name,
        rect(r.x + 31., r.y + 2., r.w - 33., 19.),
        &th.text(12.).medium().middle().trim(),
    );
    ui.cv.text(
        &i.app,
        rect(r.x + 31., r.y + 20., r.w - 94., 16.),
        &th.text_dim(10.).middle().trim(),
    );
    if seconds > 0 {
        ui.cv.text(
            &dashboard::duration(seconds),
            rect(r.right() - 62., r.y + 20., 57., 16.),
            &th.number(10.5).right().middle().color(c).trim(),
        );
    }
    resp
}
fn icon(ui: &mut Ui, th: &Theme, r: Rect, g: &str) {
    ui.cv
        .text(g, r, &TextStyle::icon(14., th.accent).center().middle());
}
fn tile(ui: &mut Ui, th: &Theme, r: Rect, hover: bool) {
    if hover {
        ui.cv.fill_rrect(r, 7., th.ink.a(0.075));
    }
}
fn label(ui: &mut Ui, th: &Theme, r: Rect, s: &str) {
    ui.cv.text(&t(s), r, &th.title(14.).middle().trim());
}
fn button(ui: &mut Ui, th: &Theme, r: Rect, s: &str, tone: Tone) -> bool {
    let text = t(s);
    let (resp, zoom) = pixo_kit::draw_capsule(ui, th, id(&format!("flow.btn{s}")), r, tone);
    let mut style = th.text(11.5).color(pixo_kit::capsule_ink(th, tone));
    if tone != Tone::Plain {
        style = style.medium();
    }
    let width = ui.cv.measure(&text, &style, f32::INFINITY).w;
    let area = r.inset_xy(4., 0.);
    if width > area.w && width > 0. {
        ui.tip(&resp, r, &text);
        style = style.size((style.size * area.w / width).max(9.5));
    }
    ui.push_zoom(zoom, r.center());
    ui.cv.text(&text, area, &style.center().middle().trim());
    ui.pop();
    resp.clicked
}
fn release_editor(ui: &mut Ui, cx: &mut Cx) {
    ui.set_focus(0);
    cx.cmds.push(Cmd::WantKeyboard(false));
    cx.cmds.push(Cmd::HoldOpen(false));
}

fn edit(ui: &mut Ui, cx: &mut Cx, r: Rect, hint: &str, value: &mut String) -> bool {
    let response = field(
        ui,
        cx.th,
        id(&format!("flow.field{hint}")),
        r,
        value,
        &t(hint),
    );
    if response.focused || response.gained_focus {
        cx.cmds.push(Cmd::WantKeyboard(true));
        cx.cmds.push(Cmd::HoldOpen(true))
    }
    response.changed
}
