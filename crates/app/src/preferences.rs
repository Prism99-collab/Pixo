//! Modeless preferences. Same UI thread and live Settings as the notch, separate input and swap chain.
mod detached;
mod panel;
pub(crate) use panel::KeyField;
use detached::Detached;
use pixo_core::settings::Settings;
use pixo_ui::{win, Gfx, Input, Surface, Ui, UiState};
use std::cell::RefCell;
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    UI::WindowsAndMessaging::*,
};

const WM_MOUSELEAVE: u32 = 0x02a3;
thread_local! {
    static EVENTS:RefCell<Vec<(HWND,u32,WPARAM,LPARAM)>>=const {RefCell::new(Vec::new())};
}
unsafe extern "system" fn procedure(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        m if win::direct_message(m) => {
            EVENTS.with(|events| events.borrow_mut().push((h, m, w, l)));
            return LRESULT(0);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_DPICHANGED => {
            let r = *(l.0 as *const RECT);
            let _ = SetWindowPos(
                h,
                None,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
        WM_CLOSE
        | WM_TIMER
        | WM_KEYFIRST..=WM_KEYLAST
        | WM_MOUSEFIRST..=WM_MOUSELAST
        | WM_MOUSELEAVE
        | WM_CAPTURECHANGED
        | WM_SETFOCUS
        | WM_KILLFOCUS
        | WM_SIZE
        | WM_PAINT => {
            EVENTS.with(|events| events.borrow_mut().push((h, m, w, l)));
            if matches!(m, WM_CLOSE | WM_TIMER | WM_CHAR | WM_KEYDOWN | WM_KEYUP) {
                return LRESULT(0);
            }
        }
        _ => {}
    }
    DefWindowProcW(h, m, w, l)
}

// Keep the controls usable when resizing or snapping Preferences. The detached
// chat shares the input procedure but has its own compact layout.
fn min_track(dpi: u32, work: RECT) -> (i32, i32) {
    let scale = if dpi == 0 { 96 } else { dpi } as f32 / 96.;
    let limit = |size: f32, available: i32| (size * scale).ceil().min(available as f32) as i32;
    (limit(560., work.right - work.left), limit(360., work.bottom - work.top))
}

unsafe extern "system" fn settings_procedure(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_GETMINMAXINFO && l.0 != 0 {
        use windows::Win32::Graphics::Gdi::{
            GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
        };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut info).as_bool() {
            let dpi = windows::Win32::UI::HiDpi::GetDpiForWindow(h);
            let (x, y) = min_track(dpi, info.rcWork);
            // Windows passes a writable MINMAXINFO for this message.
            let size = &mut (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize;
            size.x = size.x.max(x);
            size.y = size.y.max(y);
            return LRESULT(0);
        }
    }
    procedure(h, m, w, l)
}

#[test]
fn preferences_fit_scaled_and_small_work_areas() {
    let work = RECT { left: -1920, top: 0, right: 0, bottom: 1040 };
    assert_eq!(min_track(96, work), (560, 360));
    assert_eq!(min_track(144, work), (840, 540));
    assert_eq!(min_track(192, RECT { right: 960, bottom: 600, ..Default::default() }), (960, 600));
}

pub struct Window {
    hwnd: HWND,
    surface: Surface,
    input: Input,
    state: UiState,
    panel: panel::Panel,
    chat: Option<Detached>,
    dirty: bool,
    pub resizing: bool,
    pub pending_drag: bool,
    size: (u32, u32, f32),
}
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
        EVENTS.with(|q| q.borrow_mut().retain(|e| e.0 != self.hwnd));
    }
}
impl Window {
    pub fn open(g: &Gfx, section: &str) -> windows::core::Result<Self> {
        Self::create(g, section, None)
    }
    pub fn open_chat(
        g: &Gfx,
        shared: crate::chat_panel::SharedChat,
        s: &Settings,
    ) -> windows::core::Result<Self> {
        let mut window = Self::create(g, "", Some(Detached::new(shared, s)))?;
        window.apply_topmost(s.ai_pop_topmost);
        Ok(window)
    }
    fn create(g: &Gfx, section: &str, chat: Option<Detached>) -> windows::core::Result<Self> {
        let class = if chat.is_some() {
            "Pixo3Chat"
        } else {
            "Pixo3Preferences"
        };
        win::register_class(
            class,
            if chat.is_some() { procedure } else { settings_procedure },
            crate::tray::app_icon(32),
        );
        let mut work = RECT::default();
        unsafe {
            SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some((&mut work as *mut RECT).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )?;
        }
        let dpi = unsafe { windows::Win32::UI::HiDpi::GetDpiForSystem() } as f32 / 96.;
        let width = ((924. * dpi) as i32).min(work.right - work.left);
        let height = ((750. * dpi) as i32).min(work.bottom - work.top);
        let left = (work.left + work.right - width) / 2;
        let top = (work.top + work.bottom - height) / 2;
        let [left, top, width, height] = chat
            .as_ref()
            .map(|c| c.placement(work, dpi))
            .unwrap_or([left, top, width, height]);
        let h = win::create_window(
            class,
            if chat.is_some() {
                "Pixo 4  ·  Ask Pixo"
            } else {
                "Pixo 4  ·  Preferences"
            },
            WS_EX_APPWINDOW | WS_EX_NOREDIRECTIONBITMAP,
            WS_OVERLAPPEDWINDOW,
            RECT {
                left,
                top,
                right: left + width,
                bottom: top + height,
            },
            None,
        )?;
        use windows::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE};
        let dark = 1i32;
        unsafe {
            let _ = DwmSetWindowAttribute(
                h,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&dark as *const i32).cast(),
                4,
            );
        }
        let (w, y) = win::client_pixels(h);
        let scale = win::dpi_scale(h);
        let surface = Surface::new(g, h, w, y, scale).inspect_err(|_| unsafe {
            let _ = DestroyWindow(h);
        })?;
        let mut window = Self {
            hwnd: h,
            surface,
            input: Input::default(),
            state: UiState::default(),
            panel: Default::default(),
            chat,
            dirty: true,
            resizing: false,
            pending_drag: false,
            size: (w, y, scale),
        };
        window.show(section);
        Ok(window)
    }
    pub fn edit_profile(&mut self, profile: &pixo_core::profiles::Profile) {
        self.panel.edit_profile(profile);
        self.refresh();
    }
    pub fn show(&mut self, section: &str) {
        self.panel.select(section);
        if self.chat.is_none() {
            self.state.scroll(pixo_ui::id("prefs.body")).jump(0.);
        }
        pixo_sound::wake();
        self.state.focus = if self.chat.is_some() {
            pixo_ui::id("chat.prompt")
        } else {
            0
        };
        unsafe {
            let _ = ShowWindow(
                self.hwnd,
                if IsIconic(self.hwnd).as_bool() {
                    SW_RESTORE
                } else {
                    SW_SHOW
                },
            );
            // A hidden startup can consume the first ShowWindow on this thread.
            if !IsWindowVisible(self.hwnd).as_bool() {
                let _ = ShowWindow(self.hwnd, SW_SHOW);
            }
            let _ = SetForegroundWindow(self.hwnd);
        }
        self.refresh();
    }
    pub fn replacement(&self, g: &Gfx) -> windows::core::Result<Surface> {
        let (w, h, scale) = self.size;
        self.surface.replacement(g, self.hwnd, w, h, scale)
    }
    pub fn install_surface(&mut self, surface: Surface) {
        self.surface = surface;
        self.refresh();
    }
    pub fn refresh(&mut self) {
        self.dirty = true;
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_TIMER, WPARAM(1), LPARAM(0));
        }
    }
    pub fn animating(&self) -> bool {
        self.state.animating
    }

    pub fn set_reduced_motion(&mut self, reduced: bool) {
        self.dirty |= self.state.reduce_motion != reduced;
        self.state.reduce_motion = reduced;
    }

    pub fn pump(
        &mut self,
        g: &Gfx,
        s: &mut Settings,
        now: f64,
        taken: bool,
        desk_conflicts: u8,
        page_conflicts: u32,
    ) -> windows::core::Result<Option<bool>> {
        self.panel.desk_conflicts = desk_conflicts;
        self.panel.page_conflicts = page_conflicts;
        let events = EVENTS.with(|q| {
            let mut queue = q.borrow_mut();
            let mut mine = Vec::new();
            queue.retain(|e| {
                if e.0 == self.hwnd {
                    mine.push(*e);
                    false
                } else {
                    true
                }
            });
            mine
        });
        for (hwnd, msg, w, l) in events {
            match msg {
                WM_CLOSE => return Ok(None),
                WM_TIMER => unsafe {
                    let _ = KillTimer(Some(hwnd), 1);
                },
                WM_SIZE | WM_PAINT => {}
                WM_CAPTURECHANGED if self.input.down.iter().any(|&down| down) => {
                    // A stolen drag is not a click on the last hovered control.
                    self.state.active = 0;
                    self.input.pressed.fill(false);
                    win::feed(&mut self.input, hwnd, msg, w, l);
                }
                _ => {
                    win::feed(&mut self.input, hwnd, msg, w, l);
                }
            }
            self.dirty = true;
        }
        if !self.dirty && !self.animating() {
            return Ok(Some(false));
        }
        self.dirty = false;
        let (w, h) = win::client_pixels(self.hwnd);
        if w == 0 || h == 0 || unsafe { IsIconic(self.hwnd).as_bool() } {
            self.state.animating = false;
            self.resizing = false;
            self.input.end_frame();
            return Ok(Some(std::mem::take(&mut self.pending_drag)));
        }
        let scale = win::dpi_scale(self.hwnd);
        if (w, h, scale) != self.size {
            self.surface.resize(g, w, h, scale)?;
            self.size = (w, h, scale);
        }
        let _ = pixo_sound::take_ui_cue();
        let mut ui = Ui::begin(
            self.surface.begin(g)?,
            &mut self.input,
            &mut self.state,
            now,
        );
        let changed = if let Some(chat) = &mut self.chat {
            chat.draw(&mut ui, s, w as f32 / scale, h as f32 / scale);
            false
        } else {
            self.panel
                .draw(&mut ui, s, w as f32 / scale, h as f32 / scale, taken)
        };
        let _ = crate::feedback::finish(&mut ui);
        self.surface.present(g, ui.end())?;
        if self.input.touch && self.input.pressed[0] && self.state.engaged_editor != 0 {
            let _ = win::show_touch_keyboard(self.hwnd);
        }
        self.input.end_frame();
        if self.input.mouse_in {
            win::set_cursor(self.state.cursor);
        }
        let delay = if self.state.animating {
            // The shared compositor loop drives all visible animations.
            None
        } else {
            self.state
                .wake_at
                .map(|at| ((at - now) * 1000.).max(10.) as u32)
        };
        if let Some(ms) = delay {
            unsafe {
                SetTimer(Some(self.hwnd), 1, ms, None);
            }
        }
        // Preview each drag frame but save and rebind only on release, including
        // when that last mouse position didn't change the slider value.
        self.resizing = self.input.down[0] && (0..4).any(|i|
            self.state.active == pixo_ui::mix(pixo_ui::id("prefs.shape.handle"), i));
        let update = changed || (self.pending_drag && !self.input.down[0]);
        self.pending_drag = self.input.down[0] && (changed || self.pending_drag);
        Ok(Some(update))
    }
}

/// Open only Preferences against an empty profile for local interaction checks.
/// The installed notch stays running and no settings are imported.
#[test]
#[ignore = "opens a temporary native Preferences window"]
fn isolated_provider_window() {
    assert!(pixo_core::paths::is_test_copy());
    assert!(!pixo_core::paths::data("settings.json").exists());
    win::init_com();
    let g = Gfx::new(false).unwrap();
    let mut settings = Settings::default();
    let mut window = Window::open(&g, "ai").unwrap();
    let begin = std::time::Instant::now();
    while begin.elapsed().as_secs() < 150 {
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if window.pump(&g, &mut settings, begin.elapsed().as_secs_f64(), false, 0, 0).unwrap().is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(12));
    }
}
