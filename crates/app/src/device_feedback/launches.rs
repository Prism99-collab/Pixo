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
    waiting: Option<(u32, u64, bool)>,
    pending: Option<(u32, u64, String)>,
    recent: VecDeque<(u32, u64)>,
}
impl Launches {
    // An app often owns the foreground before its real window has a title.
    // Remember suppression from the first observation, even if focus mode
    // ends while a splash screen is visible.
    fn ready(&mut self, pid: u32, visible: bool, now: u64, allowed: bool) -> Option<bool> {
        if self.waiting.is_some_and(|(p, _, _)| p != pid) {
            self.waiting = None;
        }
        let (_, since, eligible) = self.waiting.get_or_insert((pid, now, allowed));
        *eligible &= allowed;
        if !visible && now.saturating_sub(*since) < 6000 {
            return None;
        }
        let show = visible && *eligible;
        self.waiting = None;
        self.front = pid;
        Some(show)
    }

    fn deliver(&mut self, pid: u32, now: u64, allowed: bool, busy: bool) -> Option<String> {
        let (owner, at, _) = self.pending.as_ref()?;
        if !allowed || *owner != pid || now.saturating_sub(*at) > 2500 {
            self.pending = None;
            return None;
        }
        if busy { return None; }
        self.pending.take().map(|(_, _, app)| app)
    }

    pub(super) fn poll(&mut self, allowed: bool, busy: bool) -> Option<String> {
        unsafe {
            let hwnd = GetForegroundWindow();
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let tick = pixo_core::time::tick_ms();
            if let Some(app) = self.deliver(pid, tick, allowed, busy) {
                return Some(app);
            }
            if pid == 0 || pid == std::process::id() || pid == self.front {
                if !allowed {
                    if let Some((_, _, eligible)) = &mut self.waiting { *eligible = false; }
                }
                return None;
            }
            let visible = IsWindowVisible(hwnd).as_bool()
                && !IsIconic(hwnd).as_bool()
                && GetWindowTextLengthW(hwnd) > 0;
            let allowed = self.ready(pid, visible, tick, allowed)?;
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
            self.pending = Some((pid, tick, stem.to_string()));
            self.deliver(pid, tick, allowed, busy)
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
fn delayed_titles_and_competing_notices() {
    let mut a = Launches::default();
    assert_eq!(a.ready(8, false, 100, true), None);
    assert_eq!(a.ready(8, true, 500, true), Some(true));
    assert_eq!(a.ready(9, false, 600, false), None);
    assert_eq!(a.ready(9, true, 900, true), Some(false));
    for (pid, now, allowed, show) in [(8, 2000, true, true), (9, 2000, true, false),
        (8, 4000, true, false), (8, 2000, false, false)] {
        a.pending = Some((8, 1000, "Editor".into()));
        assert!(a.deliver(8, 1100, true, true).is_none());
        assert_eq!(a.deliver(pid, now, allowed, false).is_some(), show);
        assert!(a.pending.is_none());
    }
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
