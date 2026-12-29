use super::*;
use pixo_core::time;
use pixo_hw::strain;
use pixo_ui::{pt, Paint, Stroke};

// The UI shows the original local process names. Reports use aliases and recompute
// explanations so names cannot leak through the saved free-text causes.
pub(super) fn anonymized(e: &StrainEvent) -> StrainEvent {
    let mut event = e.clone();
    let target = strain::TARGETS.iter().find(|x| x.key == e.key);
    if !windows(e) {
        event.name = target.map_or("Reading", |t| t.name).into();
    }
    event.unit = target.map_or("", |t| t.unit).into();
    event.at = time::parse_iso(&e.at)
        .map(time::iso_utc)
        .unwrap_or_default();
    event.foreground = None;
    event.cpu_name = "CPU".into();
    if !matches!(
        event.power_mode.as_str(),
        "Performance" | "Balanced" | "Saver" | "Efficiency"
    ) {
        event.power_mode = "Unknown".into();
    }
    let mut names = Vec::new();
    for app in event
        .top_cpu
        .iter_mut()
        .chain(&mut event.top_gpu)
        .chain(&mut event.top_memory)
    {
        let idx = names
            .iter()
            .position(|v| v == &app.name)
            .unwrap_or_else(|| {
                names.push(app.name.clone());
                names.len() - 1
            });
        app.name = format!("App {}", idx + 1);
    }
    // The Windows collector supplies predefined summaries without raw event text.
    if windows(e) {
        return event;
    }
    event.causes = strain::explain(
        &event.key,
        event.value,
        event.line,
        &event.now,
        &event.before,
        &event.top_cpu,
        &event.top_gpu,
        &event.top_memory,
        event.plugged_in,
        &event.power_mode,
    );
    event
}
pub(super) fn windows(e: &StrainEvent) -> bool {
    e.key.starts_with("win:")
}

pub(super) fn summary(e: &StrainEvent) -> String {
    if windows(e) {
        t(&e.name)
    } else {
        format!(
            "{}  {:.0}{} / {:.0}{}  ·  {}s",
            t(&e.name),
            e.value,
            e.unit,
            e.line,
            e.unit,
            e.seconds
        )
    }
}

fn clock(at: i64) -> String {
    let d = time::local_from_unix(at);
    format!("{:02}:{:02}:{:02}", d.hour, d.minute, d.second)
}

pub(super) fn stamp(e: &StrainEvent, full: bool) -> String {
    let Some(at) = time::parse_iso(&e.at) else {
        return "—".into();
    };
    let d = time::local_from_unix(at);
    if full {
        format!("{:04}-{:02}-{:02}  {}", d.year, d.month, d.day, clock(at))
    } else {
        format!("{:02}/{:02}  {}", d.day, d.month, clock(at))
    }
}

const METRICS: [&str; 5] = ["cpu", "gpu", "ram", "gputemp", "cputemp"];
const NAMES: [&str; 5] = ["CPU", "GPU", "RAM", "GPU °", "Zone °"];
type Values = [Option<f64>; 5];

pub(super) struct Incident {
    event: StrainEvent,
    end: Option<i64>,
    // One slot per local display second. Missing times remain empty, including
    // the event itself when Windows delivered it between two readings.
    series: Vec<Values>,
    baseline: Values,
}

impl Incident {
    pub(super) fn new(event: StrainEvent) -> Self {
        let end = time::parse_iso(&event.at);
        let mut series = vec![[None; 5]; 61];
        if let Some(end) = end {
            for sample in event.before.iter().chain(std::iter::once(&event.now)) {
                let Some(at) = time::parse_iso(&sample.at) else {
                    continue;
                };
                let age = end - at;
                if (0..=60).contains(&age) {
                    series[60 - age as usize] =
                        METRICS.map(|key| sample.pick(key).filter(|v| v.is_finite()));
                }
            }
        }
        // A legacy warning may have only its threshold reading, no timed sample.
        if let Some(i) = METRICS.iter().position(|key| *key == event.key) {
            if event.value.is_finite() && event.value > 0. {
                series[60][i].get_or_insert(event.value);
            }
        }
        let baseline = std::array::from_fn(|i| {
            let readings = series[..60].iter().filter_map(|s| s[i]);
            let n = readings.clone().count();
            (n > 0).then(|| readings.sum::<f64>() / n as f64)
        });
        Self {
            event,
            end,
            series,
            baseline,
        }
    }

    fn nearest(&self, second: usize) -> usize {
        // Snap to the closest recorded second only within a normal sampling
        // interval. Never project old observations into a long gap.
        if second == 60 {
            return second;
        }
        (second.saturating_sub(2)..=(second + 2).min(59))
            .filter(|i| self.series[*i].iter().any(Option::is_some))
            .min_by_key(|i| i.abs_diff(second))
            .unwrap_or(second)
    }

    fn chart(&self, ui: &mut Ui, th: &Theme, r: Rect) -> f32 {
        let palette = draw::pal(th);
        let mut rows = [0, 1, 2, 0, 0];
        let mut count = 3;
        for i in [3, 4] {
            if self.series.iter().any(|v| v[i].is_some()) || self.event.key == METRICS[i] {
                rows[count] = i;
                count += 1;
            }
        }
        let height = count as f32 * 28.;
        let plot = rect(r.x + 48., r.y + 19., r.w - 159., height);
        let selected = if ui.contains_mouse(plot) {
            ui.cursor(Cursor::SizeWE);
            self.nearest(
                ((ui.mouse().x - plot.x) / plot.w * 60.)
                    .round()
                    .clamp(0., 60.) as usize,
            )
        } else {
            60
        };
        let x_at = |second: usize| plot.x + plot.w * second as f32 / 60.;
        let label = if selected == 60 {
            t(if self.event.key == "win:reboot" {
                "Last sample"
            } else {
                "At event"
            })
        } else {
            self.end
                .map(|end| clock(end - (60 - selected) as i64))
                .unwrap_or_else(|| "—".into())
        };
        let value_x = plot.right() + 5.;
        let dim = th.text_dim(10.).middle().trim();
        ui.cv.text(
            &t("Previous minute"),
            rect(r.x, r.y, value_x - r.x, 17.),
            &dim,
        );
        ui.cv
            .text(&label, rect(value_x, r.y, 60., 17.), &dim.right());
        ui.cv
            .text(&t("Avg"), rect(value_x + 63., r.y, 43., 17.), &dim.right());
        draw::well(ui, th, rect(plot.x - 3., plot.y, plot.w + 6., plot.h));
        for tick in [0, 15, 30, 45, 60] {
            let x = x_at(tick);
            ui.cv.line(
                pt(x, plot.y),
                pt(x, plot.bottom()),
                th.ink.a(0.09),
                &Stroke::new(1.),
            );
        }
        ui.cv.line(
            pt(x_at(selected), plot.y),
            pt(x_at(selected), plot.bottom()),
            th.ink.a(0.46),
            &Stroke::new(1.),
        );
        for (row, i) in rows.into_iter().take(count).enumerate() {
            let y = plot.y + row as f32 * 28.;
            let base = if i < 3 {
                crate::apps::metric(th, i)
            } else {
                palette.trace
            };
            let (warm, hot) = match i {
                3 => (78., 88.),
                4 => (80., 92.),
                _ => (75., 90.),
            };
            let tint = |v: f64| draw::severity(base, v as f32, warm, hot);
            let color = self.series[selected][i].map_or(th.dim, tint);
            let unit = if i < 3 { "%" } else { "°C" };
            let format_value =
                |v: Option<f64>| v.map_or_else(|| "—".into(), |n| format!("{n:.0}{unit}"));
            ui.cv.text(
                NAMES[i],
                rect(r.x, y, 44., 28.),
                &th.text(11.).semibold().middle().trim(),
            );
            ui.cv.text(
                &format_value(self.series[selected][i]),
                rect(value_x, y, 60., 28.),
                &th.number(13.).color(color).right().middle().trim(),
            );
            ui.cv.text(
                &format_value(self.baseline[i]),
                rect(value_x + 63., y, 43., 28.),
                &th.text_dim(11.).middle().right().trim(),
            );
            if row != 0 {
                ui.cv.line(
                    pt(plot.x, y),
                    pt(plot.right(), y),
                    th.ink.a(0.12),
                    &Stroke::new(1.),
                );
            }
            let scale = if i < 3 { 100. } else { 120. };
            let y_at = |value: f64| y + 24. - 20. * (value / scale).clamp(0., 1.) as f32;
            if self.event.key == METRICS[i] && self.event.line > 0. {
                let limit = y_at(self.event.line);
                ui.cv.line(
                    pt(plot.x, limit),
                    pt(plot.right(), limit),
                    palette.hot.a(0.65),
                    &Stroke::new(1.),
                );
            }
            let mut previous: Option<(usize, pixo_ui::Point)> = None;
            for (second, values) in self.series.iter().enumerate() {
                let Some(value) = values[i] else {
                    if values.iter().any(Option::is_some) {
                        previous = None;
                    }
                    continue;
                };
                let p = pt(x_at(second), y_at(value));
                let color = tint(value);
                if let Some((prior, point)) = previous {
                    if second - prior <= 6 {
                        ui.cv.line(point, p, color, &Stroke::round(1.45));
                    }
                }
                // Keep isolated samples visible. Only the inspected sample
                // needs a circular marker on a continuous line.
                if previous.is_none_or(|(prior, _)| second - prior > 6) {
                    ui.cv.fill_circle(p, 1., color);
                }
                previous = Some((second, p));
            }
            if let Some(v) = self.series[selected][i] {
                draw::marker(ui, pt(x_at(selected), y_at(v)), tint(v), 2.25);
            }
        }
        for (i, label) in [(0, "−60s"), (30, "−30s"), (60, "0s")] {
            ui.cv.text(
                label,
                rect(x_at(i) - 17., plot.bottom(), 34., 17.),
                &dim.center(),
            );
        }
        let hint = if self.series[..60]
            .iter()
            .all(|v| v.iter().all(Option::is_none))
        {
            "No earlier readings in this minute. — unavailable"
        } else if self.series[60].iter().all(Option::is_none) {
            "No reading at this second. Hover to inspect earlier samples."
        } else {
            "Hover to inspect · Avg excludes the event · — unavailable"
        };
        let style = th.text_dim(10.).wrap();
        let h = ui.cv.measure(&t(hint), &style, r.w).h.ceil().max(14.);
        ui.cv
            .text(&t(hint), rect(r.x, plot.bottom() + 18., r.w, h), &style);
        plot.bottom() + 24. + h
    }
}

pub(super) fn show(ui: &mut Ui, th: &Theme, r: Rect, incident: &Incident) {
    let e = &incident.event;
    let key = id("hw.log.detail");
    let clip = rect(r.x, r.y + 30., r.w, r.h - 30.);
    ui.scroll_begin(key, clip);
    let mut y = clip.y;
    let x = clip.x + 3.;
    let w = clip.w - 14.;
    let line = |ui: &mut Ui, y: &mut f32, text: &str, strong: bool| {
        let style = if strong {
            th.text(12.).semibold()
        } else {
            th.text_dim(11.)
        }
        .wrap();
        let h = ui.cv.measure(text, &style, w).h.ceil().max(16.);
        ui.cv.text(text, rect(x, *y, w, h), &style);
        *y += h + 4.;
    };
    let title = if e.key == "win:reboot" {
        t("Last sample")
    } else if windows(e) {
        t(&e.name)
    } else {
        format!(
            "{}  {:.0}{}  ·  {}s",
            t(&e.name),
            e.value,
            e.unit,
            e.seconds
        )
    };
    ui.cv.text(
        &title,
        rect(x, y, w - 122., 21.),
        &th.text(12.).semibold().middle().trim(),
    );
    ui.cv.text(
        &stamp(e, true),
        rect(x + w - 122., y, 122., 21.),
        &th.text_dim(10.).middle().right().trim(),
    );
    y += 23.;
    if incident
        .series
        .iter()
        .all(|v| v.iter().all(Option::is_none))
    {
        line(
            ui,
            &mut y,
            &t("No hardware readings were recorded in this minute."),
            false,
        );
    } else {
        y = incident.chart(ui, th, rect(x, y, w, 0.));
    }
    if !windows(e) {
        line(
            ui,
            &mut y,
            &format!("{}  {:.0}{}  ·  {}s", t("Limit"), e.line, e.unit, e.seconds),
            true,
        );
    } else {
        line(ui, &mut y, &t(&e.name), true);
    }
    for c in &e.causes {
        line(ui, &mut y, c, false);
    }
    for (metric, list) in [
        ("CPU", &e.top_cpu),
        ("GPU", &e.top_gpu),
        ("Memory", &e.top_memory),
    ] {
        if list.is_empty() {
            continue;
        }
        line(ui, &mut y, &t(metric), true);
        for app in list {
            let value = match metric {
                "CPU" => format!("{:.1}%", app.cpu),
                "GPU" => format!("{:.1}%", app.gpu),
                _ => format!("{} MB", app.memory_mb),
            };
            let count = if app.count > 1 {
                format!(" ×{}", app.count)
            } else {
                String::new()
            };
            let (share, index) = match metric {
                "CPU" => (app.cpu as f32 / 100., 0),
                "GPU" => (app.gpu as f32 / 100., 1),
                _ => {
                    let max = list.iter().map(|a| a.memory_mb as f32).fold(1., f32::max);
                    (app.memory_mb as f32 / max, 2)
                }
            };
            let color = crate::apps::metric(th, index);
            ui.cv.text(
                &format!("{}{count}", app.name),
                rect(x, y, w - 85., 16.),
                &th.text_dim(11.).trim(),
            );
            ui.cv.text(
                &value,
                rect(x + w - 84., y, 84., 16.),
                &th.number(11.).right().color(color),
            );
            ui.cv
                .fill_rrect(rect(x, y + 17., w, 3.), 1.5, th.ink.a(0.09));
            ui.cv
                .fill_rrect(rect(x, y + 17., w * share.clamp(0., 1.), 3.), 1.5, color);
            y += 26.;
        }
    }
    let mut details = vec![];
    if let Some(f) = &e.foreground {
        details.push(f.clone());
    }
    if let Some(on) = e.plugged_in {
        details.push(t(if on { "Plugged in" } else { "On battery" }));
    }
    if let Some(b) = e.battery {
        details.push(format!("{b}%"));
    }
    if !e.power_mode.is_empty() {
        details.push(e.power_mode.clone());
    }
    if !details.is_empty() {
        line(ui, &mut y, &details.join("  ·  "), false);
    }
    ui.scroll_end(key, clip, y - clip.y, &Paint::from(th.dim));
}
#[test]
fn hardware_export_hides_names_and_cached_causes() {
    let mut e = StrainEvent {
        key: "cpu".into(),
        value: 91.,
        line: 90.,
        foreground: Some("private".into()),
        causes: vec!["private".into()],
        ..Default::default()
    };
    e.top_cpu.push(strain::ProcUse {
        name: "private".into(),
        cpu: 60.,
        ..Default::default()
    });
    let text = strain::report(&[anonymized(&e)], "");
    assert!(!text.contains("private"));
    assert!(text.contains("App 1") && text.contains("60%"));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(at: i64, cpu: f64) -> strain::StrainSample {
        strain::StrainSample {
            at: time::iso_utc(at),
            cpu,
            ram: 40.,
            ..Default::default()
        }
    }

    #[test]
    fn incident_keeps_real_seconds_and_excludes_the_event_from_the_average() {
        let at = 1_790_000_007;
        let incident = Incident::new(StrainEvent {
            at: time::iso_utc(at),
            before: vec![
                sample(at - 61, 99.),
                sample(at - 60, 10.),
                sample(at - 4, 20.),
                sample(at - 4, 30.),
                sample(at, 97.),
                sample(at + 1, 80.),
            ],
            now: sample(at, 95.),
            ..Default::default()
        });
        assert_eq!(incident.series[0][0], Some(10.));
        assert_eq!(incident.series[60][0], Some(95.));
        assert_eq!(incident.baseline[..3], [Some(20.), None, Some(40.)]);
        assert_eq!(incident.nearest(55), 56);
        assert_eq!(incident.nearest(23), 23);
        assert_eq!(incident.series[23], [None; 5]);
    }

    #[test]
    fn windows_event_between_samples_keeps_missing_data_and_safe_context() {
        let at = 1_790_000_007;
        let event = StrainEvent {
            key: "win:defender".into(),
            name: "Threat detected".into(),
            at: time::iso_utc(at),
            now: sample(at - 1, 14.),
            causes: vec!["Windows Defender · 1116".into()],
            foreground: Some("private.exe".into()),
            ..Default::default()
        };
        let safe = anonymized(&event);
        assert_eq!(summary(&safe), t("Threat detected"));
        assert_eq!(safe.causes, event.causes);
        assert!(safe.foreground.is_none());
        let incident = Incident::new(safe);
        assert_eq!(incident.nearest(60), 60);
        assert_eq!(incident.series[60], [None; 5]);
        assert_eq!(incident.series[59][0], Some(14.));
        assert_eq!(incident.baseline[0], Some(14.));
    }
}
