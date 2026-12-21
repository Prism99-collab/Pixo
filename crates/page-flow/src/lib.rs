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
    show_recent: bool,
    next: u64,
    dirty: bool,
    last_flush: u64,
    saving: Option<std::thread::JoinHandle<bool>>,
    visible: bool,
    new_chats: usize,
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
    /// The history as last read (`History::stamp`).
    history_stamp: Option<(u64, usize)>,
    saved_threads: Vec<(usize, String)>,
    body_id: String,
    waiting: Vec<Entry>,
    seen_ms: i64,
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
            page.seen_ms = (now_unix() - 1800) * 1000;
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
        self.results_dirty = true;
        self.adding = None;
        self.project = None;
        self.leave_detail();
        self.offset = 0;
        self.query.clear();
        self.filter = 0
    }
    fn scroll(&mut self, ui: &mut Ui, r: Rect, n: usize, visible: usize) {
        let wheel = ui.wheel_over(r);
        if wheel < 0. {
            self.offset += 1
        } else if wheel > 0. {
            self.offset = self.offset.saturating_sub(1)
        }
        self.offset = self.offset.min(n.saturating_sub(visible))
    }
    fn now(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let at = |x, y, w, h| rect(r.x + x, r.y + y, w, h);
        let paused = cx.settings.work_paused;
        if !paused && !cx.settings.work_recent_hidden && self.active.is_some() {
            if !self.show_recent {
                self.live_card(ui, cx, r);
                return;
            }
            if button(ui, th, at(0., 0., 148., 24.), "‹ Back to Now", Tone::Plain) {
                self.show_recent = false;
            }
        } else {
            label(
                ui,
                th,
                at(0., 0., 184., 25.),
                if paused {
                    "Tracking paused"
                } else {
                    "Recent work"
                },
            );
        }
        if button(
            ui,
            th,
            at(if cx.settings.work_recent_hidden {255.} else {188.}, 0., 68., 24.),
            if paused { "Resume" } else { "Pause" },
            Tone::Plain,
        ) {
            cx.settings.work_paused = !paused;
            cx.cmds.push(Cmd::SettingsChanged)
        }
        if !cx.settings.work_recent_hidden && button(
            ui,
            th,
            at(261., 0., 62., 24.),
            "Hide",
            Tone::Plain,
        ) {
            cx.settings.work_recent_hidden = !cx.settings.work_recent_hidden;
            cx.cmds.push(Cmd::SettingsChanged)
        }
        if cx.settings.work_recent_hidden {
            self.empty_work(ui, cx, r);
            return;
        }
        let cutoff = parse_iso(&self.log.recent_from).unwrap_or(0);
        let n = self
            .log
            .items
            .iter()
            .take(12)
            .take_while(|i| parse_iso(&i.last).unwrap_or(0) > cutoff)
            .count();
        if n == 0 {
            self.empty_work(ui, cx, r);
            return;
        }
        self.scroll(ui, r, n, 3);
        for j in 0..3.min(n) {
            let item = &self.log.items[self.offset + j];
            let rr = at(0., 31. + j as f32 * 43., 254., 39.);
            let move_rect = rect(rr.right() + 5., rr.y + 5., 29., 29.);
            let move_item = circle_button(
                ui,
                th,
                id(&format!("flow.move.{}", item.key)),
                move_rect,
                "\u{E8B7}",
                14.,
            );
            ui.tip(&move_item, move_rect, &t("Move to project"));
            let ask_rect = rect(rr.right() + 39., rr.y + 5., 29., 29.);
            let ask = circle_button(
                ui,
                th,
                id(&format!("flow.ask.{}", item.key)),
                ask_rect,
                "\u{e8bd}",
                13.,
            );
            ui.tip(&ask, ask_rect, &t("Ask about this item"));
            if ask.clicked {
                cx.cmds
                    .push(Cmd::AskContext(work::draft(None, std::iter::once(item))));
            }
            let resp = work_row(ui, th, rr, item);
            if resp.right_clicked || move_item.clicked {
                let key = item.key.clone();
                self.switch(2);
                self.adding = Some(key);
                return;
            }
            if resp.clicked && !self.preview {
                open(item)
            }

            if resp.held && resp.drag_total.x.abs() + resp.drag_total.y.abs() > 6. {
                if let Some(path) = &item.path {
                    cx.cmds.push(Cmd::DragFiles(vec![path.into()]))
                } else {
                    cx.cmds.push(Cmd::DragText(item.name.clone()))
                }
            }
        }
        if button(ui, th, at(0., 163., 108., 24.), "Clear recent", Tone::Plain) {
            self.log.recent_from = iso_utc(now_unix());
            self.dirty = true
        }
        if hints::link(
            ui,
            th,
            at(115., 160., 208., 28.),
            "\u{E8B7}",
            "View projects",
        ) {
            self.switch(2);
            ui.animate();
        }
        if n == 1
            && hints::link(
                ui,
                th,
                at(0., 83., 323., 34.),
                "\u{E710}",
                "Create a project with this item",
            )
        {
            let key = self.log.items[self.offset].key.clone();
            self.switch(2);
            self.adding = Some(key);
            self.create_project(ui);
        }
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
                label(ui, th, at(36., 102., 284., 25.), "Drop files here");
                ui.cv.text(
                    &t("Or right-click a recent item to move it here."),
                    at(36., 128., 285., 18.),
                    &th.text_dim(11.).trim(),
                );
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
            self.scroll(ui, at(0., 93., 323., 91.), list.len(), 2);
            for (j, i) in list.iter().skip(self.offset).take(2).enumerate() {
                let item = &self.log.items[*i];
                let y = 96. + j as f32 * 44.;
                if work_row(ui, th, at(0., y, 292., 39.), item).clicked && !self.preview {
                    open(item)
                }
                if circle_button(
                    ui,
                    th,
                    id(&format!("flow.remove{j}")),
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
            && button(ui, th, at(150., 0., 79., 25.), "Manage", Tone::Plain)
        {
            self.manage = Some(Manage::Projects);
            return;
        }
        if button(ui, th, at(235., 0., 88., 25.), "+ New", Tone::Accent) {
            self.create_project(ui);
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
        list.sort_by_key(|i| !self.log.projects[*i].pinned);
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
        self.scroll(ui, r, list.len(), 4);
        for (j, index) in list.iter().skip(self.offset).take(4).enumerate() {
            let p = &self.log.projects[*index];
            let y = 32. + j as f32 * 39.;
            let rr = at(0., y, 323., 35.);
            let resp = ui.interact(id(&format!("flow.project{index}")), rr);
            let c = visual::hue(th,[3,2,0][p.stage.min(2)]);
            if resp.hovered { ui.cursor(pixo_ui::Cursor::Hand); }
            tile(ui, th, rr, resp.hovered);
            visual::mark(
                ui,
                at(3., y, 30., 35.),
                if p.pinned { "\u{e718}" } else { "\u{e8b7}" }, c, 15.,
            );
            ui.cv.text(
                if p.name.is_empty() {
                    "Untitled"
                } else {
                    &p.name
                },
                at(36., y, 190., 35.),
                &th.text(12.).middle().trim(),
            );
            ui.cv.text(
                &format!(
                    "{} · {}",
                    p.keys.len(),
                    t(["Working", "Review", "Done"][p.stage.min(2)])
                ),
                at(226., y, 91., 35.),
                &th.text(10.5).color(c).right().middle().trim(),
            );
            if resp.clicked {
                self.pick(*index);
                break;
            }
            if resp.right_clicked {
                self.log.projects[*index].pinned = !p.pinned;
                self.dirty = true
            }
        }
    }
}
impl Page for FlowPage {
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
        self.new_chats = self.unread();
    }
    fn hidden(&mut self) {
        self.manage = None;
        self.visible = false;
        self.rail = RailWheel::default();
        self.focus_reply = false;
        self.thread_indices.clear();
        self.results.clear();
        self.results_dirty = true;
        self.history_stamp = None;
        self.saved_threads.clear();
        self.entries.clear();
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
                self.new_chats = self.unread();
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
    fn drop_files(&mut self, files: Vec<PathBuf>, _: Option<String>) {
        if self.preview || files.is_empty() {
            return;
        }
        self.load();
        let index = self
            .project
            .unwrap_or_else(|| self.log.create(t("New project")));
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
                ui.set_focus(0);
                cx.cmds.push(Cmd::WantKeyboard(false));
                cx.cmds.push(Cmd::HoldOpen(false));
            } else {
                self.project = None
            }
            self.offset = 0
        }
        let x = r.x + 13.;
        let y = r.y + 14.;
        if cx.current {
            let wheel = ui.wheel_over(rect(r.x, r.y, 95., r.h));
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
                self.new_chats = self.unread();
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
        self.rail_view(ui,cx,x,y);
        let content = rect(x + 87., y, 323., 188.);
        if self.manage.is_some() {
            self.manage_view(ui, cx, content);
            return;
        }
        match self.tab {
            0 => self.now(ui, cx, content),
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
fn open(i: &Item) {
    if log::activate(i) {
        return;
    }
    if let Some(path) = &i.path {
        pixo_tools::grab::open_result(std::path::Path::new(path), false)
    } else if !work::launch(i) {
        pixo_ui::win::set_clipboard_text(i.url.as_ref().unwrap_or(&i.name));
    }
}
fn work_row(ui: &mut Ui, th: &Theme, r: Rect, i: &Item) -> pixo_ui::Response {
    let resp = ui.interact(id(&format!("flow.item{}", i.key)), r);
    ui.tip(
        &resp,
        r,
        &format!(
            "{} · {}",
            i.name,
            t(if i.path.is_some() || i.url.is_some() {
                "Open"
            } else if i.window.is_some() {
                "Switch to window"
            } else {
                "Copy name"
            })
        ),
    );
    tile(ui, th, r, resp.hovered);
    if resp.hovered { ui.cursor(pixo_ui::Cursor::Hand); }
    let (glyph, tone) = match i.kind.as_str() {
        "code" => ("\u{E943}", 2),
        "tab" => ("\u{E774}", 3),
        "sheet" => ("\u{E80A}", 0),
        "pdf" => ("\u{EA90}", 1),
        "doc" => ("\u{E8A5}", 3),
        _ => ("\u{ECAA}", 2),
    };
    let c = visual::hue(th, tone);
    visual::mark(ui,rect(r.x + 3.,r.y,33.,39.),glyph,c,15.);
    ui.cv.text(
        &i.name,
        rect(r.x + 38., r.y + 2., r.w - 105., 19.),
        &th.text(12.).middle().trim(),
    );
    ui.cv.text(
        &i.app,
        rect(r.x + 38., r.y + 20., r.w - 105., 16.),
        &th.text_dim(10.).middle().trim(),
    );
    let duration = if i.seconds >= 3600 {
        format!("{}h {}m", i.seconds / 3600, i.seconds / 60 % 60)
    } else if i.seconds > 0 {
        format!("{}m", i.seconds.div_ceil(60))
    } else {
        String::new()
    };
    ui.cv.text(
        &duration,
        rect(r.x + r.w - 64., r.y, 60., 39.),
        &th.number(11.).center().middle().color(c).trim(),
    );
    resp
}
fn icon(ui: &mut Ui, th: &Theme, r: Rect, g: &str) {
    ui.cv
        .text(g, r, &TextStyle::icon(14., th.accent).center().middle());
}
fn tile(ui: &mut Ui, th: &Theme, r: Rect, hover: bool) {
    pixo_kit::faded_surface(ui,r,if hover {th.pills.unwrap_or(th.accent)} else {th.ink}, if hover {0.17} else {0.052},false);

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
