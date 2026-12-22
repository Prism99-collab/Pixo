//! DirectComposition's clear pixels are still part of the topmost HWND.
//! Constrain Windows' own target search, including other processes and OLE.
//! WM_NCHITTEST alone cannot reliably pass a click to another UI thread.

use super::*;
use windows::Win32::Graphics::Gdi::{
    CombineRgn, CreatePolygonRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject, SetWindowRgn,
    ALTERNATE, HRGN, RGN_ERROR, RGN_OR,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Clip {
    bounds: RECT,
    radius: i32,
    ears: i32,
}

impl Clip {
    fn new(body: pixo_ui::Rect, scale: f32, radius: f32, ears: f32) -> Option<Self> {
        let bounds = RECT {
            left: (body.x * scale).floor() as i32,
            top: (body.y * scale).floor() as i32,
            right: (body.right() * scale).ceil() as i32,
            bottom: (body.bottom() * scale).ceil() as i32,
        };
        let w = bounds.right - bounds.left;
        let h = bounds.bottom - bounds.top;
        if w <= 0 || h <= 0 {
            return None;
        }
        Some(Self {
            bounds,
            radius: ((radius * scale).floor() as i32).clamp(0, w.min(h) / 2),
            ears: ((ears * scale).ceil() as i32).clamp(0, h / 2),
        })
    }

    fn region(self) -> Option<HRGN> {
        let b = self.bounds;
        let r = self.radius;
        unsafe {
            // Windows excludes the last pixel of a round region's bounding box.
            let region = if r <= 1 {
                CreateRectRgn(b.left, b.top, b.right, b.bottom)
            } else {
                CreateRoundRectRgn(b.left, b.top, b.right + 1, b.bottom + 1, 2 * r, 2 * r)
            };
            if region.is_invalid() {
                return None;
            }
            if self.ears > 0 || (b.top <= 0 && r > 1) {
                // Keep the screen edge square. Follow the small flares of
                // the attached style without adding rectangular side margins.
                let e = self.ears;
                let cap = if e == 0 {
                    CreateRectRgn(b.left, b.top, b.right, b.top + r)
                } else {
                    let (x, y, z) = (b.left, b.top, b.right);
                    let p = |x, y| POINT { x, y };
                    let d = (e * 3 + 9) / 10;
                    let bottom = y + r.max(e);
                    CreatePolygonRgn(
                        &[
                            p(x - e, y),
                            p(z + e, y),
                            p(z + d, y + d),
                            p(z, y + e),
                            p(z, bottom),
                            p(x, bottom),
                            p(x, y + e),
                            p(x - d, y + d),
                        ],
                        ALTERNATE,
                    )
                };
                if !cap.is_invalid() {
                    let ok = CombineRgn(Some(region), Some(region), Some(cap), RGN_OR) != RGN_ERROR;
                    let _ = DeleteObject(cap.into());
                    if ok {
                        return Some(region);
                    }
                }
                let _ = DeleteObject(region.into());
                return None;
            }
            Some(region)
        }
    }

    fn install(self, hwnd: HWND) -> bool {
        let Some(region) = self.region() else {
            return false;
        };
        unsafe {
            // On success Windows owns the region, including replacement and teardown.
            if SetWindowRgn(hwnd, Some(region), true) != 0 {
                return true;
            }
            let _ = DeleteObject(region.into());
        }
        false
    }
}

impl Notch {
    pub(super) fn pass_input(&mut self) {
        HIT.set(None);
        self.wheel_route.update(false);
        self.set_through(true);
        if self.through
            && self.clip.is_some()
            && unsafe { SetWindowRgn(self.hwnd, None, true) } != 0
        {
            self.clip = None;
        }
    }

    /// Called after presentation and when pointer policy changes. The native
    /// region changes only when its physical dimensions change.
    pub(super) fn sync_hit(&mut self) {
        let v = &self.view;
        let live = v.shown && !self.session_locked && self.display_retry_at.is_none();
        let body = v.body(self.win.w);
        let target = match v.mode {
            Mode::Expanded if live => Some(body),
            Mode::Drop if live && !v.settings.locked => Some(body),
            mode if live
                && mode.is_base()
                && mode != Mode::Game
                && !self.fullscreen
                && !v.settings.locked
                && !v.dodged
                && body.h <= v.shape.h.target + 1.0 =>
            {
                match self.closed_hit {
                    Some((source, face)) if source == mode => Some(if face {
                        crate::face::bounds(body)
                    } else {
                        body
                    }),
                    _ => None,
                }
            }
            _ => None,
        };
        let Some(target) = target else {
            return self.pass_input();
        };
        let k = self.screen.scale;
        let (radius, ears) = v.shell_clip(body);
        let Some(clip) = Clip::new(body, k, radius, ears) else {
            return self.pass_input();
        };
        if self.clip != Some(clip) {
            if !clip.install(self.hwnd) {
                // Fail open. An allocation failure must not block the desktop.
                return self.pass_input();
            }
            self.clip = Some(clip);
        }
        HIT.set(Some(pixo_ui::rect(
            self.bounds.left as f32 + target.x * k,
            self.bounds.top as f32 + target.y * k,
            target.w * k,
            target.h * k,
        )));
        self.set_through(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Gdi::PtInRegion;

    #[test]
    fn clear_space_is_outside_the_native_region_at_each_scale() {
        for k in [1., 1.25, 1.5, 1.75, 2., 2.5] {
            for (w, h, y, r) in [
                (440., 272., 0., 30.),
                (440., 640., 0., 30.),
                (100., 26., 8., 13.),
                (120., 3., 0., 1.),
                (440., 92., 0., 28.),
            ] {
                let body = pixo_ui::rect((560. - w) / 2., y, w, h);
                let clip =
                    Clip::new(body, k, r, if y == 0. && h > 20. { 10. } else { 0. }).unwrap();
                unsafe {
                    let region = clip.region().unwrap();
                    let b = clip.bounds;
                    let cx = (b.left + b.right) / 2;
                    let cy = (b.top + b.bottom) / 2;
                    assert!(PtInRegion(region, cx, cy).as_bool());
                    assert!(PtInRegion(region, cx, b.top).as_bool());
                    assert!(!PtInRegion(region, cx, b.bottom).as_bool());
                    assert!(!PtInRegion(region, cx, b.top - 1).as_bool());
                    if clip.ears > 0 {
                        assert!(
                            !PtInRegion(region, b.left - clip.ears, b.top + clip.ears - 1)
                                .as_bool()
                        );
                    }
                    assert!(!PtInRegion(region, b.right, cy).as_bool());
                    assert!(!PtInRegion(region, b.left - 1, cy).as_bool());
                    if r > 5. {
                        assert!(!PtInRegion(region, b.left, b.bottom - 1).as_bool());
                    }
                    assert!(DeleteObject(region.into()).as_bool());
                }
            }
        }
    }

    #[test]
    fn inactive_windows_and_outside_edges_never_accept_drops() {
        HIT.set(None);
        assert!(!accepts_point(100, 10));
        HIT.set(Some(pixo_ui::rect(-160., -40., 120., 32.)));
        assert!(accepts_point(-160, -40));
        assert!(accepts_point(-41, -9));
        assert!(!accepts_point(-40, -20));
        assert!(!accepts_point(-80, -8));
        HIT.set(None);
        assert!(!accepts_point(-80, -20));
    }

    #[test]
    #[ignore = "requires an interactive Windows desktop, no mouse clicks generated"]
    fn another_thread_can_reach_the_window_behind_the_notch() {
        // Two almost invisible, non-activating test windows. Query Windows from
        // a different thread, just as an app underneath this overlay would.
        struct TestWindow(HWND);
        impl Drop for TestWindow {
            fn drop(&mut self) {
                unsafe {
                    let _ = DestroyWindow(self.0);
                }
            }
        }
        unsafe extern "system" fn proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            if msg == WM_NCHITTEST {
                return window_proc(hwnd, msg, w, l);
            }
            DefWindowProcW(hwnd, msg, w, l)
        }
        unsafe {
            let class = "PixoRegionTest";
            win::register_class(class, proc, None);
            let bounds = RECT {
                left: 62,
                top: 182,
                right: 302,
                bottom: 322,
            };
            let style = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED;
            let create = |c, style| {
                let hwnd = win::create_window(c, "", style, WS_POPUP, bounds, None).unwrap();
                let window = TestWindow(hwnd);
                SetLayeredWindowAttributes(hwnd, COLORREF(0), 1, LWA_ALPHA).unwrap();
                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                window
            };
            let under = create("STATIC", style);
            let top = create(class, style | WS_EX_NOREDIRECTIONBITMAP);
            let sample = || {
                std::thread::spawn(|| {
                    [(182, 192), (182, 268), (78, 253), (182, 312)]
                        .map(|(x, y)| WindowFromPoint(POINT { x, y }).0 as usize)
                })
                .join()
                .unwrap()
            };
            let (a, b) = (top.0 .0 as usize, under.0 .0 as usize);
            let small = pixo_ui::rect(80., 0., 80., 24.);
            HIT.set(Some(pixo_ui::rect(142., 182., 80., 24.)));
            eprintln!(
                "With only WM_NCHITTEST, number of points hitting the top window: {}",
                sample().iter().filter(|&&v| v == a).count()
            );
            assert!(Clip::new(small, 1., 12., 0.).unwrap().install(top.0));
            assert_eq!(sample(), [a, b, b, b]);
            HIT.set(Some(pixo_ui::rect(102., 182., 160., 112.)));
            assert!(Clip::new(pixo_ui::rect(40., 0., 160., 112.), 1., 18., 0.)
                .unwrap()
                .install(top.0));
            assert_eq!(sample(), [a, a, b, b]);
            HIT.set(None);
            SetWindowLongPtrW(
                top.0,
                GWL_EXSTYLE,
                (style | WS_EX_NOREDIRECTIONBITMAP | WS_EX_TRANSPARENT).0 as isize,
            );
            assert_ne!(SetWindowRgn(top.0, None, true), 0);
            assert_eq!(sample(), [b, b, b, b]);
        }
    }
}
