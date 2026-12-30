use super::*;
#[derive(Clone, Copy)]
pub enum Sample {
    Idle,
    Busy,
    Threads,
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
        if matches!(which, Sample::Threads) {
            chip.cores = 8;
            chip.threads = 16;
            s.cores = vec![18., 53., 31., 77., 43., 22., 58., 94., 62., 21., 33., 69., 41., 12., 52., 26.];
            s.cpu = Some(s.cores.iter().sum::<f32>() / s.cores.len() as f32);
            s.cpu_mhz = Some(3820.);
        }
        s.net = pixo_hw::Net {
            ready: true,
            online: true,
            down_bps: 1_650_000.,
            up_bps: 320_000.,
            adapter: Some(pixo_hw::Adapter {
                name: "Wi-Fi".into(),
                description: "Wireless adapter".into(),
                wifi: true,
                link_mbps: Some(866),
                rx_mbps: Some(1200),
                tx_mbps: Some(866),
            }),
            local_ip: Some("192.0.2.1".into()),
        };
        s.ping = pixo_hw::Ping {
            ms: Some(23),
            typical_ms: Some(20),
            jitter_ms: Some(3),
        };
        s.gpus.push(pixo_hw::Gpu {
            name: "Preview GPU".into(),
            short_name: "Preview GPU".into(),
            load: Some(load * 0.52),
            temp_c: Some(69.),
            dedicated_used: 3 << 30,
            dedicated_total: 8 << 30,
            shared_used: 1 << 30,
            shared_total: 8 << 30,
            ..Default::default()
        });
        s.uptime_s = 8420;
        s.apps.push(pixo_hw::App {
            name: "preview".into(),
            display: "Preview".into(),
            cpu: load * 0.8,
            memory: 750 << 20,
            gpu: 31.,
            count: 3,
            io: Some([1560000, 154000]),
            ..Default::default()
        });
    }
    let mut events = Vec::new();
    if matches!(which, Sample::Busy) {
        s.battery = Some(pixo_hw::Battery { percent: Some(78), health_pct: Some(94.), time_left_s: Some(7600), rate_w: Some(-10.), ..Default::default() });
        s.thermal_zone = Some(pixo_hw::ThermalZone { name:"Preview".into(), celsius:53. });
        for (i, name) in ["Editor", "Browser", "Studio", "Files", "Chat"]
            .iter()
            .enumerate()
        {
            s.apps.push(pixo_hw::App {
                name: name.to_lowercase(),
                display: name.to_string(),
                count: 2,
                cpu: 7. / (i + 1) as f32,
                gpu: 4. / (i + 1) as f32,
                memory: (256 << 20) / (i + 1) as u64,
                io: Some([540000 / (i + 1) as u64, 16000 * i as u64]),
                ..Default::default()
            });
        }
        let end = pixo_core::time::now_unix();
        let at = |age| pixo_core::time::iso_utc(end - age);
        events.push(StrainEvent {
            at: at(0),
            key: "cpu".into(),
            name: "CPU".into(),
            unit: "%".into(),
            value: 94.,
            line: 90.,
            seconds: 15,
            before: (1..=60)
                .rev()
                .map(|age| pixo_hw::strain::StrainSample {
                    at: at(age),
                    cpu: if age < 15 {
                        94.
                    } else {
                        44. + (age as f64 * 0.46).sin() * 23.
                    },
                    ram: 86.,
                    gpu: Some(48.),
                    ..Default::default()
                })
                .collect(),
            now: pixo_hw::strain::StrainSample {
                at: at(0),
                cpu: 94.,
                ram: 87.,
                gpu: Some(49.),
                ..Default::default()
            },
            ..Default::default()
        });
    }
    (s, chip, events)
}
pub(super) fn fill(hist: &mut Hist, s: &Snapshot) {
    let mut frame = s.clone();
    for i in 0..=150 {
        frame.cpu = s
            .cpu
            .map(|v| (v + (i as f32 * 0.35).sin() * 4.).clamp(0., 100.));
        frame.net.down_bps = s.net.down_bps;
        frame.net.up_bps = s.net.up_bps;
        let k = i as f64;
        if matches!(s.cpu, Some(n) if n > 90.) && i < 150 {
            frame.net.down_bps *= 0.6 + (k * 0.18).sin() * 0.35 + (k * 0.43).cos() * 0.19;
            frame.net.up_bps *= 1. + (k * 0.26).cos() * 0.85;
            frame.cpu = Some(54. + (k as f32 * 0.17).sin() * 28. + (k as f32 * 0.39).cos() * 16.);
            if let Some(z) = &mut frame.thermal_zone { z.celsius = 53. + (k as f32 * 0.07).sin()*6.; }
            frame.gpus[0].load = Some(34. + (k as f32 * 0.13).sin() * 25.);
            frame.gpus[0].temp_c = Some(68. + (k as f32 * 0.04).sin() * 22.);
        }
        hist.push(&pixo_hw::monitor::Trend::from_snapshot(&frame, i * 400));
    }
}
