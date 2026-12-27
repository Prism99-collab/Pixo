//! CPU load the way Task Manager's Performance tab shows it, each core, the clock, the ACPI thermal zone, memory.

use crate::pdh::{Counter, Query};
use std::collections::VecDeque;
use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessorPerformanceInformation, SYSTEM_INFORMATION_CLASS};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::ProcessStatus::{GetPerformanceInfo, PERFORMANCE_INFORMATION};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::GetSystemTimes;

/// Where the CPU percentages came from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CpuSource {
    /// "% Processor Utility": what Task Manager's Performance tab shows (busy time weighted by the clock the CPU
    /// really ran at, capped at 100).
    #[default]
    Utility,
    /// This PC has no utility counter (an old Windows, some VMs): plain busy time, 100 − idle.
    BusyTime,
}

/// Physical memory, in bytes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Memory {
    pub total: u64,
    /// Task Manager's "In use": total − available.
    pub used: u64,
    pub available: u64,
    /// Task Manager's "Cached": the standby lists plus the modified list. `None` when not read (Light) or unreadable.
    pub cached: Option<u64>,
    /// Reclaimable standby pages only. Modified pages count toward both
    /// Cached and In use, so they cannot be subtracted from Available.
    pub standby: Option<u64>,
    pub commit: u64,
    pub commit_limit: u64,
}

impl Memory {
    /// 0–100.
    pub fn percent(&self) -> f32 {
        if self.total == 0 { 0.0 } else { (self.used as f64 * 100.0 / self.total as f64) as f32 }
    }
}

/// An ACPI thermal zone: a sensor the PC's firmware exposes. Often next to the CPU, sometimes the board or a made-up
/// value; Windows doesn't say which, so it is never called "the CPU temperature" here.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ThermalZone {
    /// The firmware's name, e.g. `\_TZ.THRM`.
    pub name: String,
    pub celsius: f32,
}

#[derive(Default)]
pub(crate) struct CpuReading {
    pub total: Option<f32>,
    pub source: CpuSource,
    pub cores: Vec<f32>,
    pub mhz: Option<f32>,
    pub zone: Option<ThermalZone>,
}

#[derive(Default)]
pub(crate) struct Cpu {
    query: Option<Query>,
    total: Option<Counter>,
    cores: Option<Counter>,
    perf: Option<Counter>,
    zone: Option<(Counter, f64)>, // (counter, what one unit is in kelvin)
    buf: Vec<u64>,
    sys: Option<(u64, u64, u64)>,
    core_prev: Vec<(i64, i64)>,
    trust: ZoneTrust,
}

impl Cpu {
    pub fn new() -> Self {
        let query = Query::open();
        let add = |path: &str| query.as_ref().and_then(|q| q.add(path));
        let total = add(r"\Processor Information(_Total)\% Processor Utility");
        let cores = add(r"\Processor Information(*)\% Processor Utility");
        let perf = add(r"\Processor Information(_Total)\% Processor Performance");
        let zone = add(r"\Thermal Zone Information(*)\High Precision Temperature")
            .map(|c| (c, 0.1))
            .or_else(|| add(r"\Thermal Zone Information(*)\Temperature").map(|c| (c, 1.0)));
        if total.is_none() {
            pixo_core::log!("hw: no \"% Processor Utility\" counter on this PC, CPU load is plain busy time");
        }
        let mut me = Cpu { query, total, cores, perf, zone, buf: Vec::new(), sys: None, core_prev: Vec::new(), trust: ZoneTrust::default() };
        // the first reading only starts the counts
        if let Some(q) = &me.query {
            q.collect();
        }
        me.busy_total();
        me
    }

    /// `full`: also every core and the clock. `thermal`: also the thermal zone. `now_s`: any steady clock, in seconds.
    pub fn read(&mut self, full: bool, thermal: bool, now_s: f64) -> CpuReading {
        let collected = self.query.as_ref().is_some_and(|q| q.collect());
        let busy = self.busy_total(); // (always, so its own count never goes stale)
        let mut r = CpuReading::default();
        match self.total.as_ref().filter(|_| collected).and_then(Counter::value) {
            Some(v) => r.total = Some(v.clamp(0.0, 100.0) as f32),
            None => (r.total, r.source) = (busy, CpuSource::BusyTime),
        }
        if full {
            if collected {
                if let Some(c) = &self.cores {
                    let mut list: Vec<(u32, u32, f32)> = Vec::with_capacity(64);
                    c.each(&mut self.buf, |name, v| {
                        // "0,7": processor group, number in the group. "0,_Total" and "_Total" are sums, not cores.
                        if let Some((g, i)) = name.split_once(',') {
                            if let (Ok(g), Ok(i)) = (g.parse(), i.parse()) {
                                list.push((g, i, v.clamp(0.0, 100.0) as f32));
                            }
                        }
                    });
                    list.sort_unstable_by_key(|x| (x.0, x.1));
                    r.cores = list.into_iter().map(|x| x.2).collect();
                }
                r.mhz = self.perf.as_ref().and_then(Counter::value).and_then(|p| {
                    let base = crate::hwinfo::chip().base_mhz as f64;
                    // Task Manager's "Speed": the nominal clock times "% Processor Performance"
                    (base > 0.0 && p > 0.0).then(|| (base * p / 100.0) as f32)
                });
            }
            if r.cores.is_empty() {
                r.cores = self.busy_cores();
            }
        }
        if thermal && collected {
            r.zone = self.zone(r.total.unwrap_or(0.0), now_s);
        }
        r
    }

    fn busy_total(&mut self) -> Option<f32> {
        let (mut i, mut k, mut u) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
        unsafe { GetSystemTimes(Some(&mut i), Some(&mut k), Some(&mut u)) }.ok()?;
        let ft = |f: FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
        let now = (ft(i), ft(k), ft(u));
        let prev = self.sys.replace(now)?;
        busy_percent(now.0.wrapping_sub(prev.0), now.1.wrapping_sub(prev.1), now.2.wrapping_sub(prev.2))
    }

    /// Each core's busy time since the last call (the current processor group: up to 64 logical processors).
    fn busy_cores(&mut self) -> Vec<f32> {
        #[repr(C)]
        #[derive(Clone, Copy, Default)]
        struct Perf {
            idle: i64,
            kernel: i64,
            user: i64,
            dpc: i64,
            interrupt: i64,
            interrupts: u32,
        }
        let mut perf = [Perf::default(); 64];
        let mut len = 0u32;
        let class: SYSTEM_INFORMATION_CLASS = SystemProcessorPerformanceInformation;
        if unsafe { NtQuerySystemInformation(class, perf.as_mut_ptr() as _, size_of_val(&perf) as u32, &mut len) }.is_err() {
            return Vec::new();
        }
        let n = (len as usize / size_of::<Perf>()).min(perf.len());
        let first = self.core_prev.len() != n;
        if first {
            self.core_prev = vec![(0, 0); n];
        }
        let mut out = Vec::with_capacity(n);
        for (p, prev) in perf[..n].iter().zip(self.core_prev.iter_mut()) {
            let now = (p.idle, p.kernel + p.user); // (kernel time includes idle time)
            let (di, dt) = (now.0 - prev.0, now.1 - prev.1);
            *prev = now;
            out.push(if dt <= 0 { 0.0 } else { ((1.0 - di as f64 / dt as f64) * 100.0).clamp(0.0, 100.0) as f32 });
        }
        if first { Vec::new() } else { out }
    }

    /// The hottest zone, when it reads like a thermometer.
    fn zone(&mut self, cpu: f32, now_s: f64) -> Option<ThermalZone> {
        let (counter, unit) = self.zone.as_ref()?;
        let mut best: Option<ThermalZone> = None;
        counter.each(&mut self.buf, |name, v| {
            let c = (v * unit - 273.15) as f32; // kelvin
            // under 28.5 °C it's ACPI's placeholder (27.8 °C) or a zone nowhere near anything warm; 125+ is nonsense
            if (28.5..125.0).contains(&c) && best.as_ref().is_none_or(|b| c > b.celsius) {
                best = Some(ThermalZone { name: name.to_string(), celsius: (c * 10.0).round() / 10.0 });
            }
        });
        let z = best?;
        self.trust.ok(now_s, z.celsius, cpu).then_some(z)
    }
}

/// 100 − idle, from the time counters' steps (kernel time includes idle time).
pub(crate) fn busy_percent(idle: u64, kernel: u64, user: u64) -> Option<f32> {
    let total = kernel + user;
    (total > 0).then(|| (total.saturating_sub(idle) as f64 * 100.0 / total as f64).clamp(0.0, 100.0) as f32)
}

/// A thermal zone that never moves isn't a thermometer: many laptops' firmware reports a fixed value. If it hasn't
/// changed by a degree in 8 minutes while the CPU load swung by 50 points, it's stuck: hidden until Pixo restarts.
#[derive(Default)]
pub(crate) struct ZoneTrust {
    seen: VecDeque<(f64, f32, f32)>,
    stuck: bool,
}

impl ZoneTrust {
    pub fn ok(&mut self, at_s: f64, temp: f32, cpu: f32) -> bool {
        if self.stuck {
            return false;
        }
        self.seen.push_back((at_s, temp, cpu));
        while self.seen.front().is_some_and(|x| at_s - x.0 > 600.0) {
            self.seen.pop_front();
        }
        if self.seen.len() >= 20 && at_s - self.seen[0].0 > 480.0 {
            let span = |f: fn(&(f64, f32, f32)) -> f32| {
                let (lo, hi) = self.seen.iter().map(f).fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v), hi.max(v)));
                hi - lo
            };
            if span(|x| x.1) < 1.0 && span(|x| x.2) >= 50.0 {
                self.stuck = true;
                self.seen = VecDeque::new();
                pixo_core::log!("hw: the thermal zone stays at {temp:.0}°C whatever the load: not a real reading, hidden");
                return false;
            }
        }
        true
    }
}

/// `full`: also what's cached and the commit charge.
pub(crate) fn memory(full: bool) -> Option<Memory> {
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe { GlobalMemoryStatusEx(&mut m) }.ok()?;
    if m.ullTotalPhys == 0 || m.ullAvailPhys > m.ullTotalPhys {
        return None;
    }
    let mut out = Memory { total: m.ullTotalPhys, used: m.ullTotalPhys - m.ullAvailPhys, available: m.ullAvailPhys, ..Default::default() };
    if full {
        let mut p = PERFORMANCE_INFORMATION { cb: size_of::<PERFORMANCE_INFORMATION>() as u32, ..Default::default() };
        if unsafe { GetPerformanceInfo(&mut p, p.cb) }.is_ok() {
            out.commit = (p.CommitTotal * p.PageSize) as u64;
            out.commit_limit = (p.CommitLimit * p.PageSize) as u64;
            if let Some((standby, modified)) = cached_pages() {
                let page_size = p.PageSize as u64;
                out.standby = Some((standby * page_size).min(out.available));
                out.cached = Some((standby + modified) * page_size);
            }
        }
    }
    Some(out)
}

/// Standby + modified pages (SystemMemoryListInformation, readable without any privilege).
fn cached_pages() -> Option<(u64, u64)> {
    // SYSTEM_MEMORY_LIST_INFORMATION: zeroed, free, modified, modified-no-write, bad, standby by priority [8],
    // repurposed by priority [8], modified page-file pages
    let mut list = [0usize; 22];
    let mut len = 0u32;
    unsafe { NtQuerySystemInformation(SYSTEM_INFORMATION_CLASS(80), list.as_mut_ptr() as _, size_of_val(&list) as u32, &mut len) }.ok().ok()?;
    Some((list[5..13].iter().sum::<usize>() as u64, list[2] as u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_time() {
        assert_eq!(busy_percent(50, 80, 20), Some(50.0)); // kernel includes the 50 idle
        assert_eq!(busy_percent(0, 0, 0), None);
        assert_eq!(busy_percent(120, 80, 20), Some(0.0)); // (never below zero on a counter hiccup)
    }

    #[test]
    fn a_stuck_zone_is_hidden() {
        let mut t = ZoneTrust::default();
        // 9 minutes, the load swinging 5 ↔ 80, the "temperature" never moving
        let mut hidden = false;
        for i in 0..110 {
            hidden |= !t.ok(i as f64 * 5.0, 45.0, if i % 2 == 0 { 5.0 } else { 80.0 });
        }
        assert!(hidden);
        assert!(!t.ok(9999.0, 60.0, 50.0)); // for the rest of the session
    }

    #[test]
    fn a_living_zone_is_kept() {
        let mut t = ZoneTrust::default();
        for i in 0..200 {
            assert!(t.ok(i as f64 * 5.0, 45.0 + (i % 7) as f32, if i % 2 == 0 { 5.0 } else { 80.0 }));
        }
        // steady temperature under a steady load is fine too
        let mut t = ZoneTrust::default();
        for i in 0..200 {
            assert!(t.ok(i as f64 * 5.0, 45.0, 10.0 + (i % 3) as f32));
        }
    }

    #[test]
    fn memory_reads() {
        let m = memory(true).expect("memory");
        assert!(m.total > 0 && m.used <= m.total && m.used + m.available == m.total);
        assert!(m.commit > 0 && m.commit_limit >= m.commit);
        assert!(m.cached.is_some_and(|c| c > 0 && c < m.total));
        assert!(m.standby.unwrap() <= m.available && m.standby <= m.cached);
    }
}
