//! Contextual actions in the space left by a short list. Never inject sample items.
use super::*;

pub(super) fn link(ui: &mut Ui, th: &Theme, r: Rect, glyph: &str, text: &str) -> bool {
    let resp = pixo_kit::row_button(ui, th, id(&format!("flow.action.{text}")), r);
    let compact = r.w < 175.;
    let c = visual::hue(th, if glyph == "\u{E8B7}" { 2 } else { 0 });
    if compact {
        pixo_kit::faded_surface(ui, r, c, 0.15, true);
    }
    if r.w <= 106. && r.h >= 40. {
        visual::mark(ui, rect(r.x, r.y + 1., r.w, 20.), glyph, c, 14.);
        ui.cv.text(
            &t(text),
            rect(r.x + 2., r.y + 21., r.w - 4., 19.),
            &th.text(10.).middle().trim().center(),
        );
        ui.tip(&resp, r, &t(text));
        return resp.clicked;
    }
    visual::mark(ui, rect(r.x + 1., r.y, 25., r.h), glyph, c, 14.);
    ui.tip(&resp, r, &t(text));
    ui.cv.text(
        &t(text),
        rect(r.x + 28., r.y, r.w - if compact { 31. } else { 55. }, r.h),
        &th.text(if compact { 11. } else { 12. }).middle().trim(),
    );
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
    let tab = match glyph {
        "\u{E8B7}" => 2,
        "\u{E8BD}" | "\u{ED1A}" => 1,
        "\u{E7F4}" => 3,
        _ => 0,
    };
    visual::illustration(ui, th, rect(r.x, r.y + 26., r.w, 46.), glyph, tab);
    ui.cv.text(
        &t(title),
        rect(r.x, r.y + 72., r.w, 22.),
        &th.title(14.).middle().center().trim(),
    );
    let description = t(text);
    let body = rect(r.x + 6., r.y + 96., r.w - 12., 45.);
    ui.cv
        .text(&description, body, &th.text_dim(11.5).wrap().center());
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
                "Drop files here or choose items from Now. Reopen the set with one click.",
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
        let row = |i: f32| rect(r.x + 164. * i, r.y + 146., 159., 38.);
        if projects {
            if link(ui, th, row(0.), "\u{E710}", "Create a project") {
                self.create_project(ui);
                return;
            }
            if link(ui, th, row(1.), "\u{E916}", "Browse recent work") {
                self.switch(0);
                ui.animate();
            }
        } else {
            if hidden || paused {
                if link(
                    ui,
                    th,
                    row(0.),
                    "\u{E768}",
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
            } else if link(ui, th, row(0.), "\u{E710}", "Create a project") {
                self.create_project(ui);
                return;
            }
            if link(ui, th, row(1.), "\u{E8B7}", "View projects") {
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
        let empty = self.results.is_empty();
        if empty {
            let unavailable = self
                .notifications
                .as_ref()
                .is_some_and(|n| !n.available() && n.status() != "starting");
            let (glyph, title, text) = if searching {
                (
                    "\u{E721}",
                    "Nothing matches",
                    "Try a sender, an app or a few words from the message.",
                )
            } else if unavailable {
                ("\u{E7BA}","Notification access unavailable","Allow notification access in Windows and enable desktop alerts in your chat app.")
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
        let first = if triple {
            rect(r.x, r.y + 144., 105., 43.)
        } else if empty {
            rect(r.x, r.y + 146., 159., 38.)
        } else {
            rect(r.x, r.y + 114., r.w, 34.)
        };
        let second = if triple {
            rect(r.x + 109., r.y + 144., 105., 43.)
        } else if empty {
            rect(r.x + 164., r.y + 146., 159., 38.)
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
                if searching { "\u{E711}" } else { "\u{E7F4}" },
                if searching {
                    "Clear search"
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
                self.switch(3);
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
            let system = rect(r.x + 218., r.y + 144., 105., 43.);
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
