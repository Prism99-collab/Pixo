//! Prints everything pixo-hw reads, once a second, to compare with Windows' own tools.
//!
//!   probe [seconds]          every number at Full, each second (default 10 s)
//!   probe latency            time to first Overview readings, without printing personal data
//!   probe quiet [seconds]    Full with nobody printing: only the sampler's own CPU cost
//!   probe overview [seconds]  Full with the overview subpage active
//!   probe light [seconds]    the same at Light
//!   probe fps <pid> [seconds]  counts a process's frames (dwm's pid: the desktop's own frames)
//!   probe watch <pid> [seconds]  Light + one watched process's GPU share

use pixo_hw::{fps, hwinfo, Level, Monitor, Snapshot};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

/// This process's CPU time so far (kernel + user), in seconds.
fn cpu_seconds() -> f64 {
    let (mut made, mut left, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    unsafe { _ = GetProcessTimes(GetCurrentProcess(), &mut made, &mut left, &mut kernel, &mut user) };
    let ticks = |t: FILETIME| ((t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64) as f64;
    (ticks(kernel) + ticks(user)) / 1e7
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn QueryProcessCycleTime(process: isize, cycles: *mut u64) -> i32;
}

/// The same, counted by the processor itself (cycles ÷ the base clock): Windows' tick-sampled times above
/// misjudge a thread that wakes with the timer for a millisecond.
fn cycle_seconds() -> f64 {
    let mut c = 0u64;
    unsafe { _ = QueryProcessCycleTime(GetCurrentProcess().0 as isize, &mut c) };
    c as f64 / (hwinfo::chip().base_mhz as f64 * 1e6)
}

fn gb(bytes: u64) -> f64 {
    bytes as f64 / 1073741824.0
}

fn mb(bytes: u64) -> f64 {
    bytes as f64 / 1048576.0
}

fn opt<T: std::fmt::Display>(v: Option<T>, unit: &str) -> String {
    v.map(|v| format!("{v:.1}{unit}")).unwrap_or_else(|| "–".into())
}

fn clock() -> String {
    let t = pixo_core::time::local_now();
    format!("{:02}:{:02}:{:02}.{:03}", t.hour, t.minute, t.second, t.millis)
}

fn print(s: &Snapshot) {
    println!("── {} · reading {} (sensors {}, apps {}) · up {} s", clock(), s.seq, s.sensors_seq, s.apps_seq, s.uptime_s);
    println!("cpu    {} ({:?}) · {} MHz", opt(s.cpu, "%"), s.cpu_source, opt(s.cpu_mhz, ""));
    println!("cores  {}", s.cores.iter().map(|c| format!("{c:.0}")).collect::<Vec<_>>().join(" "));
    let m = &s.memory;
    println!(
        "memory {:.2} / {:.2} GB in use ({:.1}%) · available {:.2} GB · cached {} · committed {:.1} / {:.1} GB",
        gb(m.used), gb(m.total), m.percent(), gb(m.available), m.cached.map(|c| format!("{:.2} GB", gb(c))).unwrap_or_else(|| "–".into()), gb(m.commit), gb(m.commit_limit)
    );
    for g in &s.gpus {
        println!(
            "gpu    {} [{}{:#x}] load {} · {} · dedicated {:.0} / {:.0} MB · shared {:.0} / {:.0} MB",
            g.name, if g.discrete { "discrete, " } else { "" }, g.luid, opt(g.load, "%"), opt(g.temp_c, "°C"),
            mb(g.dedicated_used), mb(g.dedicated_total), mb(g.shared_used), mb(g.shared_total)
        );
    }
    println!("gpu    busiest {} · hottest {} · watched process {}", opt(s.gpu_load(), "%"), opt(s.gpu_temp(), "°C"), opt(s.watched_gpu, "%"));
    match &s.thermal_zone {
        Some(z) => println!("zone   {} {:.1}°C", z.name, z.celsius),
        None => println!("zone   –"),
    }
    match &s.net.adapter {
        Some(a) => println!(
            "net    {} ({}{}, {} Mbps) · down {:.1} KB/s · up {:.1} KB/s · {}",
            a.name, a.description, if a.wifi { ", Wi-Fi" } else { "" }, opt(a.link_mbps, ""), s.net.down_bps / 1024.0, s.net.up_bps / 1024.0, s.net.local_ip.as_deref().unwrap_or("–")
        ),
        None => println!("net    offline: {}", s.net.online),
    }
    println!("ping   {} · typical {} · jitter {}", opt(s.ping.ms, " ms"), opt(s.ping.typical_ms, " ms"), opt(s.ping.jitter_ms, " ms"));
    match &s.battery {
        Some(b) => println!(
            "power  {} · {} · {} W · {} / {} Wh (design {} Wh, health {}, cycles {:?}) · left {:?} s · to full {:?} s",
            opt(b.percent, "%"), if b.on_ac { if b.charging { "charging" } else { "plugged in" } } else { "on battery" }, opt(b.rate_w, ""),
            opt(b.remaining_wh, ""), opt(b.full_wh, ""), opt(b.design_wh, ""), opt(b.health_pct, "%"), b.cycles, b.time_left_s, b.time_to_full_s
        ),
        None => println!("power  no battery"),
    }
    let top = |by: fn(&pixo_hw::App) -> f64, n: usize| {
        let mut v: Vec<&pixo_hw::App> = s.apps.iter().collect();
        v.sort_by(|a, b| by(b).total_cmp(&by(a)));
        v.into_iter().take(n).map(|a| format!("{} ×{} {:.1}% cpu {:.1}% gpu {:.0} MB{}", a.display, a.count, a.cpu, a.gpu, mb(a.memory), if a.can_end { "" } else { " (kept)" })).collect::<Vec<_>>().join(" | ")
    };
    if !s.apps.is_empty() {
        println!("apps   by cpu: {}", top(|a| a.cpu as f64, 5));
        println!("       by gpu: {}", top(|a| a.gpu as f64, 3));
        println!("       by mem: {}", top(|a| a.memory as f64, 4));
    }
}

/// Measure delivery to the page, including the first usable counter deltas.
/// Do not pre-warm drivers or query hardware outside the normal monitor path.
fn latency() {
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let monitor = Monitor::new(std::sync::Arc::new(move || {
        let _ = tx.try_send(());
    }));
    monitor.set_app_view(pixo_hw::monitor::AppView::Overview);
    for pass in ["Cold", "Reopen"] {
        let mut seq = monitor.snapshot().seq;
        let mut times = [None; 7];
        let start = Instant::now();
        monitor.set_level(Level::Full);
        while let Some(left) = Duration::from_millis(3500).checked_sub(start.elapsed()) {
            if rx.recv_timeout(left).is_err() { break; }
            let Some(s) = monitor.snapshot_after(seq) else { continue };
            seq = s.seq;
            if s.level != Level::Full { continue; }
            let elapsed = start.elapsed().as_millis();
            let available = [
                s.memory.total > 0, s.cpu.is_some(), s.net.adapter.is_some(),
                !s.apps.is_empty(), !s.drives.is_empty(), s.gpu_load().is_some(), s.net.ready && s.net.online,
            ];
            for (time, ready) in times.iter_mut().zip(available) {
                if ready { time.get_or_insert(elapsed); }
            }
        }
        println!("{pass}  (time to first available value, including cached readings)");
        for (name, ms) in ["RAM", "CPU", "Adapter", "Apps", "Drives", "GPU", "Network rates"].into_iter().zip(times) {
            let value = ms.map_or_else(|| "unavailable".into(), |n| format!("{n} ms"));
            println!("  {name:<14} {value}");
        }
        if pass == "Cold" {
            monitor.set_level(Level::Light);
            std::thread::sleep(Duration::from_millis(750));
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = args.first().map(String::as_str).unwrap_or("");
    let number = |i: usize| args.get(i).and_then(|a| a.parse::<u64>().ok());

    if mode == "latency" { return latency(); }
    if mode == "fps" {
        let pid = number(1).unwrap_or(0) as u32;
        println!("this account can count frames itself: {}", fps::account_can_trace());
        let mut f = fps::FrameCounter::new();
        println!("ready: {} · helper alive: {}", f.ready(), f.helper_alive());
        let began = Instant::now();
        println!("start({pid}) [{:?}]: {}", pixo_hw::process_name(pid), f.start(pid));
        println!("  (took {:.0} ms)", began.elapsed().as_secs_f64() * 1000.0);
        for _ in 0..number(2).unwrap_or(5) * 2 {
            std::thread::sleep(Duration::from_millis(500));
            println!("  {} fps {:?}", clock(), f.read().map(|r| (r * 10.0).round() / 10.0));
        }
        let began = Instant::now();
        f.stop();
        println!("stopped in {:.0} ms · cpu used {:.3} s", began.elapsed().as_secs_f64() * 1000.0, cpu_seconds());
        return;
    }

    let chip = hwinfo::chip();
    println!("chip   {} ({}) · {} cores, {} threads · base {} MHz · {:.1} GB", chip.cpu, chip.cpu_short, chip.cores, chip.threads, chip.base_mhz, gb(chip.ram_bytes));
    println!("nvapi  {:?} °C (the fallback, asked directly)", pixo_hw::nvapi_temperature());

    let quiet = matches!(mode, "quiet" | "light" | "overview");
    let seconds = if mode.is_empty() || mode.parse::<u64>().is_ok() { number(0) } else { number(if mode == "watch" { 2 } else { 1 }) }.unwrap_or(10);
    let monitor = Monitor::new(pixo_core::no_wake());
    if mode == "overview" { monitor.set_app_view(pixo_hw::monitor::AppView::Overview); }
    monitor.set_level(if matches!(mode, "light" | "watch") { Level::Light } else { Level::Full });
    if mode == "watch" {
        monitor.watch_process(number(1).map(|p| p as u32));
    }
    // (the first second opens the counters: the steady cost is measured after it)
    std::thread::sleep(Duration::from_millis(1500));
    let (cpu0, cyc0, t0, seq0) = (cpu_seconds(), cycle_seconds(), Instant::now(), monitor.snapshot().seq);
    for _ in 0..seconds {
        if !quiet {
            print(&monitor.snapshot());
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    let (used, cycled, wall, s) = (cpu_seconds() - cpu0, cycle_seconds() - cyc0, t0.elapsed().as_secs_f64(), monitor.snapshot());
    if quiet {
        print(&s);
    }
    for d in &s.drives {
        println!("drive  {} [{}] {:?} · {:.1} GB used of {:.1} · {:.1} GB free", d.name, d.label, d.kind, gb(d.used()), gb(d.total), gb(d.free));
    }
    println!(
        "cost   {:.1} ms of CPU over {wall:.1} s ({} readings{}): {:.3}% of one core by GetProcessTimes, {:.3}% by cycle count ({:.2} ms a reading) · since the start {:.0} ms",
        used * 1000.0, s.seq - seq0, if quiet { "" } else { ", printing included" }, used / wall * 100.0, cycled / wall * 100.0,
        cycled * 1000.0 / (s.seq - seq0).max(1) as f64, cpu_seconds() * 1000.0
    );
    let began = Instant::now();
    drop(monitor);
    println!("stopped in {:.0} ms", began.elapsed().as_secs_f64() * 1000.0);
}
