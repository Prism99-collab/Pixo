//! Contextual actions in the space left by a short list. Never inject sample items.
use super::*;

// Keep equal spacing and hit targets as the available width changes.
fn slot(r: Rect, index: usize, count: usize) -> Rect {
    let gap = 8.;
    let width = (r.w - gap * (count - 1) as f32) / count as f32;
    rect(
        r.x + (width + gap) * index as f32,
        r.bottom() - 44.,
        width,
        43.,
    )
}

#[test]
fn action_slots_stay_inside_the_panel() {
    for width in [268., 323., 395.] {
        let area = rect(13., 8., width, 188.);
        for count in [2, 3] {
            let last = slot(area, count - 1, count);
            assert!((last.right() - area.right()).abs() < 0.001);
            assert!(last.bottom() <= area.bottom());
            assert!(slot(area, 0, count).right() < slot(area, 1, count).x);
        }
    }
}

pub(super) fn link(ui: &mut Ui, th: &Theme, r: Rect, glyph: &str, text: &str) -> bool {
    let resp = pixo_kit::row_button(ui, th, id(&format!("flow.action.{text}")), r);
    let title = t(text);
    ui.tip(&resp, r, &title);
    let compact = r.w < 175. || r.h >= 40.;
    let primary = matches!(
        text,
        "Show recent work" | "Create a project" | "Resume tracking" | "Clear search"
    );
    let c = if primary || resp.hovered {
        visual::accent(th)
    } else {
        th.dim
    };
    if compact {
        ui.cv.fill_rrect(
            r.inset_xy(0., if r.w < 140. { 0. } else { 3. }),
            8.,
            if primary { c.a(0.17) } else { th.ink.a(0.045) },
        );
    }
    if r.w < 140. && r.h >= 40. {
        visual::mark(ui, rect(r.x, r.y + 5., r.w, 16.), glyph, c, 12.);
        let area = rect(r.x + 3., r.y + 20., r.w - 6., r.h - 21.);
        ui.cv.text(
            &title,
            area,
            &th.text(10.)
                .line_height(12.)
                .wrap()
                .max_lines(2)
                .middle()
                .trim()
                .center(),
        );
        return resp.clicked;
    }
    visual::mark(ui, rect(r.x + 1., r.y, 25., r.h), glyph, c, 14.);
    let area = rect(r.x + 28., r.y, r.w - if compact { 33. } else { 55. }, r.h);
    let style = th
        .text(if compact { 11.5 } else { 12. })
        .wrap()
        .max_lines(2)
        .line_height(14.)
        .middle()
        .trim();
    let style = if primary {
        style.semibold()
    } else {
        style.color(th.dim.mix(th.ink, 0.55))
    };
    ui.cv.text(&title, area, &style);
    if !compact {
        ui.cv.text(
            "\u{E76C}",
            rect(r.right() - 23., r.y, 21., r.h),
            &th.icon(10.)
                .center()
                .middle()
                .color(if resp.hovered { th.accent } else { th.faint }),
        );
    }
    resp.clicked
}

fn intro(ui: &mut Ui, th: &Theme, r: Rect, glyph: &str, title: &str, text: &str) {
    let center = rect(r.cx() - 16., r.y + 32., 32., 32.);
    let c = visual::accent(th);
    ui.cv.fill_oval(center, c.a(0.10));
    visual::mark(ui, center, glyph, c, 17.);
    ui.cv.text(
        &t(title),
        rect(r.x, r.y + 68., r.w, 23.),
        &th.title(14.).middle().center().trim(),
    );
    let description = t(text);
    let body = rect(r.x + 10., r.y + 94., r.w - 20., 46.);
    let style = th
        .text(11.5)
        .color(th.dim.mix(th.ink, 0.3))
        .wrap()
        .line_height(15.)
        .max_lines(3)
        .trim()
        .center();
    ui.cv.text(&description, body, &style);
}
impl FlowPage {
    pub(super) fn create_project(&mut self, ui: &mut Ui) {
        if self.tab != 2 {
            self.switch(2);
        }
        let index = self.log.create(String::new());
        self.pick(index);
        self.dirty = true;
        let key = id("flow.fieldProject name");
        *ui.edit_state(key) = Default::default();
        ui.set_focus(key);
        ui.animate();
    }

    pub(super) fn empty_work(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let hidden = cx.settings.work_recent_hidden;
        let paused = cx.settings.work_paused;
        let projects = self.tab == 2;
        let (glyph, title, text) = if projects {
            (
                "\u{E8B7}",
                "Group related work",
                "Drop files here or choose recent items. Reopen the set with one click.",
            )
        } else if hidden {
            (
                "\u{ED1A}",
                "Recent work is hidden",
                "Show the list again when you’re ready. Your projects are still available.",
            )
        } else if paused {
            (
                "\u{E769}",
                "Tracking is paused",
                "Resume to see the documents and browser tabs you work on here.",
            )
        } else {
            (
                "\u{E8A5}",
                "Nothing open right now",
                "Open a document, PDF or code file. Right-click its row to move it to a project.",
            )
        };
        intro(ui, th, r, glyph, title, text);
        let row = |i| slot(r, i, 2);
        if projects {
            if link(ui, th, row(0), "\u{E710}", "Create a project") {
                self.create_project(ui);
                return;
            }
            if link(ui, th, row(1), "\u{E9D2}", "Browse recent work") {
                self.switch(0);
                ui.animate();
            }
        } else {
            if hidden || paused {
                if link(
                    ui,
                    th,
                    row(0),
                    if hidden { "\u{E890}" } else { "\u{E768}" },
                    if hidden {
                        "Show recent work"
                    } else {
                        "Resume tracking"
                    },
                ) {
                    if hidden {
                        cx.settings.work_recent_hidden = false;
                    } else {
                        cx.settings.work_paused = false;
                    }
                    cx.cmds.push(Cmd::SettingsChanged);
                }
            } else if link(ui, th, row(0), "\u{E710}", "Create a project") {
                self.create_project(ui);
                return;
            }
            if link(ui, th, row(1), "\u{E8B7}", "View projects") {
                self.switch(2);
                ui.animate();
            }
        }
    }

    pub(super) fn inbox_help(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let chats = self.tab == 1;
        let searching = !self.query.is_empty();
        let waiting = !chats && self.filter == 1;
        let unread = chats && self.filter == 1;
        let empty = self.results.is_empty();
        if empty {
            let unavailable = self
                .notifications
                .as_ref()
                .is_some_and(|n| !n.available() && n.status() != "starting");
            let blocked = if self.preview || searching || waiting || unread {
                None
            } else {
                pixo_notify::permissions::blocked_senders()
            };
            let (glyph, title, text) = if searching {
                (
                    "\u{E721}",
                    "Nothing matches",
                    "Try a sender, an app or a few words from the message.",
                )
            } else if unread {
                ("\u{E73E}", "All caught up", "No new chats to review in Flow. Other apps keep their own read status.")
            } else if unavailable {
                ("\u{E7BA}","Notification access unavailable","Allow notification access in Windows and enable desktop alerts in your chat app.")
            } else if let Some(reason) = blocked.as_deref() {
                ("\u{E7BA}", "Check Windows alerts", reason)
            } else if chats {
                ("\u{E8BD}","No recent conversations","Open the Discord DM list to check unread chats. Other apps need Windows notifications.")
            } else if waiting {
                ("\u{E73E}","All caught up","Questions and requests from recent messages appear here until you mark them done.")
            } else {
                ("\u{E7F4}","Nothing here yet","Notifications and Pixo alerts are stored locally. Choose which alerts appear in Settings.")
            };
            intro(ui, th, r, glyph, title, text);
        }
        let triple = empty && !searching;
        let count = if triple { 3 } else { 2 };
        let first = if empty {
            slot(r, 0, count)
        } else {
            rect(r.x, r.y + 114., r.w, 34.)
        };
        let second = if empty {
            slot(r, 1, count)
        } else {
            rect(r.x, r.y + 150., r.w, 34.)
        };
        let show_first = empty || self.results.len() == 1;
        if show_first
            && (searching || waiting || chats)
            && link(
                ui,
                th,
                first,
                if searching { "\u{E711}" } else if unread { "\u{E8BD}" } else { "\u{E7F4}" },
                if searching {
                    "Clear search"
                } else if unread {
                    "All chats"
                } else {
                    "All notifications"
                },
            )
        {
            if searching {
                self.query.clear();
                *ui.edit_state(id("flow.fieldSearch")) = Default::default();
                self.results_dirty = true;
                self.offset = 0;
            } else {
                self.switch(if unread { 1 } else { 3 });
            }
            ui.set_focus(0);
            cx.cmds.push(Cmd::WantKeyboard(false));
            cx.cmds.push(Cmd::HoldOpen(false));
            ui.animate();
            return;
        }
        if show_first
            && !searching
            && !waiting
            && !chats
            && link(ui, th, first, "\u{E8BD}", "View conversations")
        {
            self.switch(1);
            ui.set_focus(0);
            cx.cmds.push(Cmd::WantKeyboard(false));
            cx.cmds.push(Cmd::HoldOpen(false));
            ui.animate();
            return;
        }
        if triple {
            let system = slot(r, 2, 3);
            if link(ui, th, system, "\u{E7F4}", "Windows alerts") && !self.preview {
                let _ = std::process::Command::new("explorer.exe")
                    .arg("ms-settings:notifications")
                    .spawn();
            }
        }
        if link(ui, th, second, "\u{E713}", "Alert settings") {
            cx.cmds.push(Cmd::OpenPrefs("Alerts".into()));
        }
    }
}
