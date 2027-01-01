use super::*;

impl FlowPage {
    pub(super) fn live_card(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let at = |x, y, w, h| rect(r.x + x, r.y + y, w, h);
        let Some(item) = &self.active else { return };
        label(ui, th, at(0., 0., 80., 20.), "Now");
        ui.cv.text(
            &t(if self.question.is_empty() {
                "Live"
            } else {
                "Draft"
            }),
            at(84., 0., 114., 20.),
            &th.text_dim(10.).color(th.accent).middle().trim(),
        );
        tile(ui, th, at(0., 22., 323., 96.), false);
        let title = at(4., 24., 204., 43.);
        let hit = pixo_kit::row_button(ui, th, id("flow.live.open"), title);
        ui.tip(&hit, title, &t("Open"));
        if hit.clicked && !self.preview {
            release_editor(ui, cx);
            open(cx, item);
        }
        visual::file_mark(ui, th, at(6., 25., 34., 40.), item, hit.hovered);
        ui.cv.text(
            &item.name,
            at(45., 26., 161., 20.),
            &th.title(12.).middle().trim(),
        );
        ui.cv.text(
            &t(&item.app),
            at(45., 46., 161., 17.),
            &th.text_dim(11.).middle().trim(),
        );
        let explain = button(
            ui,
            th,
            at(211., 32., 104., 26.),
            "What's this?",
            Tone::Plain,
        );
        let response = field(
            ui,
            th,
            id("flow.question"),
            at(8., 76., 272., 30.),
            &mut self.question,
            &t("Ask anything about it…"),
        );
        if response.focused || response.gained_focus {
            cx.cmds.push(Cmd::WantKeyboard(true));
            cx.cmds.push(Cmd::HoldOpen(true));
        }
        let send = at(285., 76., 30., 30.);
        let ask = circle_button(ui, th, id("flow.ask.now"), send, "\u{E724}", 14.);
        ui.tip(&ask, send, &t("Open in Ask Pixo"));
        if explain || response.submitted || ask.clicked {
            let prompt = if explain || self.question.trim().is_empty() {
                t("What's this?")
            } else {
                self.question.trim().to_owned()
            };
            ui.set_focus(0);
            cx.cmds.push(Cmd::HoldOpen(false));
            cx.cmds.push(Cmd::WantKeyboard(false));
            cx.cmds.push(Cmd::AskContext(format!(
                "{prompt}\n\n{} ({})",
                item.name, item.app
            )));
        }
        if button(ui, th, at(0., 121., 110., 24.), "Recent  ›", Tone::Plain) {
            self.dashboard.live = false;
            ui.set_focus(0);
            cx.cmds.push(Cmd::HoldOpen(false));
            cx.cmds.push(Cmd::WantKeyboard(false));
        }
        if button(ui, th, at(255., 121., 68., 24.), "Pause", Tone::Plain) {
            cx.settings.work_paused = true;
            cx.cmds.push(Cmd::SettingsChanged);
        }
        let cutoff = parse_iso(&self.log.recent_from).unwrap_or(0);
        let rr = at(0., 149., 323., 39.);
        if let Some(last) = self
            .log
            .items
            .iter()
            .take(12)
            .find(|i| i.key != item.key && parse_iso(&i.last).unwrap_or(0) > cutoff)
        {
            if work_row(ui, th, rr, last).clicked && !self.preview {
                release_editor(ui, cx);
                open(cx, last);
            }
        } else {
            ui.cv.text(
                &t("Recent documents and web pages appear here."),
                rr,
                &th.text_dim(11.).middle().trim(),
            );
        }
    }
}
