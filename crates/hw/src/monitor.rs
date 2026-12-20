//! The live numbers, sampled on one background thread and only while someone looks.
//!
//! - `Level::Off`: nothing runs, no thread exists.
//! - `Level::Light`: what the closed notch and the strain watch need. CPU and memory every 2.5 s; the graphics
//!   cards (load, memory, temperature) and the thermal zone every 5 s (`sensors_seq` ticks then).
//! - `Level::Full`: CPU and network every 400 ms, sensors every 1.2 s, battery every 3 s,
//!   processes every 5 s when needed, drives every 15 s.
//!
//! Two extras work at any level but Off: `watch_process` (a game or a full-screen app in front: its GPU share, and
//! the fast sensors once a second) and `track_apps` (the busiest apps even at Light, for the strain log).

use crate::battery::{Battery, BatteryReader};
use crate::cpu::{Cpu, CpuSource, Memory, ThermalZone};
use crate::gpu::{Gpu, GpuEngines, GpuReader};
use crate::hwinfo::Drive;
use crate::net::{Net, NetReader, Ping, Pinger};
use crate::procs::{App, Procs};
use pixo_core::Wake;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::Win32::System::Diagnostics::Debug::{SetThreadErrorMode, SEM_FAILCRITICALERRORS};
use windows::Win32::System::SystemInformation::GetTickCount64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Level {
    #[default]
    Off,
    Light,
    Full,
}

/// Everything read so far. A value that this PC doesn't report, or that the current level doesn't read, is `None`
/// or empty: show "–", never 0.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    /// The level this was sampled at (`Off`: the sampler has stopped and the rest is the last reading, getting old).
    pub level: Level,
    /// +1 at every reading.
    pub seq: u64,
    /// +1 each time the graphics cards and temperatures were read (every 5 s at Light): the strain watch's beat.
    pub sensors_seq: u64,
    /// 0–100, the figure Task Manager's Performance tab shows. `None` for the first fraction of a second.
    pub cpu: Option<f32>,
    pub cpu_source: CpuSource,
    /// Every logical processor, 0–100, in Windows' order. Full only.
    pub cores: Vec<f32>,
    /// The clock right now (Task Manager's "Speed"). Full only.
    pub cpu_mhz: Option<f32>,
    pub memory: Memory,
    /// Every real graphics card (no software renderer, no virtual display).
    pub gpus: Vec<Gpu>,
    /// The watched process's GPU load, 0–100 (see `Monitor::watch_process`).
    pub watched_gpu: Option<f32>,
    /// The hottest ACPI thermal zone, when it reads like a thermometer. Not "the CPU temperature": see `ThermalZone`.
    pub thermal_zone: Option<ThermalZone>,
    /// Hardware page or opt-in game latency.
    pub net: Net,
    /// Full only.
    pub ping: Ping,
    /// Full only. `None`: no battery (or not read).
    pub battery: Option<Battery>,
    /// The busiest apps (at most 30, unsorted). Full, or Light with `track_apps`.
    pub apps: Vec<App>,
    /// +1 each time `apps` was read.
    pub apps_seq: u64,
    /// Full only (kept afterwards: drives rarely change).
    pub drives: Vec<Drive>,
    /// Seconds since Windows started.
    pub uptime_s: u64,
}

impl Snapshot {
    /// Pick one card for the overview so its label, usage and temperature agree.
    /// Preserve the first card on ties to avoid flickering between idle adapters.
    pub fn busiest_gpu(&self) -> Option<&Gpu> {
        self.gpus.iter().reduce(|best, card| {
            if card.load > best.load { card } else { best }
        })
    }

    /// The PC's GPU load: its busiest card (a laptop's two cards are never added together). `None`: no card
    /// reports its load.
    pub fn gpu_load(&self) -> Option<f32> {
        self.busiest_gpu()?.load
    }

    /// The hottest card.
    pub fn gpu_temp(&self) -> Option<f32> {
        self.gpus.iter().filter_map(|g| g.temp_c).reduce(f32::max)
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
pub enum AppView {
    #[default]
    List,
    Overview,
    Hidden,
}

impl AppView {
    fn needs_processes(self) -> bool {
        // Overview has a dedicated app row, independent of installed sensors.
        matches!(self, Self::Overview | Self::List)
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Ctl {
    app_view: AppView,
    level: Level,
    watch: Option<u32>,
    game_ping: bool,
    apps: bool,
    running: bool,
}

/// A timestamped chart sample. Never retain process names, paths or full snapshots.
pub struct Trend {
    pub ms: u64,
    pub seq: u64,
    pub cpu: Option<f32>,
    pub ram: Option<f32>,
    pub cards: Vec<(u64, Option<f32>, Option<f32>)>,
    pub network: Option<(f32, f32)>,
    pub watts: Option<f32>,
}

impl Trend {
    pub fn from_snapshot(s: &Snapshot, ms: u64) -> Self {
        Self {
            ms, seq: s.seq, cpu: s.cpu,
            ram: (s.memory.total > 0).then(|| s.memory.percent()),
            cards: s.gpus.iter().map(|g| (g.luid, g.load, g.temp_c)).collect(),
            network: (s.level == Level::Full && s.net.adapter.is_some())
                .then_some((s.net.down_bps as f32, s.net.up_bps as f32)),
            watts: s.battery.as_ref().and_then(|b| b.rate_w).map(f32::abs),
        }
    }
}

struct Shared {
    history: Mutex<VecDeque<Trend>>,
    ctl: Mutex<Ctl>,
    changed: Condvar,
    snapshot: Mutex<Snapshot>,
    wake: Wake,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Monitor {
    shared: Arc<Shared>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Monitor {
    /// Nothing runs until `set_level`. `wake` is called after every reading, from the sampler thread.
    pub fn new(wake: Wake) -> Self {
        Monitor { shared: Arc::new(Shared { history: Mutex::default(), ctl: Mutex::new(Ctl::default()), changed: Condvar::new(), snapshot: Mutex::new(Snapshot::default()), wake }), thread: Mutex::new(None) }
    }

    /// Avoid cloning app paths, names and GPU records on each animation frame.
    pub fn snapshot_after(&self, seq: u64) -> Option<Snapshot> {
        let latest = lock(&self.shared.snapshot);
        (latest.seq != seq).then(|| latest.clone())
    }

    /// Replay only readings missed by a hidden page, through its current snapshot.
    pub fn trends(&self, after: u64, through: u64, mut visit: impl FnMut(&Trend)) {
        let history = lock(&self.shared.history);
        let first = history.partition_point(|v| v.seq <= after);
        for point in history.range(first..).take_while(|v| v.seq <= through) {
            visit(point);
        }
    }

    pub fn cpu(&self) -> Option<f32> {
        let latest = lock(&self.shared.snapshot);
        latest.cpu.filter(|_| latest.level != Level::Off)
    }

    pub fn level(&self) -> Level {
        lock(&self.shared.ctl).level
    }

    /// Select the process information needed by the current hardware subpage.
    /// A strain warning independently requests its own live process sample.
    pub fn set_app_view(&self, view: AppView) {
        self.change(|c| c.app_view = view);
    }

    pub fn set_level(&self, level: Level) {
        self.change(|c| c.level = level);
    }

    /// A process to watch (a game, or a full-screen app that might be one): `Snapshot::watched_gpu` is its GPU
    /// load, and CPU, GPU and temperatures are read once a second even at Light. `None`: back to normal.
    pub fn watch_process(&self, pid: Option<u32>) {
        self.watch_game(pid, false);
    }

    pub fn watch_game(&self, pid: Option<u32>, ping: bool) {
        self.change(|c| {
            c.watch = pid.filter(|&p| p != 0);
            c.game_ping = ping && c.watch.is_some();
        });
    }

    /// Read the busiest apps at Light too (every 5 s): on while a strain line is crossed, so a warning can say who.
    pub fn track_apps(&self, on: bool) {
        self.change(|c| c.apps = on);
    }

    /// The latest reading (a copy: cheap, never waits for a reading in progress).
    pub fn snapshot(&self) -> Snapshot {
        lock(&self.shared.snapshot).clone()
    }

    fn change(&self, f: impl FnOnce(&mut Ctl)) {
        let mut thread = lock(&self.thread);
        let mut ctl = lock(&self.shared.ctl);
        let before = *ctl;
        f(&mut ctl);
        if *ctl == before {
            return;
        }
        if ctl.level != Level::Off && !ctl.running {
            // (a sampler told to stop has let go of everything by the time `running` is false: joining can't wait)
            if let Some(old) = thread.take() {
                let _ = old.join();
            }
            let shared = self.shared.clone();
            match std::thread::Builder::new().name("pixo-hw".into()).spawn(move || run(&shared)) {
                Ok(t) => (*thread, ctl.running) = (Some(t), true),
                Err(e) => pixo_core::log!("hw: the sampler couldn't start ({e})"),
            }
        }
        drop(ctl);
        self.shared.changed.notify_all();
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.set_level(Level::Off);
        if let Some(t) = lock(&self.thread).take() {
            let _ = t.join();
        }
    }
}

fn run(shared: &Shared) {
    // a card reader with no card in it must never put up a "no disk" dialog
    unsafe { _ = SetThreadErrorMode(SEM_FAILCRITICALERRORS, None) };
    let mut sampler = Sampler::new();
    // (the counts go on from where the last sampler stopped: a reader waiting for "newer than 41" isn't fooled)
    let last = lock(&shared.snapshot).clone();
    sampler.snap = Snapshot { seq: last.seq, sensors_seq: last.sensors_seq, apps_seq: last.apps_seq, ..Default::default() };
    loop {
        let ctl = {
            let mut c = lock(&shared.ctl);
            if c.level == Level::Off {
                c.running = false;
                lock(&shared.snapshot).level = Level::Off;
                return; // (everything the sampler held is closed as it goes)
            }
            *c
        };
        // never two readings a blink apart (a level change wakes the thread early): the rates need some time to measure
        if let Some(short) = Duration::from_millis(250).checked_sub(sampler.at.elapsed()) {
            std::thread::sleep(short);
        }
        let period = sampler.sample(&ctl);
        let ms = pixo_core::time::tick_ms();
        let point = Trend::from_snapshot(&sampler.snap, ms);
        {
            let mut history = lock(&shared.history);
            // Leave a left-edge point for clipping the first segment to one minute.
            while history.len() >= 256 || history.front().is_some_and(|p| ms.saturating_sub(p.ms) > 76_000) {
                history.pop_front();
            }
            history.push_back(point);
        }
        *lock(&shared.snapshot) = sampler.snap.clone();
        (shared.wake)();
        // Include time spent sampling in the period so expensive GPU queries
        // don't stretch a one-minute graph. Always allow the worker to sleep.
        let remaining = period.saturating_sub(sampler.at.elapsed()).max(Duration::from_millis(50));
        let _ = shared.changed.wait_timeout_while(lock(&shared.ctl), remaining, |c| *c == ctl);
    }
}

fn due(last: &mut Option<Instant>, every_ms: u64) -> bool {
    let now = Instant::now();
    // (50 ms of slack: a reading that comes a hair early still counts)
    let yes = last.is_none_or(|t| now.duration_since(t).as_millis() as u64 + 50 >= every_ms);
    if yes {
        *last = Some(now);
    }
    yes
}

struct Sampler {
    started: Instant,
    at: Instant,
    readings: u64,
    cpu: Cpu,
    gpu: GpuReader,
    net: Option<NetReader>,
    pinger: Option<Pinger>,
    battery: BatteryReader,
    procs: Option<Procs>,
    engines: Option<GpuEngines>,
    by_pid: crate::gpu::ProcessEngines,
    by_card: HashMap<u64, f32>,
    watched: Option<u32>,
    sensors_at: Option<Instant>,
    apps_at: Option<Instant>,
    battery_at: Option<Instant>,
    drives_at: Option<Instant>,
    snap: Snapshot,
}

impl Sampler {
    fn new() -> Self {
        let now = Instant::now();
        Sampler {
            started: now,
            at: now.checked_sub(Duration::from_secs(1)).unwrap_or(now),
            readings: 0,
            cpu: Cpu::new(),
            gpu: GpuReader::new(),
            net: None,
            pinger: None,
            battery: BatteryReader::new(),
            procs: None,
            engines: None,
            by_pid: HashMap::new(),
            by_card: HashMap::new(),
            watched: None,
            sensors_at: None,
            apps_at: None,
            battery_at: None,
            drives_at: None,
            snap: Snapshot::default(),
        }
    }

    /// One reading into `self.snap`. Returns how long to sleep before the next.
    fn sample(&mut self, ctl: &Ctl) -> Duration {
        let full = ctl.level == Level::Full;
        let fast = full || ctl.watch.is_some();
        // (the second reading too: a card's load is measured between two)
        // Only increase the cadence while Hardware is visible. GPU enumeration and temperature queries
        // run independently. A tracked game needs fresh engine data every tick.
        let sensor_period = if ctl.watch.is_some() { 1000 } else if full { 1200 } else { 5000 };
        // A new target must never inherit another process's GPU reading.
        if self.watched != ctl.watch || (full && self.snap.level != Level::Full) || self.readings < 2 {
            self.sensors_at = None;
            self.watched = ctl.watch;
        }
        let sensors = due(&mut self.sensors_at, sensor_period);
        self.readings += 1;
        self.at = Instant::now();
        let s = &mut self.snap;
        s.level = ctl.level;
        s.seq += 1;
        s.uptime_s = unsafe { GetTickCount64() } / 1000;

        let r = self.cpu.read(full, sensors, self.started.elapsed().as_secs_f64());
        (s.cpu, s.cpu_source, s.cores, s.cpu_mhz) = (r.total, r.source, r.cores, r.mhz);
        // A failed query must break an overload streak, not repeat the last high reading.
        s.memory = crate::cpu::memory(full).unwrap_or_default();

        if sensors {
            s.sensors_seq += 1;
            s.gpus = self.gpu.read();
            s.thermal_zone = r.zone;
            let luids = self.gpu.luids();
            let engines = self.engines.get_or_insert_with(GpuEngines::new);
            let known = engines.read(&luids, &mut self.by_pid, &mut self.by_card);
            for g in &mut s.gpus {
                // no busy engine: 0. No such counter on this PC: unknown
                g.load = self.by_card.get(&g.luid).copied();
            }
            s.watched_gpu = ctl.watch.filter(|_| known).map(|pid| {
                self.by_pid.get(&pid).into_iter().flatten().map(|(_, v)| *v).fold(0., f32::max)
            });
        }

        if full || ctl.game_ping {
            s.net = self.net.get_or_insert_with(NetReader::new).read();
            let network = s.net.adapter.as_ref().map(|a| a.name.as_str()).unwrap_or("");
            s.ping = self.pinger.get_or_insert_with(Pinger::new).step(s.net.online, network);
        } else if self.net.is_some() {
            (self.net, self.pinger) = (None, None);
            (s.net, s.ping) = (Net::default(), Ping::default());
        }
        if full {
            if due(&mut self.battery_at, 3000) {
                s.battery = self.battery.read();
            }
            if due(&mut self.drives_at, 15000) {
                s.drives = crate::hwinfo::drives();
            }
        } else {
            (self.battery_at, self.drives_at, s.battery) = (None, None, None);
        }

        if ctl.apps || full && ctl.app_view.needs_processes() {
            // (listing every process is the dearest thing here, 4 ms: hence not every second)
            if due(&mut self.apps_at, if full && ctl.app_view.needs_processes() { 2000 } else { 5000 }) {
                let fresh = self.procs.is_none();
                s.apps = self.procs.get_or_insert_with(Procs::new).sample(&self.by_pid);
                s.apps_seq += 1;
                if fresh {
                    self.apps_at = None; // that one only started the count: the first real figures come with the next reading
                }
            }
        } else if self.procs.is_some() || !s.apps.is_empty() {
            (self.procs, self.apps_at) = (None, None);
            s.apps = Vec::new();
            s.apps_seq += 1;
        }

        // the very first reading has nothing to compare with: the next one comes quickly
        let period = if self.readings == 1 { 300 } else if full { 400 } else if fast { 1000 } else { 2500 };
        Duration::from_millis(period)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[test]
    fn overview_uses_one_adapter_but_thermal_alerts_watch_all_cards() {
        let mut s = Snapshot::default();
        s.gpus.push(Gpu { luid: 1, load: None, temp_c: Some(85.), ..Default::default() });
        s.gpus.push(Gpu { luid: 2, load: Some(0.), temp_c: Some(44.), ..Default::default() });
        assert_eq!(s.busiest_gpu().unwrap().temp_c, Some(44.));
        assert_eq!(s.gpu_load(), Some(0.));
        assert_eq!(s.gpu_temp(), Some(85.));
        s.gpus[0].load = Some(72.);
        assert_eq!(s.busiest_gpu().unwrap().luid, 1);
        assert_eq!(s.gpu_load(), Some(72.));
    }

    #[test]
    fn process_sampling_only_for_views_with_an_app_row() {
        assert!(AppView::Overview.needs_processes());
        assert!(AppView::List.needs_processes());
        assert!(!AppView::Hidden.needs_processes());
    }

    #[test]
    fn off_means_no_thread_and_full_fills_everything() {
        let wakes = Arc::new(AtomicU32::new(0));
        let w = wakes.clone();
        let m = Monitor::new(Arc::new(move || _ = w.fetch_add(1, Ordering::Relaxed)));
        assert_eq!(m.level(), Level::Off);
        assert!(lock(&m.thread).is_none() && m.snapshot().seq == 0);

        m.set_level(Level::Full);
        std::thread::sleep(Duration::from_millis(1700));
        let s = m.snapshot();
        assert!(s.seq >= 2 && wakes.load(Ordering::Relaxed) >= 2, "{s:?}");
        assert!(s.cpu.is_some_and(|c| (0.0..=100.0).contains(&c)));
        assert_eq!(s.cores.len(), crate::hwinfo::chip().threads.min(64) as usize);
        assert!(s.memory.total > 0 && s.memory.cached.is_some() && !s.drives.is_empty() && s.uptime_s > 0);

        m.set_level(Level::Light);
        std::thread::sleep(Duration::from_millis(700));
        let s = m.snapshot();
        assert!(s.level == Level::Light && s.cores.is_empty() && s.net == Net::default(), "{s:?}");

        m.set_level(Level::Off);
        std::thread::sleep(Duration::from_millis(400));
        assert!(!lock(&m.shared.ctl).running && m.snapshot().level == Level::Off);
        assert!(m.cpu().is_none());
        let seq = m.snapshot().seq;
        std::thread::sleep(Duration::from_millis(400));
        assert_eq!(m.snapshot().seq, seq); // really stopped

        m.set_level(Level::Light); // and it starts again
        std::thread::sleep(Duration::from_millis(500));
        assert!(m.snapshot().seq > seq);
    }
}

