//! Window plumbing: creating windows, turning Windows messages into `Input`, the clipboard, the cursor.

use std::cell::Cell;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard, SetClipboardData};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetCapture, GetKeyState, ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT, VK_CONTROL, VK_MENU, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::geom::{pt, Point, Rect};
use crate::ui::{Cursor, Input, KeyPress, LEFT, MIDDLE, RIGHT};

const CF_UNICODETEXT: u32 = 13;
const WM_MOUSELEAVE: u32 = 0x02A3;

/// A string as Windows wants it (UTF-16, zero-terminated).
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn instance() -> HINSTANCE {
    unsafe { GetModuleHandleW(None).map(|h| HINSTANCE(h.0)).unwrap_or_default() }
}

/// The window's scale: 1.0 at 96 dpi, 1.5 at 150 %.
pub fn dpi_scale(hwnd: HWND) -> f32 {
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 {
        1.0
    } else {
        dpi as f32 / 96.0
    }
}

pub type WndProc = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

/// Registers a window class once (a second call with the same name is harmless).
pub fn register_class(name: &str, proc: WndProc, icon: Option<HICON>) {
    let name = wide(name);
    let class = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_DBLCLKS,
        lpfnWndProc: Some(proc),
        hInstance: instance(),
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW).unwrap_or_default() },
        hIcon: icon.unwrap_or_default(),
        hIconSm: icon.unwrap_or_default(),
        lpszClassName: PCWSTR(name.as_ptr()),
        ..Default::default()
    };
    unsafe { RegisterClassExW(&class) };
}

/// Creates a window (hidden). `bounds` is in physical pixels.
pub fn create_window(class: &str, title: &str, ex: WINDOW_EX_STYLE, style: WINDOW_STYLE, bounds: RECT, owner: Option<HWND>) -> windows::core::Result<HWND> {
    let (class, title) = (wide(class), wide(title));
    unsafe { CreateWindowExW(ex, PCWSTR(class.as_ptr()), PCWSTR(title.as_ptr()), style, bounds.left, bounds.top, bounds.right - bounds.left, bounds.bottom - bounds.top, owner, None, Some(instance()), None) }
}

/// The window's client area in device-independent pixels.
pub fn client_size(hwnd: HWND) -> (f32, f32) {
    let mut r = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut r);
    }
    let s = dpi_scale(hwnd);
    ((r.right - r.left) as f32 / s, (r.bottom - r.top) as f32 / s)
}

/// The window's client area in physical pixels.
pub fn client_pixels(hwnd: HWND) -> (u32, u32) {
    let mut r = RECT::default();
    unsafe {
        let _ = GetClientRect(hwnd, &mut r);
    }
    ((r.right - r.left).max(1) as u32, (r.bottom - r.top).max(1) as u32)
}

/// Where the pointer is right now, in the window's device-independent pixels (it may be outside).
pub fn pointer_in(hwnd: HWND) -> Point {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
        let _ = ScreenToClient(hwnd, &mut p);
    }
    let s = dpi_scale(hwnd);
    pt(p.x as f32 / s, p.y as f32 / s)
}

/// A local box of the window in screen pixels.
pub fn to_screen(hwnd: HWND, r: Rect) -> RECT {
    let s = dpi_scale(hwnd);
    let mut o = POINT::default();
    unsafe {
        let _ = windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut o);
    }
    RECT { left: o.x + (r.x * s).round() as i32, top: o.y + (r.y * s).round() as i32, right: o.x + (r.right() * s).round() as i32, bottom: o.y + (r.bottom() * s).round() as i32 }
}

fn key_down(vk: u16) -> bool {
    unsafe { GetKeyState(vk as i32) < 0 }
}

thread_local! {
    static HIGH_SURROGATE: Cell<u16> = const { Cell::new(0) };
    static TRACKING: Cell<isize> = const { Cell::new(0) };
}

fn lparam_point(lparam: LPARAM, scale: f32) -> Point {
    let x = (lparam.0 & 0xffff) as i16 as f32;
    let y = ((lparam.0 >> 16) & 0xffff) as i16 as f32;
    pt(x / scale, y / scale)
}

/// Only intercept direct contacts. Precision touchpads continue to use wheel messages.
pub fn direct_message(msg: u32) -> bool {
    matches!(msg, WM_POINTERDOWN | WM_POINTERUPDATE | WM_POINTERUP | WM_POINTERCAPTURECHANGED)
}

pub fn digitizer() -> bool {
    let devices = unsafe { GetSystemMetrics(SM_DIGITIZER) } as u32;
    devices & NID_READY != 0 && devices & (NID_INTEGRATED_TOUCH | NID_EXTERNAL_TOUCH | NID_INTEGRATED_PEN | NID_EXTERNAL_PEN) != 0
}

fn screen_point(hwnd: HWND, l: LPARAM, scale: f32) -> Point {
    let mut p = POINT { x: l.0 as i16 as i32, y: (l.0 >> 16) as i16 as i32 };
    unsafe { let _ = ScreenToClient(hwnd, &mut p); }
    pt(p.x as f32 / scale, p.y as f32 / scale)
}

/// Ask Windows for the touch keyboard belonging to this window, after activation.
pub fn show_touch_keyboard(hwnd: HWND) -> windows::core::Result<bool> {
    use windows::{UI::ViewManagement::InputPane, Win32::System::WinRT::IInputPaneInterop};
    let factory = windows::core::factory::<InputPane, IInputPaneInterop>()?;
    let pane: InputPane = unsafe { factory.GetForWindow(hwnd)? };
    pane.TryShow()
}

/// Feeds one window message into `input`. Returns true when the message was an input event (the caller
/// then draws a frame). The message should still go to `DefWindowProcW` unless the caller handles it.
pub fn feed(input: &mut Input, hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> bool {
    let scale = dpi_scale(hwnd);
    let mods = |input: &mut Input| {
        input.ctrl = key_down(VK_CONTROL.0);
        input.shift = key_down(VK_SHIFT.0);
        input.alt = key_down(VK_MENU.0);
    };
    let button = |input: &mut Input, b: usize, down: bool, p: Point| {
        input.mouse = p;
        input.mouse_in = true;
        if down {
            input.down[b] = true;
            input.pressed[b] = true;
            unsafe { SetCapture(hwnd) };
        } else {
            let was = input.down[b];
            input.down[b] = false;
            input.released[b] = was;
            if !input.down.iter().any(|d| *d) {
                unsafe {
                    // Another window may own capture by the time a queued up
                    // event is processed. Never release that window's drag.
                    if GetCapture() == hwnd { let _ = ReleaseCapture(); }
                }
            }
        }
    };
    match msg {
        m if direct_message(m) => {
            use crate::direct::Sample;
            let flags = (wparam.0 >> 16) as u32;
            let id = wparam.0 as u16;
            if m == WM_POINTERCAPTURECHANGED || flags & POINTER_MESSAGE_FLAG_CANCELED != 0 {
                input.direct.push(id, Sample::Cancel);
                return true;
            }
            if flags & POINTER_MESSAGE_FLAG_PRIMARY == 0 { return false; }
            let p = screen_point(hwnd, lparam, scale);
            let event = match m {
                WM_POINTERDOWN => {
                    mods(input);
                    Sample::Down(p, flags & POINTER_MESSAGE_FLAG_SECONDBUTTON != 0)
                }
                WM_POINTERUP => Sample::Up(p),
                _ if flags & POINTER_MESSAGE_FLAG_INCONTACT != 0 => Sample::Move(p),
                _ => return false,
            };
            input.direct.push(id, event);
            true
        }
        WM_MOUSEMOVE => {
            if input.direct.busy() { return false; }
            input.mouse = lparam_point(lparam, scale);
            input.mouse_in = true;
            // pen and touch arrive as mouse messages carrying this signature
            let extra = unsafe { GetMessageExtraInfo().0 } as usize;
            input.touch = extra & 0xFFFF_FF00 == 0xFF51_5700;
            if TRACKING.get() != hwnd.0 as isize {
                let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                if unsafe { TrackMouseEvent(&mut t) }.is_ok() {
                    TRACKING.set(hwnd.0 as isize);
                }
            }
            true
        }
        WM_MOUSELEAVE => {
            if TRACKING.get() == hwnd.0 as isize {
                TRACKING.set(0);
            }
            if !input.direct.busy() && !input.down.iter().any(|d| *d) {
                input.mouse_in = false;
            }
            true
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            input.touch = false;
            mods(input);
            button(input, LEFT, true, lparam_point(lparam, scale));
            input.double_click = msg == WM_LBUTTONDBLCLK;
            true
        }
        WM_LBUTTONUP => {
            button(input, LEFT, false, lparam_point(lparam, scale));
            true
        }
        WM_RBUTTONDOWN | WM_RBUTTONDBLCLK => {
            mods(input);
            button(input, RIGHT, true, lparam_point(lparam, scale));
            true
        }
        WM_RBUTTONUP => {
            button(input, RIGHT, false, lparam_point(lparam, scale));
            true
        }
        WM_MBUTTONDOWN | WM_MBUTTONDBLCLK => {
            button(input, MIDDLE, true, lparam_point(lparam, scale));
            true
        }
        WM_MBUTTONUP => {
            button(input, MIDDLE, false, lparam_point(lparam, scale));
            true
        }
        WM_CAPTURECHANGED => {
            // something took the pointer away mid-press: let go of everything
            let mut any = false;
            for b in 0..3 {
                if input.down[b] {
                    input.down[b] = false;
                    input.released[b] = true;
                    any = true;
                }
            }
            any
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
            mods(input);
            // Wheel messages carry screen coordinates, even without a preceding move.
            input.mouse = screen_point(hwnd, lparam, scale);
            input.mouse_in = true;
            input.touch = false;
            let notches = ((wparam.0 >> 16) & 0xffff) as i16 as f32 / 120.0;
            if msg == WM_MOUSEHWHEEL {
                input.wheel_tick(true, notches);
            } else if input.shift {
                input.wheel_tick(true, -notches);
            } else {
                input.wheel_tick(false, notches);
            }
            true
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            mods(input);
            input.keys.push(KeyPress { vk: wparam.0 as u16, ctrl: input.ctrl, shift: input.shift, alt: input.alt, repeat: lparam.0 & (1 << 30) != 0 });
            true
        }
        WM_KEYUP | WM_SYSKEYUP => {
            mods(input);
            true
        }
        WM_CHAR => {
            let unit = wparam.0 as u16;
            if (0xD800..0xDC00).contains(&unit) {
                HIGH_SURROGATE.set(unit);
                return false;
            }
            let high = HIGH_SURROGATE.replace(0);
            let ch = if (0xDC00..0xE000).contains(&unit) && high != 0 { char::decode_utf16([high, unit]).next().and_then(|r| r.ok()) } else { char::from_u32(unit as u32) };
            match ch {
                Some(c) if !c.is_control() => {
                    input.text.push(c);
                    true
                }
                _ => false,
            }
        }
        WM_SETFOCUS => {
            input.focused = true;
            true
        }
        WM_KILLFOCUS => {
            input.focused = false;
            true
        }
        _ => false,
    }
}

/// Shows the cursor a frame asked for. Call from `WM_SETCURSOR` (client area) and after each frame.
pub fn set_cursor(c: Cursor) {
    let name = match c {
        Cursor::Arrow => IDC_ARROW,
        Cursor::Hand => IDC_HAND,
        Cursor::Text => IDC_IBEAM,
        Cursor::SizeWE => IDC_SIZEWE,
        Cursor::SizeNS => IDC_SIZENS,
        Cursor::SizeAll | Cursor::Grab => IDC_SIZEALL,
    };
    unsafe {
        if let Ok(h) = LoadCursorW(None, name) {
            SetCursor(Some(h));
        }
    }
}

// A clipboard owner may supply less than the requested limit or omit the
// terminator. Scan only complete UTF-16 units within its actual allocation.
fn clipboard_units(units: &[u16]) -> Option<String> {
    const MAX: usize = 2_000_000;
    let len = units.iter().position(|&u| u == 0).or_else(|| (units.len() > MAX).then_some(MAX))?;
    Some(String::from_utf16_lossy(&units[..len]))
}

#[test]
fn clipboard_reads_stay_in_bounds() {
    assert_eq!(clipboard_units(&[]), None);
    assert_eq!(clipboard_units(&[65, 66]), None);
    assert_eq!(clipboard_units(&[65, 0, 66]).as_deref(), Some("A"));
    assert_eq!(clipboard_units(&wide("日本語🎶")).as_deref(), Some("日本語🎶"));
}

/// The text on the clipboard, if there is any.
pub fn clipboard_text() -> Option<String> {
    unsafe {
        IsClipboardFormatAvailable(CF_UNICODETEXT).ok()?;
        OpenClipboard(None).ok()?;
        let mut out = None;
        if let Ok(h) = GetClipboardData(CF_UNICODETEXT) {
            let g = HGLOBAL(h.0);
            let available = GlobalSize(g) / std::mem::size_of::<u16>();
            let p = GlobalLock(g) as *const u16;
            if !p.is_null() {
                // Keep the 4 MB paste limit without scanning past a short block.
                out = clipboard_units(std::slice::from_raw_parts(p, available.min(2_000_001)));
                let _ = GlobalUnlock(g);
            }
        }
        let _ = CloseClipboard();
        out
    }
}

/// Puts text on the clipboard. Returns false when another app holds the clipboard open.
pub fn set_clipboard_text(text: &str) -> bool {
    let data = wide(text);
    unsafe {
        // Prepare the replacement first. Leave the existing copy intact on
        // allocation, lock or open failures. Windows owns only successful puts.
        let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2) else { return false };
        let p = GlobalLock(g) as *mut u16;
        if p.is_null() {
            let _ = GlobalFree(Some(g));
            return false;
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
        let _ = GlobalUnlock(g);
        let ok = if OpenClipboard(None).is_ok() {
            let ok = EmptyClipboard().is_ok() && SetClipboardData(CF_UNICODETEXT, Some(HANDLE(g.0))).is_ok();
            let _ = CloseClipboard();
            ok
        } else {
            false
        };
        if !ok { let _ = GlobalFree(Some(g)); }
        ok
    }
}

/// Runs the thread's message loop until `WM_QUIT`.
pub fn run_loop() {
    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// Starts COM on this thread (single-threaded: the interface thread). Call once before `Gfx::new`.
pub fn init_com() {
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED);
    }
}
