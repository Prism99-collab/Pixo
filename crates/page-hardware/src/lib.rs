//! The Hardware page: the PC as an instrument panel. A rail on the left picks a view (overview, CPU, GPU,
//! memory, drives, network, battery, apps, alerts, the in-game overlay); each view shows a few big readings, a
//! trace of the last five minutes and the quiet facts around them. Readings come from `pixo_hw::Monitor`, which the
//! page asks to sample fully only while it is in view. What this PC doesn't report is said so, never shown as 0.

mod alerts;
mod apps;
mod draw;
mod fmt;
mod layout;
mod icons;
mod overlay;
mod pistons;
mod sample;
mod views;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use pixo_core::loc::t;
use pixo_core::Wake;
use pixo_hw::strain::{StrainEvent, StrainLog};
use pixo_hw::{Chip, Level, Monitor, Snapshot};
use pixo_kit::theme::NEON_YELLOW;
use pixo_kit::{fill_shape, Cmd, Cx, Page, Theme};
use pixo_ui::{id, mix, rect, Cursor, Ease, Rect, Ui};

use draw::Series;

pub use sample::Sample;

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One "settings changed" per frame is enough, however many controls moved.
pub(crate) fn changed(cx: &mut Cx) {
    if !cx.cmds.contains(&Cmd::SettingsChanged) {
        cx.cmds.push(Cmd::SettingsChanged);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum View {
    Overview,
    Cpu,
    Gpu,
    Memory,
    Drives,
    Network,
    Battery,
    Apps,
    Alerts,
    Overlay,
}

impl View {
    /// The name on the rail (English: the key of its translation).
    fn name(self) -> &'static str {
        match self {
            View::Overview => "Overview",
            View::Cpu => "CPU",
            View::Gpu => "GPU",
            View::Memory => "Memory",
            View::Drives => "Drives",
            View::Network => "Network",
            View::Battery => "Battery",
            View::Apps => "Apps",
            View::Alerts => "Alerts",
            View::Overlay => "Overlay",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            View::Alerts => "Overload warnings: their limits and their log",
            View::Overlay => "What the FPS pill shows in games",
            _ => "",
        }
    }
}

/// The traces the page keeps while it is in view.
#[derive(Default)]
pub(crate) struct Hist {
    pub cpu: Series,
    pub mem: Series,
    /// The busiest card's load.
    pub gpu: Series,
    /// Each card's load and temperature, by its id.
    pub cards: HashMap<u64, (Series, Series)>,
    pub down: Series,
    pub up: Series,
    /// Watts in or out of the battery (unsigned).
    pub watts: Series,
    pub thermal: Series,
}

impl Hist {
    /// One reading more on every trace.
    fn push(&mut self, s: &pixo_hw::monitor::Trend) {
        let ms = s.ms;
        let update = |series: &mut Series, value: Option<f32>| {
            if let Some(v) = value { series.push_at(ms, v); } else { series.clear(); }
        };
        update(&mut self.cpu, s.cpu);
        update(&mut self.mem, s.ram);
        update(&mut self.thermal, s.thermal);
        update(&mut self.gpu, s.cards.iter().filter_map(|g| g.1).reduce(f32::max));
        self.cards.retain(|luid, _| s.cards.iter().any(|g| g.0 == *luid));
        for &(id, load, temp) in &s.cards {
            let (loads, temps) = self.cards.entry(id).or_default();
            update(loads, load);
            update(temps, temp);
        }
        if let Some((down, up)) = s.network {
            self.down.push_at(ms, down);
            self.up.push_at(ms, up);
        } else {
            self.down.clear();
            self.up.clear();
        }
        if let Some(v) = s.watts { self.watts.push_at(ms, v); } else { self.watts.clear(); }
    }

    /// Other instruments may be changing, but only a visible moving trace needs frames.
    fn moving(&self, view: View) -> bool {
        match view {
            View::Overview => !self.thermal.still() || !self.cpu.still() || !self.mem.still() || !self.gpu.still() || !self.down.still() || !self.up.still(),
            View::Cpu => !self.cpu.still(),
            View::Gpu => self.cards.values().any(|(load, temp)| !load.still() || !temp.still()),
            View::Memory => !self.mem.still(),
            View::Network => !self.down.still() || !self.up.still(),
            View::Battery => !self.watts.still(),
            _ => false,
        }
    }
}

/// Where the overload log comes from: the real one (shared with the shell, which adds to it), or samples.
pub(crate) enum LogSource {
    Real(Arc<Mutex<StrainLog>>),
    Sample(Vec<StrainEvent>),
}

pub struct HardwarePage {
    /// `None`: sample data (pictures, tests).
    monitor: Option<Arc<Monitor>>,
    wake: Wake,
    view: View,
    editing: bool,
    icons: icons::Icons,
    snap: Snapshot,
    chip: Chip,
    seen_seq: u64,
    /// When the last reading came (uptime ms); a long gap empties the traces.
    pushed_at: u64,
    /// When the newest reading started gliding in.
    glide_at: f64,
    hist: Hist,
    network_range: usize,
    /// A battery was seen once: its view stays on the rail even between readings.
    had_battery: bool,
    apps: apps::State,
    alerts: alerts::State,
    log: LogSource,
}

impl HardwarePage {
    /// `monitor`: the app's one sampler. `wake`: asks the notch for a frame (after an app was ended, an icon loaded).
    /// Opens the overload log from Pixo's data folder; the shell adds warnings to it through `strain_log`.
    pub fn new(monitor: Arc<Monitor>, wake: Wake) -> Self {
        Self::build(Some(monitor), wake, Snapshot::default(), Chip::default(), LogSource::Real(Arc::new(Mutex::new(StrainLog::open()))))
    }

    /// The page on made-up readings, for pictures: nothing is sampled, nothing is read from disk.
    pub fn sample(which: Sample) -> Self {
        let (snap, chip, events) = sample::make(which);
        let mut p = Self::build(None, pixo_core::no_wake(), snap, chip, LogSource::Sample(events));
        sample::fill(&mut p.hist, &p.snap);
        p.had_battery = p.snap.battery.is_some();
        p.apps.fresh(&p.snap.apps, &p.wake);
        p
    }

    fn build(monitor: Option<Arc<Monitor>>, wake: Wake, snap: Snapshot, chip: Chip, log: LogSource) -> Self {
        HardwarePage { monitor, wake, view: View::Overview, editing: false, icons: Default::default(), snap, chip, seen_seq: 0, pushed_at: 0, glide_at: -10.0, hist: Hist::default(), network_range: 2, had_battery: false, apps: apps::State::default(), alerts: alerts::State::default(), log }
    }

    /// The overload log the page shows. The shell's strain watch adds its warnings here. `None` on sample data.
    pub fn strain_log(&self) -> Option<Arc<Mutex<StrainLog>>> {
        match &self.log {
            LogSource::Real(l) => Some(l.clone()),
            LogSource::Sample(_) => None,
        }
    }

    /// Warnings in the log not yet looked at (the shell may show a dot for them).
    pub fn unseen(&self) -> usize {
        match &self.log {
            LogSource::Real(l) => lock(l).unseen(),
            LogSource::Sample(e) => e.iter().filter(|e| !e.seen).count(),
        }
    }

    pub fn view(&self) -> View {
        self.view
    }

    pub fn set_view(&mut self, v: View) {
        self.apps.armed = None;
        self.alerts.clear_armed = -10.;
        self.view = v;
        self.editing = false;
    }

    /// Opens the alerts view on its log (a warning in the closed notch was clicked). `event`: open that warning.
    pub fn open_log(&mut self, event: Option<usize>) {
        self.set_view(View::Alerts);
        self.alerts = alerts::State::default();
        self.alerts.tab = alerts::Tab::Log;
        self.alerts.open = event;
    }

    /// The alerts view on its limits.
    pub fn open_limits(&mut self) {
        self.set_view(View::Alerts);
        self.alerts = alerts::State::default();
    }

    /// Sorts the apps view (0 CPU, 1 GPU, 2 memory, 3 I/O).
    pub fn sort_apps(&mut self, by: usize) {
        self.apps.sort = by.min(3);
        self.apps.reorder();
    }

    /// Takes the sampler's newest reading, if there is one.
    fn refresh(&mut self, ui: &mut Ui) {
        let Some(m) = &self.monitor else { return };
        let Some(s) = m.snapshot_after(self.seen_seq) else { return };
        if self.chip.threads == 0 {
            if let Some(chip) = pixo_hw::hwinfo::cached_chip() {
                self.chip = chip.clone();
            }
        }
        let now = ui.st.time;
        let live = self.seen_seq != 0 && s.seq == self.seen_seq + 1
            && self.snap.level == Level::Full && s.level == Level::Full;
        m.trends(self.seen_seq, s.seq, |point| {
            if point.ms.saturating_sub(self.pushed_at) > draw::GAP_MS {
                self.hist = Hist::default(); // never bridge a sleep or suspended sampler
            }
            self.pushed_at = point.ms;
            self.hist.push(point);
        });
        self.seen_seq = s.seq;
        self.glide_at = if live && self.hist.moving(self.view) { now } else { -10.0 };
        self.had_battery |= s.battery.is_some();
        if s.apps_seq != self.snap.apps_seq {
            self.apps.fresh(&s.apps, &self.wake);
        }
        self.apps.ready = s.apps_ready;
        self.snap = s;
    }

    /// 1 → 0 while the newest reading slides into the traces.
    fn glide(&self, ui: &mut Ui) -> f32 {
        let t = ((ui.st.time - self.glide_at) / 0.4) as f32;
        if ui.st.reduce_motion || !(0.0..1.0).contains(&t) {
            return 0.0;
        }
        ui.animate();
        // Constant velocity across adjacent samples, without braking at each point.
        1.0 - t
    }

    fn rail(&mut self, ui: &mut Ui, th: &Theme, r: Rect, settings: &pixo_core::settings::Settings) {
        const ROW: f32 = 18.0;
        let views = self.ordered(settings);
        if !views.contains(&self.view) {
            self.view = View::Overview;
        }
        let rid = id("hw.rail");
        let mut at = views.iter().position(|v| *v == self.view).unwrap_or(0);
        if let Some(to) = pixo_kit::wheel_selection(ui, rid, r, views.len(), at) {
            self.go(ui, views[to]);
            at = to;
        }
        let y = ui.spring_with(mix(rid, 99), at as f32 * ROW, 0.26, 0.9);
        let lit = rect(r.x, r.y + y + 1.0, r.w, ROW - 2.0);
        if th.is_neon() {
            fill_shape(ui, th, lit, 8.0, th.surface(0.12));
            ui.cv.fill_rect(rect(lit.x, lit.y + 4.0, 2.0, lit.h - 8.0), NEON_YELLOW);
            pixo_kit::signal_marks(ui, th, lit, 0.9);
        } else {
            ui.cv.fill_rrect(lit, 4., th.accent.mix(th.ink, 0.22).a(0.23));
            ui.cv.stroke_rrect(lit, 4., th.accent.mix(th.ink, 0.3).a(0.48), 1.);
        }
        let unseen = self.unseen() > 0;
        for (i, v) in views.iter().enumerate() {
            let row = rect(r.x, r.y + i as f32 * ROW, r.w, ROW);
            let resp = ui.interact(mix(rid, i as u64), row);
            let on = *v == self.view;
            if !on {
                ui.cv.fill_rrect(row.inset_xy(0., 1.), 4., th.ink.a(if resp.hovered { 0.10 } else { 0. }));
                if resp.hovered { ui.cursor(Cursor::Hand); }
            }
            // A quiet baseline shows load even while looking at another instrument.
            let metric = match v {
                View::Cpu => self.snap.cpu.map(|n| (0, n)),
                View::Gpu => self.snap.gpu_load().map(|n| (1, n)),
                View::Memory if self.snap.memory.total > 0 => Some((2, self.snap.memory.percent())),
                _ => None,
            };
            if let Some((index, n)) = metric {
                let width = (row.w - 17.) * (n / 100.).clamp(0., 1.);
                let color = draw::severity(apps::metric(th, index), n, 75., 90.);
                let track = rect(row.x + 9., row.bottom() - 2., row.w - 17., 1.5);
                ui.cv.fill_rrect(track, 0.75, th.ink.a(0.10));
                if width > 0. {
                    ui.cv.fill_rrect(rect(track.x, track.y, width, track.h), 0.75, color);
                }
            }
            let mut st = th.text(11.0).middle().trim();
            st.color = if on && th.is_neon() { NEON_YELLOW } else if on || resp.hovered { th.ink } else { th.dim };
            if on {
                st = st.semibold();
            }
            let lift = if metric.is_some() { 1. } else { 0. };
            ui.cv.text(&t(v.name()), rect(row.x + 9.0, row.y - lift, row.w - 16.0, ROW), &st);
            if *v == View::Alerts && unseen {
                ui.cv.fill_circle(pixo_ui::pt(row.right() - 7.0, row.cy()), 2.5, th.c(pixo_kit::sys::RED));
            }
            ui.tip(&resp, row, &t(v.hint()));
            if settings.hardware_pins.iter().any(|key| key == v.name()) {
                ui.cv.fill_circle(pixo_ui::pt(row.x + 4., row.cy()), 1.8, th.accent);
            }
            if resp.clicked && (!on || self.editing) {
                self.go(ui, *v);
            }
        }
    }

    fn app_view(&self) -> pixo_hw::monitor::AppView {
        use pixo_hw::monitor::AppView;
        if self.editing {return AppView::Hidden;}
        match self.view {
            View::Overview => AppView::Overview,
            View::Apps => AppView::List,
            _ => AppView::Hidden,
        }
    }

    fn go(&mut self, ui: &mut Ui, v: View) {
        self.set_view(v);
        self.glide_at = -10.0;
        if let Some(m) = &self.monitor { m.set_app_view(self.app_view()); }
        self.apps.armed = None;
        ui.tween_restart(id("hw.view.in"), 0.0);
        pixo_sound::play("Tap");
    }
}

pub(crate) const CONTENT_W: f32 = 332.0;

/// Six fixed-height rows. Accumulate precision touchpad deltas like the rail
/// while keeping list scrolling silent and preserving any earlier control cue.
fn scroll_rows(ui: &mut Ui, key: &str, r: Rect, rows: usize, offset: usize) -> usize {
    let max = rows.saturating_sub(6);
    let current = offset.min(max);
    let cue = ui.st.control_cue;
    let next = pixo_kit::wheel_selection(ui, id(key), r, max + 1, current);
    ui.st.control_cue = cue;
    next.unwrap_or(current)
}

/// A view's first line: what the part is, and a quiet fact about it on the right.
pub(crate) fn head(ui: &mut Ui, th: &Theme, c: Rect, title: &str, facts: &str) {
    let w = ui.cv.text(title, rect(c.x, c.y, c.w * 0.62, 16.0), &th.title(12.5).middle().trim()).w;
    ui.cv.text(facts, rect(c.x + w + 10.0, c.y, c.w - w - 10.0, 16.0), &th.text_dim(10.5).right().middle().trim());
}

impl Page for HardwarePage {
    fn face_signal(&self) -> pixo_kit::page::FaceSignal {
        use pixo_kit::page::FaceSignal::*;
        let s = &self.snap;
        let gpu = s.gpus.iter().filter_map(|g| g.temp_c).reduce(f32::max);
        let system = s.thermal_zone.as_ref().map(|z| z.celsius);
        let load = s.cpu.into_iter().chain(s.gpu_load()).reduce(f32::max);
        if gpu >= Some(88.) || system >= Some(92.) || load >= Some(95.) || (s.memory.total > 0 && s.memory.percent() >= 95.) {
            Strained
        } else if gpu >= Some(78.) || system >= Some(80.) || load >= Some(80.) {
            Warm
        } else if load.is_some() || gpu.is_some() || system.is_some() {
            Comfortable
        } else { Quiet }
    }

    fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        self.refresh(ui);
        let th = cx.th;
        self.rail(ui, th, rect(r.x + 14.0, r.y + 6.0, 64.0, 180.0), cx.settings);
        self.gear(ui, th, rect(r.x + 14., r.y + 188.,64.,22.));
        ui.cv.fill_rect(rect(r.x + 84.0, r.y + 8.0, 1.0, 200.0), th.line);
        let c = rect(r.x + 92.0, r.y + 6.0, CONTENT_W, 204.0);
        if self.editing {
            self.layout_editor(ui,cx,c);
            return;
        }
        if cx.current && matches!(self.view,View::Apps|View::Overview) {
            let count=if self.view==View::Apps {6} else {1};
            self.icons.request(ui,self.apps.visible(count),&self.wake);
        }
        let a = ui.tween_from(id("hw.view.in"), 0.0, 1.0, 0.18, 0.0, Ease::OutCubic);
        ui.push_alpha(a);
        match self.view {
            View::Overview => self.overview(ui, cx, c),
            View::Cpu => self.cpu(ui, cx, c),
            View::Gpu => self.gpu(ui, cx, c),
            View::Memory => self.memory(ui, cx, c),
            View::Drives => self.drives(ui, cx, c),
            View::Network => self.network(ui, cx, c),
            View::Battery => self.battery(ui, cx, c),
            View::Apps => self.apps_view(ui, cx, c),
            View::Alerts => self.alerts_view(ui, cx, c),
            View::Overlay => self.overlay(ui, cx, c),
        }
        ui.pop();
    }

    fn open_section(&mut self, name: &str, _settings: &pixo_core::settings::Settings) {
        if name == "battery" {
            // The live power service can see the battery before the hardware sampler.
            self.had_battery = true;
            self.set_view(View::Battery);
            self.glide_at = -10.;
            self.apps.armed = None;
            if let Some(m) = &self.monitor { m.set_app_view(self.app_view()); }
        }
    }

    fn shown(&mut self, _cx: &mut Cx) {
        if let Some(m) = &self.monitor {
            m.set_app_view(self.app_view());
            m.set_level(Level::Full);
        }
        self.apps.armed = None;
        if self.view == View::Alerts && self.alerts.tab == alerts::Tab::Log {
            self.mark_seen();
        }
    }

    fn hidden(&mut self) {
        if let Some(m) = &self.monitor {
            m.set_level(Level::Light);
        }
        self.apps.armed = None;
        self.alerts.clear_armed = -10.0;
        self.icons = Default::default();
    }
}

#[test]
fn network_keeps_five_minutes_through_collapse_and_resets_on_adapter_change() {
    use pixo_hw::monitor::{Trend, CHART_MS};
    let (mut snap, _, _) = sample::make(Sample::Idle);
    let mut hist = Hist::default();
    hist.push(&Trend::from_snapshot(&snap, 0));
    snap.level = Level::Light;
    for ms in (2500..CHART_MS).step_by(2500) {
        snap.net.down_bps = if ms == 2500 { 8_000_000. } else { 500. };
        snap.net.up_bps = 75.;
        hist.push(&Trend::from_snapshot(&snap, ms));
    }
    snap.level = Level::Full;
    hist.push(&Trend::from_snapshot(&snap, CHART_MS));
    assert_eq!(hist.down.peak_in(CHART_MS), 8_000_000.);
    assert_eq!(hist.up.peak_in(CHART_MS), 320_000.);
    assert_eq!(hist.down.peak_in(60_000), 500.);
    snap.net.ready = false;
    hist.push(&Trend::from_snapshot(&snap, CHART_MS + 400));
    assert!(hist.down.is_empty() && hist.up.is_empty());
}

#[test]
fn navigation_cancels_destructive_confirmations() {
    let mut page = HardwarePage::sample(Sample::Busy);
    page.alerts.clear_armed = 12.;
    page.apps.armed = Some(("sample".into(), 12.));
    page.set_view(View::Network);
    assert!(page.apps.armed.is_none());
    assert!(page.alerts.clear_armed < -3.);
}

#[test]
fn battery_shortcut_works_before_first_sample_and_exits_layout() {
    let mut p = HardwarePage::sample(Sample::Busy);
    p.had_battery = false;
    p.editing = true;
    let settings = pixo_core::settings::Settings::default();
    p.open_section("battery", &settings);
    assert!(!p.editing && p.view == View::Battery);
    assert!(p.ordered(&settings).contains(&View::Battery));
}

#[test]
fn reopen_keeps_overlay_settings() {
    let mut p = HardwarePage::sample(Sample::Busy);
    p.set_view(View::Overlay);
    p.hidden();
    assert!(p.view == View::Overlay);
}

#[test]
fn missing_readings_end_the_trace() {
    let (mut snap, _, _) = sample::make(Sample::Busy);
    let mut hist = Hist::default();
    hist.push(&pixo_hw::monitor::Trend::from_snapshot(&snap, 400));
    assert!(!hist.cpu.is_empty() && !hist.gpu.is_empty() && !hist.mem.is_empty());
    snap.cpu = None;
    snap.memory.total = 0;
    snap.gpus[0].load = None;
    snap.gpus[0].temp_c = None;
    snap.thermal_zone = None;
    hist.push(&pixo_hw::monitor::Trend::from_snapshot(&snap, 800));
    assert!(hist.cpu.is_empty() && hist.mem.is_empty() && hist.gpu.is_empty() && hist.thermal.is_empty());
    assert!(hist.cards.values().all(|(l,t)| l.is_empty() && t.is_empty()));
}
