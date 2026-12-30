use super::*;
use history::Point;
use library_ui::{btn, icon};
pub(super) fn duration(s: u64) -> String {
    if s >= 3600 {
        format!("{}h {:02}m", s / 3600, s / 60 % 60)
    } else if s >= 60 {
        format!("{}m", s / 60)
    } else {
        format!("{s}s")
    }
}
fn value(v: Option<f32>, unit: &str) -> String {
    v.filter(|x| x.is_finite())
        .map(|x| format!("{x:.0}{unit}"))
        .unwrap_or_else(|| "—".into())
}
fn metric(p: &Point, i: usize) -> Option<f32> {
    [
        p.fps,
        p.cpu,
        p.gpu,
        p.gpu_temp,
        p.system_temp,
        p.ram,
        p.vram,
        p.ping,
        p.fps.filter(|&fps| fps > 0.).map(|fps| 1000. / fps),
    ][i]
}
const METRICS: [&str; 9] = [
    "FPS",
    "CPU",
    "GPU",
    "GPU temp",
    "Thermal zone",
    "RAM",
    "VRAM",
    "Ping",
    "Frame time",
];
const UNITS: [&str; 9] = [" FPS", "%", "%", "°C", "°C", "%", "%", " ms", " ms"];
fn chart(ui: &mut Ui, th: &Theme, area: Rect, s: &Session, m: usize, c: Color) {
    let mut ceiling = 0.0f32;
    let mut floor = f32::MAX;
    let mut available = false;
    for v in s.points.iter().filter_map(|p| metric(p, m)) {
        ceiling = ceiling.max(v);
        floor = floor.min(v);
        available = true
    }
    if !available {
        ui.cv.text(
            if m == 0 {
                "No frame data · Check FPS access in Preferences"
            } else {
                "No readings for this session"
            },
            area,
            &th.text_dim(11.).middle().center().trim(),
        );
        return;
    }
    let peak = ceiling;
    let padding = ((ceiling - floor) * 0.12).max(ceiling * 0.05).max(1.);
    floor = (floor - padding).floor().max(0.);
    ceiling = (ceiling + padding).ceil();
    let hit = ui.drag_interact(id("game.plot"), area);
    let labels = rect(area.x, area.y, 32., area.h);
    let area = rect(area.x + 37., area.y, area.w - 37., area.h);
    ui.cv.text(
        &format!("{ceiling:.0}"),
        rect(labels.x, labels.y - 4., labels.w, 14.),
        &th.text_dim(10.).tabular().right(),
    );
    ui.cv.text(
        &format!("{floor:.0}"),
        rect(labels.x, labels.bottom() - 10., labels.w, 14.),
        &th.text_dim(10.).tabular().right(),
    );
    let x = |at: u64| area.x + area.w * (at as f32 / s.seconds.max(1) as f32).min(1.);
    let y = |v: f32| area.bottom() - area.h * ((v - floor) / (ceiling - floor)).clamp(0., 1.);
    for n in 0..=3 {
        let line = area.y + area.h * n as f32 / 3.;
        ui.cv.line(
            pt(area.x, line),
            pt(area.right(), line),
            th.dim.a(0.15),
            &Stroke::round(0.7),
        );
    }
    let mut last = None;
    let mut nearest = None;
    let mut dist = f32::MAX;
    for p in &s.points {
        let Some(v) = metric(p, m) else {
            last = None;
            continue;
        };
        let here = pt(x(p.at), y(v));
        if let Some(prev) = last {
            ui.cv.line(prev, here, c, &Stroke::round(1.8))
        } else {
            ui.cv.fill_ellipse(here, 1.6, 1.6, c)
        }
        if (ui.mouse().x - here.x).abs() < dist {
            nearest = Some((here, v, p.at));
            dist = (ui.mouse().x - here.x).abs();
        }
        last = Some(here);
    }
    if let Some(p) = last {
        ui.cv.fill_ellipse(p, 3., 3., c)
    }
    if !hit.hovered && !hit.held {
        ui.cv.text(
            &format!("Peak {peak:.0}{}", UNITS[m]),
            rect(labels.x + 225., area.y - 33., 61., 23.),
            &th.text_dim(10.5).middle().center().trim(),
        );
    }
    if hit.hovered || hit.held {
        if let Some((p, v, t)) = nearest {
            ui.cv.line(
                pt(p.x, area.y),
                pt(p.x, area.bottom()),
                th.ink.a(0.5),
                &Stroke::round(1.),
            );
            ui.cv.fill_ellipse(p, 3.3, 3.3, th.ink);
            let b = rect(
                (p.x - 58.).clamp(area.x, area.right() - 116.),
                area.y,
                116.,
                20.,
            );
            ui.cv.fill_rrect(b, 5., th.sheet.a(1.));
            ui.cv.text(
                &format!("{}:{:02}   ·   {v:.0}{}", t / 60, t % 60, UNITS[m]),
                b,
                &th.title(11.).middle().center(),
            );
        }
    }
}

impl GamingPage {
    pub(super) fn records(&self) -> Vec<&Session> {
        let mut list = Vec::new();
        for s in self
            .live
            .iter()
            .chain(self.report.iter())
            .chain(&self.sessions)
            .filter(|s| s.id == self.selected)
        {
            if !list.iter().any(|p: &&Session| p.ended == s.ended) {
                list.push(s)
            }
        }
        list.sort_by_key(|s| {
            std::cmp::Reverse(if self.live.as_ref().is_some_and(|v| std::ptr::eq(v, *s)) {
                u64::MAX
            } else {
                s.ended
            })
        });
        list
    }
    pub(super) fn details(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let db = self.db.clone();
        let th = cx.th;
        let fallback = || Game {
            id: self.selected.clone(),
            name: self
                .records()
                .first()
                .map(|s| s.name.clone())
                .unwrap_or_default(),
            ..Default::default()
        };
        let missing;
        let g = match db.games.iter().find(|g| g.id == self.selected) {
            Some(g) => g,
            None => {
                missing = fallback();
                &missing
            }
        };
        let at = |x, y, w, h| rect(r.x + x, r.y + y, w, h);
        let back = if matches!(self.view, View::Matches | View::Awards | View::Reset) {
            View::Recap
        } else if self.from_matches && self.view == View::Stats {
            View::Matches
        } else if self.from_sessions && self.view == View::Stats {
            View::Sessions
        } else if self.view == View::Details || g.launch.is_empty() {
            View::Library
        } else {
            View::Details
        };
        if icon(
            ui,
            th,
            at(0., 0., 26., 26.),
            "game.back",
            "\u{E72B}",
            "Back",
        ) {
            self.from_matches = false;
            self.view = back;
            return;
        }
        let title = match self.view {
            View::Recap => "Recap",
            View::Awards => "Achievements",
            View::Matches => "Matches",
            View::Reset => "Clear recap",
            View::Profile => "Profile",
            View::Stats => "Performance",
            _ => &g.store,
        };
        ui.cv.text(
            title,
            at(33., 0., 92., 26.),
            &th.text_dim(12.).medium().middle().trim(),
        );
        if self.view != View::Details {
            ui.cv.text(
                &g.name,
                at(128., 0., r.w - 128., 26.),
                &th.title(14.).middle().right().trim(),
            );
            if matches!(
                self.view,
                View::Recap | View::Matches | View::Awards | View::Reset
            ) {
                self.recap_view(ui, cx, r, g)
            } else if self.view == View::Profile {
                self.customize(ui, cx, r, g)
            } else {
                self.stats(ui, cx, r, g)
            }
            return;
        }
        if btn(
            ui,
            th,
            at(r.w - 159., 0., 90., 26.),
            "game.recap",
            "Recap   ›",
            Tone::Selected,
        ) {
            self.view = View::Recap
        }
        let pinned = db.pinned.contains(&g.id);
        if icon(
            ui,
            th,
            at(r.w - 61., 0., 26., 26.),
            "game.pin",
            if pinned { "\u{E735}" } else { "\u{E734}" },
            "Favorite",
        ) {
            self.toggle_pin(&g.id)
        }
        if g.store != "Manual"
            && icon(
                ui,
                th,
                at(r.w - 27., 0., 27., 26.),
                "game.info",
                "\u{E774}",
                "Get description and artwork from Steam",
            )
        {
            let game = g.clone();
            self.run("Checking Steam", move || {
                library::metadata(&game).map(Event::Info)
            });
        }
        let tint = self.art.tint(g, th);
        self.art
            .banner(ui, th, g, at(0., 31., r.w, 69.), self.wake.as_ref());
        self.art
            .icon(ui, g, at(12., 43., 45., 45.), tint, self.wake.as_ref());
        ui.cv.text(
            &g.name,
            at(68., 39., r.w - 162., 26.),
            &th.title(17.).middle().trim(),
        );
        let mut sub = if !g.byline.is_empty() && g.installed {
            g.byline.clone()
        } else if g.installed {
            "Installed".to_owned()
        } else {
            "In library".into()
        };
        if let Some(bytes) = library::size_bytes(g) {
            sub.push_str(&format!("    ·    {:.1} GB", bytes as f64 / 1e9))
        }
        ui.cv.text(
            &sub,
            at(68., 65., r.w - 160., 21.),
            &th.text_dim(11.).middle().trim(),
        );
        if btn(
            ui,
            th,
            at(r.w - 84., 49., 73., 32.),
            "game.play",
            if self.running(g) {
                "Resume"
            } else if g.installed {
                "▶  Play"
            } else {
                "Install"
            },
            Tone::Accent,
        ) {
            self.play(g)
        }
        let desc = at(4., 103., r.w - 8., 34.);
        let text = if g.store == "Manual" && g.description.is_empty() {
            "Manually added game"
        } else if g.description.is_empty() {
            "Get a description and artwork from Steam  ↗"
        } else {
            &g.description
        };
        let hit = ui.interact(id("games.desc"), desc);
        ui.cv.text(
            text,
            desc,
            &th.text_dim(11.5).wrap().max_lines(2).middle().trim(),
        );
        ui.tip(&hit, desc, text);
        if hit.clicked && g.store != "Manual" && g.description.is_empty() {
            let game = g.clone();
            self.run("Checking Steam", move || {
                library::metadata(&game).map(Event::Info)
            });
        }
        let records = self.records();
        let today = history::day(pixo_core::time::now_unix() as u64);
        let (mut total, mut daily, mut weekly) = self
            .totals
            .get(&g.id)
            .map(|play| {
                (
                    play.lifetime,
                    play.days.get(&today).copied().unwrap_or_default(),
                    play.days
                        .range(today - 6..=today)
                        .map(|(_, v)| v)
                        .sum::<u64>(),
                )
            })
            .unwrap_or_default();
        for rec in &records {
            if self.demo
                || self
                    .live
                    .as_ref()
                    .is_some_and(|live| std::ptr::eq(*rec, live))
                || !self
                    .sessions
                    .iter()
                    .any(|s| s.id == rec.id && s.ended == rec.ended)
            {
                total += rec.seconds;
                let d = history::day(rec.ended);
                if d == today {
                    daily += rec.seconds
                }
                if (today - 6..=today).contains(&d) {
                    weekly += rec.seconds
                }
            }
        }
        let avg = records.first().and_then(|s| s.fps);
        for (i, (label, txt)) in [
            ("Today", duration(daily)),
            ("7 days", duration(weekly)),
            ("Tracked", duration(total)),
            ("Last avg", value(avg, " FPS")),
        ]
        .iter()
        .enumerate()
        {
            let x = i as f32 * r.w / 4.;
            ui.cv.text(
                label,
                at(x, 141., r.w / 4., 14.),
                &th.text_dim(10.5).center().middle(),
            );
            ui.cv.text(
                txt,
                at(x, 155., r.w / 4., 20.),
                &th.title(13.).color(tint).middle().center(),
            );
        }
        if btn(
            ui,
            th,
            at(0., 183., r.w / 2. - 4., 29.),
            "game.history",
            "Performance  ›",
            Tone::Selected,
        ) {
            self.view = View::Stats
        }
        if btn(
            ui,
            th,
            at(r.w / 2. + 4., 183., r.w / 2. - 4., 29.),
            "game.profile",
            "Game profile  ›",
            Tone::Plain,
        ) {
            self.view = View::Profile
        }
    }

    fn stats(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect, g: &Game) {
        let th = cx.th;
        let at = |x, y, w, h| rect(r.x + x, r.y + y, w, h);
        let count = self.records().len();
        if count == 0 {
            ui.cv.text(
                if cx.settings.gaming_history {
                    "No sessions recorded yet"
                } else {
                    "History is off"
                },
                at(0., 66., r.w, 30.),
                &th.title(15.).middle().center(),
            );
            ui.cv.text(
                "Play with Pixo running to record your performance.",
                at(0., 98., r.w, 20.),
                &th.text_dim(11.5).middle().center(),
            );
            if btn(
                ui,
                th,
                at(r.w / 2. - 69., 136., 138., 29.),
                "game.enable",
                "History & reports",
                Tone::Plain,
            ) {
                self.view = View::Tracking
            }
            return;
        }
        self.session = self.session.min(count - 1);
        if count > 1 {
            if icon(
                ui,
                th,
                at(0., 29., 24., 25.),
                "game.older",
                "\u{E76B}",
                "Older session",
            ) {
                self.session = (self.session + 1) % count
            }
            if icon(
                ui,
                th,
                at(201., 29., 24., 25.),
                "game.newer",
                "\u{E76C}",
                "Newer session",
            ) {
                self.session = (self.session + count - 1) % count
            }
        }
        let b = at(r.w - 105., 29., 105., 25.);
        if btn(
            ui,
            th,
            b,
            "game.metric",
            &format!("{}   ▾", METRICS[self.metric]),
            Tone::Selected,
        ) {
            cx.menu.open(
                ui,
                id("game.metric"),
                b,
                METRICS
                    .iter()
                    .enumerate()
                    .map(|(i, label)| MenuItem::new(label).checked(i == self.metric))
                    .collect(),
            )
        }
        if let Some(i) = cx.menu.picked(id("game.metric")) {
            self.metric = i
        }
        let records = self.records();
        let s = records[self.session];
        let c = self.art.tint(g, th);
        let t = pixo_core::time::local_from_unix(s.ended as i64);
        let date = if self.live.as_ref().is_some_and(|p| std::ptr::eq(s, p)) {
            "Live".into()
        } else {
            format!("{:02}/{:02}  {:02}:{:02}", t.day, t.month, t.hour, t.minute)
        };
        ui.cv.text(
            &format!("{date}    ·    {}", duration(s.seconds)),
            at(26., 29., 174., 25.),
            &th.text(11.5).middle().center(),
        );
        chart(ui, th, at(4., 62., r.w - 8., 66.), s, self.metric, c);
        for (i, (label, num)) in [
            ("Avg FPS", value(s.fps, "")),
            ("1% low", value(s.low, "")),
            (
                "Stutters",
                s.stutters.map(|v| v.to_string()).unwrap_or("—".into()),
            ),
            ("GPU peak", value(s.gpu_temp, "°")),
        ]
        .iter()
        .enumerate()
        {
            let x = i as f32 * r.w / 4.;
            ui.cv.text(
                num,
                at(x, 135., r.w / 4., 22.),
                &th.title(16.).middle().center().color(c),
            );
            ui.cv.text(
                label,
                at(x, 157., r.w / 4., 16.),
                &th.text_dim(11.).middle().center(),
            );
        }
        let change = records
            .get(self.session + 1)
            .and_then(|p| Some(s.fps? - p.fps?));
        let summary = if let Some(line) = &s.score {
            format!(
                "{} kills   ·   {} deaths   ·   {} assists",
                line.kills, line.deaths, line.assists
            )
        } else if let Some(v) = change {
            format!("{v:+.0} FPS vs previous session")
        } else {
            format!(
                "{}   ·   {} CPU   ·   {} GPU",
                duration(s.seconds),
                value(s.cpu, "%"),
                value(s.gpu, "%")
            )
        };
        ui.cv.text(
            &summary,
            at(4., 182., r.w - 126., 28.),
            &th.text_dim(11.).middle().trim(),
        );
        if btn(
            ui,
            th,
            at(r.w - 114., 182., 114., 28.),
            "game.prefs",
            "FPS settings",
            Tone::Plain,
        ) {
            cx.cmds.push(Cmd::OpenPrefs("fps".into()))
        }
    }
}
