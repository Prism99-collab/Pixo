//! Subscription limits, pace and local model spend. Service reads start only on entry.
mod pace;
use pixo_ai::{
    ledger::{self, Entry},
    limits::{self, Reading, State, Window, COST_PROVIDERS, PROVIDERS},
};
use pixo_core::{time, Wake};
use pixo_kit::{
    capsule, card, circle_button, fill_shape, switch_row, tab_segment, Cx, Page, Tone,
};
use pixo_ui::{id, mix, pt, rect, stop, Paint, Rect, Stroke, Ui};
use std::sync::mpsc::{self, Receiver};

const VIEWS: [&str; 3] = ["limits", "pace", "cost"];
fn today() -> i32 {
    let t = time::local_now();
    ledger::day_of_text(&format!("{:04}-{:02}-{:02}", t.year, t.month, t.day)).unwrap_or_default()
}
enum Update {
    Init([bool; 6], [bool; 6], usize, bool),
    Limits(usize, State),
    Cost(Vec<Entry>),
}
struct History {
    provider: String,
    label: String,
    start: i64,
    points: Vec<(i64, f64)>,
}

#[derive(Default)]
pub struct UsagePage {
    wake: Option<Wake>,
    rx: Option<Receiver<Update>>,
    ready: bool,
    next: i64,
    visible: [bool; 6],
    found: [bool; 6],
    states: [State; 2],
    rows: Option<Vec<Entry>>,
    costs: Option<Box<Costs>>,
    pace_history: Option<Box<History>>,
    tab: usize,
    choose: bool,
    projection: bool,
    window: Option<(String, String)>,
    provider: Option<usize>,
    daily: bool,
    chart: bool,
    offset: usize,
}
impl UsagePage {
    pub fn new(wake: Wake) -> Self {
        Self {
            wake: Some(wake),
            ..Self::default()
        }
    }
    pub fn sample() -> Self {
        let now = time::now_unix();
        let states = PROVIDERS.map(|(key, name)| State {
            last: Some(Reading {
                id: key.into(),
                name: name.into(),
                plan: Some(if key == "claude" { "Max" } else { "Plus" }.into()),
                read_at: now,
                windows: vec![
                    Window {
                        label: "Session".into(),
                        used: if key == "claude" { 37. } else { 21. },
                        resets_at: Some(now + 6600),
                        hours: 5.,
                    },
                    Window {
                        label: "Week".into(),
                        used: if key == "claude" { 24. } else { 68. },
                        resets_at: Some(now + 168000),
                        hours: 168.,
                    },
                ],
            }),
            error: None,
        });
        let day = today();
        let rows = (0..7)
            .map(|i| Entry {
                provider: PROVIDERS[i % 2].0.into(),
                model: ["Claude Sonnet", "GPT-5"][i % 2].into(),
                day: day - i as i32,
                usd: Some([2.1, 1.3, 0.8, 2.6, 1.9, 1.2, 1.7][i]),
                tokens: 12400 + 113 * i as i64,
                ..Default::default()
            })
            .collect();
        let visible = [true, true, false, false, false, false];
        Self {
            ready: true,
            states,
            projection: true,
            visible,
            found: visible,
            rows: Some(rows),
            ..Self::default()
        }
    }
    pub fn sample_cost(chart: bool) -> Self {
        Self {
            tab: 2,
            chart,
            ..Self::sample()
        }
    }
    /// Offscreen review of an isolated meter. Never scan external apps or request limits.
    pub fn meter_preview() -> Self {
        assert!(pixo_core::paths::is_test_copy());
        let rows = ledger::api_rows();
        let visible = COST_PROVIDERS.map(|(key, _)| rows.iter().any(|row| row.provider == key));
        Self {
            tab: 2,
            ready: true,
            visible,
            found: visible,
            rows: Some(rows),
            ..Self::default()
        }
    }
    fn refresh(&mut self) {
        let Some(wake) = self.wake.clone() else {
            return;
        };
        if self.rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.next = time::now_unix() + 15;
        let init = !self.ready;
        let visible = self.visible;
        std::thread::spawn(move || {
            let send = |msg| {
                if tx.send(msg).is_ok() {
                    wake()
                }
            };
            let visible = if init {
                let visible = COST_PROVIDERS.map(|(key, _)| limits::shown(key));
                let view = limits::view();
                let tab = VIEWS.iter().position(|k| *k == view).unwrap_or(0);
                send(Update::Init(
                    visible,
                    COST_PROVIDERS.map(|(key, _)| limits::found(key)),
                    tab,
                    limits::projection(),
                ));
                for (i, (key, _)) in PROVIDERS.iter().enumerate() {
                    if visible[i] {
                        send(Update::Limits(i, limits::cached(key)))
                    }
                }
                visible
            } else {
                visible
            };
            std::thread::scope(|s| {
                s.spawn(|| {
                    limits::scan_cost();
                    if let Some(rows) = limits::rows() {
                        send(Update::Cost(rows))
                    }
                });
                for (i, (key, _)) in PROVIDERS.iter().enumerate() {
                    if visible[i] {
                        let deliver = &send;
                        s.spawn(move || deliver(Update::Limits(i, limits::read(key))));
                    }
                }
            });
            drop(tx);
            wake();
        });
    }
    fn poll(&mut self) {
        while let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok(Update::Init(visible, found, tab, projection)) => {
                    self.visible = visible;
                    self.found = found;
                    self.tab = tab;
                    self.projection = projection;
                    self.ready = true;
                }
                Ok(Update::Limits(i, state)) => {
                    self.pace_history = None;
                    self.states[i] = state;
                }
                Ok(Update::Cost(rows)) => {
                    self.costs = None;
                    self.rows = Some(rows);
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(_) => self.rx = None,
            }
        }
    }
    fn options(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let w = (r.w - 24.) / 2.;
        let h = r.h / 4.;
        for (i, (key, name)) in COST_PROVIDERS.iter().enumerate() {
            let a = rect(
                r.x + 4. + (i % 2) as f32 * (w + 16.),
                r.y + (i / 2) as f32 * h,
                w,
                h,
            );
            let note = if !self.found[i] {
                "Not detected"
            } else if i < 2 {
                "Use app sign-in for limits"
            } else {
                "Cost only"
            };
            if switch_row(
                ui,
                th,
                mix(id("usage-provider"), i as u64),
                a,
                name,
                note,
                self.visible[i],
            ) || ui
                .interact(
                    mix(id("usage-provider-text"), i as u64),
                    Rect { w: a.w - 36., ..a },
                )
                .clicked
            {
                self.visible[i] = !self.visible[i];
                self.provider = None;
                self.offset = 0;
                if self.wake.is_some() {
                    limits::set_shown(key, self.visible[i])
                }
                pixo_sound::play("Tap");
            }
        }
        if switch_row(
            ui,
            th,
            id("usage-projection"),
            rect(r.x + 4., r.bottom() - h, r.w - 8., h),
            "Show projected usage",
            "Estimate where each limit will finish",
            self.projection,
        ) || ui
            .interact(
                id("usage-projection-text"),
                rect(r.x + 4., r.bottom() - h, r.w - 44., h),
            )
            .clicked
        {
            self.projection = !self.projection;
            if self.wake.is_some() {
                limits::set_projection(self.projection)
            }
            pixo_sound::play("Tap");
        }
    }
    fn limits(&mut self, ui: &mut Ui, cx: &Cx, r: Rect, now: i64) {
        let th = cx.th;
        let count = self.visible[..2].iter().filter(|x| **x).count();
        // Keep both gauges on the same baseline when only one provider
        // reports a second limit. Never invent a missing session.
        let paired = count == 2
            && self.states.iter().any(|state| {
                state
                    .last
                    .as_ref()
                    .is_some_and(|last| last.windows.len() == 2)
            });
        if count == 2 {
            let edge = th.ink.a(0.);
            ui.cv.fill_rect(
                rect(r.cx() - 0.5, r.y, 1., r.h),
                Paint::vertical(&[stop(0., edge), stop(0.45, th.ink.a(0.15)), stop(1., edge)]),
            );
        }
        let width = (r.w + 8.) / count as f32 - 8.;
        let mut x = r.x;
        for (i, (_, name)) in PROVIDERS.iter().enumerate() {
            if !self.visible[i] {
                continue;
            }
            let a = rect(x, r.y, width, r.h);
            x += width + 8.;
            let tint = provider_color(th, i);
            let left = a.x + 7.;
            let w = a.w - 14.;
            let mark = pt(left + 3., a.y + 15.);
            ui.cv.fill_circle(mark, 8., Paint::glow(tint.a(0.25)));
            ui.cv.fill_circle(mark, 2.8, tint);
            ui.cv.text(
                name,
                rect(left + 12., a.y + 4., 65., 22.),
                &th.title(13.).middle(),
            );

            let state = &self.states[i];
            let Some(last) = &state.last else {
                empty(
                    ui,
                    cx,
                    rect(left, a.y + 28., w, a.h - 36.),
                    state.error.as_deref().unwrap_or("Checking limits…"),
                );
                continue;
            };
            let stale = state.error.is_some() || now - last.read_at > 900;
            let plan = if stale {
                format!("{}m ago", ((now - last.read_at) / 60).max(0))
            } else {
                last.plan.clone().unwrap_or_default()
            };
            let status = rect(left + 78., a.y + 4., w - 78., 22.);
            ui.cv
                .text(&plan, status, &th.text_dim(11.).middle().right().trim());
            let resp = ui.interact(mix(id("usage-status"), i as u64), status);
            ui.tip(&resp, status, state.error.as_deref().unwrap_or(&plan));
            let mut windows: Vec<_> = last.windows.iter().collect();
            windows.sort_by(|a, b| {
                limits::risk(b, last.read_at, now).total_cmp(&limits::risk(a, last.read_at, now))
            });
            // Give the riskiest limit a gauge when the other windows still fit.
            let remaining = windows.len().saturating_sub(1) as f32;
            let space = a.h - 34.;
            let cycle = windows
                .first()
                .filter(|win| {
                    paired
                        && windows.len() == 1
                        && space >= 105.
                        && w >= 138.
                        && win.hours.is_finite()
                        && win.hours > 0.
                })
                .and_then(|win| {
                    let reset = win.resets_at?;
                    let span = win.hours * 3600.;
                    let left = reset.saturating_sub(now);
                    (left > 0 && left as f64 <= span).then_some((reset, 1. - left as f64 / span))
                });
            let hero = if cycle.is_some() || remaining > 0. {
                (space - remaining.max(1.) * 44.).min(78.)
            } else {
                space
            };
            let hero = if hero >= 54. && w >= 138. { hero } else { 0. };
            let small =
                (space - hero) / (windows.len() as f32 - if hero > 0. { 1. } else { 0. }).max(1.);
            let mut y = a.y + 31.;
            for (j, win) in windows.iter().enumerate() {
                let gauge = j == 0 && hero > 0.;
                let h = if gauge { hero } else { small };
                let row = rect(left, y, w, h);
                y += h;
                let used = win.used.clamp(0., 100.);
                let (end, hit) = limits::pace(win, last.read_at, now);
                let detail = forecast(win, last.read_at, now, self.projection);

                let target = if cycle.is_some() {
                    rect(left, row.y, w, space)
                } else {
                    row
                };
                let resp = ui.interact(mix(id("usage-limit"), (i * 100 + j) as u64), target);
                ui.tip(
                    &resp,
                    target,
                    &format!("{} · {used:.1}%   {detail}", win.label),
                );
                let timed = win.resets_at.is_some() && win.hours > 0.;
                if resp.clicked && timed {
                    self.window = Some((last.id.clone(), win.label.clone()));
                    self.tab = 1;
                    if self.wake.is_some() {
                        limits::set_view(VIEWS[1]);
                    }
                    pixo_sound::play("Tap");
                    ui.wake_in(0.);
                }
                let key = mix(mix(id("usage-fill"), i as u64), id(&win.label));
                let hover = ui.fade(mix(key, id("hover")), timed && resp.hovered, 0.14);
                if timed && resp.hovered {
                    ui.cursor(pixo_ui::Cursor::Hand);
                }
                pixo_kit::faded_surface(ui, row, tint, 0.10 * hover, false);
                let fill = ui.tween(key, used as f32 / 100., 0.35, pixo_ui::Ease::OutCubic);
                let forecast_fill = if self.projection {
                    end.unwrap_or(if hit.is_some() { 100. } else { 0. }) as f32 / 100.
                } else {
                    0.
                };
                let center = row.y + h * 0.5;
                if gauge {
                    let radius = ((h - 10.) * 0.5).min((w - 91.) * 0.5).min(35.);
                    let c = pt(left + radius + 3., center);
                    ui.cv
                        .fill_circle(c, radius, Paint::glow(tint.a(0.11 + 0.08 * hover)));
                    // The canvas uses zero degrees at twelve o'clock.
                    ui.cv.stroke_circle(c, radius, th.track, &Stroke::new(2.5));
                    if forecast_fill > 0. {
                        ui.cv.arc(
                            c,
                            radius,
                            0.,
                            360. * forecast_fill,
                            tint.a(0.32),
                            &Stroke::round(2.5),
                        );
                    }
                    if fill > 0. {
                        let arc =
                            Paint::diagonal(&[stop(0., tint.mix(th.ink, 0.31)), stop(1., tint)]);
                        ui.cv
                            .arc(c, radius, 0., 360. * fill, arc, &Stroke::round(3.6));
                        let angle = fill * std::f32::consts::TAU;
                        let tip = pt(c.x + radius * angle.sin(), c.y - radius * angle.cos());
                        ui.cv.fill_circle(tip, 6., Paint::glow(tint.a(0.45)));
                        ui.cv.fill_circle(tip, 2.4, tint.mix(th.ink, 0.38));
                    }
                    ui.cv.text(
                        &format!("{used:.0}%"),
                        rect(c.x - radius, c.y - 12., radius * 2., 24.),
                        &th.number((radius * 0.54).min(17.)).middle().center(),
                    );
                    let dx = radius * 2. + 14.;
                    let line = |dy| rect(left + dx, center + dy, w - dx, 16.);
                    let (reset, projected) = detail.split_once(" · ").unwrap_or((&detail, ""));
                    let title_y = if projected.is_empty() { -16. } else { -24. };
                    ui.cv
                        .text(&win.label, line(title_y), &th.title(12.).middle().trim());
                    ui.cv.text(
                        reset,
                        line(title_y + 16.),
                        &th.text_dim(10.5).middle().trim(),
                    );
                    if !projected.is_empty() {
                        let value = if projected.starts_with('~') {
                            format!("{projected} at reset")
                        } else {
                            projected.to_string()
                        };
                        ui.cv.text(
                            &value,
                            line(8.),
                            &th.text(10.5).middle().color(tint.mix(th.ink, 0.33)).trim(),
                        );
                    }
                }
                if !gauge || cycle.is_some() {
                    let (bar, label, used, fill, forecast_fill, tint, detail) =
                        if let Some((reset, elapsed)) = cycle {
                            let date = pace::stamp(reset, win.hours >= 48.);
                            (
                                rect(left, y, w, space - hero),
                                "Time elapsed",
                                elapsed * 100.,
                                elapsed as f32,
                                0.,
                                th.dim,
                                format!("Reset · {date}"),
                            )
                        } else {
                            (
                                row,
                                win.label.as_str(),
                                used,
                                fill,
                                forecast_fill,
                                tint,
                                detail,
                            )
                        };
                    let show_detail = bar.h >= 39.;
                    let top = bar.cy() - if show_detail { 19. } else { 11. };
                    ui.cv.text(
                        label,
                        rect(left, top, w - 47., 16.),
                        &th.text(11.5).middle().trim(),
                    );
                    ui.cv.text(
                        &format!("{used:.0}%"),
                        rect(left + w - 46., top, 46., 16.),
                        &th.number(12.).middle().right(),
                    );
                    for (v, color) in [(1., th.track), (forecast_fill, tint.a(0.3)), (fill, tint)] {
                        if v > 0. {
                            ui.cv
                                .fill_rrect(rect(left, top + 18., w * v, 3.), 1.5, color);
                        }
                    }
                    if show_detail {
                        ui.cv.text(
                            &detail,
                            rect(left, top + 23., w, 15.),
                            &th.text_dim(10.5).middle().trim(),
                        );
                    }
                }
            }
        }
    }
}
fn provider_color(th: &pixo_kit::Theme, i: usize) -> pixo_ui::Color {
    if th.quiet {
        return th.accent;
    }
    let base = [0xff9968, 0x35d6b4, 0x86aaff, 0xff746d, 0xb798ff, 0xffcf67];
    pixo_ui::rgb(base[i % base.len()]).mix(th.ink, 0.16)
}
fn compact(n: i64) -> String {
    for (unit, suffix) in [(1_000_000_000, "B"), (1_000_000, "M"), (1000, "K")] {
        if n >= unit {
            return format!("{:.1}{suffix}", n as f64 / unit as f64);
        }
    }
    n.to_string()
}
fn empty(ui: &mut Ui, cx: &Cx, r: Rect, text: &str) {
    ui.cv
        .text(text, r, &cx.th.text_dim(12.).middle().center().trim());
    let resp = ui.interact(id("usage-message"), r);
    ui.tip(&resp, r, text);
}
fn duration(sec: i64) -> String {
    match sec.max(0) {
        s if s >= 86400 => format!("{}d {}h", s / 86400, s / 3600 % 24),
        s if s >= 3600 => format!("{}h {}m", s / 3600, s / 60 % 60),
        s => format!("{}m", (s + 59) / 60),
    }
}
fn forecast(w: &Window, at: i64, now: i64, project: bool) -> String {
    let Some(reset) = w.resets_at else {
        return "Reset unknown".into();
    };
    if reset <= now {
        return "Reset due".into();
    }
    let mut label = format!("Resets in {}", duration(reset - now));
    if project {
        match limits::pace(w, at, now) {
            (_, Some(hit)) => label.push_str(&format!(" · Full in {}", duration(hit - now))),
            (Some(end), _) => label.push_str(&format!(" · ~{end:.0}%")),
            _ => {}
        }
    }
    label
}
impl UsagePage {
    fn pace(&mut self, ui: &mut Ui, cx: &Cx, r: Rect, now: i64) {
        let th = cx.th;
        let mut all = vec![];
        for (i, state) in self.states.iter().enumerate() {
            if !self.visible[i] {
                continue;
            }
            if let Some(reading) = &state.last {
                for w in &reading.windows {
                    if let Some(reset) = w.resets_at.filter(|_| w.hours > 0.) {
                        all.push((reading, w, reset))
                    }
                }
            }
        }
        if all.is_empty() {
            return empty(
                ui,
                cx,
                r,
                "No timed limits yet. Check Limits for sign-in details.",
            );
        }
        all.sort_by(|(a, x, _), (b, y, _)| {
            limits::risk(y, b.read_at, now).total_cmp(&limits::risk(x, a.read_at, now))
        });
        let n = all.len();
        let mut selected = all
            .iter()
            .position(|(reading, w, _)| {
                self.window
                    .as_ref()
                    .is_some_and(|(key, label)| *key == reading.id && *label == w.label)
            })
            .unwrap_or(0);
        for (i, glyph) in ["\u{E76B}", "\u{E76C}"].iter().enumerate() {
            let a = rect(if i == 0 { r.x } else { r.right() - 26. }, r.y, 26., 26.);
            let resp = circle_button(ui, th, mix(id("pace-step"), i as u64), a, glyph, 11.);
            ui.tip(
                &resp,
                a,
                if i == 0 {
                    "Previous limit"
                } else {
                    "Next limit"
                },
            );
            if resp.clicked {
                selected = (selected + if i == 0 { n - 1 } else { 1 }) % n;
                self.window = Some((all[selected].0.id.clone(), all[selected].1.label.clone()));
                pixo_sound::play("Tap");
            }
        }
        let (reading, w, reset) = all[selected];
        let span = (w.hours * 3600.).round() as i64;
        let start = reset.saturating_sub(span);
        if self.pace_history.as_ref().is_some_and(|h| {
            h.provider != reading.id || h.label != w.label || h.start != start
        }) {
            self.pace_history = None;
        }
        let sample;
        let history = if self.wake.is_some() {
            &self.pace_history.get_or_insert_with(|| Box::new(History {
                provider: reading.id.clone(),
                label: w.label.clone(),
                start,
                points: limits::history(&reading.id, &w.label, start),
            })).points[..]
        } else {
            let elapsed = (reading.read_at - start).max(0);
            sample = [
                (start + elapsed / 4, w.used * 0.2),
                (start + elapsed / 2, w.used * 0.65),
            ];
            &sample[..]
        };
        pace::draw(ui, th, r, reading, w, reset, now, self.projection, history);
    }
    fn cost(&mut self, ui: &mut Ui, cx: &Cx, r: Rect) {
        let th = cx.th;
        let mut keys = vec![None];
        let mut names = vec!["All"];
        for (i, (_, name)) in COST_PROVIDERS.iter().enumerate() {
            if self.visible[i] {
                keys.push(Some(i));
                names.push(name)
            }
        }
        let add = keys.len() <= 5 && !self.visible[..2].iter().all(|v| *v);
        let width = if add { r.w - 32. } else { r.w };
        if add {
            let a = rect(r.right() - 26., r.y, 26., 25.);
            let resp = circle_button(ui, th, id("usage-add"), a, "\u{E710}", 13.);
            ui.tip(&resp, a, "Choose providers, including Claude and ChatGPT");
            if resp.clicked {
                self.choose = true;
                pixo_sound::play("Tap");
                ui.wake_in(0.);
            }
        }
        let index = keys.iter().position(|v| *v == self.provider).unwrap_or(0);
        self.provider = keys[index];
        if names.len() > 5 {
            names = keys
                .iter()
                .map(|k| {
                    k.map_or("All", |i| {
                        ["Claude", "GPT", "Gemini", "Groq", "Router", "Code"][i]
                    })
                })
                .collect()
        }
        if let Some(i) = tab_segment(
            ui,
            th,
            id("cost-provider"),
            rect(r.x, r.y, width, 25.),
            &names,
            index,
        ) {
            self.provider = keys[i];
            self.offset = 0;
            pixo_sound::play("Tap");
        }
        let Some(data) = &self.rows else {
            return empty(
                ui,
                cx,
                rect(r.x, r.y + 30., r.w, r.h - 30.),
                if self.rx.is_some() {
                    "Reading local usage…"
                } else {
                    "Usage unavailable. Refresh to retry."
                },
            );
        };
        let day = today();
        let key = (day, self.visible, self.provider);
        if self.costs.as_ref().is_some_and(|c| c.key != key) {
            self.costs = None;
            self.offset = 0;
        }
        let costs = self.costs.get_or_insert_with(|| {
            Box::new(Costs::build(data, day, self.visible, self.provider))
        });
        let width = (r.w - 88.) / 2.;
        let periods = rect(r.x, r.y + 29., 2. * width + 5., 40.);
        let period = pixo_kit::wheel_selection(ui, id("cost.periods"), periods, 2, usize::from(!self.daily));
        let tabs_motion = pixo_kit::TabStrip::new(id("cost.periods"), periods, usize::from(!self.daily));
        for (i, daily) in [true, false].into_iter().enumerate() {
            let amount = if daily { &costs.days[6] } else { &costs.week };
            let a = rect(r.x + i as f32 * (width + 5.), r.y + 29., width, 40.);
            let resp = ui.interact(mix(id("cost-period"), i as u64), a);
            let active = self.daily == daily;
            let tint = pixo_kit::tab_tint(th, i);
            let hover = ui.feedback(mix(id("cost-period-hover"), i as u64), &resp, 0.78);
            if resp.hovered {
                ui.cursor(pixo_ui::Cursor::Hand);
            }
            let color = if active { tint.mix(th.ink, 0.36) } else { th.dim.mix(tint, 0.25) };
            tabs_motion.draw(ui, i, a, tint, hover);
            let label = if daily { "Today" } else { "7 days" };
            ui.cv.text(
                label,
                rect(a.x + 7., a.y + 2., a.w - 14., 14.),
                &th.text(10.5).color(color).middle(),
            );
            let price = amount.amount();
            let size = if price.len() > 10 || width < 117. {
                13.
            } else {
                16.
            };
            ui.cv.text(
                &price,
                rect(a.x + 7., a.y + 15., a.w - 14., 23.),
                &th.number(size).middle().trim(),
            );
            ui.tip(&resp, a, &format!("{price} · {} tokens", amount.tokens));
            if resp.clicked || period == Some(i) {
                self.daily = daily;
                ui.animate();
                self.chart = false;
                self.offset = 0;
                pixo_sound::play("Tap");
            }
        }
        if capsule(
            ui,
            th,
            id("cost-mode"),
            rect(r.right() - 78., r.y + 34., 78., 30.),
            if self.chart { "Models" } else { "Chart" },
            Tone::Plain,
        )
        .clicked
        {
            self.chart = !self.chart;
            self.daily = false;
            self.offset = 0;
            pixo_sound::play("Tap");
        }
        let a = rect(r.x, r.y + 73., r.w, r.h - 90.);
        let models = &costs.models[self.daily as usize];
        if models.is_empty() {
            return empty(
                ui,
                cx,
                a,
                if self.daily {
                    "No recorded tokens today. Try 7 days."
                } else {
                    "No local records this week. Web chats don’t report tokens here."
                },
            );
        }
        let total = if self.daily { &costs.days[6] } else { &costs.week };
        if self.chart {
            let days = &costs.days;
            let value = |s: &ledger::Summary| {
                if total.usd > 0. {
                    s.usd
                } else {
                    s.tokens as f64
                }
            };
            let max = days.iter().map(value).fold(0.001, f64::max);
            let w = a.w / 7.;
            for (i, d) in days.iter().enumerate() {
                let b = rect(a.x + i as f32 * w, a.y, w, a.h);
                let h = (value(d) / max) as f32 * (a.h - 33.).max(1.);
                let date = ledger::day_text(day - 6 + i as i32);
                let resp = ui.interact(mix(id("cost-day"), i as u64), b);
                ui.tip(
                    &resp,
                    b,
                    &format!("{date}   {}   {} tokens", d.amount(), d.tokens),
                );
                let label = if total.usd > 0. {
                    d.amount()
                } else {
                    compact(d.tokens)
                };
                if value(d) > 0. {
                    ui.cv.text(
                        &label,
                        rect(b.x, b.bottom() - 33. - h, w, 15.),
                        &th.number(if label.len() > 7 { 9. } else { 10.5 })
                            .middle()
                            .center()
                            .trim(),
                    );
                }
                fill_shape(
                    ui,
                    th,
                    rect(b.x + 9., b.bottom() - 18. - h, w - 18., h.max(1.)),
                    4.,
                    if i == 6 || resp.hovered {
                        th.accent
                    } else {
                        th.accent.a(0.45)
                    },
                );
                ui.cv.text(
                    &date[5..],
                    rect(b.x, b.bottom() - 17., w, 17.),
                    &th.text_dim(10.5).middle().center(),
                );
            }
        } else {
            let wheel = ui.wheel_over(a);
            let count = ((a.h / 24.).floor().max(1.) as usize).min(models.len());
            self.offset = self
                .offset
                .saturating_add_signed((-wheel.clamp(-1., 1.).round()) as isize)
                .min(models.len().saturating_sub(count));
            let h = (a.h / count as f32).min(40.);
            for (i, item) in
                models.iter().skip(self.offset).take(count).enumerate()
            {
                let b = rect(a.x, a.y + h * i as f32, a.w, h);
                let resp = ui.interact(mix(id("cost-model"), i as u64), b);
                let Entry { provider, model, .. } = &data[item.index];
                let summary = &item.summary;
                let [input, output, cached, writes] = item.breakdown;
                ui.tip(
                    &resp,
                    b,
                    &format!(
                        "{provider} · {model} · {} tokens\n{} input · {} output · {} cached · {} writes",
                        summary.tokens,
                        input,
                        output,
                        cached,
                        writes
                    ),
                );
                if resp.hovered {
                    pixo_kit::faded_surface(ui, b, th.ink, 0.075, false)
                }
                let frac = if total.usd > 0. {
                    summary.usd / total.usd
                } else {
                    summary.tokens as f64 / total.tokens.max(1) as f64
                };
                let index = COST_PROVIDERS
                    .iter()
                    .position(|(key, _)| *key == provider.as_str())
                    .unwrap_or(0);
                let tint = provider_color(th, index);
                let line = h - 6.;
                let model_w = b.w - 176.;
                ui.cv.fill_circle(pt(b.x + 6., b.y + line * 0.5), 3., tint);
                ui.cv.text(
                    model,
                    rect(b.x + 15., b.y, model_w - 17., line),
                    &th.title(11.5).middle().trim(),
                );
                ui.cv.text(
                    &format!("{} tokens", compact(summary.tokens)),
                    rect(b.right() - 175., b.y, 81., line),
                    &th.text_dim(10.5).middle().right().trim(),
                );
                ui.cv.text(
                    &summary.amount(),
                    rect(b.right() - 91., b.y, 84., line),
                    &th.number(12.).middle().right().trim(),
                );
                let bar = rect(b.x + 3., b.bottom() - 5., b.w - 10., 3.);
                ui.cv.fill_rrect(bar, 1.5, th.track);
                if frac > 0. {
                    ui.cv.fill_rrect(
                        Rect {
                            w: bar.w * frac.clamp(0., 1.) as f32,
                            ..bar
                        },
                        1.5,
                        tint,
                    );
                }
            }
            if models.len() > count {
                let unit = a.h / models.len() as f32;
                fill_shape(
                    ui,
                    th,
                    rect(
                        a.right() - 2.,
                        a.y + unit * self.offset as f32,
                        2.,
                        unit * count as f32,
                    ),
                    1.,
                    th.accent,
                )
            }
        }
        let note = if total.missing {
            "Some prices unknown · ≥ shows the known cost"
        } else {
            "Local usage · API equivalent, not a subscription bill"
        };
        ui.cv.text(
            note,
            rect(r.x, r.bottom() - 17., r.w, 17.),
            &th.text_dim(10.5).middle().center().trim(),
        );
    }
}
// Model indices refer to the current immutable ledger. A new snapshot drops
// this cache before replacing its rows. Scrolling never sorts or scans the ledger.
#[derive(Default)]
struct ModelCost {
    index: usize,
    summary: ledger::Summary,
    breakdown: [i64; 4],
}

struct Costs {
    key: (i32, [bool; 6], Option<usize>),
    days: [ledger::Summary; 7],
    week: ledger::Summary,
    models: [Vec<ModelCost>; 2],
}

impl Costs {
    fn build(data: &[Entry], day: i32, visible: [bool; 6], provider: Option<usize>) -> Self {
        let mut days: [ledger::Summary; 7] = Default::default();
        let mut week = ledger::Summary::default();
        let mut groups = std::collections::BTreeMap::new();
        for (index, row) in data.iter().enumerate() {
            if !(day - 6..=day).contains(&row.day)
                || !COST_PROVIDERS.iter().enumerate().any(|(i, (key, _))| {
                    visible[i] && provider.is_none_or(|n| n == i) && *key == row.provider
                })
            {
                continue;
            }
            days[(row.day - (day - 6)) as usize].add_entry(row);
            week.add_entry(row);
            let pair = groups.entry((&row.provider, &row.model))
                .or_insert_with(<[Option<ModelCost>; 2]>::default);
            for part in pair.iter_mut().take(if row.day == day { 2 } else { 1 }) {
                let item = part.get_or_insert_with(|| ModelCost { index, ..Default::default() });
                item.summary.add_entry(row);
                let fields = [row.input, row.output, row.cached, row.writes];
                for (sum, value) in item.breakdown.iter_mut().zip(fields) {
                    *sum = sum.saturating_add(value);
                }
            }
        }
        let mut models = [Vec::new(), Vec::new()];
        for pair in groups.into_values() {
            for (list, item) in models.iter_mut().zip(pair) {
                list.extend(item);
            }
        }
        for list in &mut models {
            list.sort_by(|a, b| {
                b.summary.usd.total_cmp(&a.summary.usd)
                    .then_with(|| b.summary.tokens.cmp(&a.summary.tokens))
            });
        }
        Self { key: (day, visible, provider), days, week, models }
    }
}

impl Page for UsagePage {
    fn shown(&mut self, _: &mut Cx) {
        self.poll();
        if time::now_unix() >= self.next {
            self.refresh()
        }
    }
    fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        self.poll();
        let r = r.inset_xy(16., 6.);
        let th = cx.th;
        let now = time::now_unix();
        if cx.current && self.wake.is_some() && !self.choose {
            if now >= self.next {
                self.refresh()
            }
            ui.wake_in((self.next - now).max(1) as f64);
        }
        let body = rect(r.x, r.y + 36., r.w, r.h - 36.);
        if self.choose {
            ui.cv.text(
                "Choose providers",
                rect(r.x + 4., r.y, r.w - 80., 28.),
                &th.title(15.).middle(),
            );
            if capsule(
                ui,
                th,
                id("usage-done"),
                rect(r.right() - 68., r.y, 68., 28.),
                "Done",
                Tone::Accent,
            )
            .clicked
            {
                self.choose = false;
                self.next = 0;
                pixo_sound::play("Tap");
                ui.wake_in(0.);
            }
            return self.options(ui, cx, body);
        }
        if !self.ready {
            return empty(ui, cx, r, "Checking providers…");
        }
        if let Some(tab) = tab_segment(
            ui,
            th,
            id("usage-tabs"),
            rect(r.x, r.y, r.w - 72., 28.),
            &["Limits", "Pace", "Cost"],
            self.tab,
        ) {
            if tab != self.tab {
                self.tab = tab;
                if self.wake.is_some() {
                    limits::set_view(VIEWS[tab]);
                }
                pixo_sound::play("Tap");
                ui.wake_in(0.);
            }
        }
        for (i, (glyph, label)) in [
            (
                "\u{E72C}",
                if self.rx.is_some() {
                    "Refreshing…"
                } else {
                    "Ask again"
                },
            ),
            ("\u{E9E9}", "Choose providers"),
        ]
        .iter()
        .enumerate()
        {
            let a = rect(r.right() - 62. + 34. * i as f32, r.y, 28., 28.);
            let resp = circle_button(ui, th, mix(id("usage-action"), i as u64), a, glyph, 13.);
            ui.tip(&resp, a, label);
            if resp.clicked {
                pixo_sound::play("Tap");
                if i == 0 {
                    self.refresh()
                } else {
                    self.choose = true;
                    ui.wake_in(0.);
                }
            }
        }
        // Offer an explicit connection step instead of a dead end. Opening the
        // chooser alone never grants access to either app's signed-in session.
        let cost = self.tab == 2;
        if !(if cost { &self.visible[..] } else { &self.visible[..2] }).iter().any(|v| *v) {
            let center = body.y + body.h * 0.5;
            let text = if cost { "Pick providers to see local costs." }
                else { "Use Claude or ChatGPT to see your limits." };
            empty(ui, cx, rect(body.x, center - 34., body.w, 25.), text);
            if capsule(ui, th, id("usage-connect"),
                rect(body.x + (body.w - 154.) * 0.5, center, 154., 30.),
                "Choose providers", Tone::Accent).clicked {
                self.choose = true;
                ui.wake_in(0.);
                pixo_sound::play("Tap");
            }
            return;
        }
        match self.tab {
            1 => self.pace(ui, cx, body, now),
            2 => self.cost(ui, cx, body),
            _ => self.limits(ui, cx, body, now),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mixed_limits_open_the_correct_week_from_the_cycle_row() {
        pixo_ui::win::init_com();
        let g = pixo_ui::Gfx::new(true).unwrap();
        let now = time::now_unix();
        for (key, width, height) in [("g6", 408, 168), ("mono", 380, 155), ("neon", 440, 180)] {
            let off = g.offscreen(width, height, 1.).unwrap();
            let th = pixo_kit::Theme::for_key(key, 16);
            let mut page = UsagePage::sample();
            for (i, state) in page.states.iter_mut().enumerate() {
                let last = state.last.as_mut().unwrap();
                last.read_at = now;
                last.windows[0].used = 15.;
                last.windows[1].used = if i == 0 { 45. } else { 43. };
                last.windows[1].resets_at = Some(now + if i == 0 { 31 } else { 150 } * 3600);
                if i == 1 {
                    last.windows.remove(0);
                }
            }
            let mut input = pixo_ui::Input::default();
            let mut state = pixo_ui::UiState::default();
            for frame in 0..4 {
                input.focused = true;
                input.mouse_in = frame > 0;
                input.mouse = pt(width as f32 * 0.75, height as f32 - 22.);
                input.down[0] = frame == 2;
                input.pressed[0] = frame == 2;
                input.released[0] = frame == 3;
                let mut cv = off.begin(&g);
                cv.fill_rect(rect(0., 0., width as f32, height as f32), &th.body);
                let mut ui = Ui::begin(cv, &mut input, &mut state, frame as f64 * 0.2);
                page.limits(
                    &mut ui,
                    &Cx {
                        settings: &mut Default::default(),
                        th: &th,
                        current: true,
                        cmds: &mut Vec::new(),
                        menu: &mut Default::default(),
                    },
                    rect(0., 0., width as f32, height as f32),
                    now,
                );
                off.end(&g, ui.end()).unwrap();
                if frame == 0 {
                    if let Some(dir) = std::env::var_os("PIXO_LIMITS_RENDER") {
                        off.save_png(
                            &g,
                            &std::path::PathBuf::from(dir).join(format!("limits-{key}.png")),
                        )
                        .unwrap();
                    }
                }
                input.end_frame();
            }
            assert_eq!(page.tab, 1);
            assert_eq!(page.window, Some(("chatgpt".into(), "Week".into())));
        }
    }

    #[test]
    fn cost_respects_week_selection_and_visibility() {
        let rows = [
            ("claude", 3),
            ("claude", 4),
            ("chatgpt", 10),
            ("claude", 11),
        ]
        .map(|(key, day)| Entry {
            day,
            provider: key.into(),
            ..Default::default()
        });
        let all = Costs::build(&rows, 10, [true; 6], None);
        assert_eq!(all.models[0].len(), 2);
        assert_eq!(all.models[1].len(), 1);
        let single = Costs::build(&rows, 10, [true; 6], Some(1));
        assert_eq!(single.models[0][0].index, 2);
        assert!(Costs::build(&rows, 10, [false; 6], Some(1)).models[0].is_empty());
    }

    #[test]
    fn cost_rollup_preserves_partial_pricing_and_model_breakdown() {
        let rows = [(4, None), (10, Some(0.75)), (11, Some(3.0))]
            .map(|(day, usd)| Entry {
                provider: "claude".into(), day, usd, tokens: 12, input: 8, output: 4,
                ..Default::default()
            });
        let costs = Costs::build(&rows, 10, [true; 6], None);
        assert_eq!(costs.week, ledger::sum(&rows[..2]));
        assert_eq!(costs.days[6], ledger::sum(&rows[1..2]));
        assert_eq!(costs.models[0][0].breakdown, [16, 8, 0, 0]);
        assert_eq!(costs.models[1][0].breakdown, [8, 4, 0, 0]);
        let next = Costs::build(&rows, 11, [true; 6], None);
        assert_eq!(next.week, ledger::sum(&rows[1..]));
    }
    #[test]
    fn stale_and_disabled_projections_are_suppressed() {
        let w = Window {
            used: 30.,
            hours: 5.,
            resets_at: Some(18000),
            ..Default::default()
        };
        assert!(forecast(&w, 3600, 3600, true).contains("Full in"));
        assert_eq!(forecast(&w, 3600, 3600, false), "Resets in 4h 0m");
        assert!(!forecast(&w, 3600, 4600, true).contains("Full in"));
    }
}

#[test]
fn reopen_keeps_provider_list() {
    let mut p = UsagePage::sample();
    p.choose = true;
    p.hidden();
    assert!(p.choose);
}
