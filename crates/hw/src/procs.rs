//! What each app is doing to the PC right now: CPU since the last reading, memory, and GPU. All of an app's
//! processes are added together ("chrome" ×24 is one line).
//!
//! The conventions are those of Task Manager's Processes tab: CPU is the processes' kernel + user time since the
//! last reading over the time that passed, divided by the number of logical processors (so 100 % is the whole PC);
//! memory is the private working set (what the app alone holds, not pages it shares with others).

use crate::{from_wide, wide};
use std::collections::HashMap;
use std::time::Instant;
use windows::core::{w, PCWSTR, PWSTR};
use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemProcessInformation};
use windows::Win32::Foundation::{CloseHandle, STATUS_INFO_LENGTH_MISMATCH};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::*;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    /// The executable's name without ".exe": "chrome".
    pub name: String,
    /// "Google Chrome": the file's own description when it has a sensible one.
    pub display: String,
    /// Where the executable is (for its icon). `None`: Windows won't say (a protected process).
    pub path: Option<String>,
    /// How many processes.
    pub count: u32,
    /// 0–100, of the whole PC.
    pub cpu: f32,
    /// 0–100: busiest single GPU engine after combining the app’s processes.
    pub gpu: f32,
    /// Bytes: private working set.
    pub memory: u64,
    /// Process I/O bytes/s (read, write), including cached and device I/O.
    pub io: Option<[u64; 2]>,
    /// Yours, in this session, not part of Windows, not Pixo itself: may be offered to end.
    pub can_end: bool,
}

/// Windows' own processes: shown, but never offered to end.
const PROTECTED: &[&str] = &[
    "system", "registry", "idle", "smss", "csrss", "wininit", "winlogon", "services", "lsass", "svchost", "dwm", "explorer", "fontdrvhost",
    "sihost", "ctfmon", "memory compression", "audiodg", "spoolsv", "searchhost", "startmenuexperiencehost", "shellexperiencehost",
    "runtimebroker", "textinputhost", "msmpeng", "securityhealthservice", "conhost", "dllhost", "taskhostw", "wmiprvse", "lsaiso",
    "memcompression", "systemsettings",
];

struct Proc<'a> {
    pid: u32,
    name: &'a [u16],
    session: u32,
    born: i64,
    /// kernel + user, in 100 ns
    time: i64,
    private: u64,
    transfer: [u64; 2],
}

/// Every process in one call to Windows (name, session, CPU time, memory): nothing is opened per process.
#[cfg(target_pointer_width = "64")]
fn snapshot(buf: &mut Vec<u64>, mut each: impl FnMut(Proc)) -> bool {
    if buf.is_empty() {
        buf.resize(64 * 1024, 0); // 512 KB
    }
    let mut len = 0u32;
    for _ in 0..4 {
        let status = unsafe { NtQuerySystemInformation(SystemProcessInformation, buf.as_mut_ptr() as _, (buf.len() * 8) as u32, &mut len) };
        if status == STATUS_INFO_LENGTH_MISMATCH {
            buf.resize((len as usize).max(buf.len() * 8) / 8 + 8 * 1024, 0); // more processes than room: kept for next time
            continue;
        }
        if status.is_err() {
            return false;
        }
        let (base, end) = (buf.as_ptr() as *const u8, (len as usize).min(buf.len() * 8));
        let mut at = 0usize;
        // SYSTEM_PROCESS_INFORMATION, 64-bit layout
        while at + 256 <= end {
            unsafe {
                let e = base.add(at);
                let read = |off: usize| (e.add(off) as *const u64).read_unaligned();
                let next = (e as *const u32).read_unaligned() as usize;
                let name_len = (e.add(56) as *const u16).read_unaligned() as usize / 2;
                let name_ptr = read(64) as *const u16;
                // (the name lives inside the same buffer)
                let inside = name_ptr as usize >= base as usize && name_ptr as usize + name_len * 2 <= base as usize + end;
                each(Proc {
                    pid: read(80) as u32,
                    name: if inside && name_len > 0 { std::slice::from_raw_parts(name_ptr, name_len) } else { &[] },
                    session: (e.add(100) as *const u32).read_unaligned(),
                    born: read(32) as i64,
                    time: (read(40) as i64).wrapping_add(read(48) as i64), // user + kernel
                    transfer: [read(232), read(240)], // ReadTransferCount, WriteTransferCount
                    private: read(8),                                     // WorkingSetPrivateSize
                });
                if next == 0 {
                    break;
                }
                at += next;
            }
        }
        return true;
    }
    false
}

#[cfg(not(target_pointer_width = "64"))]
fn snapshot(_: &mut Vec<u64>, _: impl FnMut(Proc)) -> bool {
    false
}

fn proc_name(p: &Proc) -> String {
    if p.name.is_empty() {
        return if p.pid == 4 { "System".into() } else { String::new() };
    }
    let mut name = String::from_utf16_lossy(p.name);
    if name.len() > 4 && name.is_char_boundary(name.len() - 4) && name[name.len() - 4..].eq_ignore_ascii_case(".exe") {
        name.truncate(name.len() - 4);
    }
    name
}

/// One app's share: (process time step in 100 ns, wall time in ms, logical processors) → percent of the whole PC.
pub(crate) fn cpu_percent(step_100ns: i64, wall_ms: f64, threads: u32) -> f32 {
    if wall_ms <= 0.0 || threads == 0 || step_100ns <= 0 {
        return 0.0;
    }
    (step_100ns as f64 / 10_000.0 / (wall_ms * threads as f64) * 100.0) as f32
}

fn path_of(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(h);
        ok.then(|| String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]))
    }
}

/// The executable's "File description" ("Google Chrome"), when it's short enough to be a name.
fn file_description(path: &str) -> Option<String> {
    let file = wide(path);
    let file = PCWSTR(file.as_ptr());
    unsafe {
        let size = GetFileVersionInfoSizeW(file, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(file, None, size, data.as_mut_ptr() as _).ok()?;
        let (mut at, mut len) = (std::ptr::null_mut(), 0u32);
        let mut tries = vec![(0x0409u16, 0x04B0u16), (0x0409, 0x04E4), (0x0409, 0)];
        if VerQueryValueW(data.as_ptr() as _, w!("\\VarFileInfo\\Translation"), &mut at, &mut len).as_bool() && len >= 4 && !at.is_null() {
            let t = at as *const u16;
            tries.insert(0, (t.read_unaligned(), t.add(1).read_unaligned()));
        }
        tries.into_iter().find_map(|(lang, page)| {
            let key = wide(&format!("\\StringFileInfo\\{lang:04x}{page:04x}\\FileDescription"));
            let (mut at, mut len) = (std::ptr::null_mut(), 0u32);
            if !VerQueryValueW(data.as_ptr() as _, PCWSTR(key.as_ptr()), &mut at, &mut len).as_bool() || at.is_null() {
                return None;
            }
            let text = from_wide(std::slice::from_raw_parts(at as *const u16, len as usize)).trim().to_string();
            (2..40).contains(&text.chars().count()).then_some(text)
        })
    }
}

fn capitalised(name: &str) -> String {
    let mut c = name.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

fn windows_folder() -> String {
    std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()).to_lowercase()
}

fn my_session() -> u32 {
    let mut s = 0u32;
    unsafe { _ = ProcessIdToSessionId(GetCurrentProcessId(), &mut s) };
    s
}

#[derive(Default)]
struct Group {
    name: String,
    count: u32,
    cpu: f32,
    gpu: f32,
    engines: HashMap<(u64, u32), f32>,
    memory: u64,
    io: Option<[u64; 2]>,
    pid: u32,
    mine: bool,
    me: bool,
}

impl Group {
    fn add_engine(&mut self, engine: (u64, u32), value: f32) {
        let total = self.engines.entry(engine).or_default();
        *total += value;
        self.gpu = self.gpu.max(*total);
    }
}

#[test]
fn app_load_combines_processes_only_on_the_same_gpu_engine() {
    let mut group = Group::default();
    group.add_engine((1, 0), 20.);
    group.add_engine((1, 1), 30.);
    group.add_engine((2, 0), 25.);
    assert_eq!(group.gpu, 30.);
    group.add_engine((1, 0), 24.);
    assert_eq!(group.gpu, 44.);
}

fn io_rates(old: [u64; 2], new: [u64; 2], ms: f64) -> Option<[u64; 2]> {
    if !(1.0..6000.).contains(&ms) { return None; }
    let delta = [new[0].checked_sub(old[0])?, new[1].checked_sub(old[1])?];
    Some(delta.map(|n| (n as f64 * 1000. / ms).round() as u64))
}

#[test]
fn rates_ignore_resets_and_long_pauses() {
    assert_eq!(io_rates([100, 25], [300, 75], 500.), Some([400, 100]));
    assert_eq!(io_rates([100, 25], [90, 75], 500.), None);
    assert_eq!(io_rates([0; 2], [100; 2], 6000.), None);
}

pub(crate) struct Procs {
    buf: Vec<u64>,
    last: HashMap<u32, (i64, i64, [u64; 2])>,
    last_at: Option<Instant>,
    displayed: bool,
    /// name → (path, display name), looked up once per app that made the list
    known: HashMap<String, (Option<String>, String)>,
    session: u32,
    me: u32,
    windows: String,
}

impl Procs {
    pub fn new() -> Self {
        Procs { buf: Vec::new(), last: HashMap::new(), last_at: None, displayed: false, known: HashMap::new(), session: my_session(), me: unsafe { GetCurrentProcessId() }, windows: windows_folder() }
    }

    /// The ten busiest apps by CPU, GPU memory and I/O (at most 40), unsorted.
    /// The first call only establishes CPU counters. The monitor discards it,
    /// so skip sorting, path lookups and file version reads on that pass.
    pub fn sample(&mut self, gpu_by_pid: &crate::gpu::ProcessEngines) -> Vec<App> {
        let now = Instant::now();
        if self.last_at.is_none() {
            snapshot(&mut self.buf, |p| {
                if p.pid != 0 {
                    self.last.insert(p.pid, (p.born, p.time, p.transfer));
                }
            });
            self.last_at = Some(now);
            return Vec::new();
        }
        // a gap of more than 6 s isn't "now" any more: the count starts again
        let wall_ms = self.last_at.map(|t| now.duration_since(t).as_secs_f64() * 1000.0).filter(|&ms| ms < 6000.0).unwrap_or(0.0);
        let threads = crate::hwinfo::chip().threads;
        let mut times = HashMap::with_capacity(self.last.len() + 16);
        let mut groups: HashMap<String, Group> = HashMap::with_capacity(256);
        let (last, session, me) = (&self.last, self.session, self.me);
        snapshot(&mut self.buf, |p| {
            if p.pid == 0 {
                return; // the idle "process"
            }
            times.insert(p.pid, (p.born, p.time, p.transfer));
            // (a process id is reused after its process ends: only the same process, by its start time, is compared)
            let prior = last.get(&p.pid).filter(|v| v.0 == p.born);
            let cpu = prior.map_or(0., |v| cpu_percent(p.time - v.1, wall_ms, threads));
            let name = proc_name(&p);
            let g = groups.entry(name.to_lowercase()).or_default();
            if g.count == 0 {
                (g.name, g.pid) = (name, p.pid);
            }
            g.count += 1;
            g.cpu += cpu;
            if let Some(loads) = gpu_by_pid.get(&p.pid) {
                for &(engine, load) in loads {
                    g.add_engine(engine, load);
                }
            }
            if let Some(&(_, _, before)) = prior {
                if let Some(rates) = io_rates(before, p.transfer, wall_ms) {
                    let io = g.io.get_or_insert([0; 2]);
                    for i in 0..2 { io[i] = io[i].saturating_add(rates[i]); }
                }
            }
            g.memory += p.private;
            g.mine |= p.session == session;
            g.me |= p.pid == me;
        });
        self.last = times;
        self.last_at = Some(now);

        let mut notable: Vec<&String> = Vec::with_capacity(40);
        let mut order: Vec<(&String, &Group)> = groups.iter().collect();
        let keys: [fn(&Group) -> f64; 4] = [
            |g| g.cpu as f64, |g| g.gpu as f64, |g| g.memory as f64,
            |g| g.io.map_or(0., |[r,w]| r as f64 + w as f64),
        ];
        for (metric, by) in keys.into_iter().enumerate() {
            // Only membership in the top ten matters. The visible page sorts its own rows.
            if order.len() > 10 {
                order.select_nth_unstable_by(10, |a, b| by(b.1).total_cmp(&by(a.1))
                    .then_with(|| a.0.cmp(b.0)));
            }
            for (key, group) in order.iter().take(10) {
                if metric == 3 && by(group) == 0. { continue; }
                if !notable.contains(key) {
                    notable.push(key);
                }
            }
        }
        if self.known.len() > 256 {
            self.known.clear(); // (apps come and go over days: start the little cache again)
        }
        let mut list = Vec::with_capacity(notable.len());
        for key in notable {
            let g = &groups[key];
            // A cold file-version read can take hundreds of milliseconds.
            // Use the actual process name first and enrich it on the next refresh.
            let (path, display) = if self.displayed {
                self.known.entry(key.clone()).or_insert_with(|| {
                    let path = path_of(g.pid);
                    let display = path.as_deref().and_then(file_description).unwrap_or_else(|| capitalised(&g.name));
                    (path, display)
                }).clone()
            } else {
                (path_of(g.pid), capitalised(&g.name))
            };
            list.push(App {
                name: g.name.clone(),
                display,
                path: path.clone(),
                count: g.count,
                cpu: g.cpu.min(100.0),
                gpu: g.gpu.min(100.0),
                memory: g.memory,
                io: g.io,
                can_end: g.mine && !g.me && !PROTECTED.contains(&key.as_str()) && path.as_ref().is_some_and(|p| !p.to_lowercase().starts_with(&self.windows)),
            });
        }
        self.displayed = true;
        list
    }
}

/// Closes every process of an app (yours, in this session), checking each one really is the executable at
/// `expected_path`. False if any refused, or nothing was closed.
pub fn end_app(name: &str, expected_path: &str) -> bool {
    if expected_path.trim().is_empty() || PROTECTED.contains(&name.to_lowercase().as_str()) || expected_path.to_lowercase().starts_with(&windows_folder()) {
        return false;
    }
    let (session, me) = (my_session(), unsafe { GetCurrentProcessId() });
    let mut pids = Vec::new();
    snapshot(&mut Vec::new(), |p| {
        if p.pid != 0 && p.pid != me && p.session == session && proc_name(&p).eq_ignore_ascii_case(name) {
            pids.push(p.pid);
        }
    });
    let (mut any, mut failed) = (false, false);
    for pid in pids {
        if !path_of(pid).is_some_and(|p| p.eq_ignore_ascii_case(expected_path)) {
            failed = true;
            continue;
        }
        unsafe {
            match OpenProcess(PROCESS_TERMINATE, false, pid) {
                Ok(h) => {
                    if TerminateProcess(h, 1).is_ok() { any = true } else { failed = true }
                    let _ = CloseHandle(h);
                }
                Err(_) => failed = true,
            }
        }
    }
    any && !failed
}

/// The name of a process ("chrome"), even one Windows won't open (a game behind an anti-cheat).
pub fn process_name(pid: u32) -> Option<String> {
    let mut name = None;
    snapshot(&mut Vec::new(), |p| {
        if p.pid == pid && pid != 0 {
            name = Some(proc_name(&p));
        }
    });
    name.filter(|n| !n.is_empty())
}

/// Is another copy of this program running? (The frame helper asks: is the app itself still there?)
pub(crate) fn has_twin() -> bool {
    let me = unsafe { GetCurrentProcessId() };
    let Some(name) = process_name(me) else { return true };
    let mut twin = false;
    snapshot(&mut Vec::new(), |p| twin |= p.pid != me && p.pid != 0 && proc_name(&p).eq_ignore_ascii_case(&name));
    twin
}

/// Where a process's executable is. `None`: gone, or protected.
pub fn process_path(pid: u32) -> Option<String> {
    path_of(pid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_share_is_of_the_whole_pc() {
        // one core flat out for a second on a 16-thread PC: 6.25 %
        assert_eq!(cpu_percent(10_000_000, 1000.0, 16), 6.25);
        // all of them
        assert_eq!(cpu_percent(160_000_000, 1000.0, 16), 100.0);
        assert_eq!(cpu_percent(5_000_000, 2000.0, 1), 25.0);
        assert_eq!(cpu_percent(-5, 1000.0, 8), 0.0);
        assert_eq!(cpu_percent(5, 0.0, 8), 0.0);
    }

    #[test]
    fn snapshot_transfer_counts_match_windows() {
        let counters = || unsafe {
            let mut c = IO_COUNTERS::default();
            GetProcessIoCounters(GetCurrentProcess(), &mut c).unwrap();
            [c.ReadTransferCount, c.WriteTransferCount]
        };
        let before = counters();
        let mut captured = None;
        assert!(snapshot(&mut Vec::new(), |p| {
            if p.pid == std::process::id() { captured = Some(p.transfer); }
        }));
        let after = counters();
        for i in 0..2 {
            assert!((before[i]..=after[i]).contains(&captured.unwrap()[i]));
        }
    }

    #[test]
    fn lists_this_pc() {
        let mut p = Procs::new();
        assert!(p.sample(&HashMap::new()).is_empty());
        assert!(p.known.is_empty() && !p.last.is_empty());
        let mut spin = 0u64;
        let until = Instant::now() + std::time::Duration::from_millis(300);
        while Instant::now() < until {
            spin = spin.wrapping_add(1);
        }
        let apps = p.sample(&HashMap::new());
        assert!(spin > 0 && !apps.is_empty() && apps.len() <= 40);
        assert!(apps.iter().all(|a| a.count >= 1 && (0.0..=100.0).contains(&a.cpu)));
        // this test is busy on one core, so it's in the list, and never offered to end itself
        let me = process_name(std::process::id()).expect("my own name");
        let mine = apps.iter().find(|a| a.name.eq_ignore_ascii_case(&me)).expect("the test's own process is among the busiest");
        assert!(mine.cpu > 0.0 && mine.memory > 0 && !mine.can_end, "{mine:?}");
        assert!(process_path(std::process::id()).is_some());
    }

    #[test]
    fn windows_parts_are_never_ended() {
        assert!(!end_app("svchost", r"C:\Windows\System32\svchost.exe"));
        assert!(!end_app("anything", r"C:\Windows\notepad.exe"));
        assert!(!end_app("anything", ""));
        assert!(!end_app("no-such-app-running", r"C:\Tools\no-such-app-running.exe"));
    }
}
