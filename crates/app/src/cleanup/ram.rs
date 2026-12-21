//! Optional one-shot working-set trim for minimized desktop apps only.
//! No service, elevated token, driver, priority change, or system cache purge.
use std::{collections::HashMap, path::Path, thread, time::Duration};
use windows::{
    core::BOOL,
    Win32::{
        Foundation::{CloseHandle, FILETIME, HANDLE, HWND, LPARAM, LUID},
        Security::{GetTokenInformation, TokenStatistics, TOKEN_QUERY, TOKEN_STATISTICS},
        System::{ProcessStatus::*, Threading::*},
        UI::WindowsAndMessaging::*,
    },
};

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn logon(process: HANDLE) -> Option<LUID> {
    let mut token = HANDLE::default();
    let mut stats = TOKEN_STATISTICS::default();
    let mut n = 0;
    unsafe {
        OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
        let token = Handle(token);
        GetTokenInformation(
            token.0,
            TokenStatistics,
            Some((&mut stats as *mut TOKEN_STATISTICS).cast()),
            std::mem::size_of_val(&stats) as u32,
            &mut n,
        )
        .ok()?;
    }
    Some(stats.AuthenticationId)
}

// Require at least one minimized titled window, with no visible restored
// window in that process. Even a newly opened dialog excludes the app.
#[derive(Default)]
struct Windows {
    minimized: bool,
    restored: bool,
}
unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> BOOL {
    unsafe {
        if IsWindowVisible(hwnd).as_bool() {
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let map = &mut *(data.0 as *mut HashMap<u32, Windows>);
            let app = map.entry(pid).or_default();
            if IsIconic(hwnd).as_bool() {
                app.minimized |= GetWindowTextLengthW(hwnd) > 0;
            } else {
                app.restored = true;
            }
        }
    }
    BOOL(1)
}

fn minimized() -> Vec<u32> {
    let mut map = HashMap::<u32, Windows>::new();
    unsafe {
        if EnumWindows(Some(collect), LPARAM(std::ptr::addr_of_mut!(map) as isize)).is_err() {
            return vec![];
        }
    }
    map.into_iter()
        .filter_map(|(pid, w)| {
            (w.minimized && !w.restored && pid != std::process::id() && pid > 4).then_some(pid)
        })
        .collect()
}

fn allowed(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "chrome.exe"
            | "msedge.exe"
            | "brave.exe"
            | "firefox.exe"
            | "opera.exe"
            | "vivaldi.exe"
            | "notepad.exe"
            | "notepad++.exe"
            | "code.exe"
            | "sublime_text.exe"
            | "obsidian.exe"
            | "winword.exe"
            | "excel.exe"
            | "powerpnt.exe"
            | "sumatrapdf.exe"
            | "acrord32.exe"
            | "mspaint.exe"
            | "figma.exe"
            | "notion.exe"
    )
}

#[derive(Clone, Default)]
pub struct App {
    pub name: String,
    pub pid: u32,
    pub size: u64,
    started: u64,
    cpu: u64,
    io: u64,
}

fn ticks(f: FILETIME) -> u64 {
    (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64
}

fn read(pid: u32, trim: bool) -> Option<(Handle, App)> {
    let mut rights = PROCESS_QUERY_LIMITED_INFORMATION;
    if trim {
        rights |= PROCESS_SET_QUOTA;
    }
    unsafe {
        let handle = Handle(OpenProcess(rights, false, pid).ok()?);
        let h = handle.0;
        let mut critical = BOOL(1);
        IsProcessCritical(h, &mut critical).ok()?;
        if critical.as_bool() || logon(h)? != logon(GetCurrentProcess())? {
            return None;
        }
        let path = pixo_hw::process_path(pid)?;
        let name = Path::new(&path).file_name()?.to_str()?.to_string();
        if !allowed(&name) {
            return None;
        }
        let mut times = [FILETIME::default(); 4];
        let [made, exit, kernel, user] = &mut times;
        GetProcessTimes(h, made, exit, kernel, user).ok()?;
        let mut io = IO_COUNTERS::default();
        GetProcessIoCounters(h, &mut io).ok()?;
        let mut pm = PROCESS_MEMORY_COUNTERS::default();
        pm.cb = std::mem::size_of_val(&pm) as u32;
        if !K32GetProcessMemoryInfo(h, &mut pm, pm.cb).as_bool() {
            return None;
        }
        Some((
            handle,
            App {
                pid,
                name,
                size: pm.WorkingSetSize as u64,
                started: ticks(*made),
                cpu: ticks(*kernel) + ticks(*user),
                io: io.ReadTransferCount.saturating_add(io.WriteTransferCount),
            },
        ))
    }
}

fn idle(a: &App, b: &App) -> bool {
    a.pid == b.pid
        && a.name == b.name
        && a.started == b.started
        && b.size >= 32 * 1024 * 1024
        && b.io == a.io
        && b.cpu.checked_sub(a.cpu).is_some_and(|t| t <= 200_000)
}

pub fn scan() -> Vec<App> {
    let first: Vec<_> = minimized()
        .into_iter()
        .filter_map(|pid| read(pid, false).map(|(_, a)| a))
        .collect();
    if first.is_empty() {
        return vec![];
    }
    thread::sleep(Duration::from_secs(2));
    let still = minimized();
    let mut apps: Vec<_> = first
        .iter()
        .filter(|a| still.contains(&a.pid))
        .filter_map(|a| {
            let (_, b) = read(a.pid, false)?;
            idle(a, &b).then_some(b)
        })
        .collect();
    apps.sort_by_key(|a| std::cmp::Reverse(a.size));
    apps
}

pub fn trim(app: &App) -> Option<u64> {
    let (h, now) = read(app.pid, true)?;
    if !idle(app, &now) || !minimized().contains(&app.pid) {
        return None;
    }
    unsafe {
        let mut foreground = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut foreground));
        if foreground == 0 || foreground == app.pid || !K32EmptyWorkingSet(h.0).as_bool() {
            return None;
        }
        let mut pm = PROCESS_MEMORY_COUNTERS::default();
        pm.cb = std::mem::size_of_val(&pm) as u32;
        if !K32GetProcessMemoryInfo(h.0, &mut pm, pm.cb).as_bool() {
            return Some(0);
        }
        Some(now.size.saturating_sub(pm.WorkingSetSize as u64))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn excludes_services_and_changed_processes() {
        assert!(allowed("Chrome.EXE"));
        for s in [
            "svchost.exe",
            "System",
            "Pixo.exe",
            "explorer.exe",
            "csrss.exe",
            "chrome.exe.bak",
        ] {
            assert!(!allowed(s));
        }
        let a = App {
            pid: 55,
            size: 64 << 20,
            ..Default::default()
        };
        assert!(idle(&a, &a));
        for b in [
            App {
                started: 3,
                ..a.clone()
            },
            App {
                cpu: 300_000,
                ..a.clone()
            },
            App { io: 1, ..a.clone() },
            App {
                pid: 56,
                ..a.clone()
            },
        ] {
            assert!(!idle(&a, &b));
        }
    }
}
