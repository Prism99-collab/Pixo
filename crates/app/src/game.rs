//! Foreground game policy. Never start a trace for an unclassified app.
//! Trace startup/shutdown can block. One lazy worker serializes the two, and
//! each target gets an independent result so late frames cannot cross games.
mod league;
mod recording;

use pixo_core::settings::Settings;
use pixo_hw::{
    fps::FrameCounter,
    game::{classify, Probe, Verdict, Window},
    Level, Monitor, Snapshot,
};
use pixo_kit::Theme;
use pixo_page_gaming::{
    history::{Session, Writer},
    profiles::Profile,
};
use pixo_ui::{rect, size, Color, Rect, Size, Ui};
use recording::{Capture, Recording};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::{
    sync::{
        atomic::{AtomicU32, Ordering::Relaxed},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{HANDLE, WAIT_TIMEOUT},
    System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
};

/// Store games can own the child renderer while ApplicationFrameHost owns
/// the visible top-level window. Do not attribute a different foreground PID.
fn hosted_pid(host: u32) -> u32 {
    use windows::{
        core::BOOL,
        Win32::{
            Foundation::{HWND, LPARAM},
            UI::WindowsAndMessaging::{
                EnumChildWindows, GetForegroundWindow, GetWindowThreadProcessId,
            },
        },
    };
    unsafe extern "system" fn each(child: HWND, param: LPARAM) -> BOOL {
        // EnumChildWindows invokes this callback synchronously.
        let current = unsafe { &mut *(param.0 as *mut u32) };
        let mut candidate = 0;
        unsafe {
            GetWindowThreadProcessId(child, Some(&mut candidate));
        }
        if candidate != 0 && candidate != *current {
            *current = candidate;
            return false.into();
        }
        true.into()
    }
    let mut pid = 0;
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_invalid() {
            return host;
        }
        GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid != host {
            return host;
        }
        let _ = EnumChildWindows(Some(fg), Some(each), LPARAM(&mut pid as *mut u32 as isize));
    }
    pid
}
fn exclusive() -> bool {
    use windows::Win32::UI::Shell::{SHQueryUserNotificationState, QUNS_RUNNING_D3D_FULL_SCREEN};
    unsafe { SHQueryUserNotificationState() }.is_ok_and(|s| s == QUNS_RUNNING_D3D_FULL_SCREEN)
}

// Two seconds for a quick Alt+Tab, then one minute of warm tracing.
// Rendering and hardware sampling stop as soon as focus leaves the game.
const LINGER: Duration = Duration::from_secs(62);

#[derive(Default)]
struct Silence {
    since: Option<Instant>,
    retried: bool,
}
impl Silence {
    fn cadence(&self, now: Instant) -> Duration {
        let paused = self
            .since
            .is_some_and(|at| now.duration_since(at) >= Duration::from_secs(2));
        Duration::from_millis(if paused { 500 } else { 50 })
    }
    fn needs_retry(&mut self, rate: u32, now: Instant) -> bool {
        if rate > 0 {
            *self = Self::default();
            return false;
        }
        let start = self.since.get_or_insert(now);
        if !self.retried && now.duration_since(*start) >= Duration::from_secs(3) {
            self.retried = true;
            return true;
        }
        false
    }
}
enum Request {
    Start(u32, Arc<AtomicU32>),
    Capture(Option<Capture>),
    Stop,
    Park,
    Resume(Arc<AtomicU32>),
}
#[derive(Default)]
struct Reader {
    tx: Option<mpsc::Sender<Request>>,
    process: Option<(u32, OwnedHandle)>,
    parked: Option<f64>,
    value: Option<Arc<AtomicU32>>,
    worker: Option<std::thread::JoinHandle<()>>,
}
impl Reader {
    fn alive(&self) -> bool {
        self.process.as_ref().is_some_and(|(_, handle)| unsafe {
            WaitForSingleObject(HANDLE(handle.as_raw_handle()), 0) == WAIT_TIMEOUT
        })
    }
    fn park(&mut self, now: f64) {
        if self.value.is_none() || self.parked.is_some() {
            return;
        }
        if self.alive()
            && self
                .tx
                .as_ref()
                .is_some_and(|tx| tx.send(Request::Park).is_ok())
        {
            self.parked = Some(now);
        } else {
            self.stop();
        }
    }
    fn expire(&mut self, now: f64) {
        if self
            .parked
            .is_some_and(|at| now - at >= LINGER.as_secs_f64() || !self.alive())
        {
            self.stop();
        }
    }
    fn resume(&mut self, pid: u32) -> bool {
        if self.parked.is_none()
            || !self.process.as_ref().is_some_and(|p| p.0 == pid)
            || !self.alive()
        {
            return false;
        }
        let value = Arc::new(AtomicU32::new(0));
        if !self
            .tx
            .as_ref()
            .is_some_and(|tx| tx.send(Request::Resume(value.clone())).is_ok())
        {
            return false;
        }
        self.parked = None;
        self.value = Some(value);
        true
    }
    fn stop(&mut self) {
        self.parked = None;
        self.process = None;
        if self.value.take().is_some() {
            if let Some(tx) = &self.tx {
                let _ = tx.send(Request::Stop);
            }
        }
    }
    fn start(&mut self, pid: u32) {
        self.stop();
        // A live process handle distinguishes the game from a reused PID.
        // Protected games can still display FPS, but never linger blindly.
        self.process = unsafe {
            OpenProcess(PROCESS_SYNCHRONIZE, false, pid)
                .ok()
                .map(|h| (pid, OwnedHandle::from_raw_handle(h.0)))
        };
        if self.tx.is_none() {
            let (tx, rx) = mpsc::channel::<Request>();
            self.worker = std::thread::Builder::new()
                .name("game-frames".into())
                .spawn(move || {
                    let mut reader = FrameCounter::new();
                    let mut active = None;
                    let mut capture: Option<Capture> = None;
                    let mut silence = Silence::default();
                    let mut started = Instant::now();
                    let mut target = 0;
                    let mut parked = false;
                    let remote = !pixo_hw::fps::account_can_trace();
                    loop {
                        let next = if parked {
                            rx.recv_timeout(LINGER)
                        } else if active.is_some() {
                            rx.recv_timeout(silence.cadence(Instant::now()))
                        } else {
                            rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected)
                        };
                        match next {
                            Ok(Request::Capture(c)) => capture = c,
                            Ok(Request::Park) => {
                                capture = None;
                                parked = active.is_some();
                            }
                            Ok(Request::Resume(value)) => {
                                if parked {
                                    active = Some(value);
                                    silence = Silence::default();
                                } else {
                                    value.store(u32::MAX, Relaxed);
                                }
                                parked = false;
                            }
                            Ok(Request::Start(pid, value)) => {
                                capture = None;
                                parked = false;
                                reader.stop();
                                silence = Silence::default();
                                target = pid;
                                started = Instant::now();
                                active = if reader.start(pid) {
                                    Some(value)
                                } else {
                                    value.store(u32::MAX, Relaxed);
                                    None
                                };
                            }
                            Err(mpsc::RecvTimeoutError::Timeout) if parked => {
                                reader.stop();
                                active = None;
                                parked = false;
                            }
                            Ok(Request::Stop) => {
                                capture = None;
                                parked = false;
                                reader.stop();
                                active = None;
                            }
                            Err(mpsc::RecvTimeoutError::Timeout) => {
                                if let Some(v) = &active {
                                    // A remote reader checks for a new target every 250ms.
                                    if remote && started.elapsed() < Duration::from_millis(350) {
                                        continue;
                                    }
                                    if let Some(trace) = &mut capture {
                                        trace.drain(&reader);
                                    }
                                    let rate = reader
                                        .read()
                                        .filter(|r| r.is_finite() && *r >= 1.)
                                        .unwrap_or(0.)
                                        .round_ties_even()
                                        as u32;
                                    v.store(rate, Relaxed);
                                    // A trace may have been interrupted. Retry only once
                                    // per silent stretch, then use the slow paused cadence.
                                    if silence.needs_retry(rate, Instant::now()) {
                                        reader.stop();
                                        started = Instant::now();
                                        if !reader.start(target) {
                                            v.store(u32::MAX, Relaxed);
                                            active = None;
                                        }
                                    }
                                }
                            }
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        }
                    }
                })
                .ok();
            if self.worker.is_some() {
                self.tx = Some(tx);
            }
        }
        let value = Arc::new(AtomicU32::new(0));
        if self
            .tx
            .as_ref()
            .is_some_and(|tx| tx.send(Request::Start(pid, value.clone())).is_ok())
        {
            self.value = Some(value);
        }
    }
    fn rate(&self) -> u32 {
        if self.parked.is_some() {
            return 0;
        }
        self.value.as_ref().map_or(0, |v| v.load(Relaxed))
    }
    fn capture(&self, capture: Option<Capture>) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Request::Capture(capture));
        }
    }
}
impl Drop for Reader {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

struct Game {
    pid: u32,
    path: String,
    name: String,
    handle: Option<OwnedHandle>,
    check_at: f64,
    recording: Option<Recording>,
    league: Option<league::Reader>,
}

impl Game {
    fn new(pid: u32, path: Option<String>, name: String) -> Self {
        // Keep this handle independent of the overlay's short-lived trace.
        let handle = unsafe {
            OpenProcess(PROCESS_SYNCHRONIZE, false, pid)
                .ok()
                .map(|h| OwnedHandle::from_raw_handle(h.0))
        };
        Self {
            pid,
            path: path.unwrap_or_else(|| format!("{name}.exe")),
            name,
            handle,
            check_at: 0.,
            recording: None,
            league: None,
        }
    }

    fn alive(&mut self, now: f64) -> bool {
        if let Some(h) = &self.handle {
            return unsafe { WaitForSingleObject(HANDLE(h.as_raw_handle()), 0) == WAIT_TIMEOUT };
        }
        // Anti-cheat may withhold the handle. Don't enumerate processes on
        // every poll. Check the executable name as well as the PID.
        if now < self.check_at {
            return true;
        }
        self.check_at = now + 2.;
        pixo_hw::process_name(self.pid).is_some_and(|name| self.name.eq_ignore_ascii_case(&name))
    }

    fn identity(&self) -> (String, String) {
        pixo_page_gaming::identify(&self.path).unwrap_or_else(|| {
            (
                self.path.replace('/', "\\").to_lowercase(),
                self.name.clone(),
            )
        })
    }

    fn finish(&mut self) -> Option<Session> {
        let mut r = self.recording.take()?;
        // The library may have finished scanning since the game came into focus.
        if let Some((id, name)) = pixo_page_gaming::identify(&self.path) {
            (r.id, r.name) = (id, name);
        }
        r.sample(None, false);
        let mut s = r.summary();
        s.score = self.league.take().and_then(|reader| reader.score());
        (s.seconds > 0).then_some(s)
    }
}

#[derive(Clone, Copy, PartialEq)]
struct TracePolicy {
    history: bool,
    overlay: bool,
}

#[derive(Default)]
pub struct Tracker {
    target: Option<(u32, bool, bool)>,
    reader: Reader,
    probe: Option<(Probe, Game)>,
    watch: Option<u32>,
    ping_enabled: bool,
    sensors: u64,
    checked: f64,
    started: f64,
    stats: Stats,
    // Most recently focused last. Alt-tabbing between games doesn't end either.
    running: Vec<Game>,
    focused: bool,
    last_poll: f64,
    profile: Profile,
    tracing: Option<TracePolicy>,
    library: usize,
    history: Writer,
    report: Option<Session>,
}

impl Drop for Tracker {
    fn drop(&mut self) {
        for game in &mut self.running {
            if let Some(s) = game.finish() {
                self.history.push(s);
            }
        }
    }
}

impl Tracker {
    pub fn active_game(&self) -> Option<(u32, &str)> {
        self.running.last().map(|g| (g.pid, g.path.as_str()))
    }

    pub fn game_focused(&self) -> bool {
        self.focused
    }

    pub fn live_session(&self) -> Option<Session> {
        self.running
            .last()?
            .recording
            .as_ref()
            .map(Recording::summary)
    }

    pub fn reset_history(&mut self, reset: pixo_page_gaming::history::Reset) {
        if self.running.iter().any(|game| {
            game.identity().0 == reset.id
                || game.recording.as_ref().is_some_and(|r| r.id == reset.id)
        }) {
            reset.finish(false);
            return;
        }
        if self.report.as_ref().is_some_and(|s| s.id == reset.id) {
            self.report = None
        }
        self.history.reset(reset)
    }
    pub fn take_report(&mut self) -> Option<Session> {
        self.report.take()
    }

    pub fn suspend(&mut self) {
        self.reader.stop();
        self.target = None;
        self.blur();
    }

    fn blur(&mut self) {
        self.focused = false;
        self.profile = Profile::default();
        self.probe = None;
        self.tracing = None;
        self.stats = Stats::default();
    }

    fn advance(&mut self, now: f64, history: bool) {
        if self.focused {
            if let Some(r) = self.running.last_mut().and_then(|g| g.recording.as_mut()) {
                r.advance(now - self.last_poll);
            }
        }
        self.last_poll = now;
        for i in (0..self.running.len()).rev() {
            let exited = !self.running[i].alive(now);
            if exited || !history {
                if let Some(s) = self.running[i].finish() {
                    if exited && history {
                        self.report = Some(s.clone());
                    }
                    self.history.push(s);
                }
            }
            if exited {
                if self.focused && i + 1 == self.running.len() {
                    self.suspend();
                }
                self.running.remove(i);
            }
        }
    }

    fn detect(&mut self, mut pid: u32, full: bool, covers: bool, s: &Settings) {
        let mut path = pixo_hw::process_path(pid);
        if path
            .as_deref()
            .and_then(|p| std::path::Path::new(p).file_name())
            .is_some_and(|p| p.eq_ignore_ascii_case("ApplicationFrameHost.exe"))
        {
            pid = hosted_pid(pid);
            path = pixo_hw::process_path(pid);
        }
        if let Some(i) = self.running.iter().position(|g| g.pid == pid) {
            let game = self.running.remove(i);
            self.running.push(game);
            self.focused = true;
            return;
        }
        let Some(name) = path
            .as_deref()
            .and_then(|p| std::path::Path::new(p).file_stem())
            .and_then(|s| s.to_str())
            .map(str::to_owned)
            .or_else(|| pixo_hw::process_name(pid))
            .filter(|s| !s.is_empty())
        else {
            return;
        };
        let window = Window {
            fullscreen: full,
            covers_screen: covers,
            exclusive: full && exclusive(),
        };
        let verdict = if path
            .as_deref()
            .and_then(pixo_page_gaming::identify)
            .is_some()
        {
            Verdict::Game
        } else {
            classify(path.as_deref(), &name, window)
        };
        match verdict {
            Verdict::Game => {
                self.running.push(Game::new(pid, path, name));
                self.focused = true;
            }
            Verdict::Probe if s.gaming_history || FrameCounter::new().ready() => {
                self.probe = Some((Probe::default(), Game::new(pid, path, name)));
            }
            _ => {}
        }
    }

    fn sample(&mut self, hw: &Monitor, now: f64) {
        let pid = self
            .probe
            .as_ref()
            .map(|(_, g)| g.pid)
            .or_else(|| self.running.last().filter(|_| self.focused).map(|g| g.pid));
        if self.watch.is_none() || self.watch != pid || now - self.checked < 0.9 {
            return;
        }
        self.checked = now;
        let snap = hw.snapshot();
        let fresh = snap.level != Level::Off && snap.sensors_seq != self.sensors;
        if fresh {
            self.sensors = snap.sensors_seq;
        }
        if let Some((probe, game)) = &mut self.probe {
            let verdict = if !game.alive(now) || now - self.started > 24. {
                Some(false)
            } else {
                snap.watched_gpu
                    .filter(|_| fresh)
                    .and_then(|g| probe.feed(g))
            };
            if let Some(confirmed) = verdict {
                let (_, candidate) = self.probe.take().unwrap();
                if confirmed {
                    self.running.push(candidate);
                    self.focused = true;
                }
            }
        } else if self.focused {
            if fresh {
                self.stats = Stats::from_snapshot(&snap);
            }
            if let Some(r) = self.running.last_mut().and_then(|g| g.recording.as_mut()) {
                r.sample(fresh.then_some(&snap), self.ping_enabled);
            }
        }
    }

    fn show_fps(&self, s: &Settings) -> bool {
        !self.profile.hide_notch && self.profile.fps.unwrap_or(s.game_stats)
    }

    fn trace(&mut self, s: &Settings, changed: bool) {
        if self.reader.rate() == u32::MAX {
            self.reader.stop();
        }
        if !self.focused {
            return;
        }
        let game = self.running.last().unwrap();
        if changed || self.tracing.is_none() {
            self.profile = pixo_page_gaming::profile(&game.path);
        }
        let policy = TracePolicy {
            history: s.gaming_history,
            overlay: self.show_fps(s),
        };
        if self.tracing == Some(policy) {
            return;
        }
        self.tracing = Some(policy);
        if !policy.history && !policy.overlay {
            self.reader.stop();
            return;
        }
        let pid = game.pid;
        if !self.reading() && !self.reader.resume(pid) {
            // start() only uses existing permissions or an already running helper.
            self.reader.start(pid);
        }
        let game = self.running.last_mut().unwrap();
        if policy.history && game.recording.is_none() {
            game.recording = Some(Recording::new(game.identity()));
        }
        self.reader
            .capture(game.recording.as_ref().map(Recording::capture));
    }

    /// Target is (foreground PID, fullscreen, at least 60% coverage).
    /// An exact library match also supports smaller windowed games.
    pub fn foreground(
        &mut self,
        target: Option<(u32, bool, bool)>,
        now: f64,
        hw: &Monitor,
        s: &Settings,
    ) -> bool {
        let enabled = s.game_stats || s.gaming_history || pixo_page_gaming::has_profiles();
        let target = target.filter(|(pid, ..)| enabled && *pid != 0 && *pid != std::process::id());
        self.advance(now, s.gaming_history);
        let library = pixo_page_gaming::library_revision();
        let changed = self.library != library;
        self.library = library;
        if changed {
            for game in &mut self.running {
                if let Some(r) = &mut game.recording {
                    if let Some((id, name)) = pixo_page_gaming::identify(&game.path) {
                        (r.id, r.name) = (id, name);
                    }
                }
            }
        }
        if !enabled {
            self.suspend();
            self.running.clear();
        }
        self.reader.expire(now);
        if self.target != target || changed && !self.focused {
            self.target = target;
            self.reader.park(now);
            self.blur();
            if let Some((pid, full, covers)) = target {
                self.detect(pid, full, covers, s);
            }
        }
        self.sample(hw, now);
        self.trace(s, changed);
        if self.focused || changed || !s.gaming_history {
            let focused = self.focused;
            let len = self.running.len();
            for (i, g) in self.running.iter_mut().enumerate() {
                if !s.gaming_history || g.recording.is_none() {
                    g.league = None;
                    continue;
                }
                if changed || focused && i + 1 == len {
                    if !league::eligible(&g.path) {
                        continue;
                    }
                    let enabled = g
                        .recording
                        .as_ref()
                        .is_some_and(|r| pixo_page_gaming::league_enabled(&r.id));
                    if !enabled {
                        g.league = None
                    } else if g.league.is_none() {
                        g.league = league::Reader::start()
                    }
                }
            }
        }
        let extra =
            s.fps_cpu || s.fps_gpu || s.fps_cpu_temp || s.fps_gpu_temp || s.fps_ram || s.fps_ping;
        let stats = s.gaming_history || self.counting() && extra;
        let watch = self.probe.as_ref().map(|(_, g)| g.pid).or_else(|| {
            self.running
                .last()
                .filter(|_| self.focused && stats)
                .map(|g| g.pid)
        });
        let ping = watch.is_some() && self.focused && s.fps_ping;
        if self.watch == watch && self.ping_enabled == ping {
            return false;
        }
        self.watch = watch;
        self.stats = Stats::default();
        self.started = now;
        self.checked = now;
        self.ping_enabled = ping;
        hw.watch_game(watch, ping);
        self.sensors = hw.snapshot().sensors_seq;
        true
    }
    pub fn observing(&self) -> bool {
        self.watch.is_some()
    }
    fn reading(&self) -> bool {
        self.reader.value.is_some() && self.reader.parked.is_none()
    }
    /// Only the visible overlay needs the shell's faster redraw cadence.
    pub fn counting(&self) -> bool {
        self.tracing.is_some_and(|policy| policy.overlay) && self.reading()
    }
    pub fn overlay(&self, s: &Settings) -> Option<Overlay> {
        let fps = self.reader.rate();
        if !self.show_fps(s) || fps == 0 || fps == u32::MAX {
            return None;
        }
        Some(Overlay {
            fps,
            stats: self.stats,
            scale: self.profile.scale,
            color: self.profile.color,
        })
    }
}

#[derive(Default, Clone, Copy, PartialEq, Debug)]
struct Stats {
    cpu: Option<i32>,
    gpu: Option<i32>,
    system: Option<i32>,
    gpu_temp: Option<i32>,
    ram: Option<i32>,
    ping: Option<u32>,
}
impl Stats {
    fn from_snapshot(s: &Snapshot) -> Self {
        let valid = |v: f32| v.is_finite().then(|| v.round() as i32);
        Self {
            ram: (s.memory.total > 0)
                .then(|| s.memory.percent())
                .and_then(valid),
            ping: s.ping.ms,
            cpu: s.cpu.and_then(valid),
            gpu: s.gpu_load().and_then(valid),
            system: s.thermal_zone.as_ref().and_then(|z| valid(z.celsius)),
            // Keep the load and temperature on this single GPU label
            // tied to one adapter. Alerts still track the hottest card.
            gpu_temp: s.busiest_gpu().and_then(|card| card.temp_c).and_then(valid),
        }
    }
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Overlay {
    fps: u32,
    stats: Stats,
    scale: Option<f32>,
    color: Option<u32>,
}
impl Overlay {
    pub(crate) fn sample() -> Self {
        Self {
            fps: 144,
            scale: None,
            color: None,
            stats: Stats {
                cpu: Some(38),
                system: Some(51),
                gpu: Some(82),
                gpu_temp: Some(69),
                ram: Some(58),
                ping: Some(32),
            },
        }
    }

    fn groups(&self, s: &Settings, th: &Theme) -> Vec<(String, Color)> {
        let fps = self
            .color
            .map(pixo_ui::rgb)
            .or_else(|| s.fps_color.as_deref().and_then(Color::parse))
            .unwrap_or(th.fps);
        let mut labels = vec![(format!("{} FPS", self.fps), fps)];
        let color = |v: &Option<String>| v.as_deref().and_then(Color::parse).unwrap_or(th.ink);
        let temp = |c: i32| {
            if s.temp_unit == "f" {
                format!("{:.0}°F", c as f32 * 1.8 + 32.)
            } else {
                format!("{c}°C")
            }
        };
        if let Some(load) = self.stats.cpu.filter(|_| s.fps_cpu) {
            labels.push((format!("CPU {load}%"), color(&s.fps_cpu_color)));
        }
        // ACPI thermal zones do not identify the CPU package on this machine.
        if let Some(c) = self.stats.system.filter(|_| s.fps_cpu_temp) {
            labels.push((format!("SYS {}", temp(c)), color(&s.fps_cpu_temp_color)));
        }
        if let Some(load) = self.stats.gpu.filter(|_| s.fps_gpu) {
            labels.push((format!("GPU {load}%"), color(&s.fps_gpu_color)));
        }
        if let Some(c) = self.stats.gpu_temp.filter(|_| s.fps_gpu_temp) {
            labels.push((format!("GPU {}", temp(c)), color(&s.fps_gpu_temp_color)));
        }
        if let Some(v) = self.stats.ram.filter(|_| s.fps_ram) {
            labels.push((format!("RAM {v}%"), color(&s.fps_ram_color)));
        }
        if let Some(ms) = self.stats.ping.filter(|_| s.fps_ping) {
            labels.push((format!("{ms} ms"), color(&s.fps_ping_color)));
        }
        labels
    }
    pub fn target(&self, s: &Settings, th: &Theme, g: &pixo_ui::Gfx) -> Size {
        let scale = self.scale.unwrap_or(s.fps_scale as f32).clamp(0.7, 1.6);
        let style = th.number(10.5 * scale).semibold().tabular();
        let mut width = 8. * scale;
        for (label, _) in self.groups(s, th) {
            let w = g.measure(&label, &style, f32::INFINITY).w.ceil();
            width += w + 8. * scale;
        }
        let (min, h) = if th.is_neon() { (46., 16.) } else { (54., 18.) };
        size(
            ((width / 8.).ceil() * 8.).max(min * scale).min(560.),
            h * scale,
        )
    }
    pub fn draw(&self, ui: &mut Ui, body: Rect, s: &Settings, th: &Theme) {
        let scale = self.scale.unwrap_or(s.fps_scale as f32).clamp(0.7, 1.6);
        let style = th.number(10.5 * scale).semibold().tabular().middle();
        let groups = self.groups(s, th);
        let gap = 8. * scale;
        let widths: Vec<_> = groups
            .iter()
            .map(|(text, _)| ui.cv.measure(text, &style, f32::INFINITY).w.ceil())
            .collect();
        let mut x = body.cx() - (widths.iter().sum::<f32>() + gap * (groups.len() - 1) as f32) / 2.;
        ui.push_clip(body);
        let fit = (body.w / (2. * (body.cx() - x) + 8. * scale)).clamp(0.01, 1.);
        ui.push_zoom(fit, pixo_ui::pt(body.cx(), body.cy()));
        for (i, ((text, color), w)) in groups.into_iter().zip(widths).enumerate() {
            if i > 0 {
                ui.cv.fill_rect(
                    rect(x - gap / 2., body.cy() - 4. * scale, 1., 8. * scale),
                    th.ink.a(0.24),
                );
            }
            ui.cv.text(
                &text,
                rect(x, body.y, w, body.h),
                &style.clone().color(color),
            );
            x += w + gap;
        }
        ui.pop();
        ui.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retry_once_after_three_seconds_of_silence() {
        let mut silence = Silence::default();
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        assert!(!silence.needs_retry(0, start));
        assert_eq!(silence.cadence(at(2)), Duration::from_millis(500));
        assert!(silence.needs_retry(0, at(3)));
        assert!(!silence.needs_retry(0, at(60)));
        assert!(!silence.needs_retry(60, at(61)));
        assert_eq!(silence.cadence(at(61)), Duration::from_millis(50));
        assert!(!silence.needs_retry(0, at(62)));
        assert!(silence.needs_retry(0, at(65)));
    }
    #[test]
    fn parked_reader_cannot_show_old_frames_or_follow_a_different_process() {
        let pid = std::process::id();
        let h = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid).unwrap() };
        let (tx, rx) = mpsc::channel();
        // No tracing in this test. Inspect commands on the receiving end.
        let mut reader = Reader {
            tx: Some(tx),
            value: Some(Arc::new(AtomicU32::new(120))),
            process: Some((pid, unsafe { OwnedHandle::from_raw_handle(h.0) })),
            parked: None,
            worker: None,
        };
        reader.park(1.);
        assert_eq!(reader.rate(), 0);
        assert!(matches!(rx.try_recv(), Ok(Request::Park)));
        assert!(!reader.resume(pid + 1));
        reader.expire(60.);
        assert!(reader.resume(pid));
        assert_eq!(reader.rate(), 0);
        let Request::Resume(v) = rx.try_recv().unwrap() else {
            panic!()
        };
        v.store(95, Relaxed);
        assert_eq!(reader.rate(), 95);
        reader.park(61.);
        reader.expire(123.);
        assert!(!reader.resume(pid));
        assert!(reader.process.is_none());
    }

    #[test]
    fn no_game_counter_without_real_frames() {
        let mut s = Settings::default();
        s.game_stats = true;
        let mut t = Tracker::default();
        assert!(t.overlay(&s).is_none());
        let rate = Arc::new(AtomicU32::new(0));
        t.reader.value = Some(rate.clone());
        assert!(t.overlay(&s).is_none());
        rate.store(121, Relaxed);
        assert_eq!(t.overlay(&s).unwrap().fps, 121);
        s.game_stats = false;
        assert!(t.overlay(&s).is_none());
    }

    #[test]
    fn focus_and_lock_pause_time_without_splitting_the_process() {
        let mut t = Tracker::default();
        let pid = std::process::id();
        let mut game = Game::new(pid, Some(r"C:\Games\Example.exe".into()), "Example".into());
        game.recording = Some(Recording::new(("test".into(), "Example".into())));
        t.running.push(game);
        t.focused = true;
        t.advance(3., true);
        t.blur();
        t.advance(7., true);
        t.advance(11., true);
        assert_eq!(t.active_game(), Some((pid, r"C:\Games\Example.exe")));
        assert!(!t.game_focused());
        t.detect(pid, false, true, &Settings::default());
        t.advance(15., true);
        t.suspend();
        t.advance(18., true);
        assert_eq!(t.running.len(), 1);
        assert!(t.take_report().is_none());
        let summary = t.running.pop().unwrap().finish().unwrap();
        assert_eq!(summary.seconds, 7);
        assert_eq!(summary.fps, None);
    }

    #[test]
    fn history_alone_shares_the_reader_without_enabling_overlay_redraws() {
        let mut s = Settings::default();
        s.game_stats = false;
        s.gaming_history = true;
        let mut t = Tracker::default();
        let (tx, rx) = mpsc::channel();
        t.reader.tx = Some(tx);
        t.reader.value = Some(Arc::new(AtomicU32::new(60)));
        t.running.push(Game::new(
            std::process::id(),
            Some(r"C:\Games\Example.exe".into()),
            "Example".into(),
        ));
        t.focused = true;
        t.trace(&s, false);
        assert!(matches!(rx.try_recv(), Ok(Request::Capture(Some(_)))));
        assert!(t.live_session().is_some());
        assert!(t.overlay(&s).is_none());
        assert!(!t.counting());
        s.game_stats = true;
        t.trace(&s, false);
        assert_eq!(t.overlay(&s).unwrap().fps, 60);
        assert!(t.counting());
        s.gaming_history = false;
        t.advance(0., false);
        t.trace(&s, false);
        assert!(t.live_session().is_none());
        assert_eq!(t.overlay(&s).unwrap().fps, 60);
    }

    #[test]
    fn per_game_overlay_override_ends_on_blur() {
        let mut s = Settings::default();
        s.game_stats = false;
        let mut t = Tracker::default();
        t.reader.value = Some(Arc::new(AtomicU32::new(80)));
        t.profile.fps = Some(true);
        t.profile.scale = Some(1.45);
        t.profile.color = Some(0x123456);
        let overlay = t.overlay(&s).unwrap();
        assert_eq!(overlay.scale, Some(1.45));
        assert_eq!(
            overlay.groups(&s, &Theme::for_key("mono", 12))[0].1,
            pixo_ui::rgb(0x123456)
        );
        t.profile.hide_notch = true;
        assert!(t.overlay(&s).is_none());
        t.blur();
        assert!(t.overlay(&s).is_none());
        assert!(!s.game_stats);
    }
    #[test]
    fn all_metrics_fit_the_overlay_across_themes() {
        pixo_ui::win::init_com();
        let g = pixo_ui::Gfx::new(true).unwrap();
        let off = g.offscreen(560, 48, 1.).unwrap();
        let mut s = Settings::default();
        s.fps_cpu = true;
        s.fps_gpu = true;
        s.fps_gpu_temp = true;
        s.fps_cpu_temp = true;
        s.fps_ping = true;
        s.fps_ram = true;
        s.temp_unit = "f".into();
        let overlay = Overlay {
            fps: 144,
            scale: None,
            color: None,
            stats: Stats {
                cpu: Some(100),
                gpu: Some(100),
                system: Some(90),
                gpu_temp: Some(90),
                ram: Some(100),
                ping: Some(1024),
            },
        };
        for theme in ["mono", "neon", "g6"] {
            let th = Theme::for_key(theme, 12);
            for k in [0.7, 0.85, 1., 1.2, 1.4, 1.6] {
                s.fps_scale = k;
                let d = overlay.target(&s, &th, &g);
                assert!(d.w <= 560. && d.h <= 48.);
                let mut state = Default::default();
                let mut input = Default::default();
                let mut ui = Ui::begin(off.begin(&g), &mut input, &mut state, 1.);
                overlay.draw(&mut ui, rect(0., 0., d.w, d.h), &s, &th);
                off.end(&g, ui.end()).unwrap();
            }
        }
    }
    #[test]
    fn fps_colors_and_optional_readings_are_independent() {
        let th = Theme::for_key("mono", 12);
        let mut s = Settings::default();
        let mut overlay = Overlay::sample();
        assert_eq!(overlay.groups(&s, &th).len(), 1);
        s.fps_ram = true;
        s.fps_ping = true;
        s.fps_gpu = true;
        s.fps_gpu_temp = true;
        s.fps_cpu_temp = true;
        s.fps_color = Some("#FFE36B".into());
        s.fps_gpu_temp_color = Some("#78DEFF".into());
        let labels = overlay.groups(&s, &th);
        assert_eq!(labels[0].1, Color::parse("#FFE36B").unwrap());
        assert_eq!(labels[2].1, th.ink);
        assert_eq!(labels[3].1, Color::parse("#78DEFF").unwrap());
        assert_eq!(labels[4].0, "RAM 58%");
        assert_eq!(labels[5].0, "32 ms");
        overlay.stats = Stats::from_snapshot(&Snapshot::default());
        assert_eq!(overlay.groups(&s, &th).len(), 1);
    }

    #[test]
    fn overlay_keeps_temperature_with_the_busy_card() {
        let mut snapshot = Snapshot::default();
        snapshot.gpus = vec![
            pixo_hw::Gpu {
                load: Some(8.),
                temp_c: Some(85.),
                ..Default::default()
            },
            pixo_hw::Gpu {
                load: Some(71.),
                temp_c: Some(57.),
                ..Default::default()
            },
        ];
        let stats = Stats::from_snapshot(&snapshot);
        assert_eq!((stats.gpu, stats.gpu_temp), (Some(71), Some(57)));
        snapshot.gpus[1].temp_c = None;
        assert_eq!(Stats::from_snapshot(&snapshot).gpu_temp, None);
        assert_eq!(snapshot.gpu_temp(), Some(85.));
    }

    #[test]
    fn missing_measurements_do_not_report_zero() {
        let th = Theme::for_key("mono", 10);
        let mut s = Settings::default();
        s.fps_cpu = true;
        s.fps_gpu = true;
        s.fps_gpu_temp = true;
        s.fps_cpu_temp = true;
        let mut overlay = Overlay {
            fps: 120,
            scale: None,
            color: None,
            stats: Stats::default(),
        };
        assert_eq!(overlay.groups(&s, &th).len(), 1);
        overlay.stats = Stats {
            cpu: Some(0),
            gpu: None,
            system: Some(55),
            gpu_temp: Some(60),
            ..Default::default()
        };
        s.temp_unit = "f".into();
        let labels = overlay.groups(&s, &th);
        assert_eq!(labels[1].0, "CPU 0%");
        assert_eq!(labels[2].0, "SYS 131°F");
        assert_eq!(labels[3].0, "GPU 140°F");
    }
}
