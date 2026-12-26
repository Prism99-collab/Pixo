mod detail;
mod report;
use super::*;
use pixo_kit::{capsule, tab_segment, switch_row, Tone};

#[derive(Default, PartialEq, Eq)]
pub(super) enum Tab {
    #[default]
    Limits,
    Log,
}
pub(super) struct State {
    pub tab: Tab,
    pub open: Option<usize>,
    pub clear_armed: f64,
    offset: usize,
    detail: Option<detail::Incident>,
    report: Option<report::Report>,
}
impl Default for State {
    fn default() -> Self {
        Self {
            tab: Tab::Limits,
            open: None,
            clear_armed: -10.,
            offset: 0,
            detail: None,
            report: None,
        }
    }
}
impl HardwarePage {
    pub fn preview_report(&mut self) {
        if self.monitor.is_some() { return; }
        self.open_log(None);
        if let LogSource::Sample(events) = &self.log {
            self.alerts.report = Some(report::Report::new(events, &self.snap));
        }
    }

    pub(super) fn mark_seen(&mut self) {
        match &mut self.log {
            LogSource::Real(log) => lock(log).mark_seen(),
            LogSource::Sample(events) => events.iter_mut().for_each(|e| e.seen = true),
        }
    }
    pub(super) fn alerts_view(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let log = self.alerts.tab == Tab::Log;
        if let Some(i) = tab_segment(
            ui,
            th,
            id("hw.alerts.tabs"),
            rect(r.x, r.y, 169., 25.),
            &[&t("Limits"), &t("Log")],
            log as usize,
        ) {
            self.alerts = State::default();
            if i == 1 {
                self.alerts.tab = Tab::Log;
                self.mark_seen();
            }
        }
        if self.alerts.tab == Tab::Log {
            self.log_view(ui, th, r);
            return;
        }
        let s = &mut *cx.settings;
        let mut dirty = false;
        if switch_row(
            ui,
            th,
            id("hw.alerts.enabled"),
            rect(r.x + 188., r.y, 144., 25.),
            &t("Warnings"),
            "",
            s.strain_warnings,
        ) {
            s.strain_warnings = !s.strain_warnings;
            dirty = true;
        }
        let limits = id("hw.alerts.limits");
        let viewport = rect(r.x, r.y + 30., r.w, r.h - 30.);
        ui.scroll_begin(limits, viewport);
        let values = [
            (&mut s.strain_cpu, &mut s.strain_cpu_line),
            (&mut s.strain_gpu, &mut s.strain_gpu_line),
            (&mut s.strain_ram, &mut s.strain_ram_line),
            (&mut s.strain_gpu_temp, &mut s.strain_gpu_temp_line),
            (&mut s.strain_cpu_temp, &mut s.strain_cpu_temp_line),
        ];
        for (i, ((on, line), target)) in
            values.into_iter().zip(pixo_hw::strain::TARGETS).enumerate()
        {
            let y = viewport.y + 27. * i as f32;
            let key = mix(id("hw.limit"), i as u64);
            if switch_row(
                ui,
                th,
                key,
                rect(r.x, y, 193., 26.),
                &t(target.name),
                "",
                *on,
            ) {
                *on = !*on;
                dirty = true;
            }
            ui.cv.text(
                &format!("{:.0}{}", *line, target.unit),
                rect(r.x + 239., y, 49., 26.),
                &th.text(11.).middle(),
            );
            for (j, (label, delta)) in [("−", -1.), ("+", 1.)].into_iter().enumerate() {
                if capsule(
                    ui,
                    th,
                    mix(key, 20 + j as u64),
                    rect(r.x + 201. + j as f32 * 99., y + 1., 32., 24.),
                    label,
                    Tone::Plain,
                )
                .clicked
                {
                    *line = fmt::move_line(*line, delta, i >= 3);
                    dirty = true;
                }
            }
        }
        let status = match &self.log {
            LogSource::Real(l) => lock(l).windows_status(),
            LogSource::Sample(_) => "Preview",
        };
        if switch_row(
            ui, th, id("hw.alerts.windows"),
            rect(r.x, viewport.y + 136., viewport.w, 37.),
            &t("Windows events"), &t(status), s.windows_incidents,
        ) {
            s.windows_incidents = !s.windows_incidents;
            dirty = true;
        }
        ui.scroll_end(limits, viewport, 173., &pixo_ui::Paint::from(th.dim));
        if dirty {
            changed(cx);
        }
    }
    fn log_view(&mut self, ui: &mut Ui, th: &Theme, r: Rect) {
        if let Some(idx) = self.alerts.open.take() {
            self.alerts.detail = match &self.log {
                LogSource::Real(l) => lock(l).events().get(idx).cloned(),
                LogSource::Sample(e) => e.get(idx).cloned(),
            }.map(detail::Incident::new);
            ui.st.scroll(id("hw.log.detail")).jump(0.);
        }
        if let Some(e) = &self.alerts.detail {
            if capsule(
                ui,
                th,
                id("hw.log.back"),
                rect(r.x + 251., r.y, 81., 25.),
                &t("Back"),
                Tone::Plain,
            )
            .clicked
                || ui.take_key(27, false, false)
            {
                self.alerts.detail = None;
                ui.animate();
            } else {
                detail::show(ui, th, r, e);
            }
            return;
        }
        if let Some(report) = &mut self.alerts.report {
            match report.show(ui, th, r) {
                report::Navigation::Stay => {}
                report::Navigation::Back => self.alerts.report = None,
                report::Navigation::Inspect(event) => {
                    self.alerts.detail = Some(detail::Incident::new(*event));
                    ui.st.scroll(id("hw.log.detail")).jump(0.);
                }
            }
            return;
        }
        let export = capsule(
            ui,
            th,
            id("hw.log.report"),
            rect(r.x + 174., r.y, 77., 25.),
            &t("Report"),
            Tone::Plain,
        );
        ui.tip(
            &export,
            rect(r.x + 174., r.y, 77., 25.),
            &t("View report here with app names hidden"),
        );
        if export.clicked {
            let events = match &self.log {
                LogSource::Real(l) => lock(l).events().to_vec(),
                LogSource::Sample(e) => e.clone(),
            };
            self.alerts.clear_armed = -10.;
            self.alerts.report = Some(report::Report::new(&events, &self.snap));
            ui.st.scroll(id("hw.report.body")).jump(0.);
            ui.animate();
            return;
        }
        let armed = ui.st.time - self.alerts.clear_armed < 3.;
        if capsule(
            ui,
            th,
            id("hw.log.clear"),
            rect(r.x + 255., r.y, 77., 25.),
            &t(if armed { "Confirm" } else { "Clear" }),
            if armed { Tone::Danger } else { Tone::Plain },
        )
        .clicked
        {
            if armed {
                match &mut self.log {
                    LogSource::Real(l) => lock(l).clear(),
                    LogSource::Sample(e) => e.clear(),
                }
                self.alerts.clear_armed = -10.;
                self.alerts.offset = 0;
                self.alerts.open = None;
            } else {
                self.alerts.clear_armed = ui.st.time;
            }
        }
        let guard;
        let events = match &self.log {
            LogSource::Real(l) => {
                guard = lock(l);
                guard.events()
            }
            LogSource::Sample(e) => e.as_slice(),
        };
        if events.is_empty() {
            report::empty_log(ui, th, r, &self.snap);
            return;
        }
        let wheel = ui.wheel_over(r);
        if wheel != 0. {
            self.alerts.offset = self
                .alerts
                .offset
                .saturating_add_signed(if wheel > 0. { -1 } else { 1 })
                .min(events.len().saturating_sub(6));
            self.alerts.open = None;
        }
        let start = self
            .alerts
            .open
            .unwrap_or(self.alerts.offset)
            .min(events.len() - 1);
        for (i, e) in events.iter().enumerate().skip(start).take(6) {
            let row = rect(r.x, r.y + 30. + (i - start) as f32 * 29., r.w, 28.);

            let hit = pixo_kit::row_button(ui, th, mix(id("hw.log.entry"), i as u64), row);
            if hit.hovered {
                let when = fmt::when(&e.at, pixo_core::time::now_unix());
                ui.tip(&hit, row, &format!("{}  ·  {}", when, detail::summary(e)));
            }
            if hit.clicked {
                self.alerts.detail = Some(detail::Incident::new(e.clone()));
                ui.st.scroll(id("hw.log.detail")).jump(0.);
                ui.animate();
            }
            let color = if e.key == "win:defender" { draw::pal(th).hot }
                else if detail::windows(e) { draw::pal(th).trace } else { draw::pal(th).warm };
            ui.cv.fill_ellipse(pixo_ui::pt(row.x + 6., row.cy()), 2.5, 2.5, color);
            let stamp = detail::stamp(e, false);
            ui.cv.text(&stamp, rect(row.x + 14., row.y, 96., row.h), &th.text_dim(10.).middle().trim());
            ui.cv.text(&detail::summary(e), rect(row.x + 116., row.y, row.w - 136., row.h),
                &th.text(11.).semibold().middle().trim());
            ui.cv.text("›", rect(row.right() - 17., row.y, 14., row.h), &th.text_dim(16.).middle().center());
        }
    }
}
