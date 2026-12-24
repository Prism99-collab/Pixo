//! App handoffs run on a worker. Shell acceptance alone is not evidence
//! that an application window appeared. Never repeat a successful handoff.
use super::*;
use std::time::Duration;
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{CloseHandle, HWND, LPARAM},
        System::Threading::GetProcessId,
        UI::{
            Shell::{ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOCLOSEPROCESS, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW},
            WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible, SW_SHOWNORMAL},
        },
    },
};

struct Probe {
    pid: u32,
    visible: bool,
}
unsafe extern "system" fn check_window(hwnd: HWND, arg: LPARAM) -> windows::core::BOOL {
    // EnumWindows invokes us synchronously with the caller's Probe.
    let probe = unsafe { &mut *(arg.0 as *mut Probe) };
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)); }
    if pid == probe.pid && unsafe { IsWindowVisible(hwnd).as_bool() } {
        probe.visible = true;
        return false.into();
    }
    true.into()
}

pub(super) fn app(target: &str, cancel: &AtomicBool) -> Result<&'static str, &'static str> {
    if cfg!(test) || cancel.load(Ordering::Acquire) || target.is_empty() || target.contains('\0') {
        return Err("Launch cancelled.");
    }
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) { unsafe { CoUninitialize(); } }
    }
    let _apartment = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok().then(|| Apartment);
    let wide: Vec<u16> = target.encode_utf16().chain([0]).collect();
    let mut run = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        lpFile: PCWSTR(wide.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut run) }
        .map_err(|_| "Windows couldn't start this app. Check its shortcut or choose another match.")?;
    // Store apps and already-open apps often supply no process handle.
    let mut visible = false;
    if !run.hProcess.is_invalid() {
        let pid = unsafe { GetProcessId(run.hProcess) };
        if pid != 0 {
            let mut probe = Probe { pid, visible: false };
            for wait in [0, 75, 150, 250, 400] {
                if cancel.load(Ordering::Acquire) { break; }
                if wait != 0 { std::thread::sleep(Duration::from_millis(wait)); }
                let _ = unsafe { EnumWindows(Some(check_window), LPARAM(std::ptr::addr_of_mut!(probe) as isize)) };
                if probe.visible {
                    visible = true;
                    break;
                }
            }
        }
        let _ = unsafe { CloseHandle(run.hProcess) };
    }
    Ok(if visible { "Window detected" } else { "Launch requested · Window not verified" })
}
