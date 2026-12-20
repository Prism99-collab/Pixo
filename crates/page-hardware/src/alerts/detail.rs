use super::*;
use pixo_core::time;
use pixo_hw::strain;
use pixo_ui::{pt, Paint, Stroke};

// The UI shows the original local process names. Reports use aliases and recompute
// explanations so names cannot leak through the saved free-text causes.
pub(super) fn anonymized(e: &StrainEvent) -> StrainEvent {
    let mut event = e.clone();
    let target = strain::TARGETS.iter().find(|x| x.key == e.key);
    event.name = target.map_or("Reading", |t| t.name).into();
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
pub(super) fn show(ui: &mut Ui, th: &Theme, r: Rect, e: &StrainEvent) {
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
    let stamp = time::parse_iso(&e.at)
        .map(time::local_from_unix)
        .map(|d| {
            format!(
                "{:04}-{:02}-{:02}  {:02}:{:02}:{:02}",
                d.year, d.month, d.day, d.hour, d.minute, d.second
            )
        })
        .unwrap_or_default();
    line(
        ui,
        &mut y,
        &format!(
            "{}  {:.0}{}    ·    {}s    ·    Limit {:.0}{}",
            t(&e.name),
            e.value,
            e.unit,
            e.seconds,
            e.line,
            e.unit
        ),
        true,
    );
    line(ui, &mut y, &stamp, false);
    for c in &e.causes {
        line(ui, &mut y, c, false);
    }
    if e.before.len() > 1 {
        line(ui, &mut y, &t("Leading up to the warning"), true);
        let ry = y;
        let high = e
            .before
            .iter()
            .filter_map(|s| s.pick(&e.key))
            .fold(e.line.max(100.), f64::max);
        let py = |v: f64| ry + 38. * (1. - (v / high).clamp(0., 1.) as f32);
        ui.cv.line(
            pt(x, py(e.line)),
            pt(x + w, py(e.line)),
            th.ink.a(0.32),
            &Stroke::new(1.),
        );
        let mut prev = None;
        for (i, sample) in e.before.iter().enumerate() {
            let p = sample
                .pick(&e.key)
                .map(|v| pt(x + w * i as f32 / (e.before.len() - 1) as f32, py(v)));
            if let Some((a, b)) = prev.zip(p) {
                ui.cv.line(a, b, th.accent, &Stroke::round(1.8));
            }
            prev = p;
        }
        y += 44.;
        let values = e.before.iter().filter_map(|s| s.pick(&e.key));
        if let Some((f, l)) = values.clone().next().zip(values.last()) {
            line(
                ui,
                &mut y,
                &format!("{f:.0}{}  →  {l:.0}{}", e.unit, e.unit),
                false,
            );
        }
    }
    line(ui, &mut y, &t("At the time"), true);
    let now = &e.now;
    let mut facts = vec![
        format!("CPU {:.0}%", now.cpu),
        format!("RAM {:.0}%", now.ram),
    ];
    for (label, value, unit) in [
        ("GPU", now.gpu, "%"),
        ("GPU", now.gpu_temp, "°C"),
        ("System", now.zone_temp, "°C"),
    ] {
        if let Some(v) = value {
            facts.push(format!("{label} {v:.0}{unit}"));
        }
    }
    line(ui, &mut y, &facts.join("   ·   "), false);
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
            line(
                ui,
                &mut y,
                &format!("{}{}   ·   {}", app.name, count, value),
                false,
            );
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
