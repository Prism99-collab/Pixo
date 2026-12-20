//! Foreground game policy. Never start a trace for an unclassified app.
//! Trace startup/shutdown can block. One lazy worker serializes the two, and
//! each target gets an independent result so late frames cannot cross games.
use pixo_core::settings::Settings;
use pixo_hw::{
    fps::FrameCounter,
    game::{classify, Probe, Verdict, Window},
    Level, Monitor, Snapshot,
};
use pixo_kit::Theme;
use pixo_ui::{rect, size, Color, Rect, Size, Ui};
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
                            Ok(Request::Park) => {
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
}
impl Drop for Reader {
    fn drop(&mut self) {
        self.tx.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[derive(Default)]
pub struct Tracker {
    target: Option<(u32, bool)>,
    hosted: Option<u32>,
    reader: Reader,
    probe: Option<Probe>,
    watch: Option<u32>,
    ping_enabled: bool,
    sensors: u64,
    checked: f64,
    started: f64,
    stats: Stats,
}
impl Tracker {
    pub fn suspend(&mut self) {
        self.reader.stop();
        self.probe = None;
    }

    /// Check only when foreground PID or coverage changes. A missing executable
    /// and missing process name are insufficient evidence, even in fullscreen.
    pub fn foreground(
        &mut self,
        target: Option<(u32, bool)>,
        now: f64,
        hw: &Monitor,
        s: &Settings,
    ) -> bool {
        let target =
            target.filter(|(pid, _)| s.game_stats && *pid != 0 && *pid != std::process::id());
        if !s.game_stats {
            self.suspend();
        }
        self.reader.expire(now);
        if self.target != target {
            self.target = target;
            self.hosted = None;
            self.reader.park(now);
            self.probe = None;
            self.stats = Stats::default();
            if let Some((pid, full)) = target {
                let mut path = pixo_hw::process_path(pid);
                let mut pid = pid;
                if path
                    .as_deref()
                    .and_then(|p| std::path::Path::new(p).file_name())
                    .is_some_and(|p| p.eq_ignore_ascii_case("ApplicationFrameHost.exe"))
                {
                    pid = hosted_pid(pid);
                    self.hosted = Some(pid);
                    path = pixo_hw::process_path(pid);
                }
                let name = path
                    .as_deref()
                    .and_then(|s| std::path::Path::new(s).file_stem())
                    .and_then(|s| s.to_str())
                    .map(str::to_owned)
                    .or_else(|| pixo_hw::process_name(pid));
                if let Some(name) = name.filter(|n| !n.is_empty() && !self.reader.resume(pid)) {
                    let window = Window {
                        fullscreen: full,
                        covers_screen: true,
                        exclusive: full && exclusive(),
                    };
                    match classify(path.as_deref(), &name, window) {
                        Verdict::Game => self.reader.start(pid),
                        Verdict::Probe if FrameCounter::new().ready() => {
                            self.probe = Some(Probe::default())
                        }
                        _ => {}
                    }
                }
            }
        }
        let target = target.map(|(pid, full)| (self.hosted.unwrap_or(pid), full));
        if self.watch.is_some() && self.watch == target.map(|t| t.0) && now - self.checked >= 0.9 {
            self.checked = now;
            let snap = hw.snapshot();
            if snap.level != Level::Off && snap.sensors_seq != self.sensors {
                self.sensors = snap.sensors_seq;
                if let Some(probe) = &mut self.probe {
                    if let Some(verdict) = snap.watched_gpu.and_then(|g| probe.feed(g)) {
                        self.probe = None;
                        if verdict {
                            self.reader.start(self.watch.unwrap());
                        }
                    }
                } else {
                    self.stats = Stats::from_snapshot(&snap);
                }
            }
            if now - self.started > 24. {
                self.probe = None;
            }
        }
        if self.reader.rate() == u32::MAX {
            self.reader.stop();
        }
        let watch = target.map(|t| t.0).filter(|_| {
            self.probe.is_some()
                || self.counting() && (s.fps_cpu || s.fps_gpu || s.fps_cpu_temp || s.fps_gpu_temp || s.fps_ram || s.fps_ping)
        });
        let ping = watch.is_some() && self.counting() && s.fps_ping;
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
    pub fn counting(&self) -> bool {
        self.reader.value.is_some() && self.reader.parked.is_none()
    }
    pub fn overlay(&self, s: &Settings) -> Option<Overlay> {
        let fps = self.reader.rate();
        if !s.game_stats || fps == 0 || fps == u32::MAX {
            return None;
        }
        Some(Overlay {
            fps,
            stats: self.stats,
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
            ram: (s.memory.total > 0).then(|| s.memory.percent()).and_then(valid),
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
}
impl Overlay {
    pub(crate) fn sample() -> Self {
        Self {
            fps: 144,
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
        let fps = s.fps_color.as_deref().and_then(Color::parse).unwrap_or(th.fps);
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
        let scale = s.fps_scale.clamp(0.7, 1.6) as f32;
        let style = th.number(10.5 * scale).semibold().tabular();
        let mut width = 8. * scale;
        for (label, _) in self.groups(s, th) {
            let w = g.measure(&label, &style, f32::INFINITY).w.ceil();
            width += w + 8. * scale;
        }
        let (min, h) = if th.is_neon() { (46., 16.) } else { (54., 18.) };
        size(((width / 8.).ceil() * 8.).max(min * scale).min(560.), h * scale)
    }
    pub fn draw(&self, ui: &mut Ui, body: Rect, s: &Settings, th: &Theme) {
        let scale = s.fps_scale.clamp(0.7, 1.6) as f32;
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
            pixo_hw::Gpu { load: Some(8.), temp_c: Some(85.), ..Default::default() },
            pixo_hw::Gpu { load: Some(71.), temp_c: Some(57.), ..Default::default() },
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
