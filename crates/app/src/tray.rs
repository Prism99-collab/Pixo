//! The icon in the taskbar's corner: a click opens the notch, a right click shows a short menu.

use pixo_core::loc::t;
use pixo_ui::win::wide;
use windows::core::{w, PCSTR, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::UI::Shell::{Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW};
use windows::Win32::UI::WindowsAndMessaging::*;

static ICON: &[u8] = include_bytes!("../../../assets/app.ico");

/// What the tray asks the notch to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayAsk {
    Open,
    Settings,
    Updates,
    ToggleLock,
    Exit,
}

/// The image inside an .ico file closest to `size` pixels (its bytes: a PNG or a bitmap).
fn icon_image(ico: &[u8], size: u32) -> Option<&[u8]> {
    let count = u16::from_le_bytes([*ico.get(4)?, *ico.get(5)?]) as usize;
    let mut best: Option<(u32, &[u8])> = None;
    for i in 0..count {
        let e = ico.get(6 + i * 16..22 + i * 16)?;
        let w = if e[0] == 0 { 256 } else { e[0] as u32 };
        let len = u32::from_le_bytes([e[8], e[9], e[10], e[11]]) as usize;
        let at = u32::from_le_bytes([e[12], e[13], e[14], e[15]]) as usize;
        let bytes = ico.get(at..at.checked_add(len)?)?;
        // the smallest one that is big enough, else the biggest there is
        let better = match best {
            None => true,
            Some((bw, _)) => (w >= size && (bw < size || w < bw)) || (w < size && bw < size && w > bw),
        };
        if better {
            best = Some((w, bytes));
        }
    }
    best.map(|b| b.1)
}

/// Use the embedded PNG frame for the phone header and home-screen icon.
pub(crate) fn phone_logo_png() -> Option<Vec<u8>> {
    icon_image(ICON, 180)
        .filter(|bytes| bytes.starts_with(b"\x89PNG\r\n\x1a\n"))
        .map(<[u8]>::to_vec)
}

/// Pixo's icon at `size` pixels.
pub fn app_icon(size: u32) -> Option<HICON> {
    let bytes = icon_image(ICON, size)?;
    unsafe { CreateIconFromResourceEx(bytes, true, 0x0003_0000, size as i32, size as i32, LR_DEFAULTCOLOR).ok() }
}

/// Windows' pop-up menus follow the dark theme (they are light by default even on a dark desktop).
fn dark_menus() {
    unsafe {
        let Ok(ux) = LoadLibraryW(w!("uxtheme.dll")) else { return };
        // SetPreferredAppMode (ordinal 135, Windows 10 1903+): 1 = follow the system's theme
        if let Some(f) = GetProcAddress(ux, PCSTR(135 as _)) {
            let set: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(f);
            set(1);
        }
    }
}

pub struct Tray {
    hwnd: HWND,
    message: u32,
    shown: bool,
}

impl Tray {
    /// Adds the icon. `message` is sent to `hwnd` when it is clicked.
    pub fn new(hwnd: HWND, message: u32) -> Tray {
        dark_menus();
        let mut t = Tray { hwnd, message, shown: false };
        t.add();
        t
    }

    fn data(&self, tip: &str) -> NOTIFYICONDATAW {
        let mut d = NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: self.hwnd, uID: 1, uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP, uCallbackMessage: self.message, ..Default::default() };
        let size = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16) as u32;
        d.hIcon = app_icon(size).unwrap_or_default();
        for (i, c) in tip.encode_utf16().take(d.szTip.len() - 1).enumerate() {
            d.szTip[i] = c;
        }
        d
    }

    /// Puts the icon there (again: Explorer restarted and forgot it).
    pub fn add(&mut self) {
        let d = self.data("Pixo");
        self.shown = unsafe { Shell_NotifyIconW(NIM_ADD, &d) }.as_bool();
    }

    pub fn set_locked(&self, locked: bool) {
        let d = self.data(&if locked { t("Pixo (locked, click to unlock)") } else { "Pixo".to_string() });
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
        }
    }

    /// A message from the icon: what the user wants, if anything.
    pub fn on_message(&self, lparam: LPARAM, locked: bool, update: Option<&str>) -> Option<TrayAsk> {
        match (lparam.0 & 0xFFFF) as u32 {
            WM_LBUTTONUP => Some(TrayAsk::Open),
            WM_RBUTTONUP | WM_CONTEXTMENU => self.menu(locked, update),
            _ => None,
        }
    }

    fn menu(&self, locked: bool, update: Option<&str>) -> Option<TrayAsk> {
        unsafe {
            let menu = CreatePopupMenu().ok()?;
            let add = |id: usize, text: String, flags: MENU_ITEM_FLAGS| {
                let text = wide(&text);
                let _ = AppendMenuW(menu, MF_STRING | flags, id, PCWSTR(text.as_ptr()));
            };
            add(1, format!("{}\tWin+Alt+N", t("Open control center")), MENU_ITEM_FLAGS(0));
            add(2, t("Settings…"), MENU_ITEM_FLAGS(0));
            add(3, match update {
                Some(v) => format!("{}  •  {v}", t("Updates")),
                None => t("Updates"),
            }, MENU_ITEM_FLAGS(0));
            add(4, t("Lock the notch (shows things, won't react)"), if locked { MF_CHECKED } else { MENU_ITEM_FLAGS(0) });
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            add(5, t("Exit"), MENU_ITEM_FLAGS(0));
            let _ = SetMenuDefaultItem(menu, 2, 0);
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            // the menu closes when you click elsewhere only if our window is in front
            let _ = SetForegroundWindow(self.hwnd);
            let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, p.x, p.y, None, self.hwnd, None).0;
            let _ = PostMessageW(Some(self.hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(menu);
            match picked {
                1 => Some(TrayAsk::Open),
                2 => Some(TrayAsk::Settings),
                3 => Some(TrayAsk::Updates),
                4 => Some(TrayAsk::ToggleLock),
                5 => Some(TrayAsk::Exit),
                _ => None,
            }
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        if self.shown {
            let d = NOTIFYICONDATAW { cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32, hWnd: self.hwnd, uID: 1, ..Default::default() };
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &d);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phone_logo_is_a_large_png_frame() {
        let logo = phone_logo_png().expect("phone portal needs a PNG in app.ico");
        assert_eq!(&logo[..8], b"\x89PNG\r\n\x1a\n");
        assert!(u32::from_be_bytes(logo[16..20].try_into().unwrap()) >= 180);
        assert_eq!(logo[16..20], logo[20..24]);
    }


    #[test]
    fn the_icon_file_holds_a_small_and_a_big_image() {
        let small = icon_image(ICON, 16).expect("16 px");
        let big = icon_image(ICON, 256).expect("256 px");
        assert!(!small.is_empty() && big.len() >= small.len());
        assert!(icon_image(&[0, 0, 1, 0, 9, 0], 16).is_none(), "a cut-off file is refused, not read past its end");
    }
}
