//! Strain warnings ("Overload risk"): a watched reading that stays over its line for 20 s warns once, then that
//! target rests for six minutes. And their log: the last 60 warnings with what led to each, kept in the data
//! folder as `strain-log.json` (the same shape Pixo 2 wrote), plus a readable report, `strain-log.txt`.
//!
//! The watch is plain logic: the app feeds it readings from `Monitor::snapshot()` (each time `sensors_seq` moves)
//! and decides when not to (in a game, while the screen is off): then it calls `reset`.

use crate::procs::App;
use crate::Snapshot;
use pixo_core::time;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

/// What the watch looks at, each 0–100 or °C. `None`: this PC doesn't report it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Reading {
    pub cpu: f64,
    pub gpu: Option<f64>,
    pub ram: f64,
    pub gpu_temp: Option<f64>,
    pub zone_temp: Option<f64>,
}

impl Reading {
    /// `None` until the CPU has been measured once.
    pub fn from(s: &Snapshot) -> Option<Reading> {
        Some(Reading {
            cpu: s.cpu? as f64,
            gpu: s.gpu_load().map(f64::from),
            ram: s.memory.percent() as f64,
            gpu_temp: s.gpu_temp().map(f64::from),
            zone_temp: s.thermal_zone.as_ref().map(|z| z.celsius as f64),
        })
    }

    pub fn sample(&self, at: i64) -> StrainSample {
        StrainSample { at: time::iso_utc(at), cpu: self.cpu, gpu: self.gpu,
            ram: self.ram, gpu_temp: self.gpu_temp, zone_temp: self.zone_temp }
    }

    fn pick(&self, target: usize) -> Option<f64> {
        [Some(self.cpu), self.gpu, Some(self.ram), self.gpu_temp, self.zone_temp][target]
    }
}

pub struct Target {
    /// The key in settings and in the log. ("cputemp" is the thermal zone: the key is Pixo 2's, kept so old logs
    /// and settings still mean the same target.)
    pub key: &'static str,
    pub name: &'static str,
    pub unit: &'static str,
}

pub const TARGETS: [Target; 5] = [
    Target { key: "cpu", name: "CPU", unit: "%" },
    Target { key: "gpu", name: "GPU", unit: "%" },
    Target { key: "ram", name: "Memory", unit: "%" },
    Target { key: "gputemp", name: "GPU temperature", unit: "°C" },
    Target { key: "cputemp", name: "System temperature", unit: "°C" },
];

/// Each target's line; `None`: not watched. In `TARGETS` order.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Lines {
    pub cpu: Option<f64>,
    pub gpu: Option<f64>,
    pub ram: Option<f64>,
    pub gpu_temp: Option<f64>,
    pub zone_temp: Option<f64>,
}

impl Lines {
    fn get(&self, target: usize) -> Option<f64> {
        [self.cpu, self.gpu, self.ram, self.gpu_temp, self.zone_temp][target]
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Warning {
    pub key: &'static str,
    pub name: &'static str,
    pub unit: &'static str,
    pub value: f64,
    pub line: f64,
    /// How long it has been over its line.
    pub seconds: u32,
}

const OVER_MS: i64 = 19_500; // "20 s" (four readings 5 s apart), with room for a timer that fires a hair early
const REST_MS: i64 = 6 * 60_000;
const PAUSE_MS: i64 = 12_000;

#[derive(Default)]
pub struct StrainWatch {
    over_since: [Option<i64>; 5],
    rested_at: [Option<i64>; 5],
    fed_at: Option<i64>,
    history: VecDeque<StrainSample>,
    history_at: Option<i64>,
    latest: Option<StrainSample>,
}

impl StrainWatch {
    pub fn new() -> Self {
        Self::default()
    }

    /// One reading. `now_ms`: any steady clock (`pixo_core::time::tick_ms()`). At most one warning per call.
    pub fn feed(&mut self, r: &Reading, lines: &Lines, now_ms: u64) -> Option<Warning> {
        self.feed_at(r, lines, now_ms, time::now_unix())
    }

    pub fn feed_at(&mut self, r: &Reading, lines: &Lines, now_ms: u64, at: i64) -> Option<Warning> {
        let now = now_ms as i64;
        let gap = self.fed_at.map(|t| now - t);
        if gap.is_some_and(|g| g > PAUSE_MS) {
            self.over_since = [None; 5]; // the watch was paused: nothing is "still" over its line
        }
        self.fed_at = Some(now);
        // a reading stands for the time since the one before (5 s at the watch's usual pace)
        let step = gap.unwrap_or(5000).clamp(0, 5000);
        self.latest = Some(r.sample(at));
        // the last minute, one reading every 5 s, for the log
        if self.history_at.is_none_or(|t| now - t >= 4500) {
            self.history_at = Some(now);
            self.history.push_back(r.sample(at));
            while self.history.len() > 14 {
                self.history.pop_front();
            }
        }
        // Only emit one warning, but observe every recovery in this sample.
        let mut warning = None;
        for (i, t) in TARGETS.iter().enumerate() {
            let (Some(line), Some(value)) = (lines.get(i), r.pick(i)) else {
                self.over_since[i] = None;
                continue;
            };
            if !value.is_finite() || !line.is_finite() || value < line {
                self.over_since[i] = None;
                continue;
            }
            let lasted = now - *self.over_since[i].get_or_insert(now - step);
            if warning.is_some() || lasted < OVER_MS || self.rested_at[i].is_some_and(|at| now - at < REST_MS) {
                continue;
            }
            self.rested_at[i] = Some(now);
            self.over_since[i] = None;
            warning = Some(Warning { key: t.key, name: t.name, unit: t.unit, value, line, seconds: (lasted as f64 / 1000.0).round() as u32 });
        }
        warning
    }

    /// Forget what was over its line (a game came to the front, the screen went off, a line was moved).
    pub fn reset(&mut self) {
        self.over_since = [None; 5];
    }

    /// Something is over its line right now: worth reading who's behind it (`Monitor::track_apps`).
    pub fn any_over(&self) -> bool {
        self.over_since.iter().any(Option::is_some)
    }

    /// The last minute of readings, oldest first.
    pub fn history(&self) -> Vec<StrainSample> {
        self.history.iter().cloned().collect()
    }
}

// ───────────── the log ─────────────

/// One reading of the PC. A value the PC doesn't report is null.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct StrainSample {
    /// UTC, ISO 8601.
    pub at: String,
    pub cpu: f64,
    pub gpu: Option<f64>,
    pub ram: f64,
    pub gpu_temp: Option<f64>,
    /// The thermal zone (Pixo 2 called it the CPU temperature; the file keeps that name).
    #[serde(rename = "CpuTemp")]
    pub zone_temp: Option<f64>,
}

impl StrainSample {
    pub fn pick(&self, key: &str) -> Option<f64> {
        match key {
            "cpu" => Some(self.cpu),
            "gpu" => self.gpu,
            "ram" => Some(self.ram),
            "gputemp" => self.gpu_temp,
            "cputemp" => self.zone_temp,
            _ => None,
        }
    }
}

/// An app's share of the PC at the moment of a warning (all its processes together: "chrome" ×24).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct ProcUse {
    pub name: String,
    pub count: u32,
    pub cpu: f64,
    pub gpu: f64,
    pub memory_mb: u64,
}

/// One warning and everything around it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct StrainEvent {
    pub at: String,
    pub key: String,
    pub name: String,
    pub unit: String,
    pub value: f64,
    pub line: f64,
    pub seconds: u32,
    pub now: StrainSample,
    pub before: Vec<StrainSample>,
    pub top_cpu: Vec<ProcUse>,
    pub top_gpu: Vec<ProcUse>,
    pub top_memory: Vec<ProcUse>,
    pub foreground: Option<String>,
    /// null on a desktop.
    pub plugged_in: Option<bool>,
    pub battery: Option<i32>,
    pub power_mode: String,
    pub cpu_name: String,
    /// Logical processors.
    pub cores: u32,
    pub memory_gb: u64,
    pub causes: Vec<String>,
    pub seen: bool,
}

/// What only the app knows at the moment of a warning.
#[derive(Clone, Debug, Default)]
pub struct Context {
    /// The app in front ("chrome").
    pub foreground: Option<String>,
    pub plugged_in: Option<bool>,
    pub battery_percent: Option<i32>,
    /// "Balanced", "Performance"…
    pub power_mode: String,
}

fn round1(v: f32) -> f64 {
    (v as f64 * 10.0).round() / 10.0
}

/// The six apps doing the most CPU, GPU and memory work (from `Snapshot::apps`); idle ones are left out.
pub fn top_apps(apps: &[App]) -> (Vec<ProcUse>, Vec<ProcUse>, Vec<ProcUse>) {
    let all: Vec<ProcUse> = apps.iter().map(|a| ProcUse { name: a.name.clone(), count: a.count, cpu: round1(a.cpu), gpu: round1(a.gpu), memory_mb: a.memory >> 20 }).collect();
    let top = |by: fn(&ProcUse) -> f64, least: f64| {
        let mut v = all.clone();
        v.sort_by(|a, b| by(b).total_cmp(&by(a)));
        v.truncate(6);
        v.retain(|a| by(a) >= least);
        v
    };
    (top(|a| a.cpu, 0.5), top(|a| a.gpu, 0.5), top(|a| a.memory_mb as f64, 0.0))
}

fn share(a: &ProcUse) -> String {
    if a.count > 1 { format!("{} ×{}", a.name, a.count) } else { a.name.clone() }
}

/// The likely reasons, in plain words, from what was measured.
#[allow(clippy::too_many_arguments)]
pub fn explain(key: &str, value: f64, line: f64, now: &StrainSample, before: &[StrainSample], cpu: &[ProcUse], gpu: &[ProcUse], mem: &[ProcUse], plugged: Option<bool>, power_mode: &str) -> Vec<String> {
    let mut why = Vec::new();
    let top = |list: &[ProcUse], v: fn(&ProcUse) -> f64| list.iter().take(3).map(|a| format!("{} {:.0}%", share(a), v(a).round())).collect::<Vec<_>>().join(", ");
    // how it built up: steady, or a jump
    if before.len() >= 3 {
        let (first, mid) = (before[0].pick(key), before[before.len() / 2].pick(key));
        match (first, mid) {
            (Some(f), _) if value - f >= 25.0 => {
                let secs = time::parse_iso(&now.at).zip(time::parse_iso(&before[0].at)).map(|(a, b)| a - b).unwrap_or(0);
                why.push(format!("It rose fast: from {:.0} to {:.0} in about {secs} s.", f.round(), value.round()));
            }
            (Some(f), Some(m)) if f >= line * 0.9 && m >= line * 0.9 => why.push("It had already been high for the whole minute before.".into()),
            _ => {}
        }
    }
    match key {
        "cpu" => {
            if !cpu.is_empty() {
                why.push(format!("Busiest apps: {}.", top(cpu, |a| a.cpu)));
                if cpu[0].cpu >= value * 0.5 {
                    why.push(format!("{} alone was about half of it or more.", cpu[0].name));
                }
            }
            // protected processes (an antivirus scan, Windows Update, drivers) can't be looked into by any app
            if cpu.iter().map(|a| a.cpu).sum::<f64>() < value * 0.5 {
                why.push("Much of it was in system processes Windows keeps private (often an antivirus scan, Windows Update or a driver).".into());
            }
        }
        "gpu" => why.push(if gpu.is_empty() {
            "No single app stood out on the graphics card (a video, the desktop's effects, or several apps together).".into()
        } else {
            format!("The graphics card was used most by: {}.", top(gpu, |a| a.gpu))
        }),
        "ram" => {
            if !mem.is_empty() {
                let list: Vec<String> = mem.iter().take(3).map(|a| format!("{} {:.1} GB", share(a), a.memory_mb as f64 / 1024.0)).collect();
                why.push(format!("Biggest memory users: {}.", list.join(", ")));
            }
            why.push("Closing tabs or apps you're not using frees memory fastest.".into());
        }
        "cputemp" | "gputemp" => {
            let cpu_side = key == "cputemp";
            let (part, load, list) = if cpu_side { ("CPU", now.cpu, cpu) } else { ("GPU", now.gpu.unwrap_or(0.0), gpu) };
            if load >= 70.0 {
                let who = if list.is_empty() { String::new() } else { format!(", mostly {}", top(list, if cpu_side { |a| a.cpu } else { |a| a.gpu })) };
                why.push(format!("The heat came with heavy work: {part} at {:.0}%{who}.", load.round()));
            } else {
                why.push(format!("It was hot while the {part} was only at {:.0}%: the cooling may be struggling (blocked vents, dust, a soft surface under a laptop, a warm room).", load.round()));
            }
            if power_mode == "Performance" {
                why.push("The power mode was set to Performance, which lets it run hotter.".into());
            }
        }
        _ => {}
    }
    if plugged == Some(false) && matches!(key, "cpu" | "gpu") {
        why.push("It was on battery.".into());
    }
    why
}

/// A warning with its whole story, ready for `StrainLog::add`. `apps`: `Snapshot::apps` (read while the line was
/// crossed, thanks to `Monitor::track_apps`).
pub fn event(w: &Warning, watch: &StrainWatch, apps: &[App], ctx: Context) -> StrainEvent {
    let now = watch.latest.clone().unwrap_or_default();
    let at = now.at.clone();
    let end = time::parse_iso(&at).unwrap_or_default();
    let before: Vec<_> = watch.history.iter().filter(|s| time::parse_iso(&s.at)
        .is_some_and(|t| (end - 60..end).contains(&t))).cloned().collect();
    let (top_cpu, top_gpu, top_memory) = top_apps(apps);
    let chip = crate::hwinfo::chip();
    StrainEvent {
        causes: explain(w.key, w.value, w.line, &now, &before, &top_cpu, &top_gpu, &top_memory, ctx.plugged_in, &ctx.power_mode),
        at,
        key: w.key.into(),
        name: w.name.into(),
        unit: w.unit.into(),
        value: w.value.round(),
        line: w.line,
        seconds: w.seconds,
        now,
        before,
        top_cpu,
        top_gpu,
        top_memory,
        foreground: ctx.foreground,
        plugged_in: ctx.plugged_in,
        battery: ctx.battery_percent,
        power_mode: ctx.power_mode,
        cpu_name: if chip.cpu.is_empty() { "CPU".into() } else { chip.cpu.clone() },
        cores: chip.threads,
        memory_gb: (chip.ram_bytes as f64 / 1073741824.0).round() as u64,
        seen: false,
    }
}

const KEEP: usize = 60;

/// The strain log: the last 60 warnings, newest first.
type PendingLog = std::sync::Arc<std::sync::Mutex<(bool, Option<(Vec<StrainEvent>, i64)>)>>;

pub struct StrainLog {
    pending: PendingLog,
    writer: Option<std::thread::JoinHandle<()>>,
    dir: PathBuf,
    events: Vec<StrainEvent>,
    status: &'static str,
    cleared: i64,
}

impl Drop for StrainLog {
    fn drop(&mut self) { self.flush(); }
}

impl StrainLog {
    /// From Pixo's data folder.
    pub fn open() -> Self {
        Self::open_in(pixo_core::paths::data_dir())
    }

    pub fn open_in(dir: &Path) -> Self {
        let file = dir.join("strain-log.json");
        let events = match std::fs::read(&file) {
            // (Pixo 2 wrote no byte-order mark, but an editor may have added one)
            Ok(bytes) => serde_json::from_slice(bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes)).unwrap_or_else(|e| {
                pixo_core::log!("strain log: unreadable, starting a new one ({e})");
                Vec::new()
            }),
            Err(_) => Vec::new(),
        };
        let cleared = std::fs::read_to_string(dir.join("incident-clear")).ok().and_then(|s| s.parse().ok()).unwrap_or(0);
        StrainLog { pending: Default::default(), writer: None, dir: dir.to_path_buf(), events, status: "Checking Windows logs", cleared }
    }

    pub fn windows_status(&self) -> &'static str {
        self.status
    }

    pub(crate) fn status(&mut self, status: &'static str) {
        self.status = status;
    }

    pub(crate) fn import(&mut self, records: Vec<StrainEvent>) {
        let mut changed = false;
        for event in records {
            if time::parse_iso(&event.at).unwrap_or(0) <= self.cleared ||
                self.events.iter().any(|e| e.key.starts_with("win:") && e.causes.first() == event.causes.first()) {
                continue;
            }
            let index = self.events.partition_point(|e| e.at >= event.at);
            if index < KEEP {
                self.events.insert(index, event);
                self.events.truncate(KEEP);
                changed = true;
            }
        }
        if changed { self.save(); }
    }

    pub fn events(&self) -> &[StrainEvent] {
        &self.events
    }

    pub fn unseen(&self) -> usize {
        self.events.iter().filter(|e| !e.seen).count()
    }

    pub fn report_path(&self) -> PathBuf {
        self.dir.join("strain-log.txt")
    }

    // One worker, one replaceable pending snapshot. Taking the last snapshot
    // and retiring the worker must be atomic relative to a new request.
    fn save(&mut self) {
        let mut slot = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        slot.1 = Some((self.events.clone(), self.cleared));
        if slot.0 { return; }
        slot.0 = true;
        let pending = self.pending.clone();
        let dir = self.dir.clone();
        let result = std::thread::Builder::new().name("pixo-alert-save".into()).spawn(move || {
            let mut next = pending.lock().unwrap_or_else(|e| e.into_inner()).1.take();
            while let Some((events, cleared)) = next {
                let save = || -> std::io::Result<()> {
                    std::fs::create_dir_all(&dir)?;
                    if cleared > 0 { std::fs::write(dir.join("incident-clear"), cleared.to_string())?; }
                    let tmp = dir.join("strain-log.json.tmp");
                    std::fs::write(&tmp, serde_json::to_vec_pretty(&events)?)?;
                    std::fs::rename(tmp, dir.join("strain-log.json"))
                };
                if let Err(e) = save() { pixo_core::log!("strain log: {e}"); }
                let mut state = pending.lock().unwrap_or_else(|e| e.into_inner());
                next = state.1.take();
                if next.is_none() { state.0 = false; return; }
            }
        });
        match result {
            Ok(handle) => self.writer = Some(handle),
            Err(e) => { slot.0 = false; pixo_core::log!("strain log worker: {e}"); }
        }
    }

    fn flush(&mut self) {
        if let Some(handle) = self.writer.take() { let _ = handle.join(); }
    }

    pub fn add(&mut self, e: StrainEvent) {
        self.events.insert(0, e);
        self.events.truncate(KEEP);
        self.save();
    }

    pub fn mark_seen(&mut self) {
        if self.events.iter().all(|e| e.seen) {
            return;
        }
        self.events.iter_mut().for_each(|e| e.seen = true);
        self.save();
    }

    pub fn clear(&mut self) {
        self.cleared = time::now_unix();
        self.events.clear();
        self.save();
    }

    /// Writes `strain-log.txt` and returns where it is.
    pub fn write_report(&self) -> PathBuf {
        let path = self.report_path();
        // (with a byte-order mark, so Notepad on an old Windows reads the accents and the lines right)
        if let Err(e) = std::fs::write(&path, format!("\u{FEFF}{}", report(&self.events, &stamp(time::now_unix(), false)))) {
            pixo_core::log!("strain report: {e}");
        }
        path
    }
}

/// "2026-11-22 17:47[:00]", local time.
fn stamp(unix: i64, seconds: bool) -> String {
    let t = time::local_from_unix(unix);
    let mut s = format!("{:04}-{:02}-{:02} {:02}:{:02}", t.year, t.month, t.day, t.hour, t.minute);
    if seconds {
        s += &format!(":{:02}", t.second);
    }
    s
}

/// 12345 → "12,345"
fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// The readable report. `written`: the date in its heading.
pub fn report(events: &[StrainEvent], written: &str) -> String {
    let mut sb = String::new();
    let mut line = |text: String| {
        sb.push_str(&text);
        sb.push_str("\r\n");
    };
    line("Pixo · strain log (overload risk)".into());
    line(format!("{} warning(s), newest first · {written}", events.len()));
    line("═".repeat(64));
    for e in events {
        let when = time::parse_iso(&e.at).map(|u| stamp(u, true)).unwrap_or_else(|| e.at.clone());
        line(String::new());
        if e.key.starts_with("win:") {
            line(format!("{when}   {}", e.name));
            for c in &e.causes { line(format!("  • {c}")); }
            for sample in e.before.iter().chain(std::iter::once(&e.now)).filter(|s| !s.at.is_empty()) {
                let gpu = sample.gpu.map_or_else(|| "—".into(), |v| format!("{v:.0}%"));
                line(format!("  {}   CPU {:.0}% · RAM {:.0}% · GPU {gpu}", sample.at, sample.cpu, sample.ram));
            }
            if e.now.at.is_empty() { line("  No sample at this second".into()); }
            continue;
        }
        line(format!("{when}   {} {:.0}{} for {} s (line {:.0}{})", e.name, e.value.round(), e.unit, e.seconds, e.line.round(), e.unit));
        line("─".repeat(64));
        for c in &e.causes {
            line(format!("  • {c}"));
        }
        let n = &e.now;
        let opt = |v: Option<f64>, text: fn(f64) -> String| v.map(text).unwrap_or_default();
        line(format!(
            "  At that moment: CPU {:.0}%{} · memory {:.0}%{}{}",
            n.cpu.round(),
            opt(n.gpu, |g| format!(" · GPU {:.0}%", g.round())),
            n.ram.round(),
            opt(n.zone_temp, |t| format!(" · system {:.0}°C", t.round())),
            opt(n.gpu_temp, |t| format!(" · GPU {:.0}°C", t.round())),
        ));
        if !e.before.is_empty() {
            let trail: Vec<String> = e.before.iter().map(|s| s.pick(&e.key).map(|v| format!("{:.0}", v.round())).unwrap_or_else(|| "–".into())).collect();
            line(format!("  The minute before ({}): {}", e.name, trail.join(" → ")));
        }
        let mut list = |title: &str, apps: &[ProcUse], value: fn(&ProcUse) -> String| {
            if apps.is_empty() {
                return;
            }
            line(format!("  {title}:"));
            for a in apps {
                let times = if a.count > 1 { format!(" ×{}", a.count) } else { String::new() };
                line(format!("     {}{times:<6}  {}", a.name, value(a)));
            }
        };
        list("CPU", &e.top_cpu, |a| format!("{:.1}%", a.cpu));
        list("GPU", &e.top_gpu, |a| format!("{:.1}%", a.gpu));
        list("Memory", &e.top_memory, |a| format!("{} MB", grouped(a.memory_mb)));
        let power = match e.plugged_in {
            None => "desktop",
            Some(true) => "plugged in",
            Some(false) => "on battery",
        };
        let battery = e.battery.map(|b| format!(" {b}%")).unwrap_or_default();
        line(format!("  In front: {} · power: {power}{battery} · mode: {}", e.foreground.as_deref().unwrap_or("–"), e.power_mode));
        line(format!("  PC: {} · {} threads · {} GB", e.cpu_name, e.cores, e.memory_gb));
    }
    sb
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: Lines = Lines { cpu: Some(90.0), gpu: Some(95.0), ram: Some(90.0), gpu_temp: Some(85.0), zone_temp: Some(90.0) };

    fn calm() -> Reading {
        Reading { cpu: 10.0, gpu: Some(5.0), ram: 40.0, gpu_temp: Some(50.0), zone_temp: Some(45.0) }
    }

    fn busy() -> Reading {
        Reading { cpu: 97.0, ..calm() }
    }

    #[test]
    fn one_warning_does_not_hide_another_sensors_recovery() {
        let mut w = StrainWatch::new();
        let both = Reading { ram: 98.0, ..busy() };
        for t in [0, 5000, 10000] {
            assert_eq!(w.feed(&both, &ALL, t), None);
        }
        assert_eq!(w.feed(&busy(), &ALL, 15000).unwrap().key, "cpu");
        assert_eq!(w.feed(&both, &ALL, 20000), None);
    }

    #[test]
    fn invalid_readings_never_count_as_overload() {
        let mut w = StrainWatch::new();
        let invalid = Reading { gpu: Some(f64::NAN), gpu_temp: Some(f64::INFINITY), ..calm() };
        for t in [0, 5000, 10000, 15000] {
            assert_eq!(w.feed(&invalid, &ALL, t), None);
        }
        assert!(!w.any_over());
    }

    #[test]
    fn warns_after_twenty_seconds_over_the_line() {
        let mut w = StrainWatch::new();
        assert_eq!(w.feed(&calm(), &ALL, 0), None);
        // four readings 5 s apart, the fourth one warns: "20 s"
        assert_eq!(w.feed(&busy(), &ALL, 5_000), None);
        assert!(w.any_over());
        assert_eq!(w.feed(&busy(), &ALL, 10_000), None);
        assert_eq!(w.feed(&busy(), &ALL, 15_000), None);
        let warn = w.feed(&busy(), &ALL, 20_000).expect("a warning");
        assert_eq!((warn.key, warn.name, warn.unit, warn.value, warn.line, warn.seconds), ("cpu", "CPU", "%", 97.0, 90.0, 20));
        assert!(!w.any_over());
    }

    #[test]
    fn one_reading_under_the_line_starts_the_count_again() {
        let mut w = StrainWatch::new();
        for t in [0, 5, 10] {
            assert_eq!(w.feed(&busy(), &ALL, t * 1000), None);
        }
        assert_eq!(w.feed(&Reading { cpu: 89.9, ..calm() }, &ALL, 15_000), None); // just under: not over
        assert!(!w.any_over());
        for t in [20, 25, 30] {
            assert_eq!(w.feed(&busy(), &ALL, t * 1000), None);
        }
        assert!(w.feed(&busy(), &ALL, 35_000).is_some());
        // exactly on the line counts as over
        let mut w = StrainWatch::new();
        let on = Reading { cpu: 90.0, ..calm() };
        assert!([0, 5, 10, 15].iter().filter_map(|t| w.feed(&on, &ALL, t * 1000)).count() == 1);
    }

    #[test]
    fn a_target_rests_six_minutes_after_its_warning() {
        let mut w = StrainWatch::new();
        let mut warned = Vec::new();
        for t in (0..800).step_by(5) {
            if let Some(x) = w.feed(&busy(), &ALL, t * 1000) {
                warned.push((t, x.seconds));
            }
        }
        // at 15 s (the 4th reading), then not before six minutes have passed: by then it has lasted that long
        assert_eq!(warned, vec![(15, 20), (375, 360), (735, 360)]);
    }

    #[test]
    fn only_what_is_watched_and_reported() {
        let hot = Reading { cpu: 99.0, gpu: None, ram: 99.0, gpu_temp: Some(99.0), zone_temp: None };
        // nothing watched: nothing counted
        let mut w = StrainWatch::new();
        assert!((0..10).all(|i| w.feed(&hot, &Lines::default(), i * 5000).is_none()) && !w.any_over());
        // a GPU and a zone this PC doesn't report are never "over"; one warning at a time, in the targets' order
        let mut w = StrainWatch::new();
        let got: Vec<&str> = (0..6).filter_map(|i| w.feed(&hot, &ALL, i * 5000)).map(|x| x.key).collect();
        assert_eq!(got, vec!["cpu", "ram", "gputemp"]);
    }

    #[test]
    fn a_pause_or_a_reset_forgets_the_count() {
        let mut w = StrainWatch::new();
        for t in [0, 5, 10] {
            w.feed(&busy(), &ALL, t * 1000);
        }
        // a game for a minute (no readings), then back: not "over for 70 s"
        assert_eq!(w.feed(&busy(), &ALL, 70_000), None);
        assert_eq!(w.feed(&busy(), &ALL, 75_000), None);
        w.reset();
        assert!(!w.any_over());
        for t in [80, 85, 90] {
            assert_eq!(w.feed(&busy(), &ALL, t * 1000), None);
        }
        assert!(w.feed(&busy(), &ALL, 95_000).is_some());
    }

    #[test]
    fn the_same_twenty_seconds_at_one_reading_a_second() {
        // the Hardware page is open: readings come every second
        let mut w = StrainWatch::new();
        w.feed(&calm(), &ALL, 0);
        let at = (1..60).find(|&t| w.feed(&busy(), &ALL, t * 1000).is_some());
        assert_eq!(at, Some(20));
        // and the minute before is still one reading every 5 s
        assert!(w.history().len() <= 5);
    }

    fn sample(at: &str, cpu: f64) -> StrainSample {
        StrainSample { at: at.into(), cpu, gpu: Some(12.0), ram: 61.0, gpu_temp: Some(55.0), zone_temp: None }
    }

    fn an_event() -> StrainEvent {
        let before = vec![sample("2026-11-22T17:46:00Z", 30.0), sample("2026-11-22T17:46:30Z", 80.0), sample("2026-11-22T17:47:00Z", 96.0)];
        let cpu = vec![ProcUse { name: "chrome".into(), count: 24, cpu: 61.4, gpu: 3.0, memory_mb: 5321 }, ProcUse { name: "Code".into(), count: 1, cpu: 9.0, gpu: 0.0, memory_mb: 812 }];
        let causes = explain("cpu", 96.0, 90.0, &before[2], &before, &cpu, &[], &cpu, Some(false), "Balanced");
        StrainEvent {
            at: "2026-11-22T17:47:00Z".into(), key: "cpu".into(), name: "CPU".into(), unit: "%".into(), value: 96.0, line: 90.0, seconds: 20,
            now: before[2].clone(), before, top_cpu: cpu.clone(), top_gpu: vec![], top_memory: cpu, foreground: Some("chrome".into()),
            plugged_in: Some(false), battery: Some(54), power_mode: "Balanced".into(), cpu_name: "AMD Ryzen 7 7735HS".into(), cores: 16, memory_gb: 32, causes, seen: false,
        }
    }

    #[test]
    fn causes_in_plain_words() {
        let e = an_event();
        assert_eq!(e.causes, vec![
            "It rose fast: from 30 to 96 in about 60 s.",
            "Busiest apps: chrome ×24 61%, Code 9%.",
            "chrome alone was about half of it or more.",
            "It was on battery.",
        ]);
        let hot = StrainSample { cpu: 20.0, gpu: Some(15.0), ..sample("2026-11-22T17:47:00Z", 20.0) };
        let why = explain("gputemp", 91.0, 85.0, &hot, &[], &[], &[], &[], None, "Performance");
        assert!(why[0].starts_with("It was hot while the GPU was only at 15%") && why[1].contains("Performance"), "{why:?}");
        let why = explain("cpu", 95.0, 90.0, &hot, &[], &[], &[], &[], None, "Balanced");
        assert!(why.len() == 1 && why[0].contains("system processes"), "{why:?}");
    }

    #[test]
    fn the_file_keeps_pixo_2s_shape() {
        // what Pixo 2 (C#, System.Text.Json) wrote: PascalCase, nulls kept, a 7-digit fraction in dates
        let old = r#"[{"Seen":true,"At":"2026-11-22T17:47:00.1234567Z","Key":"cputemp","Name":"CPU temperature","Unit":"°C","Value":92,"Line":90,"Seconds":20,
            "Now":{"At":"2026-11-22T17:46:58.5Z","Cpu":88.5,"Gpu":null,"Ram":61,"GpuTemp":null,"CpuTemp":92},
            "Before":[],"TopCpu":[{"Name":"chrome","Count":24,"Cpu":61.4,"Gpu":0,"MemoryMb":5321}],"TopGpu":[],"TopMemory":[],
            "Foreground":null,"PluggedIn":null,"Battery":null,"PowerMode":"Balanced","CpuName":"AMD Ryzen 7 7735HS","Cores":16,"MemoryGb":32,"Causes":["x"]}]"#;
        let dir = std::env::temp_dir().join(format!("pixo-hw-strain-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("strain-log.json"), old).unwrap();
        let mut log = StrainLog::open_in(&dir);
        assert_eq!((log.events().len(), log.unseen()), (1, 0));
        let e = &log.events()[0];
        assert_eq!((e.key.as_str(), e.value, e.now.zone_temp, e.now.gpu, e.top_cpu[0].memory_mb, e.plugged_in), ("cputemp", 92.0, Some(92.0), None, 5321, None));

        log.add(an_event());
        assert_eq!((log.events().len(), log.unseen(), log.events()[0].key.as_str()), (2, 1, "cpu")); // newest first
        log.flush();
        let text = std::fs::read_to_string(dir.join("strain-log.json")).unwrap();
        for field in ["\"At\"", "\"TopCpu\"", "\"MemoryMb\"", "\"PluggedIn\"", "\"CpuTemp\": null", "\"PowerMode\"", "\"MemoryGb\"", "\"Seen\": false", "\n  {"] {
            assert!(text.contains(field), "{field} missing in {text}");
        }
        assert_eq!(StrainLog::open_in(&dir).events(), log.events()); // and it reads back the same

        for _ in 0..70 {
            log.add(an_event());
        }
        assert_eq!(log.events().len(), 60);
        log.mark_seen();
        log.flush();
        assert_eq!(StrainLog::open_in(&dir).unseen(), 0);
        log.clear();
        log.flush();
        assert!(StrainLog::open_in(&dir).events().is_empty());

        // a damaged file starts a new log instead of failing
        std::fs::write(dir.join("strain-log.json"), "{ not json").unwrap();
        assert!(StrainLog::open_in(&dir).events().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_readable_report() {
        let text = report(&[an_event()], "2026-11-22 18:00");
        let lines: Vec<&str> = text.split("\r\n").collect();
        assert_eq!(lines[0], "Pixo · strain log (overload risk)");
        assert_eq!(lines[1], "1 warning(s), newest first · 2026-11-22 18:00");
        assert!(lines[4].ends_with("   CPU 96% for 20 s (line 90%)"), "{}", lines[4]);
        assert_eq!(lines[6], "  • It rose fast: from 30 to 96 in about 60 s.");
        assert!(text.contains("  At that moment: CPU 96% · GPU 12% · memory 61% · GPU 55°C\r\n"));
        assert!(text.contains("  The minute before (CPU): 30 → 80 → 96\r\n"));
        assert!(text.contains("  CPU:\r\n     chrome ×24    61.4%\r\n     Code        9.0%\r\n"));
        assert!(text.contains("  Memory:\r\n     chrome ×24    5,321 MB\r\n"));
        assert!(text.contains("  In front: chrome · power: on battery 54% · mode: Balanced\r\n"));
        assert!(text.ends_with("  PC: AMD Ryzen 7 7735HS · 16 threads · 32 GB\r\n"));
    }

    #[test]
    fn the_busiest_apps() {
        let app = |name: &str, cpu: f32, gpu: f32, mb: u64| App { name: name.into(), count: 1, cpu, gpu, memory: mb << 20, ..Default::default() };
        let apps: Vec<App> = (0..9).map(|i| app(&format!("app{i}"), i as f32 * 0.3, if i == 4 { 40.0 } else { 0.0 }, 100 + i)).collect();
        let (cpu, gpu, mem) = top_apps(&apps);
        assert_eq!(cpu.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), ["app8", "app7", "app6", "app5", "app4", "app3"]); // six, busiest first
        assert_eq!((gpu.len(), gpu[0].name.as_str(), gpu[0].gpu), (1, "app4", 40.0)); // (idle ones are left out)
        assert_eq!((mem.len(), mem[0].memory_mb), (6, 108));
    }
}
