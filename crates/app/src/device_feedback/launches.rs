//! A foreground change is not necessarily a launch. Match the same live window and
//! a fresh process creation time. Do not bring back suppressed events on Alt+Tab.
use std::{
    collections::VecDeque,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use windows::Win32::{
    Foundation::{CloseHandle, FILETIME},
    System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
    UI::WindowsAndMessaging::*,
};

#[derive(Default)]
pub(super) struct Launches {
    front: u32,
    recent: VecDeque<(u32, u64)>,
}
impl Launches {
    pub(super) fn poll(&mut self, allowed: bool) -> Option<String> {
        unsafe {
            let hwnd = GetForegroundWindow();
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 || pid == std::process::id() || pid == self.front {
                return None;
            }
            self.front = pid;
            if !IsWindowVisible(hwnd).as_bool()
                || IsIconic(hwnd).as_bool()
                || GetWindowTextLengthW(hwnd) == 0
            {
                return None;
            }
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut times = [FILETIME::default(); 4];
            let [made, exit, kernel, user] = &mut times;
            let ok = GetProcessTimes(handle, made, exit, kernel, user);
            let _ = CloseHandle(handle);
            ok.ok()?;
            let started =
                (((made.dwHighDateTime as u64) << 32) | made.dwLowDateTime as u64) / 10_000;
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_millis() as u64
                + 11_644_473_600_000;
            if !self.take(pid, started, now, allowed) {
                return None;
            }
            let exe = pixo_hw::process_path(pid)?;
            let stem = Path::new(&exe).file_stem()?.to_str()?;
            if excluded(stem) || GetForegroundWindow() != hwnd {
                return None;
            }
            Some(stem.to_string())
        }
    }

    fn take(&mut self, pid: u32, started: u64, now: u64, allowed: bool) -> bool {
        while self
            .recent
            .front()
            .is_some_and(|(_, at)| now.saturating_sub(*at) > 8000)
        {
            self.recent.pop_front();
        }
        if started > now || now - started > 8000 || self.recent.contains(&(pid, started)) {
            return false;
        }
        self.recent.push_back((pid, started));
        allowed
    }
}
fn excluded(stem: &str) -> bool {
    matches!(
        stem.to_ascii_lowercase().as_str(),
        "explorer"
            | "shellexperiencehost"
            | "startmenuexperiencehost"
            | "searchhost"
            | "searchapp"
            | "lockapp"
            | "textinputhost"
            | "applicationframehost"
            | "dllhost"
            | "rundll32"
            | "consent"
            | "openwith"
            | "pickerhost"
            | "shellhost"
            | "systemsettingsbroker"
            | "pixo"
            | "dynamicnotch"
            | "conhost"
            | "smartscreen"
            | "werfault"
            | "credentialuibroker"
            | "useroobebroker"
            | "runtimebroker"
            | "searchui"
            | "sihost"
            | "taskhostw"
    )
}
#[test]
fn switching_between_existing_apps_never_replays_an_open() {
    let mut a = Launches::default();
    assert!(!a.take(1, 100, 10000, true));
    assert!(!a.take(1, 10001, 10000, true));
    assert!(!a.take(2, 9800, 10000, false));
    assert!(!a.take(2, 9800, 10100, true));
    assert!(a.take(3, 9800, 10100, true));
    assert!(!a.take(3, 9800, 10200, true));
    assert!(a.take(3, 10200, 10300, true));
    assert!(excluded("SearchHost") && excluded("PIXO"));
}
