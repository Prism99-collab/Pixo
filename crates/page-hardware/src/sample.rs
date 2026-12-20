use super::*;
#[derive(Clone, Copy)]
pub enum Sample {
    Idle,
    Busy,
    Unavailable,
}

pub(super) fn make(which: Sample) -> (Snapshot, Chip, Vec<StrainEvent>) {
    let mut s = Snapshot::default();
    let mut chip = Chip::default();
    if !matches!(which, Sample::Unavailable) {
        let load = if matches!(which, Sample::Busy) {
            94.
        } else {
            7.
        };
        s.cpu = Some(load);
        s.level = Level::Full;
        s.cores = vec![load; 8];
        s.memory.total = 16 << 30;
        s.memory.used = if load > 90. { 14 << 30 } else { 5 << 30 };
        s.memory.available = s.memory.total - s.memory.used;
        chip.cpu_short = "Preview CPU".into();
        chip.cpu = chip.cpu_short.clone();
        chip.threads = 8;
        chip.cores = 4;
        s.apps.push(pixo_hw::App {
            name: "preview".into(),
            display: "Preview".into(),
            cpu: load * 0.8,
            memory: 750 << 20,
            ..Default::default()
        });
    }
    (s, chip, Vec::new())
}
pub(super) fn fill(hist: &mut Hist, s: &Snapshot) {
    let mut frame = s.clone();
    for i in 0..=150 {
        frame.cpu = s
            .cpu
            .map(|v| (v + (i as f32 * 0.35).sin() * 4.).clamp(0., 100.));
        hist.push(&pixo_hw::monitor::Trend::from_snapshot(&frame, i * 400));
    }
}
