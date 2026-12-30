//! Session aggregates. Raw frame times never reach disk. Reuse Pixo's sensor
//! snapshots and the FPS worker; no additional sampling thread or timer.
use pixo_hw::{
    fps::{FrameCounter, FrameCursor},
    Snapshot,
};
use pixo_page_gaming::history::{Point, Session, MAX_POINTS};
use std::sync::{Arc, Mutex};

#[derive(Default, Clone, Copy)]
struct Sum {
    total: f64,
    n: u64,
}

impl Sum {
    fn add(&mut self, v: f64) {
        self.total += v;
        self.n += 1;
    }
    fn merge(&mut self, other: Self) {
        self.total += other.total;
        self.n += other.n;
    }
    fn average(self) -> Option<f32> {
        (self.n != 0).then(|| (self.total / self.n as f64) as f32)
    }
    fn fps(self) -> Option<f32> {
        (self.n >= 2 && self.total > 0.).then(|| (self.n as f64 / self.total) as f32)
    }
}

#[derive(Default)]
struct Frames {
    all: Sum,
    recent: Sum,
    bins: Vec<Sum>,
    stutters: u32,
    baseline: f64,
    warmup: u8,
}

impl Frames {
    fn add(&mut self, dt: f64) {
        self.all.add(dt);
        self.recent.add(dt);
        // Each bin holds exact sums. Retain eight significant bits in the
        // microsecond index (under 1920 bins even at the 2-second cutoff). Only
        // a bin straddling the slowest 1% boundary needs interpolation.
        let micros = (dt * 1e6).round() as u32;
        let shift = (32 - micros.leading_zeros()).saturating_sub(8);
        let bin = ((micros >> shift) + shift * 128) as usize;
        if self.bins.len() <= bin {
            self.bins.resize(bin + 1, Sum::default());
        }
        self.bins[bin].add(dt);
        // A frame at least 50 ms and at least twice the recent frame time.
        // Require a baseline so steady 15 FPS isn't a stream of stutters.
        if self.warmup >= 8 && dt >= 0.050 && dt >= 2. * self.baseline {
            self.stutters = self.stutters.saturating_add(1);
        }
        self.warmup = self.warmup.saturating_add(1).min(30);
        self.baseline += (dt - self.baseline) / f64::from(self.warmup);
    }
    fn low(&self) -> Option<f32> {
        if self.all.n < 100 {
            return None;
        }
        let wanted = self.all.n.div_ceil(100);
        let mut remaining = wanted;
        let mut duration = 0.;
        for bin in self.bins.iter().rev().filter(|b| b.n > 0) {
            let take = remaining.min(bin.n);
            duration += bin.total * take as f64 / bin.n as f64;
            remaining -= take;
            if remaining == 0 {
                break;
            }
        }
        Some((wanted as f64 / duration) as f32)
    }
}

pub(super) struct Capture {
    frames: Arc<Mutex<Frames>>,
    cursor: FrameCursor,
}
impl Capture {
    pub(super) fn drain(&mut self, reader: &FrameCounter) {
        let mut frames = self.frames.lock().unwrap_or_else(|e| e.into_inner());
        reader.intervals(&mut self.cursor, |dt| frames.add(dt));
    }
}

#[derive(Default, Clone, Copy)]
struct Window {
    at: u64,
    fps: Sum,
    metrics: [Sum; 7],
}

impl Window {
    fn merge(&mut self, other: Self) {
        self.at = other.at;
        self.fps.merge(other.fps);
        for (metric, sample) in self.metrics.iter_mut().zip(other.metrics) {
            metric.merge(sample);
        }
    }
    fn point(self) -> Point {
        let [cpu, gpu, ping, system_temp, gpu_temp, ram, vram] = self.metrics.map(Sum::average);
        Point {
            at: self.at,
            fps: self.fps.fps(),
            cpu,
            gpu,
            ping,
            system_temp,
            gpu_temp,
            ram,
            vram,
        }
    }
}

#[derive(Default)]
pub(super) struct Recording {
    pub id: String,
    pub name: String,
    seconds: f64,
    frames: Arc<Mutex<Frames>>,
    total: Window,
    peaks: [Option<f32>; 4],
    timeline: Vec<Window>,
    // Compact pairs of adjacent windows whenever the timeline fills.
    span: u64,
}

impl Recording {
    pub(super) fn new((id, name): (String, String)) -> Self {
        Self {
            id,
            name,
            span: 1,
            ..Self::default()
        }
    }
    pub(super) fn capture(&self) -> Capture {
        let mut frames = self.frames.lock().unwrap_or_else(|e| e.into_inner());
        frames.warmup = 0;
        Capture {
            frames: self.frames.clone(),
            cursor: FrameCursor::default(),
        }
    }
    pub(super) fn advance(&mut self, elapsed: f64) {
        // Foreground checks normally run every 250–400ms. Never count
        // resume from sleep or an unattended, suspended application.
        if (0.0..=5.0).contains(&elapsed) {
            self.seconds += elapsed;
        }
    }
    pub(super) fn sample(&mut self, snap: Option<&Snapshot>, ping: bool) {
        let recent =
            std::mem::take(&mut self.frames.lock().unwrap_or_else(|e| e.into_inner()).recent);
        let mut window = Window {
            at: self.seconds.round() as u64,
            fps: recent,
            ..Default::default()
        };
        if let Some(s) = snap {
            let gpu = s.busiest_gpu();
            let metrics = [
                s.cpu,
                gpu.and_then(|g| g.load),
                s.ping.ms.filter(|_| ping).map(|p| p as f32),
                s.thermal_zone.as_ref().map(|z| z.celsius),
                gpu.and_then(|g| g.temp_c),
                (s.memory.total > 0).then(|| s.memory.percent()),
                gpu.filter(|g| g.dedicated_total > 0)
                    .map(|g| 100. * g.dedicated_used as f32 / g.dedicated_total as f32),
            ];
            for (i, metric) in metrics.iter().enumerate() {
                if let Some(v) = metric.filter(|v| v.is_finite()) {
                    window.metrics[i].add(v as f64);
                    if i >= 3 {
                        let peak = &mut self.peaks[i - 3];
                        *peak = Some(peak.map_or(v, |p| p.max(v)));
                    }
                }
            }
        }
        self.total.merge(window);
        if window.at == 0 {
            return;
        }
        if self.timeline.len() == MAX_POINTS && window.at > self.span * MAX_POINTS as u64 {
            for i in 0..MAX_POINTS / 2 {
                let mut combined = self.timeline[2 * i];
                combined.merge(self.timeline[2 * i + 1]);
                self.timeline[i] = combined;
            }
            self.timeline.truncate(MAX_POINTS / 2);
            self.span *= 2;
        }
        if let Some(last) = self
            .timeline
            .last_mut()
            .filter(|last| last.at.div_ceil(self.span) == window.at.div_ceil(self.span))
        {
            last.merge(window);
        } else {
            self.timeline.push(window);
        }
    }
    pub(super) fn summary(&self) -> Session {
        let aggregate = self.total.point();
        let [system_temp, gpu_temp, ram, vram] = self.peaks;
        let frames = self.frames.lock().unwrap_or_else(|e| e.into_inner());
        let fps = frames.all.fps();
        Session {
            score: None,
            id: self.id.clone(),
            name: self.name.clone(),
            ended: pixo_core::time::now_unix().max(0) as u64,
            seconds: self.seconds.round() as u64,
            fps,
            low: frames.low(),
            stutters: fps.map(|_| frames.stutters),
            cpu: aggregate.cpu,
            gpu: aggregate.gpu,
            ping: aggregate.ping,
            system_temp,
            gpu_temp,
            ram,
            vram,
            points: self.timeline.iter().copied().map(Window::point).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slowest_percent_uses_frames_instead_of_overlay_samples() {
        let mut f = Frames::default();
        for _ in 0..99 {
            f.add(0.01);
        }
        assert_eq!(f.low(), None);
        for _ in 99..198 {
            f.add(0.01);
        }
        f.add(0.060);
        f.add(0.100);
        assert_eq!(f.stutters, 2);
        assert!((f.all.fps().unwrap() - 200. / 2.14).abs() < 0.001);
        assert_eq!(f.low(), Some(12.5));
        let mut slow = Frames::default();
        for _ in 0..200 {
            slow.add(1. / 15.);
        }
        assert_eq!(slow.stutters, 0);
    }

    #[test]
    fn compact_history_preserves_time_missing_values_and_peaks() {
        let mut r = Recording::new(("abc".into(), "Game".into()));
        let mut snap = Snapshot::default();
        snap.gpus.push(pixo_hw::Gpu {
            dedicated_used: 5,
            dedicated_total: 10,
            temp_c: Some(82.),
            ..Default::default()
        });
        snap.ping.ms = Some(21);
        snap.cpu = Some(40.);
        r.advance(10000.);
        r.advance(1.);
        r.sample(Some(&snap), false);
        snap.cpu = Some(0.);
        snap.gpus[0].temp_c = Some(45.);
        r.advance(1.);
        r.sample(Some(&snap), false);
        for _ in 2..36_000 {
            r.advance(1.);
            r.sample(None, false);
        }
        let s = r.summary();
        assert_eq!(s.seconds, 36_000);
        assert_eq!(s.cpu, Some(20.));
        assert_eq!(s.gpu_temp, Some(82.));
        assert_eq!(s.vram, Some(50.));
        assert_eq!(
            (s.fps, s.low, s.ram, s.ping, s.stutters),
            (None, None, None, None, None)
        );
        assert!(s.points.len() <= MAX_POINTS);
        assert_eq!(s.points[0].cpu, Some(20.));
        assert_eq!(s.points.last().unwrap().at, s.seconds);
    }
}
