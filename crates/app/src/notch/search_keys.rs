//! When another app already holds the search shortcut (Windows' Copilot app and PowerToys Run take Alt+Space, and
//! so does an old Pixo 2 left running), Windows refuses it to Pixo and the search never opens. Then a keyboard hook
//! answers it instead: it sees the keys before that app does and keeps the shortcut for the notch.
//!
//! The hook runs on a thread of its own: every key typed on the PC passes through it, so it must never wait for
//! the notch to finish drawing a frame.
use super::*;
use std::sync::atomic::AtomicU32;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VIRTUAL_KEY};

/// The modifiers the shortcut wants (`MOD_*` bits); 0 while no hook is wanted.
static WANT: AtomicU32 = AtomicU32::new(0);
/// The space that opened the search went down: its repeats and its release stay with Pixo too.
static HELD: AtomicBool = AtomicBool::new(false);

const SPACE: u32 = 0x20;
/// A key no keyboard has: pressed while Alt is down, it stops the app in front from opening its menu bar when Alt
/// goes up (Alt alone would, since the space never reached it).
const NOTHING: u16 = 0xE8;

/// The hook's thread, while there is one.
#[derive(Default)]
pub(super) struct SearchKeys(Option<u32>);

impl SearchKeys {
    /// Answers `mods` + Space from now on, or nothing when `None`.
    pub(super) fn set(&mut self, mods: Option<HOT_KEY_MODIFIERS>) {
        if let Some(thread) = self.0.take() {
            unsafe {
                let _ = PostThreadMessageW(thread, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
        let Some(mods) = mods else {
            WANT.store(0, Ordering::Relaxed);
            return;
        };
        WANT.store(mods.0 & (MOD_ALT.0 | MOD_CONTROL.0 | MOD_WIN.0), Ordering::Relaxed);
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new().name("pixo-search-keys".into()).spawn(move || unsafe {
            let Ok(hook) = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keys), Some(win::instance()), 0) else {
                let _ = tx.send(None);
                return;
            };
            let _ = tx.send(Some(GetCurrentThreadId()));
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {}
            let _ = UnhookWindowsHookEx(hook);
        });
        self.0 = spawned.ok().and_then(|_| rx.recv().ok().flatten());
        if self.0.is_none() {
            log!("Search shortcut: the keyboard hook couldn't start either");
        }
    }

    pub(super) fn active(&self) -> bool {
        self.0.is_some()
    }
}

impl Drop for SearchKeys {
    fn drop(&mut self) {
        self.set(None);
    }
}

/// The `MOD_*` bits held right now (Shift held means it's another shortcut).
fn held() -> Option<u32> {
    let down = |vk: i32| unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000 != 0;
    if down(0x10) {
        return None;
    }
    let mut mods = 0;
    if down(0x12) {
        mods |= MOD_ALT.0;
    }
    if down(0x11) {
        mods |= MOD_CONTROL.0;
    }
    if down(0x5B) || down(0x5C) {
        mods |= MOD_WIN.0;
    }
    Some(mods)
}

fn tap(vk: u16) {
    let key = |up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), dwFlags: if up { KEYEVENTF_KEYUP } else { Default::default() }, ..Default::default() } },
    };
    unsafe {
        SendInput(&[key(false), key(true)], std::mem::size_of::<INPUT>() as i32);
    }
}

unsafe extern "system" fn keys(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let k = &*(l.0 as *const KBDLLHOOKSTRUCT);
        let want = WANT.load(Ordering::Relaxed);
        if k.vkCode == SPACE && want != 0 {
            match w.0 as u32 {
                WM_KEYDOWN | WM_SYSKEYDOWN if HELD.load(Ordering::Relaxed) => return LRESULT(1), // a repeat
                WM_KEYDOWN | WM_SYSKEYDOWN if held() == Some(want) => {
                    let hwnd = WINDOW.load(Ordering::Relaxed);
                    if hwnd != 0 {
                        if want & MOD_ALT.0 != 0 {
                            tap(NOTHING);
                        }
                        HELD.store(true, Ordering::Relaxed);
                        let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_HOTKEY, WPARAM(HOTKEY_SEARCH as usize), LPARAM(0));
                        return LRESULT(1);
                    }
                }
                WM_KEYUP | WM_SYSKEYUP if HELD.swap(false, Ordering::Relaxed) => return LRESULT(1),
                _ => {}
            }
        }
    }
    CallNextHookEx(None, code, w, l)
}
