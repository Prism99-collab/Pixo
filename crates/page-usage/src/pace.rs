//! Project the cycle-average rate from the provider's own reading timestamp.
//! Keep measured values, the even-use guide and the forecast visually distinct.
use super::*;

const DAY: i64 = 86400;
const HOUR: i64 = 3600;

pub(super) fn stamp(unix: i64, weekly: bool) -> String {
    let d = time::local_from_unix(unix);
    let weekday = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][d.weekday as usize];
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ][d.month.saturating_sub(1).min(11) as usize];
    if weekly {
        format!("{weekday} {} {month}  {:02}:{:02}", d.day, d.hour, d.minute)
    } else {
        format!("{weekday} {:02}:{:02}", d.hour, d.minute)
    }
}

struct Cycle {
    start: i64,
    span: i64,
    reset: i64,
    step: i64,
    count: i64,
}
impl Cycle {
    fn new(reset: i64, hours: f64) -> Self {
        let span = ((hours * 3600.).round() as i64).max(1);
        let step = if span >= 2 * DAY { DAY } else { HOUR };
        Self {
            start: reset.saturating_sub(span),
            span,
            reset,
            step,
            count: 1 + (span - 1) / step,
        }
    }
    fn index(&self, at: i64) -> i64 {
        (1 + at.saturating_sub(self.start).max(0) / self.step).min(self.count)
    }
    fn fraction(&self, at: i64) -> f64 {
        (at.saturating_sub(self.start) as f64 / self.span as f64).clamp(0., 1.)
    }
    fn label(&self, at: i64) -> String {
        if at >= self.reset {
            return "Reset due".into();
        }
        if at < self.start {
            return "Not started".into();
        }
        format!(
            "{} {} of {}",
            if self.step == DAY { "Day" } else { "Hour" },
            self.index(at),
            self.count
        )
    }
    fn tick(&self, at: i64) -> String {
        let local = time::local_from_unix(at);
        if self.step == DAY {
            format!("{:02}", local.day)
        } else {
            format!("{:02}:{:02}", local.hour, local.minute)
        }
    }
}

fn outcome(
    w: &Window,
    c: &Cycle,
    read: i64,
    now: i64,
    project: bool,
) -> (String, String, Option<(i64, f64)>) {
    if now >= c.reset {
        return ("Reset due".into(), "Waiting for refresh".into(), None);
    }
    if read < c.start || read > now || now - read > 900 {
        return ("Last reading".into(), "Refresh for forecast".into(), None);
    }
    if w.used >= 100. {
        return ("100% reached".into(), "Wait for reset".into(), None);
    }
    if !project {
        return ("Forecast off".into(), "Enable in settings".into(), None);
    }
    match limits::pace(w, read, now) {
        (_, Some(hit)) if hit <= now => ("Estimate passed".into(), "Refresh to check".into(), None),
        (_, Some(hit)) => (
            "Est. 100%".into(),
            stamp(hit, c.step == DAY),
            Some((hit, 100.)),
        ),
        (Some(p), _) => (
            "Est. at reset".into(),
            format!("{p:.1}% used"),
            Some((c.reset, p)),
        ),
        _ if w.used <= 0. => ("No usage yet".into(), "No estimate".into(), None),
        _ => (
            "Early reading".into(),
            format!("Wait until {}", stamp(c.start + c.span / 10, false)),
            None,
        ),
    }
}

pub(super) fn draw(
    ui: &mut Ui,
    th: &pixo_kit::Theme,
    r: Rect,
    reading: &Reading,
    w: &Window,
    reset: i64,
    now: i64,
    project: bool,
    history: &[(i64, f64)],
) {
    let c = Cycle::new(reset, w.hours);
    let at = reading.read_at;
    let used = w.used.clamp(0., 100.);
    let (heading, value, estimate) = outcome(w, &c, at, now, project);
    let today = stamp(now, true);
    let today = today.split("  ").next().unwrap_or(&today);
    let title = format!(
        "{}  /  {}   ·   {}   ·   {today}",
        reading.name,
        w.label,
        c.label(now)
    );
    ui.cv.text(
        &title,
        rect(r.x + 30., r.y, r.w - 60., 26.),
        &th.title(12.).middle().center().trim(),
    );
    let a = rect(r.x, r.y + 30., r.w, r.h - 30.);
    card(ui, th, a, th.radius(14.));
    let hot = if th.quiet {
        th.ink
    } else {
        pixo_ui::rgb(0xffb660).mix(th.ink, 0.1)
    };
    let future = if estimate.is_some_and(|(hit, _)| hit < reset) {
        hot
    } else {
        th.accent.mix(th.ink, 0.36)
    };
    let left = a.x + 12.;
    ui.cv.text(
        &format!("{used:.0}%"),
        rect(left, a.y + 2., 72., 23.),
        &th.number(19.).middle().color(th.accent),
    );
    ui.cv.text(
        &format!("{:.0}% left", 100. - used),
        rect(left, a.y + 23., 76., 15.),
        &th.text_dim(10.).middle().trim(),
    );
    let col = (a.w - 96.) / 2.;
    for (i, (name, detail, color)) in [
        (heading, value, future),
        ("Resets".to_owned(), stamp(reset, true), th.ink),
    ]
    .iter()
    .enumerate()
    {
        let x = a.x + 90. + i as f32 * col;
        ui.cv.fill_rect(rect(x - 10., a.y + 8., 1., 25.), th.line);
        ui.cv.text(
            name,
            rect(x, a.y + 3., col - 13., 16.),
            &th.text_dim(10.).middle().trim(),
        );
        ui.cv.text(
            detail,
            rect(x, a.y + 18., col - 11., 19.),
            &th.number(11.5).middle().color(*color).trim(),
        );
    }
    let plot = rect(a.x + 41., a.y + 47., a.w - 57., (a.h - 88.).max(12.));
    let point = |t: i64, p: f64| {
        pt(
            plot.x + plot.w * c.fraction(t) as f32,
            plot.bottom() - plot.h * (p.clamp(0., 100.) / 100.) as f32,
        )
    };
    for pct in [0., 50., 100.] {
        let pos = point(c.start, pct);
        ui.cv
            .line(pos, point(reset, pct), th.line, &Stroke::round(1.));
        ui.cv.text(
            &format!("{pct:.0}%"),
            rect(a.x + 2., pos.y - 7., 33., 14.),
            &th.text_dim(9.).middle().right(),
        );
    }
    let ticks = c.count.min(if c.step == DAY { 8 } else { 5 });
    let current_tick = c.tick(now);
    for i in 0..=ticks {
        let time = c.start + (c.span as f64 * i as f64 / ticks as f64).round() as i64;
        let x = point(time, 0.).x;
        let label = c.tick(time);
        ui.cv.line(
            pt(x, plot.y),
            pt(x, plot.bottom()),
            th.ink.a(0.075),
            &Stroke::round(1.),
        );
        ui.cv.text(
            &label,
            rect(x.min(a.right() - 21.) - 20., plot.bottom() + 2., 40., 14.),
            &th.number(9.5).middle().center().color(
                if (c.step == DAY && label == current_tick)
                    || (c.step != DAY
                        && i < ticks
                        && (c.fraction(now) * ticks as f64).floor() as i64 == i)
                {
                    th.accent
                } else {
                    th.dim
                },
            ),
        );
    }
    ui.cv.line(
        point(c.start, 0.),
        point(reset, 100.),
        th.ink.a(0.23),
        &Stroke::round(1.),
    );
    let mut prev = point(c.start, 0.);
    let mut last = c.start;
    for (t, p) in history
        .iter()
        .copied()
        .filter(|(t, p)| *t < at && p.is_finite())
        .chain([(at, used)])
    {
        if t < last || t > reset {
            continue;
        }
        let next = point(t, p);
        ui.cv.line(prev, next, th.accent, &Stroke::round(2.));
        prev = next;
        last = t;
    }
    if let Some((hit, p)) = estimate {
        let end = point(hit, p);
        let steps = ((end.x - prev.x) / 7.).ceil().max(1.) as usize;
        let between = |k: f32| pt(prev.x + (end.x - prev.x) * k, prev.y + (end.y - prev.y) * k);
        for i in 0..steps {
            ui.cv.line(
                between(i as f32 / steps as f32),
                between((i as f32 + 0.48) / steps as f32),
                future,
                &Stroke::round(1.7),
            );
        }
        fill_shape(ui, th, rect(end.x - 3., end.y - 3., 6., 6.), 3., future);
    }
    if at >= c.start && at <= reset {
        ui.cv.line(
            pt(prev.x, plot.y),
            pt(prev.x, plot.bottom()),
            th.accent.a(0.45),
            &Stroke::round(1.),
        );
        fill_shape(
            ui,
            th,
            rect(prev.x - 3., prev.y - 3., 6., 6.),
            3.,
            th.accent,
        );
    }
    let footer = if now >= reset || at < c.start || at > now || now - at > 900 {
        format!("Last update   {}", stamp(at, true))
    } else if ui.contains_mouse(plot) {
        let t = c.start
            + (((ui.mouse().x - plot.x) / plot.w).clamp(0., 1.) as f64 * c.span as f64) as i64;
        let x = point(t, 0.).x;
        ui.cv.line(
            pt(x, plot.y),
            pt(x, plot.bottom()),
            th.ink.a(0.8),
            &Stroke::round(1.),
        );
        if t >= at {
            match estimate {
                Some((hit, _)) if t >= hit && hit < reset => {
                    format!("{}   ·   Estimated limit reached", stamp(t, true))
                }
                Some((hit, target)) if hit > at => format!(
                    "{}   ·   Est. {:.1}% used",
                    stamp(t, true),
                    used + (target - used) * (t - at) as f64 / (hit - at) as f64
                ),
                _ => format!(
                    "{}   ·   Even pace {:.1}%",
                    stamp(t, true),
                    c.fraction(t) * 100.
                ),
            }
        } else if let Some((time, p)) = history
            .iter()
            .rev()
            .find(|(time, _)| *time >= c.start && *time <= t)
        {
            format!("{}   ·   Recorded {p:.1}%", stamp(*time, true))
        } else {
            format!("{}   ·   No reading yet", stamp(t, true))
        }
    } else {
        let elapsed = c.fraction(at) * 100.;
        let gap = used - elapsed;
        let diff = if gap.abs() < 0.05 {
            "On pace".into()
        } else {
            format!(
                "{:.1} pts {}",
                gap.abs(),
                if gap > 0. { "ahead" } else { "behind" }
            )
        };
        let budget = (100. - used) * c.step as f64 / (reset - at).max(1) as f64;
        format!(
            "{elapsed:.1}% elapsed   ·   {diff}   ·   Budget {:.1}%/{}",
            budget.min(100. - used),
            if c.step == DAY { "day" } else { "hr" }
        )
    };
    ui.cv.text(
        &footer,
        rect(a.x + 6., a.bottom() - 21., a.w - 12., 18.),
        &th.text_dim(10.5).middle().center().trim(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn week_hour_reset_and_insufficient_data() {
        let start = 1_800_000_000;
        let reset = start + 7 * DAY;
        let c = Cycle::new(reset, 168.);
        let w = Window {
            used: 29.,
            hours: 168.,
            resets_at: Some(reset),
            ..Default::default()
        };
        let read = start + 20 * HOUR;
        assert_eq!(c.label(read), "Day 1 of 7");
        assert_eq!(c.label(start + DAY), "Day 2 of 7");
        assert_eq!(c.label(reset - 1), "Day 7 of 7");
        let (_, label, hit) = outcome(&w, &c, read, read, true);
        let expected = start + (20. * 3600. / 0.29) as i64;
        assert_eq!(hit, Some((expected, 100.)));
        assert_eq!(label, stamp(expected, true));
        assert!(outcome(&w, &c, read, read, false).2.is_none());
        assert!(outcome(&w, &c, read, read + 901, true).2.is_none());
        assert!(outcome(&w, &c, start + 10, start + 10, true).2.is_none());
        assert!(outcome(&w, &c, reset - 1, reset, true).2.is_none());
        let slow = Window { used: 5., ..w };
        let (_, _, end) = outcome(&slow, &c, read, read, true);
        assert_eq!(end, Some((reset, 42.)));
        assert_eq!(
            Cycle::new(start + 5 * HOUR, 5.).label(start + HOUR),
            "Hour 2 of 5"
        );
    }
    #[test]
    fn pace_views() {
        pixo_ui::win::init_com();
        let g = pixo_ui::Gfx::new(true).unwrap();
        let off = g.offscreen(440, 216, 1.).unwrap();
        let now = time::now_unix();
        for key in ["neon", "g6", "mono"] {
            let th = pixo_kit::Theme::for_key(key, 16);
            let mut page = UsagePage::sample();
            page.tab = 1;
            page.window = Some(("chatgpt".into(), "Week".into()));
            let reading = page.states[1].last.as_mut().unwrap();
            reading.read_at = now;
            let window = &mut reading.windows[1];
            window.used = 29.;
            window.resets_at = Some(now + 6 * DAY + 4 * HOUR);
            let mut input = pixo_ui::Input::default();
            if let Ok(x) = std::env::var("PIXO_PACE_TEST_HOVER") {
                input.mouse_in = true;
                input.mouse = pt(x.parse().unwrap(), 138.);
            }
            let mut state = pixo_ui::UiState::default();
            let mut cv = off.begin(&g);
            cv.fill_rect(rect(0., 0., 440., 216.), &th.body);
            let mut ui = Ui::begin(cv, &mut input, &mut state, 1.);
            page.draw(
                &mut ui,
                &mut Cx {
                    settings: &mut Default::default(),
                    th: &th,
                    current: true,
                    cmds: &mut Vec::new(),
                    menu: &mut Default::default(),
                },
                rect(0., 0., 440., 216.),
            );
            off.end(&g, ui.end()).unwrap();
            if let Some(dir) = std::env::var_os("PIXO_PACE_RENDER") {
                off.save_png(
                    &g,
                    &std::path::PathBuf::from(dir).join(format!("pace-{key}.png")),
                )
                .unwrap();
            }
        }
    }
}
