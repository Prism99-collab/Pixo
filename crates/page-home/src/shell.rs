//! The few things Home asks of Windows itself: open a settings page or a link, bring the player's window forward.
//! All of it on a short-lived thread: opening can take a moment and never holds a frame.

use windows::core::{BOOL, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindow, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow, GW_OWNER, SW_RESTORE, SW_SHOWNORMAL};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn spawn(name: &str, f: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name(name.into()).spawn(f) {
        pixo_core::log!("home: no thread ({e})");
    }
}

/// Opens a settings page ("ms-settings:…"), a link or an app the way Explorer would.
pub fn launch(target: &str) {
    let target = wide(target);
    spawn("pixo-home-open", move || unsafe {
        ShellExecuteW(None, PCWSTR::null(), PCWSTR(target.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    });
}

/// The exe's name without its folder or ".exe", lower case: what a media session's app id is matched on.
pub fn exe_stem(app: &str) -> String {
    let file = app.rsplit(['\\', '/']).next().unwrap_or(app);
    let stem = match file.rsplit_once('.') {
        Some((a, ext)) if ext.eq_ignore_ascii_case("exe") => a,
        _ => file,
    };
    stem.to_lowercase()
}

/// Brings the app behind a media session to the front: a Store app by its id, any other by its window.
pub fn open_player(source_app: &str, exe: &str) {
    if source_app.contains('!') {
        // a Store app ("SpotifyAB.SpotifyMusic_…!Spotify")
        return launch(&format!("shell:AppsFolder\\{source_app}"));
    }
    let want = exe_stem(if exe.is_empty() { source_app } else { exe });
    if want.is_empty() {
        return;
    }
    spawn("pixo-home-front", move || {
        if let Some(h) = main_window_of(&want) {
            unsafe {
                if IsIconic(h).as_bool() {
                    let _ = ShowWindow(h, SW_RESTORE);
                }
                let _ = SetForegroundWindow(h);
            }
        }
    });
}

fn main_window_of(stem: &str) -> Option<HWND> {
    windows_matching(|p| exe_stem(p) == stem).next()
}

pub fn has_window(path: &str) -> bool {
    windows_matching(|p| p.eq_ignore_ascii_case(path)).next().is_some()
}

/// Recheck exact image paths at invocation. Ask the window to close normally.
pub fn act_on_window(path: &str, close: bool) -> bool {
    use windows::Win32::{Foundation::WPARAM, UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE}};
    let mut acted = false;
    for h in windows_matching(|p| p.eq_ignore_ascii_case(path)) {
        unsafe {
            if close {
                acted |= PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)).is_ok();
            } else {
                if IsIconic(h).as_bool() { let _ = ShowWindow(h, SW_RESTORE); }
                return SetForegroundWindow(h).as_bool();
            }
        }
    }
    acted
}

fn windows_matching(matches: impl Fn(&str) -> bool) -> impl Iterator<Item=HWND> {
    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> BOOL {
        let list = unsafe { &mut *(out.0 as *mut Vec<HWND>) };
        // a main window: visible, owned by nobody
        if unsafe { IsWindowVisible(h) }.as_bool() && unsafe { GetWindow(h, GW_OWNER) }.map(|o| o.0.is_null()).unwrap_or(true) {
            list.push(h);
        }
        true.into()
    }
    let mut handles: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut handles as *mut _ as isize)) };
    handles.into_iter().filter(move |h| {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(*h, Some(&mut pid)) };
        pid != 0 && path_of(pid).is_some_and(|p| matches(&p))
    })
}

pub(super) fn path_of(pid: u32) -> Option<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
        let _ = CloseHandle(process);
        ok.then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }
}

#[cfg(test)]
mod tests {
    use super::exe_stem;

    #[test]
    fn app_ids_become_exe_names() {
        assert_eq!(exe_stem("Spotify.exe"), "spotify");
        assert_eq!(exe_stem(r"C:\Program Files\VLC\vlc.EXE"), "vlc");
        assert_eq!(exe_stem("MSEdge"), "msedge");
        assert_eq!(exe_stem("com.squirrel.Teams.Teams"), "com.squirrel.teams.teams");
    }
}
