//! City-local timetable. ISO times carry their own offsets, independent of PC time.
use super::{
    data::{self, Place},
    task,
};
use pixo_core::{
    loc::t,
    store,
    time::{iso_utc, now_unix, parse_iso},
    Wake,
};
use pixo_kit::{capsule, circle_button, field, row_button, sys, Cmd, Cx, Page, Tone};
use pixo_ui::{id, mix, pt, rect, stop, Color, Paint, Point, Rect, Stroke, Ui};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::mpsc::{self, Receiver, Sender};

const LABELS: [&str; 6] = ["Fajr", "Sunrise", "Dhuhr", "Asr", "Maghrib", "Isha"];
const METHODS: [(&str, u8); 7] = [
    ("Auto", 0),
    ("Morocco", 21),
    ("World League", 3),
    ("Umm al-Qura", 4),
    ("North America", 2),
    ("Egypt", 5),
    ("Karachi", 1),
];
const FILE: &str = "salat.json";
#[derive(Clone, Serialize, Deserialize, Default)]
struct Saved {
    place: Option<Place>,
    method: usize,
    hanafi: bool,
    days: Vec<Day>,
}
#[derive(Clone, Serialize, Deserialize, Default)]
struct Day {
    date: String,
    method: String,
    start: i64,
    at: [i64; 6],
    clock: [String; 6],
}
fn parse_day(v: &Value) -> Option<Day> {
    let mut day = Day {
        date: v["date"]["readable"].as_str()?.into(),
        method: v["meta"]["method"]["name"].as_str()?.into(),
        ..Default::default()
    };
    for (i, key) in LABELS.iter().enumerate() {
        let s = v["timings"][*key].as_str()?;
        if !s.is_ascii() || !matches!(s.as_bytes().get(19), Some(b'+' | b'-' | b'Z')) {
            return None;
        }
        day.at[i] = parse_iso(s)?;
        day.clock[i] = s.get(11..16)?.into();
        if i == 0 {
            day.start = parse_iso(&format!("{}T00:00:00{}", &s[..10], &s[19..]))?;
        }
    }
    day.at
        .windows(2)
        .all(|pair| pair[0] < pair[1])
        .then_some(day)
}
fn month(state: &Saved, when: i64) -> Option<Vec<Day>> {
    let p = state.place.as_ref()?;
    let date = iso_utc(when);
    let method = METHODS.get(state.method)?.1;
    let extra = if method == 0 {
        String::new()
    } else {
        format!("&method={method}")
    };
    let value=data::read(&format!("https://api.aladhan.com/v1/calendar/{}/{}?latitude={:.4}&longitude={:.4}&iso8601=true&school={}{}",&date[..4],&date[5..7],p.lat,p.lon,state.hanafi as u8,extra))?;
    let days = value["data"]
        .as_array()?
        .iter()
        .filter_map(parse_day)
        .collect::<Vec<_>>();
    (!days.is_empty()).then_some(days)
}
fn today(days: &[Day], now: i64) -> Option<usize> {
    let i = days.partition_point(|d| d.start <= now).checked_sub(1)?;
    (now - days[i].start < 86400
        || (now - days[i].start < 90000
            && days
                .get(i + 1)
                .is_some_and(|d| d.start - days[i].start == 90000)))
    .then_some(i)
}
fn next(days: &[Day], i: usize, now: i64) -> Option<(usize, usize)> {
    let day = days.get(i)?;
    if let Some(j) = (0..6).find(|&j| j != 1 && day.at[j] > now) {
        return Some((i, j));
    }
    let tomorrow = days.get(i + 1)?;
    ((82800..=90000).contains(&(tomorrow.start - day.start))).then_some((i + 1, 0))
}
// Fajr can be several hours after an overnight clock change. Midnight still
// follows yesterday's offset, e.g. Morocco at the start and end of Ramadan.
// Walk backwards so the previous day's original offset is still available.
fn adjust_midnights(days: &mut [Day]) {
    for i in (1..days.len()).rev() {
        let delta = days[i].start - days[i - 1].start;
        if (82_800..=90_000).contains(&delta) {
            days[i].start = days[i - 1].start + 86_400;
        }
    }
}
fn fetch(state: Saved, now: i64) -> Option<Vec<Day>> {
    let mut days = month(&state, now)?;
    for when in [now - 86400, now + 2 * 86400] {
        if iso_utc(now)[..7] != iso_utc(when)[..7] {
            if let Some(extra) = month(&state, when) {
                days.extend(extra);
            }
        }
    }
    days.sort_by_key(|d| d.start);
    adjust_midnights(&mut days);
    today(&days, now)?;
    Some(days)
}
fn locate() -> Option<Place> {
    use windows::{
        Devices::Geolocation::Geolocator,
        Foundation::TimeSpan,
        Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
    };
    // Only on an explicit click. Respect Windows permissions. Round to roughly 1 km.
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED).ok()?;
    }
    let place = (|| {
        let p = Geolocator::new()
            .ok()?
            .GetGeopositionAsyncWithAgeAndTimeout(
                TimeSpan {
                    Duration: 3_000_000_000,
                },
                TimeSpan {
                    Duration: 120_000_000,
                },
            )
            .ok()?
            .get()
            .ok()?
            .Coordinate()
            .ok()?
            .Point()
            .ok()?
            .Position()
            .ok()?;
        Some(Place {
            name: t("My location"),
            lat: (p.Latitude * 100.).round() / 100.,
            lon: (p.Longitude * 100.).round() / 100.,
            ..Default::default()
        })
    })();
    unsafe {
        RoUninitialize();
    }
    place
}
pub struct SalatPage {
    wake: Wake,
    state: Saved,
    load: Option<Receiver<Saved>>,
    save: Option<Sender<Saved>>,
    loaded: bool,
    fetch: Option<Receiver<Option<Vec<Day>>>>,
    search: Option<Receiver<Option<Vec<Place>>>>,
    query: String,
    found: Vec<Place>,
    finding: bool,
    locating: bool,
    setup: bool,
    note: &'static str,
    failed: bool,
    sample: Option<i64>,
    release: bool,
}
impl SalatPage {
    pub fn new(wake: Wake) -> Self {
        Self {
            wake,
            state: Saved::default(),
            load: None,
            save: None,
            loaded: false,
            fetch: None,
            search: None,
            query: String::new(),
            found: vec![],
            finding: false,
            locating: false,
            setup: false,
            note: "",
            failed: false,
            sample: None,
            release: false,
        }
    }
    pub fn sample() -> Self {
        let mut s = Self::new(pixo_core::no_wake());
        s.loaded = true;
        s.state.place = Some(Place {
            name: "Casablanca".into(),
            ..Default::default()
        });
        let start = parse_iso("2026-12-01T00:00:00Z").unwrap();
        let minutes = [344, 437, 745, 904, 1047, 1125];
        s.state.days.push(Day {
            start,
            date: "01 Dec 2026".into(),
            method: "Morocco".into(),
            at: minutes.map(|m| start + m * 60),
            clock: minutes.map(|m| format!("{:02}:{:02}", m / 60, m % 60)),
        });
        s.sample = Some(start + 16 * 3600 + 900);
        s
    }
    fn save(&mut self) {
        if self.sample.is_some() {
            return;
        }
        let tx = self.save.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel::<Saved>();
            std::thread::spawn(move || {
                while let Ok(state) = rx.recv() {
                    store::save(FILE, &state);
                }
            });
            tx
        });
        let _ = tx.send(self.state.clone());
    }
    fn refresh(&mut self) {
        if self.sample.is_some() || self.fetch.is_some() || self.state.place.is_none() {
            return;
        }
        self.failed = false;
        let state = self.state.clone();
        self.fetch = Some(task(self.wake.clone(), move || fetch(state, now_unix())));
    }
    fn change(&mut self) {
        self.state.days.clear();
        self.fetch = None;
        self.save();
        self.refresh();
    }
    fn receive(&mut self, now: i64) {
        if let Some(mut s) = self.load.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.load = None;
            if s.method >= METHODS.len() {
                s.method = 0;
                s.days.clear();
            }
            self.loaded = true;
            self.state = s;
        }
        if let Some(days) = self.fetch.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.fetch = None;
            self.failed = days.is_none();
            if let Some(days) = days {
                self.failed = today(&days, now).is_none_or(|i| days.get(i + 1).is_none());
                self.state.days = days;
                self.save();
            }
        }
        if !self.failed
            && today(&self.state.days, now).is_none_or(|i| self.state.days.get(i + 1).is_none())
        {
            self.refresh();
        }
        if let Some(result) = self.search.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.search = None;
            self.note = match &result {
                None if self.locating => "Location unavailable · type your city instead",
                None => "No connection · try again",
                Some(v) if v.is_empty() => "No place found by that name",
                _ => "",
            };
            self.found = result.unwrap_or_default();
            self.locating = false;
        }
    }
    fn close_find(&mut self, ui: &mut Ui, cx: &mut Cx) {
        self.finding = false;
        self.search = None;
        self.found.clear();
        self.query.clear();
        self.note = "";
        ui.set_focus(0);
        cx.cmds.push(Cmd::WantKeyboard(false));
    }
    fn find(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let x = r.x + 20.;
        let y = r.y + 4.;
        ui.cv.text(
            &t("Choose your city"),
            rect(x, y, 216., 24.),
            &th.title(16.).middle(),
        );
        if capsule(
            ui,
            th,
            id("sal.loc"),
            rect(x + 226., y, 138., 24.),
            &t("Use Windows location"),
            Tone::Plain,
        )
        .clicked
        {
            self.found.clear();
            self.locating = true;
            self.search = Some(task(self.wake.clone(), || locate().map(|p| vec![p])));
        }
        if self.state.place.is_some()
            && (circle_button(
                ui,
                th,
                id("sal.exit"),
                rect(x + 370., y, 26., 24.),
                "\u{E711}",
                11.,
            )
            .clicked
                || ui.take_key(27, false, false))
        {
            self.close_find(ui, cx);
            return;
        }
        ui.cv.text(
            &t("City search via Open-Meteo · selected coordinates sent to AlAdhan"),
            rect(x, y + 25., 400., 19.),
            &th.text_dim(11.).middle().trim(),
        );
        let ed = field(
            ui,
            th,
            id("sal.city"),
            rect(x, y + 47., 310., 29.),
            &mut self.query,
            &t("Type a city"),
        );
        if ed.gained_focus {
            cx.cmds.push(Cmd::WantKeyboard(true));
        }
        if ed.changed {
            self.search = None;
            self.found.clear();
            self.note = "";
        }
        let go = capsule(
            ui,
            th,
            id("sal.go"),
            rect(x + 317., y + 47., 83., 29.),
            &t("Search"),
            Tone::Accent,
        );
        if go.clicked || ed.submitted {
            self.found.clear();
            self.locating = false;
            if self.query.trim().chars().count() < 2 {
                self.note = "Enter at least two letters";
                self.search = None;
            } else {
                let q = self.query.clone();
                self.search = Some(task(self.wake.clone(), move || data::search(&q)));
            }
        }
        if self.found.is_empty() {
            let msg = if self.search.is_some() {
                "Looking…"
            } else {
                self.note
            };
            ui.cv.text(
                &t(msg),
                rect(x, y + 84., 400., 24.),
                &th.text_dim(12.).middle(),
            );
        }
        for (i, p) in self.found.iter().enumerate() {
            let row = rect(x, y + 80. + i as f32 * 25., 400., 25.);
            let hit = row_button(ui, th, mix(id("sal.place"), i as u64), row);
            let area = if p.country.is_some() {
                [p.region.as_deref(), p.country.as_deref()]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(", ")
            } else {
                format!("{:.2}, {:.2}  ·  {}", p.lat, p.lon, t("Confirm"))
            };
            ui.cv.text(
                &p.name,
                rect(x + 5., row.y, 169., 25.),
                &th.title(12.).middle().trim(),
            );
            ui.cv.text(
                &area,
                rect(x + 177., row.y, 215., 25.),
                &th.text_dim(11.).middle().right().trim(),
            );
            if hit.clicked {
                self.state.place = Some(p.clone());
                self.close_find(ui, cx);
                self.change();
                break;
            }
        }
    }
    fn settings(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let x = r.x + 20.;
        let y = r.y + 6.;
        ui.cv.text(
            &t("Calculation method"),
            rect(x, y, 292., 26.),
            &th.title(16.).middle(),
        );
        if capsule(
            ui,
            th,
            id("sal.done"),
            rect(x + 326., y, 74., 25.),
            &t("Done"),
            Tone::Accent,
        )
        .clicked
            || ui.take_key(27, false, false)
        {
            self.setup = false;
            return;
        }
        for (i, (name, _)) in METHODS.iter().enumerate() {
            let b = rect(
                x + 202. * (i % 2) as f32,
                y + 34. + (i / 2) as f32 * 30.,
                196.,
                26.,
            );
            if capsule(
                ui,
                th,
                mix(id("sal.method"), i as u64),
                b,
                &t(name),
                if self.state.method == i {
                    Tone::Accent
                } else {
                    Tone::Plain
                },
            )
            .clicked
                && self.state.method != i
            {
                self.state.method = i;
                self.change();
            }
        }
        ui.cv
            .text("Asr", rect(x, y + 158., 80., 26.), &th.title(13.).middle());
        if let Some(idx) = pixo_kit::segment(
            ui,
            th,
            id("sal.asr"),
            rect(x + 90., y + 158., 310., 26.),
            &["Standard", "Hanafi"],
            self.state.hanafi as usize,
        ) {
            if self.state.hanafi != (idx == 1) {
                self.state.hanafi = idx == 1;
                self.change();
            }
        }
        ui.cv.text(
            &t("AlAdhan estimates · confirm local adjustments with your mosque"),
            rect(x, y + 185., 400., 20.),
            &th.text_dim(10.5).middle().trim(),
        );
    }
}
// Derive local time from the city's wall clock and the matching UTC instant.
// Midnight can have a different offset from dawn on a clock-change day.
fn wall_seconds(day: &Day, now: i64) -> i64 {
    let elapsed = now - day.start;
    let Some((h, m)) = day.clock[0].split_once(':') else {
        return elapsed;
    };
    let (Ok(hour), Ok(minute)) = (h.parse::<i64>(), m.parse::<i64>()) else {
        return elapsed;
    };
    let dawn = hour * 3600 + minute * 60;
    let delta = dawn - (day.at[0] - day.start);
    // Timetables supply event offsets, not transition instants. Morocco
    // changes at 03:00 on rollback, and 02:00 on spring forward.
    let transition = if delta < 0 && day.method.contains("Morocco") {
        3
    } else {
        2
    };
    if elapsed < transition * 3600 && now < day.at[0] {
        elapsed
    } else {
        elapsed + delta
    }
}

impl SalatPage {
    pub const CLOCKS: [(&'static str, &'static str); 4] = [
        ("mosque", "Mosque"),
        ("crescent", "Crescent"),
        ("mosaic", "Mosaic"),
        ("orbit", "Orbit"),
    ];

    /// Shared by the city timetable and the live Appearance thumbnails.
    pub fn draw_clock(
        ui: &mut Ui,
        center: Point,
        seconds: f64,
        ink: Color,
        accent: Color,
        style: &str,
    ) {
        if !matches!(style, "crescent" | "mosaic" | "orbit") {
            mosque(ui, center, seconds, ink, accent);
            dial_numbers(ui, center, ink, pixo_ui::rgb(0xffcf83).mix(accent, 0.25));
            return;
        }
        let gold = pixo_ui::rgb(0xffcf83).mix(accent, 0.18);
        let jade = pixo_ui::rgb(0x55e7cb).mix(accent, 0.17);
        let sky = pixo_ui::rgb(0x8bc6ff).mix(accent, 0.18);
        let at = |turn: f64, r: f32| {
            let (sin, cos) = (turn * std::f64::consts::TAU).sin_cos();
            pt(center.x + r * sin as f32, center.y - r * cos as f32)
        };
        let x = center.x;
        let y = center.y;
        let fine = Stroke::round(1.);
        let hour = seconds / 43200.;
        let minute = seconds / 3600.;
        let second = seconds / 60.;
        let glow = match style {
            "crescent" => sky,
            "mosaic" => jade,
            _ => accent,
        };
        ui.cv.fill_oval(
            rect(x - 80., y - 55., 160., 110.),
            Paint::glow(glow.a(0.21)),
        );
        dial_numbers(ui, center, ink, if style == "mosaic" { gold } else { glow });
        if style == "orbit" {
            // Each hand carries a satellite. Radius, weight and color all
            // distinguish the three even when they pass one another.
            for i in (0..12).filter(|i| i % 3 != 0) {
                ui.cv.fill_circle(
                    at(i as f64 / 12., 46.),
                    0.9,
                    ink.a(0.65),
                );
            }
            for (turn, radius, color, width) in [
                (second, 38., jade, 1.),
                (minute, 32., sky, 2.),
                (hour, 21., gold, 3.3),
            ] {
                ui.cv.stroke_circle(center, radius, color.a(0.22), &fine);
                ui.cv.arc(
                    center,
                    radius,
                    (turn.fract() * 360.) as f32 - 142.,
                    52.,
                    color.a(0.62),
                    &Stroke::round(1.6),
                );
                ui.cv
                    .line(center, at(turn, radius), color, &Stroke::round(width));
                ui.cv
                    .fill_circle(at(turn, radius), width * 0.7 + 1.9, color);
            }
            ui.cv.fill_circle(center, 3., ink);
            return;
        }
        if style == "crescent" {
            const MOON: &str =
                "M12 -38 C-28 -27 -23 21 16 25 C-13 40 -42 15 -37 -12 C-33 -32 -13 -45 12 -38 Z";
            const STAR: &str = "M0 -5 L1 -1 L5 0 L1 1 L0 5 L-1 1 L-5 0 L-1 -1 Z";
            ui.cv.fill_path(
                MOON,
                center,
                0.88,
                Paint::diagonal(&[stop(0., sky.a(0.78)), stop(1., sky.a(0.06))]),
            );
            for (dx, dy, k) in [
                (13., -19., 1.),
                (27., -6., 0.54),
                (9., -5., 0.33),
                (18., 21., 0.58),
            ] {
                ui.cv.fill_path(STAR, pt(x + dx, y + dy), k, gold.a(0.86));
            }
            for side in [-1., 1.] {
                for (dx, top, len) in [(59., -31., 31.), (71., -19., 42.), (81., -10., 17.)] {
                    let a = pt(x + side * dx, y + top);
                    let b = pt(a.x, a.y + len);
                    ui.cv.line(a, b, sky.a(0.21), &fine);
                    ui.cv.fill_path(STAR, b, 0.95, gold.a(0.74));
                }
            }
            for i in (0..12).filter(|i| i % 3 != 0) {
                let t = i as f64 / 12.;
                ui.cv
                    .fill_circle(at(t, 43.), 1.15, sky);
            }
        } else {
            // Eightfold interlace from two squares. The smaller rosettes
            // repeat the same geometry beyond the dial.
            const ROSE: &str = "M0 -40 L40 0 L0 40 L-40 0 Z M-28 -28 L28 -28 L28 28 L-28 28 Z";
            ui.cv
                .stroke_path(ROSE, center, 1., jade.a(0.51), &Stroke::round(1.35));
            ui.cv.stroke_path(ROSE, center, 0.77, gold.a(0.3), &fine);
            for side in [-1., 1.] {
                for (dx, dy, k) in [(68., 0., 0.35), (78., -19., 0.19), (78., 19., 0.19)] {
                    let p = pt(x + side * dx, y + dy);
                    ui.cv.stroke_path(ROSE, p, k, jade.a(0.49), &fine);
                    ui.cv.fill_circle(p, 2., gold.a(0.65));
                }
            }
            for i in (0..12).filter(|i| i % 3 != 0) {
                let turn = i as f64 / 12.;
                ui.cv.line(
                    at(turn, 41.),
                    at(turn, 46.),
                    jade,
                    &Stroke::round(2.),
                );
            }
        }
        ui.cv
            .line(at(hour, -4.), at(hour, 22.), ink, &Stroke::round(3.7));
        ui.cv
            .line(at(minute, -5.), at(minute, 36.), ink, &Stroke::round(2.));
        ui.cv.line(at(second, -9.), at(second, 38.), gold, &fine);
        ui.cv.fill_circle(at(second, 38.), 2., gold);
        ui.cv.fill_circle(center, 3.1, gold);
        ui.cv.fill_circle(center, 1.45, Color::BLACK);
    }
}

// Four anchors keep the dial legible without crowding the artwork. The
// numeral band sits between the moving hands and the prayer-progress arc.
fn dial_numbers(ui: &mut Ui, center: Point, ink: Color, tint: Color) {
    let style = pixo_ui::TextStyle::new(10., ink.mix(tint, 0.32))
        .tabular().semibold().middle().center();
    for (label, dx, dy) in [("12", 0., -45.), ("3", 46., 0.), ("6", 0., 45.), ("9", -46., 0.)] {
        ui.cv.text(label, rect(center.x + dx - 9., center.y + dy - 7., 18., 14.), &style);
    }
}

fn mosque(ui: &mut Ui, center: Point, seconds: f64, ink: Color, accent: Color) {
    let gold = pixo_ui::rgb(0xFFCF83).mix(accent, 0.25);
    let at = |turn: f64, r: f32| {
        let (sin, cos) = (turn * std::f64::consts::TAU).sin_cos();
        pt(center.x + r * sin as f32, center.y - r * cos as f32)
    };
    let x = center.x;
    let y = center.y;
    ui.cv.fill_oval(
        rect(x - 92., y - 55., 184., 114.),
        Paint::glow(accent.a(0.15)),
    );
    // Layer a pair of distant minarets behind the illuminated central dome.
    let veil = |c: Color, a: f32| {
        Paint::linear(
            pt(0.5, 0.),
            pt(0.5, 1.),
            &[
                stop(0., c.a(a)),
                stop(0.8, c.a(a * 0.63)),
                stop(1., c.a(0.)),
            ],
        )
    };
    const TOWER: &str = "M0 0 L4 -4 L4 -41 L2 -44 L2 -46 L5 -46 L5 -55 L3 -58 L6 -58 L8 -70 L10 -58 L13 -58 L11 -55 L11 -46 L14 -46 L14 -44 L12 -41 L12 -4 L16 0 Z";
    for side in [-1., 1.] {
        ui.cv.fill_path(
            TOWER,
            pt(x + side * 69. - 8., y + 48.),
            1.,
            veil(accent, 0.43),
        );
        ui.cv.fill_path(
            TOWER,
            pt(x + side * 56. - 6., y + 48.),
            0.75,
            veil(gold, 0.25),
        );
        ui.cv
            .fill_circle(pt(x + side * 69., y - 24.), 1.3, gold.a(0.8));
    }
    const DOME: &str = "M0 47 L0 30 L5 30 C2 21 14 19 15 14 C17 20 27 21 25 30 L29 30 L29 23 C21 8 45 6 48 -5 C51 6 75 8 67 23 L67 30 L71 30 C69 21 79 20 81 14 C82 19 94 21 91 30 L96 30 L96 47 Z";
    ui.cv.fill_path(DOME, pt(x - 48., y), 1., veil(gold, 0.56));
    for i in -2..=2 {
        ui.cv.fill_rrect(
            rect(x + i as f32 * 7. - 1.6, y + 26., 3.2, 7.),
            1.6,
            gold.a(0.53),
        );
    }
    let fine = Stroke::round(1.);
    ui.cv.stroke_circle(center, 50., ink.a(0.13), &fine);
    for i in 0..60 {
        // Leave a gap on either side of each cardinal numeral.
        if matches!(i % 15, 0 | 1 | 14) {
            continue;
        }
        let turn = i as f64 / 60.;
        if i % 5 == 0 {
            ui.cv.line(
                at(turn, 42.),
                at(turn, 46.),
                gold.a(0.94),
                &Stroke::round(1.7),
            );
        } else {
            ui.cv.fill_circle(at(turn, 45.), 0.65, ink.a(0.48));
        }
    }
    let hour = seconds / 43200.;
    let minute = seconds / 3600.;
    let second = seconds / 60.;
    ui.cv
        .line(at(hour, -3.), at(hour, 23.), ink, &Stroke::round(3.4));
    ui.cv
        .line(at(minute, -4.), at(minute, 36.), ink, &Stroke::round(2.1));
    ui.cv.line(at(second, -9.), at(second, 38.), gold, &fine);
    ui.cv.fill_circle(at(second, 38.), 1.7, gold);
    ui.cv.fill_circle(center, 3., gold);
    ui.cv.fill_circle(center, 1.25, Color::BLACK.a(0.8));
}

impl Page for SalatPage {
    fn shown(&mut self, _: &mut Cx) {
        if !self.loaded && self.load.is_none() {
            self.load = Some(task(self.wake.clone(), || {
                store::load(FILE).unwrap_or_default()
            }));
        }
    }
    fn hidden(&mut self) {
        self.release = true;
    }
    fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let instant = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let now = self.sample.unwrap_or(instant.as_secs() as i64);
        if std::mem::take(&mut self.release) && ui.st.focus == id("sal.city") {
            ui.set_focus(0);
            cx.cmds.push(Cmd::WantKeyboard(false));
        }
        if cx.current {
            self.receive(now);
        }
        let th = cx.th;
        if !self.loaded {
            ui.cv
                .text(&t("Loading…"), r, &th.text_dim(12.).middle().center());
            return;
        }
        if self.finding || self.state.place.is_none() {
            self.find(ui, cx, r);
            return;
        }
        if self.setup {
            self.settings(ui, cx, r);
            return;
        }
        let x = r.x + 19.;
        let y = r.y + 4.;
        let city = rect(x, y, 171., 26.);
        if row_button(ui, th, id("sal.change"), city).clicked {
            self.finding = true;
        }
        ui.cv.text(
            "\u{E707}",
            rect(x, y, 19., 26.),
            &th.icon(14.).color(th.label).middle().center(),
        );
        ui.cv.text(
            &self.state.place.as_ref().unwrap().name,
            rect(x + 23., y, 133., 26.),
            &th.title(14.).middle().trim(),
        );
        ui.cv.text(
            "\u{E70D}",
            rect(x + 156., y, 14., 26.),
            &th.icon(9.).middle().center(),
        );
        if circle_button(
            ui,
            th,
            id("sal.reload"),
            rect(x + 344., y, 26., 26.),
            "\u{E72C}",
            13.,
        )
        .clicked
        {
            self.refresh();
        }
        if circle_button(
            ui,
            th,
            id("sal.options"),
            rect(x + 375., y, 26., 26.),
            "\u{E713}",
            13.,
        )
        .clicked
        {
            self.setup = true;
        }
        let days = &self.state.days;
        let Some(i) = today(days, now) else {
            ui.cv.text(
                &t(if self.failed {
                    "No timetable available · refresh to retry"
                } else {
                    "Loading prayer times…"
                }),
                r,
                &th.text(13.).middle().center(),
            );
            return;
        };
        let day = &days[i];
        let upcoming = next(days, i, now);
        ui.wake_in((60 - now.rem_euclid(60)) as f64);
        ui.cv.text(
            &day.date,
            rect(x + 191., y, 146., 26.),
            &th.text_dim(12.).middle().trim(),
        );
        let card = rect(x, y + 140., 180., 46.);
        let accent = if th.label == th.ink {
            th.accent
        } else {
            th.label
        };
        let moving = !ui.st.reduce_motion && self.sample.is_none();
        let seconds = wall_seconds(day, now) as f64
            + if moving {
                instant.subsec_nanos() as f64 / 1e9
            } else {
                0.
            };
        Self::draw_clock(
            ui,
            pt(x + 88., y + 84.),
            seconds,
            th.ink,
            accent,
            &cx.settings.salat_clock,
        );
        if cx.current && self.sample.is_none() {
            ui.wake_in(if moving { 1. / 60. } else { 1. });
        }
        if let Some((n, j)) = upcoming {
            let mins = (days[n].at[j] - now + 59) / 60;
            let prev = if j == 0 {
                days.get(n.wrapping_sub(1))
                    .map(|d| d.at[5])
                    .unwrap_or(days[n].start)
            } else {
                days[n].at[if j == 2 { 0 } else { j - 1 }]
            };
            let fraction =
                ((now - prev) as f32 / (days[n].at[j] - prev).max(1) as f32).clamp(0., 1.);
            ui.cv.arc(
                pt(x + 88., y + 84.),
                52.,
                0.,
                360. * fraction,
                accent.a(0.9),
                &Stroke::round(2.),
            );
            // The prayer marker rides the existing time arc, independent of the hands.
            let marker = pixo_kit::motion::dial_point(pt(x + 88., y + 84.), 52., 360. * fraction);
            ui.cv.fill_circle(marker, 2.9, accent);
            ui.cv.fill_circle(marker, 1.35, th.top);
            ui.cv.text(
                &format!(
                    "{}  ·  {}",
                    t(if n == i { "Next prayer" } else { "Tomorrow" }),
                    days[n].clock[j]
                ),
                rect(x, y + 139., 176., 18.),
                &th.text_dim(11.).middle().center().trim(),
            );
            ui.cv.text(
                &t(LABELS[j]),
                rect(x, y + 156., 94., 28.),
                &th.title(17.).middle().right().trim(),
            );
            ui.cv.text(
                &format!("{}h {:02}m", mins / 60, mins % 60),
                rect(x + 102., y + 156., 80., 28.),
                &th.title(15.).middle().color(accent).trim(),
            );
        } else {
            ui.cv.text(
                &t("Refresh for tomorrow"),
                card,
                &th.text_dim(12.).center().middle(),
            );
        }
        let foot = if self.failed {
            t("Offline · saved times")
        } else if self.fetch.is_some() {
            t("Updating…")
        } else {
            format!("AlAdhan · {}", day.method)
        };
        ui.cv.text(
            &foot,
            rect(x + 2., y + 185., 170., 22.),
            &th.text_dim(10.5).middle().center().trim(),
        );
        for (j, name) in LABELS.iter().enumerate() {
            let row = rect(x + 185., y + 32. + j as f32 * 29., 216., 28.);
            let lit = upcoming == Some((i, j));
            if lit {
                ui.cv.fill_oval(row, Paint::glow(accent.a(0.24)));
                ui.cv.fill_circle(pt(row.x + 1., row.cy()), 2., accent);
                pixo_kit::signal_marks(ui, th, row, 0.68);
            }
            let color = if lit {
                accent
            } else if now >= day.at[j] {
                th.dim
            } else {
                th.ink
            };
            let (glyph, c) = match j {
                0 | 5 => ("\u{E708}", sys::INDIGO),
                1 | 4 => ("\u{E706}", sys::ORANGE),
                _ => ("\u{E706}", sys::YELLOW),
            };
            ui.cv.text(
                glyph,
                rect(row.x + 6., row.y, 24., 28.),
                &th.icon(14.).center().middle().color(c),
            );
            ui.cv.text(
                &t(name),
                rect(row.x + 36., row.y, 102., 28.),
                &th.text(12.).medium().middle().color(color).trim(),
            );
            ui.cv.text(
                &day.clock[j],
                rect(row.x + 141., row.y, 64., 28.),
                &th.title(13.).middle().right().color(color),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn four_dials_render_with_prayer_progress_and_live_preview() {
        pixo_ui::win::init_com();
        let g = pixo_ui::Gfx::new(true).unwrap();
        let surface = g.offscreen(720, 240, 1.).unwrap();
        let mut input = pixo_ui::Input::default();
        let mut state = pixo_ui::UiState::default();
        let theme = pixo_kit::Theme::for_key("g6", 12);
        let mut cv = surface.begin(&g);
        cv.fill_rect(rect(0., 0., 720., 240.), &theme.body);
        let mut ui = Ui::begin(cv, &mut input, &mut state, 1.);
        for (i, (style, _)) in SalatPage::CLOCKS.into_iter().enumerate() {
            for (y, seconds) in [(60., 10800.), (180., 36522.5)] {
                let center = pt(i as f32 * 180. + 90., y);
                SalatPage::draw_clock(&mut ui, center, seconds, theme.ink, theme.accent, style);
                if y == 60. {
                    ui.cv.arc(center, 52., 0., 280., theme.ink, &Stroke::round(2.));
                }
            }
        }
        surface.end(&g, ui.end()).unwrap();
        if let Some(path) = std::env::var_os("PIXO_CLOCK_TEST_RENDER") {
            surface.save_png(&g, std::path::Path::new(&path)).unwrap();
        }
    }

    #[test]
    fn sunrise_is_a_marker_and_not_a_prayer() {
        let s = SalatPage::sample();
        let d = &s.state.days[0];
        assert_eq!(next(&s.state.days, 0, d.at[0] - 1), Some((0, 0)));
        assert_eq!(next(&s.state.days, 0, d.at[0]), Some((0, 2)));
        assert_eq!(next(&s.state.days, 0, d.at[5]), None);
        let mut tomorrow = d.clone();
        tomorrow.start += 86400;
        assert_eq!(next(&[d.clone(), tomorrow], 0, d.at[5]), Some((1, 0)));
    }
    #[test]
    fn morocco_ramadan_clock_changes() {
        for (dates, midnight, hours) in [
            (
                [
                    "2026-02-14T00:00:00+01:00",
                    "2026-02-15T00:00:00+00:00",
                    "2026-02-16T00:00:00+00:00",
                ],
                "2026-02-14T23:00:00Z",
                25,
            ),
            (
                [
                    "2026-03-21T00:00:00+00:00",
                    "2026-03-22T00:00:00+01:00",
                    "2026-03-23T00:00:00+01:00",
                ],
                "2026-03-22T00:00:00Z",
                23,
            ),
        ] {
            let mut days = dates.map(|s| Day {
                start: parse_iso(s).unwrap(),
                ..Default::default()
            });
            adjust_midnights(&mut days);
            let start = parse_iso(midnight).unwrap();
            assert_eq!(today(&days, start - 1), Some(0));
            assert_eq!(today(&days, start), Some(1));
            assert_eq!(today(&days, start + hours * 3600 - 1), Some(1));
            assert_eq!(today(&days, start + hours * 3600), Some(2));
        }
    }
    #[test]
    fn city_offset_and_untrusted_data() {
        let mut v = serde_json::json!({"date":{"readable":"05 Dec 2026"},"meta":{"method":{"name":"Test"}},"timings":{}});
        for (k, h) in LABELS.into_iter().zip([5, 7, 12, 15, 17, 19]) {
            v["timings"][k] = format!("2026-12-05T{h:02}:45:00+05:30").into();
        }
        let d = parse_day(&v).unwrap();
        assert_eq!(d.start, parse_iso("2026-12-04T18:30:00Z").unwrap());
        assert_eq!(d.at[0], parse_iso("2026-12-05T00:15:00Z").unwrap());
        assert_eq!(d.clock[0], "05:45");
        assert_eq!(today(&[d.clone()], d.start - 1), None);
        assert_eq!(today(&[d.clone()], d.start + 86400), None);
        v["timings"]["Fajr"] = "2026-12-05T09:45:00+05:30".into();
        assert!(parse_day(&v).is_none());
        v["timings"]["Fajr"] = "2026-12-05T05:45:00".into();
        assert!(parse_day(&v).is_none());
    }
    #[test]
    #[ignore = "public Casablanca calendar, no personal location"]
    fn salat_live_casablanca() {
        let s = Saved {
            place: Some(Place {
                name: "Casablanca".into(),
                lat: 33.59,
                lon: -7.62,
                ..Default::default()
            }),
            method: 1,
            ..Default::default()
        };
        let now = parse_iso("2026-12-31T23:00:00Z").unwrap();
        let days = fetch(s, now).expect("calendar request");
        let i = today(&days, now).unwrap();
        assert_eq!(days[i].method, "Morocco");
        assert_eq!(next(&days, i, now), Some((i + 1, 0)));
    }
}
