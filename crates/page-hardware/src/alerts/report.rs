//! A point-in-time report. No filesystem writes or shell launches.
use super::*;
use pixo_core::time;
use pixo_ui::Paint;

pub(super) enum Navigation {
    Stay,
    Back,
    Inspect(Box<StrainEvent>),
}

pub(super) struct Report {
    events: Vec<StrainEvent>,
    loads: [Option<f32>; 3],
    plots: Vec<[Option<f32>; 61]>,
    stamp: i64,
    feedback: Option<(bool, f64)>,
}

fn loads(s: &Snapshot) -> [Option<f32>; 3] {
    [
        s.cpu,
        s.gpu_load(),
        (s.memory.total > 0).then(|| s.memory.percent()),
    ]
}

fn percent(v: Option<f32>) -> String {
    v.filter(|n| n.is_finite())
        .map_or_else(|| "—".into(), |n| format!("{:.0}%", n.clamp(0., 100.)))
}

const LABELS: [&str; 3] = ["CPU", "GPU", "RAM"];

fn readings(ui: &mut Ui, th: &Theme, r: Rect, values: [Option<f32>; 3]) {
    let width = (r.w - 12.) / 3.;
    for (i, v) in values.into_iter().enumerate() {
        let b = rect(r.x + i as f32 * (width + 6.), r.y, width, 52.);
        let color = v.map_or(th.dim, |n| {
            draw::severity(crate::apps::metric(th, i), n, 75., 90.)
        });
        draw::well(ui, th, b);
        ui.cv.text(
            LABELS[i],
            rect(b.x + 9., b.y + 6., 36., 24.),
            &th.text_dim(11.).middle(),
        );
        ui.cv.text(
            &percent(v),
            rect(b.x + 40., b.y + 6., width - 49., 24.),
            &th.number(15.).color(color).right().middle(),
        );
        draw::meter(
            ui,
            th,
            mix(id("hw.report.meter"), i as u64),
            rect(b.x + 9., b.y + 37., width - 18., 4.),
            v.filter(|n| n.is_finite()).map(|n| n / 100.),
            color,
            None,
        );
    }
}

pub(super) fn empty_log(ui: &mut Ui, th: &Theme, r: Rect, snap: &Snapshot) {
    let x = r.x + 2.;
    let y = r.y + 46.;
    ui.cv.text(
        &t("No incidents recorded"),
        rect(x, y, r.w - 4., 22.),
        &th.text(14.).semibold().middle(),
    );
    ui.cv.text(
        &t("Open Limits to choose when Pixo warns you."),
        rect(x, y + 24., r.w - 6., 34.),
        &th.text_dim(11.).wrap(),
    );
    ui.cv.text(
        &t("Current readings"),
        rect(x, y + 75., r.w, 18.),
        &th.text_dim(11.).middle(),
    );
    readings(ui, th, rect(x, y + 96., r.w - 4., 52.), loads(snap));
}

// Keep missing seconds empty. A Windows incident has no single load metric.
fn event_plot(e: &StrainEvent) -> [Option<f32>; 61] {
    let mut data = [None; 61];
    let Some(end) = time::parse_iso(&e.at) else {
        return data;
    };
    for sample in e.before.iter().chain(std::iter::once(&e.now)) {
        let Some(at) = time::parse_iso(&sample.at) else {
            continue;
        };
        let age = end - at;
        if (0..=60).contains(&age) {
            data[60 - age as usize] = sample
                .pick(&e.key)
                .filter(|v| v.is_finite())
                .map(|v| v as f32);
        }
    }
    data
}

impl Report {
    pub(super) fn new(events: &[StrainEvent], snap: &Snapshot) -> Self {
        Self {
            events: events.iter().map(detail::anonymized).collect(),
            loads: loads(snap),
            plots: events.iter().map(event_plot).collect(),
            stamp: time::now_unix(),
            feedback: None,
        }
    }
    fn copy_text(&self) -> String {
        let body = pixo_hw::strain::report(&self.events, &time::iso_utc(self.stamp));
        format!(
            "Pixo · Hardware\r\nCPU {}   GPU {}   RAM {}\r\n\r\n{body}",
            percent(self.loads[0]),
            percent(self.loads[1]),
            percent(self.loads[2])
        )
    }
    pub(super) fn show(&mut self, ui: &mut Ui, th: &Theme, r: Rect) -> Navigation {
        let mut result = Navigation::Stay;
        let label = match self.feedback {
            Some((ok, until)) if ui.st.time < until => {
                if ok {
                    "Copied"
                } else {
                    "Failed"
                }
            }
            _ => "Copy",
        };
        let b = rect(r.x + 174., r.y, 77., 25.);
        let copy = capsule(ui, th, id("hw.report.copy"), b, &t(label), Tone::Plain);
        ui.tip(&copy, b, &t("Copy report with app names hidden"));
        if copy.clicked {
            self.feedback = Some((
                pixo_ui::win::set_clipboard_text(&self.copy_text()),
                ui.st.time + 2.,
            ));
            ui.wake_in(2.);
            ui.animate();
        }
        if capsule(
            ui,
            th,
            id("hw.report.back"),
            rect(r.x + 255., r.y, 77., 25.),
            &t("Back"),
            Tone::Plain,
        )
        .clicked
            || ui.take_key(27, false, false)
        {
            ui.animate();
            return Navigation::Back;
        }
        let clip = rect(r.x, r.y + 31., r.w, r.h - 31.);
        let key = id("hw.report.body");
        ui.scroll_begin(key, clip);
        let x = r.x + 2.;
        let mut y = clip.y;
        let w = clip.w - 13.;
        ui.cv.text(
            &t("Hardware report"),
            rect(x, y, w - 110., 24.),
            &th.text(14.).semibold().middle().trim(),
        );
        let d = time::local_from_unix(self.stamp);
        ui.cv.text(
            &format!(
                "{:02}/{:02}   {:02}:{:02}",
                d.day, d.month, d.hour, d.minute
            ),
            rect(x + w - 110., y, 110., 24.),
            &th.text_dim(11.).middle().right(),
        );
        y += 24.;
        readings(ui, th, rect(x, y, w, 52.), self.loads);
        y += 54.;
        ui.cv.text(
            &format!("{}   ·   {}", t("Incidents"), self.events.len()),
            rect(x, y, w, 21.),
            &th.text(12.).semibold().middle(),
        );
        y += 19.;
        if self.events.is_empty() {
            ui.cv.text(&t("No incidents recorded. When a limit is crossed, the timeline and likely causes will appear here."),rect(x,y,w,54.),&th.text_dim(11.).wrap());
            y += 54.;
        }
        for (i, e) in self.events.iter().enumerate() {
            let row = rect(x, y, w, 60.);
            y += 66.;
            if !ui.visible(row) {
                continue;
            }
            let hit = pixo_kit::row_button(ui, th, mix(id("hw.report.item"), i as u64), row);
            fill_shape(
                ui,
                th,
                row,
                8.,
                th.ink.a(if hit.hovered { 0.10 } else { 0.045 }),
            );
            let name = detail::summary(e);
            ui.cv.text(
                &name,
                rect(x + 10., row.y + 4., w - 110., 18.),
                &th.text(12.).semibold().middle().trim(),
            );
            ui.cv.text(
                &detail::stamp(e, false),
                rect(x + w - 106., row.y + 4., 96., 18.),
                &th.text_dim(10.).middle().right().trim(),
            );
            let plot = &self.plots[i];
            let mut inspecting = false;
            if plot.iter().flatten().count() >= 2 {
                let bar = rect(x + 10., row.y + 27., w - 94., 24.);
                let max = if e.unit == "%" { 100. } else { 120. };
                let limit = (e.line as f32).clamp(0., max);
                let progress = ui.tween_from(
                    mix(id("hw.report.reveal"), i as u64),
                    0.,
                    1.,
                    0.22,
                    0.,
                    Ease::OutCubic,
                );
                if limit > 0. {
                    ui.cv.fill_rect(
                        rect(bar.x, bar.bottom() - bar.h * limit / max, bar.w, 1.),
                        th.ink.a(0.22),
                    );
                }
                let hot = draw::pal(th).hot;
                let normal = match e.key.as_str() {
                    "cpu" => crate::apps::metric(th, 0),
                    "gpu" => crate::apps::metric(th, 1),
                    "ram" => crate::apps::metric(th, 2),
                    _ => crate::apps::metric(th, 3),
                };
                for (j, value) in plot.iter().enumerate() {
                    let Some(v) = value else { continue };
                    let h = (bar.h * (v / max).clamp(0., 1.) * progress).max(1.);
                    let color = if limit > 0. && *v >= limit {
                        hot
                    } else {
                        normal
                    };
                    ui.cv.fill_rrect(
                        rect(
                            bar.x + j as f32 * bar.w / 61.,
                            bar.bottom() - h,
                            bar.w / 61. - 1.,
                            h,
                        ),
                        1.,
                        color,
                    );
                }
                let detail = rect(bar.right() + 3., bar.y, 64., bar.h);
                inspecting = hit.hovered && ui.contains_mouse(bar);
                if inspecting {
                    let step = bar.w / plot.len() as f32;
                    let sec = (((ui.mouse().x - bar.x) / step) as usize).min(60);
                    let x = bar.x + sec as f32 * step + (step - 1.) * 0.5;
                    ui.cv.fill_rect(rect(x - 0.5, bar.y, 1., bar.h), th.ink.a(0.65));
                    let value = plot[sec].map_or_else(|| "—".into(), |v| format!("{v:.1}{}", e.unit));
                    let stamp = if sec == 60 { "0s".into() } else { format!("−{}s", 60 - sec) };
                    let label = rect(detail.x, detail.y - 2., detail.w, 14.);
                    ui.cv.text(&value, label, &th.number(11.).right().middle().trim());
                    ui.cv.text(&stamp, label.offset(0., 14.), &th.text_dim(10.).right().middle());
                } else {
                    ui.cv.text("−60s  ›", detail, &th.text_dim(11.).right().middle());
                }
            } else {
                let cause = e.causes.first().cloned().unwrap_or_else(|| {
                    if detail::windows(e) {
                        t("Windows event")
                    } else {
                        format!("{}  {:.0}{}", t("Limit"), e.line, e.unit)
                    }
                });
                ui.cv.text(
                    &cause,
                    rect(x + 10., row.y + 26., w - 40., 22.),
                    &th.text_dim(11.).middle().trim(),
                );
                ui.cv.text(
                    "›",
                    rect(x + w - 27., row.y + 26., 16., 22.),
                    &th.text(14.).middle().color(th.accent),
                );
            }
            if hit.hovered && !inspecting {
                ui.tip(&hit, row, &t("Timeline and causes  ›"));
            }
            if hit.clicked {
                result = Navigation::Inspect(Box::new(e.clone()));
                ui.animate();
            }
        }
        ui.scroll_end(key, clip, y - clip.y, &Paint::from(th.dim));
        result
    }
}

#[test]
fn inline_report_round_trip() {
    pixo_ui::win::init_com();
    let gfx = pixo_ui::Gfx::new(true).unwrap();
    let off = gfx.offscreen(332, 204, 1.).unwrap();
    let th = Theme::for_key("mono", 12);
    let mut p = HardwarePage::sample(Sample::Busy);
    p.open_log(None);
    let at = 1_790_000_007;
    p.log = LogSource::Sample(vec![StrainEvent {
        key: "cpu".into(),
        at: time::iso_utc(at),
        name: "CPU".into(),
        unit: "%".into(),
        before: (1..=12)
            .rev()
            .map(|i| pixo_hw::strain::StrainSample {
                at: time::iso_utc(at - 5 * i),
                cpu: (98 - 5 * i) as f64,
                ram: 50.,
                ..Default::default()
            })
            .collect(),
        value: 94.,
        line: 90.,
        seconds: 8,
        foreground: Some("SensitiveProcess.exe".into()),
        causes: vec!["SensitiveProcess.exe".into()],
        ..Default::default()
    }]);
    let mut input = pixo_ui::Input::default();
    input.mouse_in = true;
    let mut state = pixo_ui::UiState::default();
    let mut settings = pixo_core::settings::Settings::default();
    let mut cmds = vec![];
    let mut menu = Default::default();
    for (n, (x, y)) in [
        (204., 12.),
        (90., 170.),
        (290., 12.),
        (290., 12.), // anonymized report and back
        (100., 43.),
        (129., 82.),
        (290., 12.), // log row, chart inspection, back
    ]
    .into_iter()
    .enumerate()
    {
        input.mouse = pixo_ui::pt(x, y);
        for i in 0..3 {
            input.pressed[0] = i == 1;
            input.down[0] = i == 1;
            input.released[0] = i == 2;
            let mut cv = off.begin(&gfx);
            cv.fill_rect(rect(0., 0., 332., 204.), &th.body);
            let mut ui = Ui::begin(cv, &mut input, &mut state, (n * 3 + i) as f64 * 0.04);
            p.alerts_view(
                &mut ui,
                &mut Cx {
                    th: &th,
                    settings: &mut settings,
                    cmds: &mut cmds,
                    menu: &mut menu,
                    current: true,
                },
                rect(0., 0., 332., 204.),
            );
            off.end(&gfx, ui.end()).unwrap();
            input.end_frame();
        }
        assert_eq!(p.alerts.report.is_some(), n < 3);
        assert_eq!(p.alerts.detail.is_some(), matches!(n, 1 | 4 | 5));
        if let Some(report) = &p.alerts.report {
            let text = report.copy_text();
            assert!(
                text.contains("94") && !text.contains("SensitiveProcess.exe"),
                "{text}"
            );
        }
        assert!(cmds.is_empty());
    }
}
