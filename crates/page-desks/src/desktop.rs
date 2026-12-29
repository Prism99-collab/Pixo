//! On-demand Win32 operations. No hook, screen capture, title collection or polling.
use crate::layout::{self, Bounds, Identity, Layout, Match, Slot};
use std::{
    mem::size_of,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use windows::{
    core::{BOOL, PCWSTR, PWSTR},
    Win32::{
        Foundation::{CloseHandle, FILETIME, HWND, LPARAM, POINT, RECT},
        Graphics::{
            Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
            Gdi::*,
        },
        Storage::FileSystem::GetDriveTypeW,
        System::Threading::*,
        UI::WindowsAndMessaging::*,
    },
};

#[derive(Clone)]
pub(super) struct Screen {
    handle: isize,
    primary: bool,
    monitor: RECT,
    work: RECT,
}

impl Screen {
    pub fn label(&self, index: usize) -> String {
        format!(
            "{} {}   ·   {} × {}",
            pixo_core::loc::tr("Display"),
            index + 1,
            self.monitor.right - self.monitor.left,
            self.monitor.bottom - self.monitor.top
        )
    }

    pub fn same(&self, other: &Self) -> bool {
        self.handle == other.handle && self.monitor == other.monitor
    }

    // WINDOWPLACEMENT of non-tool windows uses workspace coordinates.
    // Keep taskbars on the left or at the top out of the saved position.
    fn relative(&self, rect: RECT, workspace: bool) -> Bounds {
        let origin = if workspace { self.monitor } else { self.work };
        let w = (self.work.right - self.work.left) as f32;
        let h = (self.work.bottom - self.work.top) as f32;
        Bounds {
            x: (rect.left - origin.left) as f32 / w,
            y: (rect.top - origin.top) as f32 / h,
            w: (rect.right - rect.left) as f32 / w,
            h: (rect.bottom - rect.top) as f32 / h,
        }
    }

    fn placement(&self, b: Bounds) -> RECT {
        let x = |v: f32| {
            self.monitor.left + ((self.work.right - self.work.left) as f32 * v).round() as i32
        };
        let y = |v: f32| {
            self.monitor.top + ((self.work.bottom - self.work.top) as f32 * v).round() as i32
        };
        RECT {
            left: x(b.x),
            top: y(b.y),
            right: x(b.x + b.w),
            bottom: y(b.y + b.h),
        }
    }
}

pub(super) fn screens() -> Result<Vec<Screen>, &'static str> {
    unsafe extern "system" fn add(h: HMONITOR, _: HDC, _: *mut RECT, p: LPARAM) -> BOOL {
        let mut m = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(h, &mut m).as_bool()
            && m.rcWork.right > m.rcWork.left
            && m.rcWork.bottom > m.rcWork.top
        {
            (*(p.0 as *mut Vec<Screen>)).push(Screen {
                handle: h.0 as isize,
                primary: m.dwFlags & MONITORINFOF_PRIMARY != 0,
                monitor: m.rcMonitor,
                work: m.rcWork,
            });
        }
        true.into()
    }
    let mut all = Vec::<Screen>::new();
    let ok =
        unsafe { EnumDisplayMonitors(None, None, Some(add), LPARAM(&mut all as *mut _ as isize)) };
    if !ok.as_bool() || all.is_empty() {
        return Err("Couldn’t read the displays. Try again.");
    }
    all.sort_by_key(|s| (!s.primary, s.monitor.left, s.monitor.top));
    Ok(all)
}

pub fn fixed_exe(path: &str) -> bool {
    if !layout::local_exe(path) {
        return false;
    }
    let root = [u16::from(path.as_bytes()[0]), 58, 92, 0];
    unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) == 3 }
}

// The outer ApplicationFrameHost window owns the placement. Resolve the
// package's actual process for matching, instead of grouping every UWP app.
fn hosted_pid(frame: HWND) -> Option<u32> {
    unsafe extern "system" fn child(h: HWND, p: LPARAM) -> BOOL {
        let mut class = [0; 80];
        let n = GetClassNameW(h, &mut class).max(0) as usize;
        if class[..n]
            .iter()
            .copied()
            .eq("Windows.UI.Core.CoreWindow".encode_utf16())
        {
            GetWindowThreadProcessId(h, Some(p.0 as *mut u32));
            return false.into();
        }
        true.into()
    }
    let mut pid = 0u32;
    unsafe {
        let _ = EnumChildWindows(
            Some(frame),
            Some(child),
            LPARAM(&mut pid as *mut u32 as isize),
        );
    }
    (pid != 0).then_some(pid)
}

fn identity(hwnd: HWND) -> Option<(Identity, String, String)> {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        if pid == 0
            || pid == std::process::id()
            || !IsWindowVisible(hwnd).as_bool()
            || style & WS_DISABLED.0 != 0
            || (ex & WS_EX_APPWINDOW.0 == 0
                && GetWindow(hwnd, GW_OWNER).is_ok_and(|h| !h.is_invalid()))
            || ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE).0 != 0
            || style & WS_CHILD.0 != 0
            || (style & WS_CAPTION.0 != WS_CAPTION.0
                && style & (WS_MINIMIZEBOX | WS_THICKFRAME).0 == 0
                && ex & WS_EX_APPWINDOW.0 == 0
                && GetWindowTextLengthW(hwnd) == 0)
            || IsHungAppWindow(hwnd).as_bool()
        {
            return None;
        }
        let mut cloaked = 0_u32;
        DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&mut cloaked as *mut u32).cast(), 4).ok()?;
        if cloaked != 0 {
            return None;
        }
        let mut buf = [0; 256];
        let n = GetClassNameW(hwnd, &mut buf);
        if n <= 0 {
            return None;
        }
        let class = String::from_utf16(&buf[..n as usize]).ok()?;
        if matches!(
            class.as_str(),
            "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "TaskListThumbnailWnd"
                | "XamlExplorerHostIslandWindow"
                | "MultitaskingViewFrame"
                | "NotifyIconOverflowWindow"
                | "tooltips_class32"
                | "#32768"
        ) || (class == "#32770" && style & WS_MINIMIZEBOX.0 == 0)
        {
            return None;
        }
        if class == "ApplicationFrameWindow" {
            pid = hosted_pid(hwnd)?;
        }
        let proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut path = [0u16; 2048];
        let mut n = path.len() as u32;
        let (mut start, mut end, mut kernel, mut user) = (
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
            FILETIME::default(),
        );
        let ok =
            QueryFullProcessImageNameW(proc, PROCESS_NAME_WIN32, PWSTR(path.as_mut_ptr()), &mut n)
                .is_ok()
                && GetProcessTimes(proc, &mut start, &mut end, &mut kernel, &mut user).is_ok();
        let _ = CloseHandle(proc);
        if !ok {
            return None;
        }
        let path = String::from_utf16(&path[..n as usize]).ok()?;
        let file = path.rsplit('\\').next()?;
        if !fixed_exe(&path)
            || [
                "Pixo.exe",
                "ApplicationFrameHost.exe",
                "ShellExperienceHost.exe",
                "StartMenuExperienceHost.exe",
                "SearchHost.exe",
                "TextInputHost.exe",
                "LockApp.exe",
                "ShellHost.exe",
                "Widgets.exe",
                "SystemSettingsBroker.exe",
            ]
            .iter()
            .any(|s| file.eq_ignore_ascii_case(s))
        {
            return None;
        }
        let created = ((start.dwHighDateTime as u64) << 32) | start.dwLowDateTime as u64;
        Some((
            Identity {
                handle: hwnd.0 as isize,
                pid,
                created,
            },
            path,
            class,
        ))
    }
}

fn current(h: HWND, displays: &[Screen]) -> Option<(Slot, WINDOWPLACEMENT)> {
    let (id, path, class) = identity(h)?;
    unsafe {
        let screen = displays
            .iter()
            .position(|d| d.handle == MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST).0 as isize)?;
        let mut wp = WINDOWPLACEMENT {
            length: size_of::<WINDOWPLACEMENT>() as u32,
            ..Default::default()
        };
        GetWindowPlacement(h, &mut wp).ok()?;
        let minimized = IsIconic(h).as_bool();
        let maximized =
            IsZoomed(h).as_bool() || (minimized && wp.flags.contains(WPF_RESTORETOMAXIMIZED));
        let bounds = if maximized || minimized {
            displays[screen].relative(wp.rcNormalPosition, true)
        } else {
            let mut r = RECT::default();
            GetWindowRect(h, &mut r).ok()?;
            displays[screen].relative(r, false)
        };
        if !bounds.valid() {
            return None;
        }
        Some((
            Slot {
                path,
                class,
                screen,
                bounds,
                maximized,
                multiple: false,
                live: Some(id),
                minimized,
            },
            wp,
        ))
    }
}

fn windows(displays: &[Screen]) -> Result<Vec<Slot>, &'static str> {
    unsafe extern "system" fn append(hwnd: HWND, p: LPARAM) -> BOOL {
        (*(p.0 as *mut Vec<HWND>)).push(hwnd);
        true.into()
    }
    let mut handles = Vec::<HWND>::new();
    unsafe { EnumWindows(Some(append), LPARAM(&mut handles as *mut _ as isize)) }
        .map_err(|_| "Couldn’t list open windows.")?;
    let slots = handles
        .into_iter()
        .filter_map(|h| current(h, displays).map(|p| p.0))
        .collect::<Vec<_>>();
    Ok(slots)
}

pub struct Snapshot {
    pub counts: layout::Counts,
    pub live: std::collections::HashMap<String, Identity>,
}

pub fn open_counts(book: &layout::Book) -> Option<Snapshot> {
    let entries = windows(&screens().ok()?).ok()?;
    let counts = layout::count_open(book, &entries);
    let live = entries
        .into_iter()
        .filter_map(|s| Some((s.path, s.live?)))
        .collect();
    Some(Snapshot { counts, live })
}

pub fn verified_handle(path: &str, id: Identity) -> Option<HWND> {
    let hwnd = HWND(id.handle as _);
    let (now, exe, _) = identity(hwnd)?;
    (now == id && path.eq_ignore_ascii_case(&exe)).then_some(hwnd)
}

pub fn capture() -> Result<Vec<Slot>, &'static str> {
    let monitors = screens()?;
    let mut slots = windows(&monitors)?;
    for i in 0..slots.len() {
        slots[i].multiple = slots
            .iter()
            .enumerate()
            .any(|(j, s)| j != i && s.same_app(&slots[i]));
    }
    slots.sort_by_key(|s| s.minimized);
    if slots.is_empty() {
        return Err("Open some app windows first, then try again.");
    }
    Ok(slots)
}

#[derive(Clone)]
pub struct Undo {
    slot: Slot,
    previous: WINDOWPLACEMENT,
    work: RECT,
}

impl Undo {
    pub fn same_window(&self, other: &Self) -> bool {
        self.slot.live == other.slot.live
    }
}

fn move_window(
    candidate: &Slot,
    displays: &[Screen],
    target: (usize, Bounds, bool),
    undo: Option<&Undo>,
) -> Option<Undo> {
    let id = candidate.live?;
    let hwnd = HWND(id.handle as _);
    // Recheck the window immediately before placing it. Never match by title.
    let (slot, previous) = current(hwnd, displays)?;
    if slot.live != Some(id) || !slot.same_app(candidate) {
        return None;
    }
    let (display, bounds, maximized) = target;
    let mut wp = previous;
    wp.flags = WPF_ASYNCWINDOWPLACEMENT;
    wp.rcNormalPosition = displays.get(display)?.placement(bounds);
    wp.ptMaxPosition = POINT { x: -1, y: -1 };
    wp.showCmd = if maximized {
        SW_SHOWMAXIMIZED
    } else {
        SW_SHOWNOACTIVATE
    }
    .0 as u32;
    if let Some(saved) = undo {
        if displays
            .get(saved.slot.screen)
            .is_some_and(|d| d.work == saved.work)
        {
            wp.rcNormalPosition = saved.previous.rcNormalPosition;
            wp.ptMaxPosition = saved.previous.ptMaxPosition;
        }
        if saved.previous.showCmd == SW_SHOWMINIMIZED.0 as u32 {
            wp.showCmd = SW_SHOWMINNOACTIVE.0 as u32;
            wp.flags |= saved.previous.flags & WPF_RESTORETOMAXIMIZED;
        }
    }
    unsafe { SetWindowPlacement(hwnd, &wp) }.ok()?;
    Some(Undo {
        work: displays[slot.screen].work,
        slot,
        previous,
    })
}

#[derive(Default)]
pub struct ResultInfo {
    pub undo: Vec<Undo>,
    pub missing: Vec<String>,
    pub permission: Vec<String>,
    pub placed: usize,
    pub minimized: usize,
    pub skipped: usize,
    pub remapped: bool,
}

fn selected_index(
    monitors: &[Screen],
    selected: Option<&Screen>,
) -> Result<Option<usize>, &'static str> {
    selected
        .map(|target| {
            monitors
                .iter()
                .position(|m| m.same(target))
                .ok_or("Display changed. Choose a display again.")
        })
        .transpose()
}

fn destination(
    s: &Slot,
    used: &[usize],
    count: usize,
    target: Option<usize>,
) -> (usize, Bounds, bool) {
    if let Some(i) = target {
        // Preserve the relative layout of each saved display within the chosen one.
        let (_, bounds, maximized) = layout::destination(s, used, 1);
        (i, bounds, maximized)
    } else {
        layout::destination(s, used, count)
    }
}

// Minimize without activating a different app. Keep the exact placement,
// including the restore-to-maximized bit, for the same one-click Undo.
fn minimize(candidate: &Slot, displays: &[Screen], target: Option<usize>) -> Option<Undo> {
    let id = candidate.live?;
    let h = HWND(id.handle as _);
    let (slot, previous) = current(h, displays)?;
    if slot.minimized
        || slot.live != Some(id)
        || !slot.same_app(candidate)
        || target.is_some_and(|i| i != slot.screen)
    {
        return None;
    }
    let mut wp = previous;
    wp.flags = WPF_ASYNCWINDOWPLACEMENT;
    if slot.maximized {
        wp.flags |= WPF_RESTORETOMAXIMIZED;
    }
    wp.showCmd = SW_SHOWMINNOACTIVE.0 as u32;
    unsafe { SetWindowPlacement(h, &wp) }.ok()?;
    Some(Undo {
        work: displays[slot.screen].work,
        slot,
        previous,
    })
}

pub fn clear(selected: Option<&Screen>) -> Result<ResultInfo, &'static str> {
    let monitors = screens()?;
    let target = selected_index(&monitors, selected)?;
    let all = windows(&monitors)?;
    Ok(apply_windows(None, target, &monitors, &all))
}

// All discovery and waiting runs on the existing Desks worker. Never launch a
// second copy for another position of the same app, or for a minimized window.
pub fn restore(
    layout: &Layout,
    selected: Option<&Screen>,
    approval: Option<(&str, &[String])>,
    cancel: &AtomicBool,
) -> Result<ResultInfo, &'static str> {
    let monitors = screens()?;
    let target = selected_index(&monitors, selected)?;
    let initial = windows(&monitors)?;
    let mut info = apply_windows(Some(layout), target, &monitors, &initial);
    if info.missing.is_empty() {
        return Ok(info);
    }
    let mut launcher = crate::launch::Launcher::new();
    let waiting = start_missing(layout, &initial, &mut info, |s| {
        if cancel.load(Ordering::Relaxed) {
            return crate::launch::Started::Unavailable;
        }
        // Approving one legacy app must not start a second instance of
        // another app that timed out during the original restore.
        if let Some((path, pending)) = approval {
            if path != s.path {
                return if pending.contains(&s.path) {
                    crate::launch::Started::NeedsApproval
                } else {
                    crate::launch::Started::Unavailable
                };
            }
        }
        launcher.open(s, approval.map(|(path, _)| path))
    });
    if !waiting.is_empty() {
        wait_for_apps(
            layout,
            &monitors,
            target,
            &initial,
            &mut info,
            waiting,
            cancel,
            || windows(&monitors),
        );
    }
    Ok(info)
}

fn missing_slots<'a>(
    layout: &'a Layout,
    initial: &'a [Slot],
    path: &'a str,
) -> impl Iterator<Item = &'a Slot> {
    layout.slots.iter().filter(move |s| {
        s.path.eq_ignore_ascii_case(path) && layout::matching(s, initial) == Match::Missing
    })
}

fn start_missing(
    layout: &Layout,
    initial: &[Slot],
    info: &mut ResultInfo,
    mut launch: impl FnMut(&Slot) -> crate::launch::Started,
) -> Vec<String> {
    let mut waiting = Vec::new();
    for path in &info.missing {
        let Some(slot) = missing_slots(layout, initial, path).next() else {
            continue;
        };
        match launch(slot) {
            crate::launch::Started::Waiting => waiting.push(path.clone()),
            crate::launch::Started::NeedsApproval => info.permission.push(path.clone()),
            crate::launch::Started::Unavailable => {}
        }
    }
    waiting
}

// Some apps hand off to another process and some briefly show a splash
// screen. Require a matching window to survive two scans, never just a PID.
// Only the original desktop may be minimized, never a window the user opens
// while waiting for a slow app.
fn wait_for_apps(
    layout: &Layout,
    monitors: &[Screen],
    target: Option<usize>,
    initial: &[Slot],
    info: &mut ResultInfo,
    mut waiting: Vec<String>,
    cancel: &AtomicBool,
    mut scan: impl FnMut() -> Result<Vec<Slot>, &'static str>,
) {
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut stable = std::collections::HashMap::new();
    let used = layout.screens();
    let mut delay = 100;
    while !waiting.is_empty() && Instant::now() < deadline && !cancel.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(delay));
        delay = (delay + 75).min(550);
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Ok(displays) = screens() else {
            break;
        };
        if displays.len() != monitors.len()
            || !displays.iter().zip(monitors).all(|(a, b)| a.same(b))
        {
            break;
        }
        let Ok(current) = scan() else {
            continue;
        };
        for path in &waiting {
            let Some(slot) = missing_slots(layout, initial, path).next() else {
                continue;
            };
            // A prior capture with two windows can leave the surviving slot
            // marked multiple. We just launched this missing app, so accept
            // a single fresh matching window, never guess between two.
            let mut matches = current.iter().filter(|w| slot.same_app(w));
            let Some(candidate) = matches.next().filter(|_| matches.next().is_none()) else {
                stable.remove(path);
                continue;
            };
            let Some(live) = candidate.live else {
                continue;
            };
            if stable.insert(path.clone(), live) != Some(live) {
                continue;
            }
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let position = destination(slot, &used, monitors.len(), target);
            if let Some(prev) = move_window(candidate, monitors, position, None) {
                info.undo.push(prev);
                info.placed += 1;
                info.skipped += missing_slots(layout, initial, path)
                    .count()
                    .saturating_sub(1);
                info.missing.retain(|p| p != path);
                if info.placed == 1 {
                    let keep: Vec<_> = initial
                        .iter()
                        .map(|w| layout.slots.iter().any(|s| s.same_app(w)))
                        .collect();
                    hide_others(info, initial, &keep, monitors, target);
                }
            }
        }
        waiting.retain(|p| info.missing.contains(p));
    }
}

fn apply_windows(
    layout: Option<&Layout>,
    target: Option<usize>,
    monitors: &[Screen],
    all: &[Slot],
) -> ResultInfo {
    let mut info = ResultInfo::default();
    let mut keep = vec![false; all.len()];
    if let Some(layout) = layout {
        let used = layout.screens();
        info.remapped = target.is_none() && used.iter().any(|&i| i >= monitors.len());
        for s in layout.slots.iter().rev() {
            let i = match layout::matching(s, all) {
                Match::Missing => {
                    if !info.missing.iter().any(|p| p.eq_ignore_ascii_case(&s.path)) {
                        info.missing.push(s.path.clone());
                    }
                    continue;
                }
                Match::Ambiguous => {
                    // Do not hide a possible match if we could not distinguish it.
                    for (j, w) in all.iter().enumerate() {
                        if s.same_app(w) {
                            keep[j] = true;
                        }
                    }
                    info.skipped += 1;
                    continue;
                }
                Match::Exact(i) => i,
            };
            keep[i] = true;
            if info.undo.iter().any(|u| u.slot.live == all[i].live) {
                info.skipped += 1;
                continue;
            }
            let place = destination(s, &used, monitors.len(), target);
            if let Some(before) = move_window(&all[i], monitors, place, None) {
                info.undo.push(before);
                info.placed += 1;
            } else {
                info.skipped += 1;
            }
        }
        if info.placed == 0 {
            return info;
        }
    }
    hide_others(&mut info, all, &keep, monitors, target);
    info
}
fn hide_others(
    info: &mut ResultInfo,
    all: &[Slot],
    keep: &[bool],
    monitors: &[Screen],
    target: Option<usize>,
) {
    for (i, app) in all.iter().enumerate() {
        if keep[i] || app.minimized || target.is_some_and(|screen| app.screen != screen) {
            continue;
        }
        if let Some(before) = minimize(app, monitors, target) {
            info.undo.push(before);
            info.minimized += 1;
        } else {
            info.skipped += 1;
        }
    }
}

#[cfg(test)]
pub(super) fn test_apply(layout: Option<&Layout>, children: &[u32]) -> ResultInfo {
    // Never operate on user windows in a test. Include only the child fixtures.
    let monitors = screens().unwrap();
    let mut fixtures = windows(&monitors).unwrap();
    fixtures.retain(|s| s.live.is_some_and(|id| children.contains(&id.pid)));
    apply_windows(layout, None, &monitors, &fixtures)
}

pub fn undo(list: &[Undo]) -> Result<usize, &'static str> {
    let displays = screens()?;
    Ok(list
        .iter()
        .filter(|prev| {
            let s = &prev.slot;
            move_window(
                s,
                &displays,
                (
                    if s.screen < displays.len() {
                        s.screen
                    } else {
                        0
                    },
                    s.bounds.fitted(),
                    s.maximized,
                ),
                Some(prev),
            )
            .is_some()
        })
        .count())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "uses one disposable app on an interactive Windows desktop"]
    fn closed_app_handoff_reaches_saved_position_without_retry() {
        use std::process::Command;
        let monitors = screens().unwrap();
        let image = std::env::current_exe().unwrap();
        let slot = Slot {
            path: image.to_str().unwrap().into(),
            class: "Static".into(),
            screen: 0,
            bounds: Bounds {
                x: 0.25,
                y: 0.2,
                w: 0.42,
                h: 0.45,
            },
            maximized: false,
            multiple: true,
            live: None,
            minimized: false,
        };
        let layout = Layout {
            profile: Default::default(),
            name: "Focus".into(),
            slots: vec![slot.clone(), slot],
        };
        let mut result = apply_windows(Some(&layout), None, &monitors, &[]);
        assert_eq!(result.missing.len(), 1);
        let mut child = None;
        let waiting = start_missing(&layout, &[], &mut result, |_| {
            assert!(child.is_none());
            child = Some(
                Command::new(&image)
                    .args(["--exact", "native_test::placement_round_trip", "--ignored"])
                    .env("PIXO_DESKS_TEST_CHILD", "delayed")
                    .spawn()
                    .unwrap(),
            );
            crate::launch::Started::Waiting
        });
        let mut child = child.unwrap();
        let pid = child.id();
        let scan = || {
            windows(&monitors).map(|mut all| {
                all.retain(|s| s.live.is_some_and(|i| i.pid == pid));
                all
            })
        };
        wait_for_apps(
            &layout,
            &monitors,
            None,
            &[],
            &mut result,
            waiting,
            &AtomicBool::new(false),
            scan,
        );
        assert_eq!(
            (result.placed, result.skipped, result.missing.len()),
            (1, 1, 0)
        );
        let start = Instant::now();
        loop {
            let found = scan().unwrap();
            let w = found.first().unwrap();
            if (w.bounds.x - 0.25).abs() < 0.02 && (w.bounds.w - 0.42).abs() < 0.02 {
                let hwnd = HWND(w.live.unwrap().handle as _);
                unsafe {
                    let _ =
                        PostMessageW(Some(hwnd), WM_CLOSE, Default::default(), Default::default());
                }
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(1));
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(child.wait().unwrap().success());
    }
    #[test]
    fn taskbar_offset_negative_origin_and_rescaling() {
        let s = Screen {
            handle: 0,
            primary: false,
            monitor: RECT {
                left: -1920,
                top: 0,
                right: 0,
                bottom: 1080,
            },
            work: RECT {
                left: -1880,
                top: 40,
                right: 0,
                bottom: 1080,
            },
        };
        let area = s.relative(
            RECT {
                left: -1880,
                top: 40,
                right: -940,
                bottom: 1080,
            },
            false,
        );
        let placement = s.placement(area);
        assert_eq!(
            (
                placement.left,
                placement.top,
                placement.right,
                placement.bottom
            ),
            (-1920, 0, -980, 1040)
        );
        assert_eq!(s.relative(placement, true), area);
        let main = Screen {
            handle: 1,
            primary: true,
            monitor: RECT {
                left: 0,
                top: 0,
                right: 2560,
                bottom: 1600,
            },
            work: RECT {
                left: 0,
                top: 0,
                right: 2560,
                bottom: 1540,
            },
        };
        assert_eq!(main.placement(area).right, 1280);
        let displays = [main.clone(), s.clone()];
        assert_eq!(selected_index(&displays, Some(&s)), Ok(Some(1)));
        assert!(selected_index(&displays[..1], Some(&s)).is_err());
        let mut slot = Slot {
            path: String::new(),
            class: String::new(),
            screen: 0,
            bounds: Bounds::FULL,
            maximized: true,
            multiple: false,
            live: None,
            minimized: false,
        };
        assert_eq!(
            destination(&slot, &[0], 2, Some(1)),
            (1, Bounds::FULL, true)
        );
        let (display, left, maximized) = destination(&slot, &[0, 1], 2, Some(1));
        slot.screen = 1;
        let (_, right, _) = destination(&slot, &[0, 1], 2, Some(1));
        assert_eq!((display, left.w, right.x, maximized), (1, 0.5, 0.5, false));
    }
}
