//! Keep the native overlay in step with the notch even after Windows moves,
//! hides or minimizes it during a display or fullscreen transition.
use super::*;

pub(super) fn wanted(mode: Mode, game: bool, full: bool, hide: bool) -> bool {
    mode == Mode::Expanded || game || !full || !hide
}

fn covers(r: RECT, s: &Screen) -> bool {
    r.left <= s.left && r.top <= s.top && r.right >= s.right && r.bottom >= s.bottom
}

pub(super) fn fullscreen(fg: HWND, outer: RECT, screen: &Screen) -> bool {
    if !covers(outer, screen) {
        return false;
    }
    unsafe {
        let style = GetWindowLongPtrW(fg, GWL_STYLE) as u32;
        // A maximized browser can extend past every monitor edge when the
        // taskbar auto-hides. Its invisible resize border is not content.
        if style & WS_MAXIMIZE.0 != 0 && style & WS_CAPTION.0 == WS_CAPTION.0 {
            return false;
        }
        if style & (WS_THICKFRAME.0 | WS_CAPTION.0) == 0 {
            return true;
        }
        let mut client = RECT::default();
        let mut origin = POINT::default();
        if GetClientRect(fg, &mut client).is_err()
            || !windows::Win32::Graphics::Gdi::ClientToScreen(fg, &mut origin).as_bool()
        {
            return true;
        }
        covers(
            RECT {
                left: origin.x,
                top: origin.y,
                right: origin.x + client.right,
                bottom: origin.y + client.bottom,
            },
            screen,
        )
    }
}

/// Return true only when the native window needed repair. Do not repeatedly
/// raise a healthy topmost window or steal focus from the foreground app.
pub(super) fn restore(hwnd: HWND, bounds: RECT, reveal: bool) -> bool {
    unsafe {
        let minimized = IsIconic(hwnd).as_bool();
        let mut actual = RECT::default();
        if !reveal
            && !minimized
            && IsWindowVisible(hwnd).as_bool()
            && GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0
            && GetWindowRect(hwnd, &mut actual).is_ok()
            && actual == bounds
        {
            return false;
        }
        if minimized {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            bounds.left,
            bounds.top,
            bounds.right - bounds.left,
            bounds.bottom - bounds.top,
            SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        )
        .is_ok()
    }
}

/// Yield to controls immediately beneath the notch. A pointer parked in
/// the old fullscreen player must not leave the idle display transparent.
pub(super) fn dodge(
    over: bool,
    dodged: bool,
    body: pixo_ui::Rect,
    cursor: pixo_ui::Point,
    moving: bool,
) -> bool {
    over && moving && body.inset(if dodged { -12. } else { -5. }).contains(cursor)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hide_only_during_fullscreen_and_respect_explicit_open_and_game_overlay() {
        for mode in [Mode::Idle, Mode::Slim, Mode::Media, Mode::Activity] {
            assert!(!wanted(mode, false, true, true));
            assert!(wanted(mode, false, true, false));
            assert!(wanted(mode, false, false, true));
        }
        assert!(wanted(Mode::Expanded, false, true, true));
        assert!(wanted(Mode::Game, true, true, true));
    }

    #[test]
    fn secondary_screen_and_window_borders_do_not_count_as_video() {
        let screen = Screen {
            left: -1920,
            right: 0,
            top: 0,
            bottom: 1080,
            scale: 1.5,
        };
        let video = RECT {
            left: -1920,
            right: 0,
            top: 0,
            bottom: 1080,
        };
        assert!(covers(video, &screen));
        assert!(!covers(RECT { top: 1, ..video }, &screen));
        assert!(!covers(
            RECT {
                left: 0,
                right: 1920,
                ..video
            },
            &screen
        ));
        assert!(!covers(
            RECT {
                bottom: 1079,
                ..video
            },
            &screen
        ));
    }

    #[test]
    fn desktop_nearby_tabs_and_stationary_cursor_do_not_keep_pixo_clear() {
        let body = pixo_ui::rect(60., 8., 280., 28.);
        let over = body.center();
        assert!(dodge(true, false, body, over, true));
        assert!(!dodge(false, true, body, over, true));
        assert!(!dodge(true, true, body, over, false));
        assert!(!dodge(true, true, body, pixo_ui::pt(200., 60.), true));
    }

    #[test]
    fn restore_an_unexpectedly_hidden_or_moved_window_then_leave_it_alone() {
        // Invisible and non-interactive throughout, including when visible in Win32.
        let bounds = RECT {
            left: 100,
            top: 50,
            right: 340,
            bottom: 88,
        };
        let style = WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT;
        let hwnd = win::create_window("STATIC", "", style, WS_POPUP, bounds, None).unwrap();
        struct TestWindow(HWND);
        impl Drop for TestWindow {
            fn drop(&mut self) {
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
        let _window = TestWindow(hwnd);
        unsafe {
            SetLayeredWindowAttributes(hwnd, COLORREF(0), 0, LWA_ALPHA).unwrap();
            assert!(restore(hwnd, bounds, true));
            assert!(!restore(hwnd, bounds, false));
            let _ = ShowWindow(hwnd, SW_HIDE);
            assert!(restore(hwnd, bounds, false));
            assert!(IsWindowVisible(hwnd).as_bool());
            let _ = ShowWindow(hwnd, SW_SHOWMINNOACTIVE);
            assert!(IsIconic(hwnd).as_bool());
            assert!(restore(hwnd, bounds, false));
            assert!(!IsIconic(hwnd).as_bool());
            SetWindowPos(
                hwnd,
                Some(HWND_NOTOPMOST),
                400,
                200,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE,
            )
            .unwrap();
            assert!(restore(hwnd, bounds, false));
            assert!(!restore(hwnd, bounds, false));
        }
    }
}
