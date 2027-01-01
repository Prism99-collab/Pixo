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

fn intro(ui: &mut Ui, cx: &Cx, r: Rect, glyph: &str, title: &str) {
    let th = cx.th;
    let center = rect(r.cx() - 32., r.y + 54., 64., 39.);
    pixo_kit::companion::illustration(ui, cx, center, glyph);
    ui.cv.text(
        &t(title),
        rect(r.x, r.y + 98., r.w, 22.),
        &th.title(14.).middle().center().trim(),
    );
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
        if self.tab == 2 {
            intro(ui, cx, r, "\u{E8B7}", "Drop files here");
            if link(
                ui,
                th,
                rect(r.cx() - 82., r.bottom() - 38., 164., 34.),
                "\u{E9D2}",
                "Browse recent work",
            ) {
                self.switch(0);
                ui.animate();
            }
            return;
        }
        intro(ui, cx, r, "\u{ED1A}", "Recent work is hidden");
        if link(ui, th, slot(r, 0, 2), "\u{E890}", "Show recent work") {
            cx.settings.work_recent_hidden = false;
            cx.cmds.push(Cmd::SettingsChanged);
        }
        if link(ui, th, slot(r, 1, 2), "\u{E8B7}", "View projects") {
            self.switch(2);
            ui.animate();
        }
    }

    pub(super) fn inbox_help(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let chats = self.tab == 1;
        let searching = !self.query.is_empty();
        let filtered = self.filter != 0;
        let unavailable = self
            .notifications
            .as_ref()
            .is_some_and(|n| !n.available() && n.status() != "starting");
        let blocked = if self.preview || searching || filtered {
            None
        } else {
            pixo_notify::permissions::blocked_senders()
        };
        let (glyph, title) = if searching {
            ("\u{E721}", "Nothing matches")
        } else if filtered {
            ("\u{E73E}", "All caught up")
        } else if unavailable || blocked.is_some() {
            ("\u{E7BA}", "Check Windows alerts")
        } else if chats {
            ("\u{E8BD}", "")
        } else {
            ("\u{EA8F}", "Nothing here yet")
        };
        let center = rect(
            r.cx() - 38.,
            r.y + if title.is_empty() { 83. } else { 57. },
            76.,
            45.,
        );
        pixo_kit::companion::illustration(ui, cx, center, glyph);
        if !title.is_empty() {
            let area = rect(r.x, r.y + 107., r.w, 22.);
            ui.cv
                .text(&t(title), area, &th.title(13.).middle().center().trim());
            if let Some(reason) = blocked {
                let hit = ui.interact(id("flow.blocked"), area);
                ui.tip(&hit, area, &reason);
            }
        }
        if searching
            && link(
                ui,
                th,
                rect(r.cx() - 62., r.y + 139., 124., 32.),
                "\u{E711}",
                "Clear search",
            )
        {
            self.query.clear();
            *ui.edit_state(id("flow.fieldSearch")) = Default::default();
            self.results_dirty = true;
            self.offset = 0;
            release_editor(ui, cx);
            ui.animate();
        } else if !searching && !title.is_empty() {
            let slot = |i: f32| rect(r.cx() - 38. + i * 44., r.y + 144., 32., 30.);
            let (glyph, label, target) = match (chats, filtered) {
                (true, true) => ("\u{E8BD}", "All chats", 1),
                (false, false) => ("\u{E8BD}", "View conversations", 1),
                _ => ("\u{EA8F}", "All notifications", 3),
            };
            if visual::tool(ui, th, slot(0.), "flow.empty.view", glyph, label) {
                self.switch(target);
                release_editor(ui, cx);
                ui.animate();
            }
            if visual::tool(
                ui,
                th,
                slot(1.),
                "flow.empty.windows",
                "\u{E7F4}",
                "Windows alerts",
            ) && !self.preview
            {
                let _ = std::process::Command::new("explorer.exe")
                    .arg("ms-settings:notifications")
                    .spawn();
            }
        }
    }
}
