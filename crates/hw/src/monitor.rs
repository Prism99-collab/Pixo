//! The live numbers, published by one background thread and only while someone looks.
//!
//! - `Level::Off`: no new requests, workers exit after any outstanding OS call.
//! - `Level::Light`: CPU, memory and passive adapter counters every 2.5 s; the graphics
//!   cards (load, memory, temperature) and the thermal zone every 5 s (`sensors_seq` ticks then).
//! - `Level::Full`: CPU and network every 400 ms, sensors every 1.2 s, battery every 3 s,
//!   processes every 2 s when needed, drives every 15 s.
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
    /// UTC second at publication, independent of any delay in the UI loop.
    pub sampled_at: i64,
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
    /// Passive interface counters at Light and Full. Only Full reads the local IP.
    pub net: Net,
    /// Hardware page or opt-in game latency.
    pub ping: Ping,
    /// Full only. `None`: no battery (or not read).
    pub battery: Option<Battery>,
    /// The busiest apps (at most 30, unsorted). Full, or Light with `track_apps`.
    pub apps: Vec<App>,
    /// +1 each time `apps` was read.
    pub apps_seq: u64,
    pub apps_ready: bool,
    pub battery_ready: bool,
    /// Full only.
    pub drives: Vec<Drive>,
    /// Distinguish an outstanding request from an empty drive list.
    pub drives_ready: bool,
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
    suspended: bool,
    app_view: AppView,
    level: Level,
    watch: Option<u32>,
    game_ping: bool,
    apps: bool,
    running: bool,
}

pub const CHART_MS: u64 = 5 * 60_000;
const MIN_SAMPLE_MS: u64 = 250;
// Extra space for the interpolated left edge at the fastest possible cadence.
const MAX_TRENDS: usize = (CHART_MS / MIN_SAMPLE_MS) as usize + 3;

/// A timestamped chart sample. Never retain process names, paths or full snapshots.
pub struct Trend {
    pub ms: u64,
    pub seq: u64,
    pub cpu: Option<f32>,
    pub ram: Option<f32>,
    pub cards: Vec<(u64, Option<f32>, Option<f32>)>,
    pub network: Option<(f32, f32)>,
    pub watts: Option<f32>,
    pub thermal: Option<f32>,
}

impl Trend {
    pub fn from_snapshot(s: &Snapshot, ms: u64) -> Self {
        Self {
            ms, seq: s.seq, cpu: s.cpu,
            ram: (s.memory.total > 0).then(|| s.memory.percent()),
            cards: s.gpus.iter().map(|g| (g.luid, g.load, g.temp_c)).collect(),
            network: (s.level != Level::Off && s.net.ready && s.net.online && s.net.adapter.is_some())
                .then_some((s.net.down_bps as f32, s.net.up_bps as f32)),
            thermal: s.thermal_zone.as_ref().map(|z| z.celsius),
            watts: s.battery.as_ref().and_then(|b| b.rate_w).map(f32::abs),
        }
    }
}

fn record(history: &mut VecDeque<Trend>, point: Trend) {
    // Keep two real samples for the left edge while the latest one slides in.
    while history.len() >= MAX_TRENDS
        || history.get(2).is_some_and(|p| point.ms.saturating_sub(p.ms) > CHART_MS)
    {
        history.pop_front();
    }
    history.push_back(point);
}

struct Shared {
    workers: Workers,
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
        Monitor { shared: Arc::new(Shared { workers: Workers::default(), history: Mutex::default(), ctl: Mutex::new(Ctl::default()), changed: Condvar::new(), snapshot: Mutex::new(Snapshot::default()), wake }), thread: Mutex::new(None) }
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

    pub fn memory_percent(&self) -> Option<u8> {
        let latest = lock(&self.shared.snapshot);
        let m = &latest.memory;
        (latest.level != Level::Off && m.total > 0).then(|| (100. * m.used as f64 / m.total as f64).round() as u8)
    }

    pub fn level(&self) -> Level {
        lock(&self.shared.ctl).level
    }

    /// Select the process information needed by the current hardware subpage.
    /// A strain warning independently requests its own live process sample.
    pub fn set_app_view(&self, view: AppView) {
        self.change(|c| c.app_view = view);
    }

    /// Preserve requested detail while Windows powers devices down. Do not
    /// block the message thread waiting for a driver to release a handle.
    pub fn set_suspended(&self, suspended: bool) {
        self.change(|c| c.suspended = suspended);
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
        if *ctl == before && (ctl.running || ctl.suspended || ctl.level == Level::Off) {
            return;
        }
        if !ctl.suspended && ctl.level != Level::Off && !ctl.running {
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
        // Detached workers release their own handles when Windows returns.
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
            if c.suspended || c.level == Level::Off {
                c.running = false;
                lock(&shared.snapshot).level = Level::Off;
                return; // (everything the sampler held is closed as it goes)
            }
            *c
        };
        // never two readings a blink apart (a level change wakes the thread early): the rates need some time to measure
        if let Some(short) = Duration::from_millis(MIN_SAMPLE_MS).checked_sub(sampler.at.elapsed()) {
            let (current, _) = shared.changed.wait_timeout_while(lock(&shared.ctl), short, |c| *c == ctl)
                .unwrap_or_else(PoisonError::into_inner);
            if *current != ctl {
                continue;
            }
        }
        let period = sampler.sample(&ctl, &shared.workers);
        let ms = pixo_core::time::tick_ms();
        sampler.snap.sampled_at = pixo_core::time::now_unix();
        let point = Trend::from_snapshot(&sampler.snap, ms);
        record(&mut lock(&shared.history), point);
        *lock(&shared.snapshot) = sampler.snap.clone();
        (shared.wake)();
        // Include time spent sampling in the period so expensive GPU queries
        // don't stretch a graph. Always allow the worker to sleep.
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

// Keep slots across Off/On cycles. Even a stuck destructor cannot cause a
// replacement thread to pile up. Only the sampler ever touches this registry.
type Workers = Mutex<HashMap<&'static str, JoinHandle<()>>>;

struct Probe<I, O> {
    tx: std::sync::mpsc::SyncSender<I>,
    rx: std::sync::mpsc::Receiver<O>,
    pending: Option<Instant>,
    last: Option<Instant>,
}

impl<I: Send + 'static, O: Send + 'static> Probe<I, O> {
    /// During the first two reads only, let fast replies land in the current
    /// frame. Every probe shares one deadline on the background sampler. A
    /// slow driver never blocks the UI or delays the steady-state cadence.
    fn warm_poll<F: FnMut(I) -> O + 'static>(
        slot: &mut Option<Self>,
        deadline: Option<Instant>,
        workers: &Workers,
        name: &'static str,
        request: Option<I>,
        ttl_ms: u64,
        init: impl FnOnce() -> F + Send + 'static,
    ) -> Option<O> {
        let result = Self::poll(slot, workers, name, request, ttl_ms, init);
        if result.is_some() {
            return result;
        }
        let remaining = deadline?.saturating_duration_since(Instant::now());
        let probe = slot.as_mut()?;
        let started = probe.pending?;
        let value = probe.rx.recv_timeout(remaining).ok()?;
        probe.pending = None;
        probe.last = (started.elapsed() <= Duration::from_millis(ttl_ms)).then_some(started);
        probe.last.map(|_| value)
    }

    // Construct thread-affine readers inside their worker. Never enqueue a
    // second request before retrieving the first, even after its deadline.
    fn poll<F: FnMut(I) -> O + 'static>(
        slot: &mut Option<Self>,
        workers: &Workers,
        name: &'static str,
        request: Option<I>,
        ttl_ms: u64,
        init: impl FnOnce() -> F + Send + 'static,
    ) -> Option<O> {
        use std::sync::mpsc::{sync_channel, TryRecvError};
        if slot.is_none() {
            request.as_ref()?;
            let mut workers = lock(workers);
            if workers.get(name).is_some_and(|t| !t.is_finished()) {
                return None;
            }
            let (tx, jobs) = sync_channel(1);
            let (results, rx) = sync_channel(1);
            let thread = std::thread::Builder::new().name(format!("pixo-{name}")).spawn(move || {
                unsafe { _ = SetThreadErrorMode(SEM_FAILCRITICALERRORS, None) };
                let mut read = init();
                while let Ok(job) = jobs.recv() {
                    if results.send(read(job)).is_err() {
                        break;
                    }
                }
            }).ok()?;
            workers.insert(name, thread);
            *slot = Some(Self { tx, rx, pending: None, last: None });
        }
        let probe = slot.as_mut()?;
        let ttl = Duration::from_millis(ttl_ms);
        let result = match probe.rx.try_recv() {
            Ok(value) => {
                // Age includes time inside the driver, even for late replies.
                probe.last = probe.pending.take().filter(|t| t.elapsed() <= ttl);
                probe.last.map(|_| value)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                *slot = None;
                return None;
            }
        };
        if probe.last.is_some_and(|t| t.elapsed() > ttl) {
            probe.last = None;
        }
        if let Some(input) = request.filter(|_| probe.pending.is_none()) {
            let now = Instant::now();
            if probe.tx.try_send(input).is_ok() {
                probe.pending = Some(now);
            }
        }
        result
    }

    fn stale(slot: &Option<Self>) -> bool {
        slot.as_ref().is_none_or(|p| p.last.is_none())
    }
}

type Graphics = (Vec<Gpu>, crate::gpu::ProcessEngines, bool);

#[derive(Clone, Copy)]
struct NetworkRequest {
    details: bool,
    ping: bool,
}

fn network_reader() -> impl FnMut(NetworkRequest) -> (Net, Ping) {
    let mut net = NetReader::new();
    let mut pinger = None;
    move |request| {
        let net = net.read(request.details);
        let ping = if request.ping && net.online && net.ready {
            let name = net.adapter.as_ref().map_or("", |a| a.name.as_str());
            pinger.get_or_insert_with(Pinger::new).step(true, name)
        } else {
            // A pending reply must not reappear after a disconnect or idle.
            pinger = None;
            Ping::default()
        };
        (net, ping)
    }
}

#[derive(Default)]
struct Readers {
    cpu: Option<Probe<(bool, bool, f64), (crate::cpu::CpuReading, bool)>>,
    gpu: Option<Probe<(), Graphics>>,
    net: Option<Probe<NetworkRequest, (Net, Ping)>>,
    battery: Option<Probe<(), Option<Battery>>>,
    drives: Option<Probe<(), Vec<Drive>>>,
    apps: Option<Probe<Arc<crate::gpu::ProcessEngines>, Vec<App>>>,
}

struct Sampler {
    started: Instant,
    at: Instant,
    readings: u64,
    warm_left: u8,
    apps_visible: bool,
    fallback: Cpu,
    readers: Readers,
    by_pid: Arc<crate::gpu::ProcessEngines>,
    watched: Option<u32>,
    sensors_at: Option<Instant>,
    live_since: Option<Instant>,
    zone_at: Option<Instant>,
    gpu_missing: bool,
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
            warm_left: 2,
            apps_visible: false,
            fallback: Cpu::default(), // GetSystemTimes only, no PDH or firmware
            readers: Readers::default(),
            by_pid: Arc::default(),
            watched: None,
            sensors_at: None,
            live_since: None,
            zone_at: None,
            gpu_missing: false,
            apps_at: None,
            battery_at: None,
            drives_at: None,
            snap: Snapshot::default(),
        }
    }

    /// A valid idle measurement may already be older than the live timeout.
    /// Keep its original deadline while the first live probes return. Never
    /// extend that grace period when switching tabs or refreshing the list.
    fn handoff(&mut self, fast: bool) -> bool {
        if !fast {
            self.live_since = None;
            return false;
        }
        self.live_since.get_or_insert_with(Instant::now).elapsed() < Duration::from_millis(1200)
    }

    /// One reading into `self.snap`. Returns how long to sleep before the next.
    fn sample(&mut self, ctl: &Ctl, workers: &Workers) -> Duration {
        let full = ctl.level == Level::Full;
        let fast = full || ctl.watch.is_some();
        let handoff = self.handoff(fast);
        let visible = full && ctl.app_view.needs_processes();
        let entering = full && self.snap.level != Level::Full;
        if entering || (visible && !self.apps_visible) {
            self.warm_left = 2;
        }
        self.apps_visible = visible;
        let quick = (self.warm_left > 0).then(|| Instant::now() + Duration::from_millis(20));
        self.warm_left = self.warm_left.saturating_sub(1);
        // (the second reading too: a card's load is measured between two)
        // Only increase the cadence while Hardware is visible. GPU enumeration and temperature queries
        // run independently. A tracked game needs fresh engine data every tick.
        let sensor_period = if ctl.watch.is_some() { 1000 } else if full { 1200 } else { 5000 };
        // A new target must never inherit another process's GPU reading.
        if self.watched != ctl.watch || entering || self.readings < 2 {
            self.sensors_at = None;
            self.watched = ctl.watch;
            self.snap.watched_gpu = None;
        }
        let sensors = due(&mut self.sensors_at, sensor_period);
        self.readings += 1;
        self.at = Instant::now();
        let s = &mut self.snap;
        s.level = ctl.level;
        s.seq += 1;
        s.uptime_s = unsafe { GetTickCount64() } / 1000;

        let readers = &mut self.readers;
        let now = self.started.elapsed().as_secs_f64();
        let busy = self.fallback.read(false, false, now);
        s.memory = crate::cpu::memory(full).unwrap_or_default();
        let cpu = Probe::warm_poll(&mut readers.cpu, quick, workers, "cpu", Some((full, sensors, now)),
            if fast && !handoff { 2000 } else { 6000 }, || {
                crate::hwinfo::chip();
                let mut cpu = Cpu::new();
                move |(full, thermal, time)| (cpu.read(full, thermal, time), thermal)
            });
        if let Some((r, thermal)) = cpu {
            (s.cpu, s.cpu_source) = if r.total.is_some() { (r.total, r.source) } else { (busy.total, busy.source) };
            (s.cores, s.cpu_mhz) = (r.cores, r.mhz);
            if thermal {
                s.thermal_zone = r.zone;
                self.zone_at = readers.cpu.as_ref().and_then(|p| p.last);
            }
        } else {
            (s.cpu, s.cpu_source) = (busy.total, busy.source);
        }
        if !full || Probe::stale(&readers.cpu) {
            s.cores.clear();
            s.cpu_mhz = None;
        }
        let sensor_ttl = if handoff { 10_500 } else { sensor_period * 2 + 500 };
        if Probe::stale(&readers.cpu) || self.zone_at.is_some_and(|t| t.elapsed() > Duration::from_millis(sensor_ttl)) {
            s.thermal_zone = None;
        }

        let was_fresh = !Probe::stale(&readers.gpu);
        if let Some((cards, processes, known)) = Probe::warm_poll(&mut readers.gpu, quick, workers, "gpu",
            sensors.then_some(()), sensor_ttl, || {
                let mut gpu = GpuReader::new();
                let mut engines = GpuEngines::new();
                let mut loads = HashMap::new();
                move |()| {
                    let mut cards = gpu.read();
                    let mut processes = HashMap::new();
                    let known = engines.read(&gpu.luids(), &mut processes, &mut loads);
                    for card in &mut cards {
                        card.load = loads.get(&card.luid).copied();
                    }
                    (cards, processes, known)
                }
            }) {
            self.gpu_missing = false;
            s.sensors_seq += 1;
            if self.by_pid.is_empty() && !processes.is_empty() {
                self.apps_at = None; // refresh the app row when engine counts become available
            }
            s.gpus = cards;
            self.by_pid = Arc::new(processes);
            s.watched_gpu = ctl.watch.filter(|_| known).map(|pid| {
                self.by_pid.get(&pid).into_iter().flatten().map(|(_, v)| *v).fold(0., f32::max)
            });
        } else if Probe::stale(&readers.gpu) {
            // Keep the strain watch running on CPU and RAM if GPU never returns.
            if was_fresh || self.started.elapsed() >= Duration::from_millis(sensor_ttl) && !self.gpu_missing {
                self.gpu_missing = true;
                s.sensors_seq += 1;
            } else if self.gpu_missing && sensors {
                s.sensors_seq += 1;
            }
            s.gpus.clear();
            s.watched_gpu = None;
            Arc::make_mut(&mut self.by_pid).clear();
        }

        if readers.gpu.is_none() {
            self.sensors_at = None;
        }

        // Preserve the byte-counter baseline when the notch collapses. Use
        // the existing sampler cadence, with no idle ping or address lookup.
        let network = NetworkRequest { details: full, ping: full || ctl.game_ping };
        let deadline = quick.or_else(|| (!fast).then(|| Instant::now() + Duration::from_millis(3)));
        if let Some(pair) = Probe::warm_poll(&mut readers.net, deadline, workers, "network",
            Some(network), if fast && !handoff { 3000 } else { 6000 }, network_reader) {
            (s.net, s.ping) = pair;
        }
        if !full {
            s.net.local_ip = None;
        }
        if !network.ping {
            s.ping = Ping::default();
        }
        if Probe::stale(&readers.net) {
            (s.net, s.ping) = Default::default();
        }
        if full {
            let battery = due(&mut self.battery_at, 3000);
            if let Some(value) = Probe::warm_poll(&mut readers.battery, quick, workers, "battery", battery.then_some(()), 7000, || {
                let mut reader = BatteryReader::new();
                move |()| reader.read()
            }) {
                s.battery = value;
            }
            if readers.battery.is_none() {
                self.battery_at = None;
            }
            let drives = due(&mut self.drives_at, 15000);
            if let Some(value) = Probe::warm_poll(&mut readers.drives, quick, workers, "drives", drives.then_some(()), 31000,
                || |()| crate::hwinfo::drives()) {
                s.drives = value;
            }
            if readers.drives.is_none() {
                self.drives_at = None;
            }
        } else {
            (self.battery_at, self.drives_at) = (None, None);
            (readers.battery, readers.drives) = (None, None);
        }
        s.battery_ready = !Probe::stale(&readers.battery);
        if !s.battery_ready {
            s.battery = None;
        }
        s.drives_ready = !Probe::stale(&readers.drives);
        if !s.drives_ready {
            s.drives.clear();
        }

        if ctl.apps || visible {
            let period = if visible { 2000 } else { 5000 };
            let request = due(&mut self.apps_at, period).then(|| self.by_pid.clone());
            let priming = Probe::stale(&readers.apps);
            if let Some(apps) = Probe::warm_poll(&mut readers.apps, quick, workers, "apps", request, period * 2 + 1000, || {
                let mut procs = Procs::new();
                move |gpu: Arc<crate::gpu::ProcessEngines>| procs.sample(&gpu)
            }) {
                // First enumeration establishes process times. Publish the next
                // one with real CPU deltas and the latest available GPU engines.
                if !priming {
                    s.apps_ready = true;
                    s.apps = apps;
                    s.apps_seq += 1;
                } else if readers.apps.as_ref().is_some_and(|p| p.pending.is_none()) {
                    self.apps_at = None;
                }
            }
            if Probe::stale(&readers.apps) {
                self.apps_at = None;
            }
        } else {
            (readers.apps, self.apps_at) = (None, None);
        }
        if Probe::stale(&readers.apps) && s.apps_ready {
            s.apps_ready = false;
            s.apps.clear();
            s.apps_seq += 1;
        }

        // the very first reading has nothing to compare with: the next one comes quickly
        let period = if self.warm_left > 0 || self.readings == 2 {
            MIN_SAMPLE_MS
        } else if full { 400 } else if fast { 1000 } else { 2500 };
        Duration::from_millis(period)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[test]
    fn passive_network_reader_does_not_open_ping_or_publish_an_address() {
        let mut read = network_reader();
        let passive = NetworkRequest { details: false, ping: false };
        let (start, _) = read(passive);
        std::thread::sleep(Duration::from_millis(250));
        let (idle, ping) = read(passive);
        assert!(idle.local_ip.is_none());
        assert_eq!(ping, Ping::default());
        // Offline machines have no traffic to record. Connected machines
        // must reach a valid baseline even without a visible Hardware page.
        if start.online && idle.online && start.adapter == idle.adapter {
            assert!(idle.ready);
            let snap = Snapshot { level: Level::Light, net: idle, ..Default::default() };
            assert!(Trend::from_snapshot(&snap, 250).network.is_some());
        }
    }

    #[test]
    fn five_minutes_of_real_history_at_full_speed_and_idle() {
        for step in [MIN_SAMPLE_MS, 400, 2500] {
            let mut history = VecDeque::new();
            for i in 0..=2 * CHART_MS / step {
                record(&mut history, Trend::from_snapshot(&Snapshot::default(), i * step));
            }
            let span = history.back().unwrap().ms - history.front().unwrap().ms;
            assert!((CHART_MS..=CHART_MS + 2 * step).contains(&span));
            assert!(history.len() <= MAX_TRENDS);
        }
    }

    #[test]
    fn warm_poll_consumes_fast_replies_once_and_does_not_wait_for_stalled_drivers() {
        let workers = Workers::default();
        let mut slot = None;
        let deadline = Some(Instant::now() + Duration::from_secs(2));
        assert_eq!(Probe::warm_poll(&mut slot, deadline, &workers, "fast", Some(7), 3000, || |v| v), Some(7));
        assert_eq!(Probe::poll(&mut slot, &workers, "fast", None, 3000, || |v| v), None);

        let (release, gate) = std::sync::mpsc::channel();
        let mut slow = None;
        let expired = Some(Instant::now());
        assert_eq!(Probe::warm_poll(&mut slow, expired, &workers, "slow", Some(2), 3000, move || move |v| {
            let _ = gate.recv_timeout(Duration::from_secs(2));
            v
        }), None);
        release.send(()).unwrap();
        let deadline = Some(Instant::now() + Duration::from_secs(2));
        assert_eq!(Probe::warm_poll(&mut slow, deadline, &workers, "slow", None, 3000, || |v| v), Some(2));
    }

    #[test]
    fn probe_suspend_preserves_requested_detail_without_launching_readers() {
        let m = Monitor::new(pixo_core::no_wake());
        m.set_suspended(true);
        m.set_level(Level::Full);
        assert_eq!(m.level(), Level::Full);
        assert!(lock(&m.thread).is_none());
        m.set_level(Level::Off);
        m.set_suspended(false);
        assert!(lock(&m.thread).is_none());
    }

    #[test]
    fn probe_stall_blocks_neither_other_readers_nor_shutdown() {
        let workers = Workers::default();
        let mut slow = None;
        let (release, gate) = std::sync::mpsc::channel();
        let (entered, ready) = std::sync::mpsc::channel();
        Probe::poll(&mut slow, &workers, "slow", Some(1), 1000, move || move |i| {
            entered.send(i).unwrap();
            gate.recv().unwrap()
        });
        assert_eq!(ready.recv_timeout(Duration::from_secs(3)).unwrap(), 1);
        for _ in 0..10 {
            assert_eq!(Probe::poll(&mut slow, &workers, "slow", Some(2), 1000, || |i| i), None);
        }
        let mut fast = None;
        Probe::poll(&mut fast, &workers, "fast", Some(3), 5000, || |i| i);
        let started = Instant::now();
        while Probe::poll(&mut fast, &workers, "fast", None, 5000, || |i| i) != Some(3) {
            assert!(started.elapsed() < Duration::from_secs(3));
            std::thread::yield_now();
        }
        slow = None;
        Probe::poll(&mut slow, &workers, "slow", Some(4), 1000, || |i| i);
        assert!(slow.is_none());
        release.send(1).unwrap();
        assert!(ready.recv_timeout(Duration::from_secs(3)).is_err());
    }

    #[test]
    fn live_probe_grace_is_bounded_and_only_resets_after_idle() {
        let mut sampler = Sampler::new();
        assert!(!sampler.handoff(false));
        assert!(sampler.handoff(true));
        sampler.live_since = Some(Instant::now() - Duration::from_secs(2));
        assert!(!sampler.handoff(true));
        assert!(!sampler.handoff(true));
        assert!(!sampler.handoff(false));
        assert!(sampler.handoff(true));
    }

    #[test]
    fn probe_expires_previous_sample_and_discards_late_result() {
        let workers = Workers::default();
        let (tx, _jobs) = std::sync::mpsc::sync_channel(1);
        let (results, rx) = std::sync::mpsc::sync_channel(1);
        let old = Some(Instant::now() - Duration::from_secs(5));
        let mut slot = Some(Probe { tx, rx, last: old, pending: old });
        assert_eq!(Probe::poll(&mut slot, &workers, "mock", None, 1000, || |i| i), None);
        assert!(Probe::stale(&slot));
        results.send(2).unwrap();
        assert_eq!(Probe::poll(&mut slot, &workers, "mock", Some(3), 1000, || |i| i), None);
        assert!(Probe::stale(&slot));
        results.send(3).unwrap();
        assert_eq!(Probe::poll(&mut slot, &workers, "mock", None, 1000, || |i| i), Some(3));
    }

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
        assert!(s.level == Level::Light && s.cores.is_empty());
        assert!(s.net.local_ip.is_none() && s.ping == Ping::default());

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

