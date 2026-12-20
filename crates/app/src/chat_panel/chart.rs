//! Charts in the chat (Pixo 2's ChartData and ChartView): the AI writes the numbers as a ```chart block of JSON, the
//! reply draws a line, area, bar or pie chart from them. The value under the pointer shows on it.
use super::*;
use pixo_kit::{fill_shape, Theme};
use pixo_ui::{pt, rgb, Color, PathBuilder, Stroke, TextStyle};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Type {
    Line,
    Area,
    Bar,
    Pie,
}

/// A chart's numbers, as the AI writes them.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Chart {
    pub kind: Type,
    pub title: String,
    pub unit: String,
    pub labels: Vec<String>,
    pub series: Vec<(String, Vec<Option<f64>>)>,
}

fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64().filter(|x| x.is_finite()),
        Value::String(s) => s.replace(',', ".").chars().filter(|c| c.is_ascii_digit() || matches!(c, '.' | '-')).collect::<String>().parse().ok().filter(|x: &f64| x.is_finite()),
        _ => None,
    }
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

impl Chart {
    /// `None` when the numbers can't be read (the block then shows as code).
    pub(super) fn parse(json: &str) -> Option<Chart> {
        let o: Value = serde_json::from_str(json.trim()).ok()?;
        let o = o.as_object()?;
        let kind = match o.get("type").map(text).unwrap_or_default().to_lowercase().as_str() {
            "bar" | "bars" | "column" | "columns" => Type::Bar,
            "pie" | "donut" | "doughnut" => Type::Pie,
            "area" => Type::Area,
            _ => Type::Line,
        };
        let mut series: Vec<(String, Vec<Option<f64>>)> = o
            .get("series")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .take(6)
            .filter_map(|s| Some((s.get("name").map(text).unwrap_or_default(), s.get("values")?.as_array()?.iter().map(number).collect())))
            .collect();
        if series.is_empty() {
            if let Some(values) = o.get("values").and_then(Value::as_array) {
                series.push((String::new(), values.iter().map(number).collect()));
            }
        }
        let count = series.iter().map(|s| s.1.len()).max().unwrap_or(0);
        if count == 0 || series.iter().all(|s| s.1.iter().all(Option::is_none)) {
            return None;
        }
        let mut labels: Vec<String> = o.get("labels").and_then(Value::as_array).into_iter().flatten().map(text).take(count).collect();
        while labels.len() < count {
            labels.push((labels.len() + 1).to_string());
        }
        Some(Chart { kind, title: o.get("title").map(text).unwrap_or_default(), unit: o.get("unit").map(text).unwrap_or_default(), labels, series })
    }

    /// The room it takes in the reply.
    pub(super) fn height(&self) -> f32 {
        let title = if self.title.is_empty() { 0. } else { 22. };
        let legend = if self.series.len() > 1 && self.kind != Type::Pie { 18. } else { 0. };
        title + legend + if self.kind == Type::Pie { 150. } else { 170. }
    }
}

fn palette(th: &Theme, i: usize) -> Color {
    const MORE: [u32; 5] = [0x5B9BD5, 0xED7D31, 0x70AD47, 0xFFC000, 0xA05EB5];
    if i == 0 {
        th.accent
    } else {
        rgb(MORE[(i - 1) % MORE.len()])
    }
}

/// "1,234.5", "12.3k", "4.5M": short enough for an axis.
pub(super) fn short(v: f64) -> String {
    let a = v.abs();
    if a >= 1e9 {
        format!("{:.1}B", v / 1e9)
    } else if a >= 1e6 {
        format!("{:.1}M", v / 1e6)
    } else if a >= 1e4 {
        format!("{:.1}k", v / 1e3)
    } else if a >= 100. || v.fract() == 0. {
        format!("{v:.0}")
    } else if a >= 1. {
        format!("{v:.2}")
    } else {
        format!("{v:.4}")
    }
}

/// An axis number with as many decimals as the gap between ticks needs (142.1 and 142.4 don't both read "142").
fn tick(v: f64, step: f64) -> String {
    if v.abs() >= 1e4 || step <= 0. || !step.is_finite() {
        return short(v);
    }
    let decimals = (-step.log10()).ceil().clamp(0., 6.) as usize;
    format!("{v:.decimals$}")
}

fn value_text(c: &Chart, v: f64) -> String {
    with_unit(c, short(v))
}

fn with_unit(c: &Chart, v: String) -> String {
    match c.unit.as_str() {
        "" => v,
        "$" | "€" | "£" => format!("{}{v}", c.unit),
        u => format!("{v} {u}"),
    }
}

/// Draws the chart at the top of `r` (its width); returns the height used.
pub(super) fn draw(ui: &mut Ui, th: &Theme, c: &Chart, r: Rect) -> f32 {
    let h = c.height();
    let r = rect(r.x, r.y, r.w, h);
    if !ui.visible(r) {
        return h;
    }
    fill_shape(ui, th, r, 9., th.ink.a(0.045));
    let mut top = r.y + 8.;
    if !c.title.is_empty() {
        ui.cv.text(&c.title, rect(r.x + 12., top, r.w - 24., 18.), &th.text(12.).semibold().middle().trim());
        top += 22.;
    }
    let bottom = r.bottom() - 8. - if c.series.len() > 1 && c.kind != Type::Pie { 18. } else { 0. };
    if c.kind == Type::Pie {
        pie(ui, th, c, rect(r.x + 12., top, r.w - 24., bottom - top));
    } else {
        plot(ui, th, c, rect(r.x + 8., top, r.w - 20., bottom - top));
        if c.series.len() > 1 {
            let mut x = r.x + 14.;
            for (i, (name, _)) in c.series.iter().enumerate() {
                ui.cv.fill_circle(pt(x + 4., bottom + 9.), 3.5, palette(th, i));
                let w = ui.cv.measure(name, &th.text_dim(10.5), 160.).w;
                ui.cv.text(name, rect(x + 11., bottom, w + 4., 18.), &th.text_dim(10.5).middle());
                x += w + 26.;
            }
        }
    }
    h
}

fn plot(ui: &mut Ui, th: &Theme, c: &Chart, r: Rect) {
    let all = c.series.iter().flat_map(|s| s.1.iter().flatten().copied());
    let (mut lo, mut hi) = all.fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
    if c.kind == Type::Bar {
        lo = lo.min(0.);
        hi = hi.max(0.);
    }
    if hi - lo < 1e-12 {
        hi += hi.abs().max(1.) * 0.05;
        lo -= lo.abs().max(1.) * 0.05;
    } else if c.kind != Type::Bar {
        let pad = (hi - lo) * 0.08;
        (lo, hi) = (lo - pad, hi + pad);
    }
    let axis = th.text_dim(9.5);
    let label = |v: f64| with_unit(c, tick(v, (hi - lo) / 3.));
    let left = [lo, (lo + hi) / 2., hi].iter().map(|v| ui.cv.measure(&label(*v), &axis, 80.).w).fold(0., f32::max) + 8.;
    let area = rect(r.x + left, r.y + 4., r.w - left, r.h - 22.);
    let y_of = |v: f64| area.bottom() - ((v - lo) / (hi - lo)) as f32 * area.h;
    for k in 0..=3 {
        let v = lo + (hi - lo) * k as f64 / 3.;
        let y = y_of(v);
        ui.cv.line(pt(area.x, y), pt(area.right(), y), th.ink.a(0.08), &Stroke::new(1.));
        ui.cv.text(&label(v), rect(r.x, y - 8., left - 6., 16.), &axis.right().middle());
    }
    let n = c.labels.len();
    let slot = area.w / n as f32;
    let x_of = |i: usize| if c.kind == Type::Bar || n == 1 { area.x + slot * (i as f32 + 0.5) } else { area.x + area.w * i as f32 / (n - 1) as f32 };
    // at most about six labels under the chart, evenly spread, the last one always shown
    let every = n.div_ceil(6).max(1);
    for i in (0..n).filter(|i| i % every == 0 || *i == n - 1) {
        if i != n - 1 && n - 1 - i < every / 2 + 1 && every > 1 {
            continue;
        }
        let x = x_of(i);
        let w = (area.w / 6.).max(40.);
        let style = if i == 0 && c.kind != Type::Bar { axis } else if i == n - 1 && c.kind != Type::Bar { axis.right() } else { axis.center() };
        let at = if i == 0 && c.kind != Type::Bar { x } else if i == n - 1 && c.kind != Type::Bar { x - w } else { x - w / 2. };
        ui.cv.text(&c.labels[i], rect(at, area.bottom() + 3., w, 15.), &style.trim());
    }
    ui.push_clip(rect(area.x - 4., area.y - 4., area.w + 8., area.h + 8.));
    if c.kind == Type::Bar {
        let group = slot * 0.72;
        let bar = group / c.series.len() as f32;
        for (s, (_, values)) in c.series.iter().enumerate() {
            for (i, v) in values.iter().enumerate().take(n) {
                let Some(v) = v else { continue };
                let (a, b) = (y_of(*v), y_of(0.));
                let x = area.x + slot * i as f32 + (slot - group) / 2. + bar * s as f32;
                ui.cv.fill_rrect(rect(x + 1., a.min(b), (bar - 2.).max(1.), (a - b).abs().max(1.)), 2.5, palette(th, s));
            }
        }
    } else {
        for (s, (_, values)) in c.series.iter().enumerate() {
            let color = palette(th, s);
            let points: Vec<_> = values.iter().take(n).enumerate().filter_map(|(i, v)| v.map(|v| pt(x_of(i), y_of(v)))).collect();
            if points.len() == 1 {
                ui.cv.fill_circle(points[0], 3., color);
                continue;
            }
            let Some(first) = points.first().copied() else { continue };
            if c.kind == Type::Area || c.series.len() == 1 {
                if let Some(mut b) = PathBuilder::new(ui.cv.g) {
                    b.move_to(pt(first.x, area.bottom()));
                    for p in &points {
                        b.line_to(*p);
                    }
                    b.line_to(pt(points[points.len() - 1].x, area.bottom())).close();
                    if let Some(geo) = b.finish() {
                        let strength = if c.kind == Type::Area { 0.32 } else { 0.18 };
                        let stops = vec![pixo_ui::stop(0., color.a(strength)), pixo_ui::stop(1., color.a(0.02))];
                        ui.cv.fill_geom(&geo, Paint::Linear { from: pt(0., area.y), to: pt(0., area.bottom()), stops, absolute: true });
                    }
                }
            }
            if let Some(mut b) = PathBuilder::new(ui.cv.g) {
                b.move_to(first);
                for p in &points[1..] {
                    b.line_to(*p);
                }
                if let Some(geo) = b.finish() {
                    ui.cv.stroke_geom(&geo, color, &Stroke::round(1.8));
                }
            }
            // a dot on each point while they're far enough apart to read
            if points.len() <= 40 && area.w / points.len() as f32 >= 9. {
                for p in &points {
                    ui.cv.fill_circle(*p, 3., th.sheet);
                    ui.cv.arc(*p, 3., 0., 360., color, &Stroke::new(1.5));
                }
            }
        }
    }
    ui.pop();
    // the value under the pointer
    if ui.contains_mouse(area) {
        let m = ui.mouse();
        let i = if c.kind == Type::Bar || n == 1 { ((m.x - area.x) / slot).floor() as usize } else { (((m.x - area.x) / area.w) * (n - 1) as f32).round() as usize }.min(n - 1);
        let x = x_of(i);
        ui.cv.line(pt(x, area.y), pt(x, area.bottom()), th.ink.a(0.22), &Stroke::new(1.));
        let mut parts = vec![c.labels[i].clone()];
        for (s, (name, values)) in c.series.iter().enumerate() {
            if let Some(Some(v)) = values.get(i) {
                if c.kind != Type::Bar {
                    ui.cv.fill_circle(pt(x, y_of(*v)), 3.5, palette(th, s));
                }
                parts.push(if name.is_empty() { value_text(c, *v) } else { format!("{name} {}", value_text(c, *v)) });
            }
        }
        let tip = parts.join("  ·  ");
        let style = th.text(10.5).semibold();
        let w = ui.cv.measure(&tip, &style, area.w).w + 14.;
        let bx = (x - w / 2.).clamp(area.x, (area.right() - w).max(area.x));
        let b = rect(bx, area.y - 2., w, 20.);
        fill_shape(ui, th, b, 6., th.sheet);
        ui.cv.text(&tip, b, &style.center().middle().trim());
        ui.animate();
    }
}

fn pie(ui: &mut Ui, th: &Theme, c: &Chart, r: Rect) {
    let values: Vec<f64> = c.series[0].1.iter().map(|v| v.unwrap_or(0.).max(0.)).collect();
    let total: f64 = values.iter().sum();
    if total <= 0. {
        ui.cv.text(&t("No values to show"), r, &th.text_dim(11.).center().middle());
        return;
    }
    let radius = (r.h / 2. - 6.).min(r.w * 0.22);
    let center = pt(r.x + radius + 10., r.cy());
    let ring = Stroke::new(radius * 0.48);
    let mid = radius - ring.width / 2.;
    let mut start = 0.;
    let hover = ui.contains_mouse(rect(center.x - radius, center.y - radius, radius * 2., radius * 2.)).then(|| {
        let m = ui.mouse();
        let deg = (m.x - center.x).atan2(-(m.y - center.y)).to_degrees();
        if deg < 0. { deg + 360. } else { deg }
    });
    let mut picked = None;
    for (i, v) in values.iter().enumerate() {
        let sweep = (*v / total * 360.) as f32;
        let on = hover.is_some_and(|d| d >= start && d < start + sweep);
        if on {
            picked = Some(i);
        }
        let s = if on { Stroke::new(ring.width + 5.) } else { ring };
        ui.cv.arc(center, mid, start, (sweep - 0.8).max(0.2), palette(th, i), &s);
        start += sweep;
    }
    let centre_text = match picked {
        Some(i) => format!("{:.0}%", values[i] / total * 100.),
        None => value_text(c, total),
    };
    ui.cv.text(&centre_text, rect(center.x - mid, center.y - 9., mid * 2., 18.), &th.text(11.5).semibold().center().middle());
    // the legend: name, share
    let x = center.x + radius + 18.;
    let rows = values.len().min(8);
    let row_h = (r.h / rows as f32).min(18.);
    let mut y = r.cy() - row_h * rows as f32 / 2.;
    for (i, v) in values.iter().enumerate().take(rows) {
        ui.cv.fill_circle(pt(x + 4., y + row_h / 2.), 3.5, palette(th, i));
        let line = format!("{}  {:.0}%", c.labels[i], v / total * 100.);
        let style: TextStyle = if picked == Some(i) { th.text(11.).semibold() } else { th.text_dim(11.) };
        ui.cv.text(&line, rect(x + 12., y, r.right() - x - 12., row_h), &style.middle().trim());
        y += row_h;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_the_ai_writes() {
        let c = Chart::parse(r#"{"type":"column","title":"Sales","unit":"$","labels":["Q1","Q2"],"series":[{"name":"2025","values":[1, "2,5"]},{"name":"2026","values":[3]}]}"#).unwrap();
        assert_eq!((c.kind, c.title.as_str(), c.labels.len()), (Type::Bar, "Sales", 2));
        assert_eq!(c.series[0].1, vec![Some(1.), Some(2.5)]);
        let flat = Chart::parse(r#"{"values":[3,4,5]}"#).unwrap();
        assert_eq!((flat.kind, flat.labels.clone()), (Type::Line, vec!["1".to_string(), "2".into(), "3".into()]));
        assert!(Chart::parse("not json").is_none() && Chart::parse(r#"{"values":[]}"#).is_none() && Chart::parse(r#"{"values":[null,"x"]}"#).is_none());
        assert_eq!(Chart::parse(r#"{"type":"donut","values":[1]}"#).unwrap().kind, Type::Pie);
    }

    #[test]
    fn ticks_keep_the_decimals_they_need() {
        assert_eq!((tick(142.1, 0.23), tick(142.4, 0.23), tick(60.25, 0.05), tick(1500., 250.), tick(25_400., 10.)), ("142.1".into(), "142.4".into(), "60.25".into(), "1500".into(), "25.4k".into()));
    }

    #[test]
    fn short_numbers_for_the_axis() {
        assert_eq!((short(1234.), short(25_400.), short(3_200_000.), short(12.5), short(0.01234)), ("1234".into(), "25.4k".into(), "3.2M".into(), "12.50".into(), "0.0123".into()));
    }
}
