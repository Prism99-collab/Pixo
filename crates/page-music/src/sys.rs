//! The few things the Music page asks Windows directly: opening a link, an app's icon.

use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{SHGetFileInfoW, ShellExecuteW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON, SW_SHOWNORMAL};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Opens a link (or an app's own link, "spotify:…") with whatever handles it. Off the interface thread: Windows
/// may take a moment to find the app.
pub fn open(target: &str) {
    if target.is_empty() {
        return;
    }
    let target = target.to_string();
    let spawned = std::thread::Builder::new().name("pixo-music-open".into()).spawn(move || unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let (verb, file) = (wide("open"), wide(&target));
        let _ = ShellExecuteW(None, PCWSTR(verb.as_ptr()), PCWSTR(file.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
        if com {
            CoUninitialize();
        }
    });
    if spawned.is_err() {
        pixo_core::log!("music: couldn't open a link");
    }
}

/// An exe's icon as a raw handle (0: none). A slow shell call: a worker thread's job. Free it with `free_icon`.
pub fn exe_icon(path: &str) -> isize {
    unsafe {
        let p = wide(path);
        let mut info = SHFILEINFOW::default();
        let ok = SHGetFileInfoW(PCWSTR(p.as_ptr()), FILE_FLAGS_AND_ATTRIBUTES(0), Some(&mut info), std::mem::size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_LARGEICON);
        if ok == 0 {
            return 0;
        }
        info.hIcon.0 as isize
    }
}

pub fn icon(raw: isize) -> HICON {
    HICON(raw as *mut _)
}

pub fn free_icon(raw: isize) {
    if raw != 0 {
        unsafe {
            let _ = DestroyIcon(icon(raw));
        }
    }
}
