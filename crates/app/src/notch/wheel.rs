//! Some PCs route wheel messages to the foreground application only.
//! Fall back to routing them while the cursor is over the inactive open notch.
use super::*;

pub(super) struct WheelRoute {
    focus_only: bool,
    hook: Option<HHOOK>,
}

impl WheelRoute {
    pub(super) fn new() -> Self {
        let mut routing = MOUSEWHEEL_ROUTING_MOUSE_POS;
        let focus_only = unsafe {
            SystemParametersInfoW(
                SPI_GETMOUSEWHEELROUTING,
                0,
                Some(std::ptr::addr_of_mut!(routing).cast()),
                Default::default(),
            )
            .is_ok()
                && routing != MOUSEWHEEL_ROUTING_MOUSE_POS
        };
        Self {
            focus_only,
            hook: None,
        }
    }

    pub(super) fn update(&mut self, over: bool) {
        if !self.focus_only || !over {
            if let Some(hook) = self.hook.take() {
                unsafe {
                    let _ = UnhookWindowsHookEx(hook);
                }
            }
        } else if self.hook.is_none() {
            self.hook =
                unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(route), Some(win::instance()), 0) }
                    .ok();
        }
    }
}

impl Drop for WheelRoute {
    fn drop(&mut self) {
        self.update(false);
    }
}

unsafe extern "system" fn route(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    let msg = w.0 as u32;
    if code == HC_ACTION as i32 && matches!(msg, WM_MOUSEHWHEEL | WM_MOUSEWHEEL) {
        let event = &*(l.0 as *const MSLLHOOKSTRUCT);
        let hwnd = HWND(WINDOW.load(Ordering::Relaxed) as *mut _);
        if !hwnd.0.is_null() && accepts_point(event.pt.x, event.pt.y)
            && GetForegroundWindow() != hwnd && WindowFromPoint(event.pt) == hwnd {
            let coords = event.pt.x as u16 as u32 | ((event.pt.y as u16 as u32) << 16);
            if PostMessageW(
                Some(hwnd),
                msg,
                WPARAM(event.mouseData as usize),
                LPARAM(coords as isize),
            )
            .is_ok()
            {
                return LRESULT(1);
            }
        }
    }
    CallNextHookEx(None, code, w, l)
}
