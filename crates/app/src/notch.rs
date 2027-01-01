//! The notch's window: where it sits, when it opens and closes, and the loop that draws it.
//!
//! Nothing is drawn while nothing changes. A frame happens when the pointer does something, a spring is
//! still moving, a service says its state changed, or a clock is due. A light timer watches the pointer
//! (the window lets clicks through while closed, so Windows sends it no mouse messages then).

mod desk_keys;
mod gaming;
mod hit;
mod search_keys;
mod visibility;
mod wheel;

use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

use pixo_core::settings::Settings;
use pixo_core::{log, Wake};
use pixo_kit::Cmd;
use pixo_ui::{size, win, Cursor, Gfx, Input, Size, Surface, Ui, UiState};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::System::RemoteDesktop::{WTSRegisterSessionNotification, WTSUnRegisterSessionNotification, NOTIFY_FOR_THIS_SESSION};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetKeyState, RegisterHotKey, UnregisterHotKey, SetFocus, HOT_KEY_MODIFIERS, MOD_CONTROL, MOD_ALT, MOD_NOREPEAT, MOD_WIN, VK_CAPITAL, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::shape::{self, ClosedStyle, Mode};
use crate::view::View;

// Time spent editing, dragging or in a picker never counts toward the leave grace.
fn leave_due(since: &mut Option<f64>, now: f64, retained: bool, unvisited_hotkey: bool) -> bool {
    if retained {
        *since = None;
        return false;
    }
    let wait = if unvisited_hotkey { 5.0 } else { 0.3 };
    now - *since.get_or_insert(now) >= wait
}

fn caps_state() -> bool {
    unsafe { GetKeyState(VK_CAPITAL.0 as i32) & 1 != 0 }
}

// Use the existing one-shot wake timer when the UI is still. Pointer
// polling can sleep for 400 ms, longer than the shortest alert.
fn next_wake(ui: Option<f64>, notice: Option<f64>) -> Option<f64> {
    match (ui, notice) {
        (Some(a), Some(b)) => Some(a.min(b)),
        _ => ui.or(notice),
    }
}

// A continuously moving graph or album cover should not submit a full notch
// at 144–360 Hz. Give direct input and transitions the panel's native cadence.
// Count rendering and the compositor wait against the passive frame budget.
fn passive_wait_ms(elapsed: f64, since_input: f64) -> u32 {
    if since_input < 0.5 { return 0; }
    let ms = ((1. / 60. - elapsed.max(0.)) * 1000.).floor() as u32;
    if ms < 2 { 0 } else { ms }
}

fn download_reaction(batch: impl Iterator<Item = pixo_tools::grab::Status>) -> Option<&'static str> {
    use pixo_tools::grab::Status;
    let mut result = None;
    for status in batch {
        match status {
            Status::Failed => return Some("Oops"),
            Status::Done => result = Some("Done"),
            _ => {}
        }
    }
    result
}

#[test]
fn download_feedback_skips_cancelled_jobs_and_prioritizes_errors() {
    use pixo_tools::grab::Status::*;
    assert_eq!(download_reaction([Waiting, Stopped].into_iter()), None);
    assert_eq!(download_reaction([Done, Stopped].into_iter()), Some("Done"));
    assert_eq!(download_reaction([Failed, Done].into_iter()), Some("Oops"));
}

fn windows_motion_enabled() -> bool {
    let mut enabled = 1i32;
    unsafe {
        SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(std::ptr::addr_of_mut!(enabled).cast()), Default::default()).is_err() || enabled != 0
    }
}

const CLASS: &str = "Pixo3Notch";
const TIMER_POLL: usize = 1;
const TIMER_WAKE: usize = 2;
const TIMER_TIDY: usize = 3;
const HOTKEY_SEARCH: i32 = 0x4E02;
const HOTKEY_STOP_AI: i32 = 0x4E09;

fn search_modifiers(name: &str) -> Option<HOT_KEY_MODIFIERS> {
    Some(match name {
        "off" => return None,
        "ctrl-space" => MOD_CONTROL,
        "ctrl-alt-space" => MOD_CONTROL | MOD_ALT,
        "win-alt-space" => MOD_WIN | MOD_ALT,
        _ => MOD_ALT,
    })
}

const HOTKEY_TOGGLE: i32 = 0x4E01;
const WM_WAKE: u32 = WM_APP + 1;
const WM_TRAY: u32 = WM_APP + 2;
const WM_MOUSELEAVE: u32 = 0x02A3;

thread_local! {
    /// Messages the window got, waiting for the loop (the window procedure never touches the notch itself:
    /// Windows calls it in the middle of other calls).
    static INBOX: RefCell<Vec<(u32, WPARAM, LPARAM)>> = const { RefCell::new(Vec::new()) };
    // A second check for mouse, wheel and OLE events. None always means pass through.
    static HIT: Cell<Option<pixo_ui::Rect>> = const { Cell::new(None) };
    static CURSOR: Cell<Cursor> = const { Cell::new(Cursor::Arrow) };
    /// The notch takes the keyboard when clicked (a text box is in use).
    static TAKES_KEYS: Cell<bool> = const { Cell::new(false) };
    /// The message Explorer sends when the taskbar is made again (the tray icon must be added again).
    static SHELL_HOOK: Cell<u32> = const { Cell::new(0) };
    static TASKBAR_MADE: Cell<u32> = const { Cell::new(0) };
}

static WINDOW: AtomicIsize = AtomicIsize::new(0);
static WAKE_SENT: AtomicBool = AtomicBool::new(false);

/// What services call after their state changed, from any thread: one message, however many calls.
pub fn waker() -> Wake {
    Arc::new(|| {
        let hwnd = WINDOW.load(Ordering::Relaxed);
        if hwnd != 0 && !WAKE_SENT.swap(true, Ordering::AcqRel) {
            unsafe {
                if PostMessageW(Some(HWND(hwnd as _)), WM_WAKE, WPARAM(0), LPARAM(0)).is_err() {
                    // A full Windows queue must not suppress every later service update.
                    WAKE_SENT.store(false, Ordering::Release);
                }
            }
        }
    })
}

pub(crate) fn accepts_point(x: i32, y: i32) -> bool {
    HIT.get().is_some_and(|r| x as f32 >= r.x && y as f32 >= r.y && (x as f32) < r.right() && (y as f32) < r.bottom())
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        m if win::direct_message(m) => {
            INBOX.with(|q| q.borrow_mut().push((m, wparam, lparam)));
            return LRESULT(0);
        }
        WM_NCHITTEST => {
            let x = lparam.0 as i16 as i32;
            let y = (lparam.0 >> 16) as i16 as i32;
            if !accepts_point(x, y) {
                return LRESULT(HTTRANSPARENT as isize);
            }
        }
        WM_MOUSEACTIVATE => return LRESULT(if TAKES_KEYS.get() { MA_ACTIVATE } else { MA_NOACTIVATE } as isize),
        WM_ERASEBKGND => return LRESULT(1),
        WM_SETCURSOR if (lparam.0 & 0xFFFF) as u32 == HTCLIENT => {
            win::set_cursor(CURSOR.get());
            return LRESULT(1);
        }
        WM_DESTROY => {
            if SHELL_HOOK.replace(0) != 0 { let _ = DeregisterShellHookWindow(hwnd); }
            let _ = WTSUnRegisterSessionNotification(hwnd);
            PostQuitMessage(0);
            return LRESULT(0);
        }
        WM_MOUSEFIRST..=WM_MOUSELAST | WM_MOUSELEAVE | WM_CAPTURECHANGED | WM_CANCELMODE | WM_KEYFIRST..=WM_KEYLAST | WM_SETFOCUS | WM_KILLFOCUS | WM_TIMER | WM_HOTKEY | WM_WAKE | WM_TRAY | WM_WTSSESSION_CHANGE | WM_DEVICECHANGE | WM_POWERBROADCAST | WM_DISPLAYCHANGE | WM_DPICHANGED | WM_SETTINGCHANGE => {
            INBOX.with(|q| q.borrow_mut().push((msg, wparam, lparam)));
            // keys are ours alone (Alt + a letter must not beep or open a menu)
            if (WM_KEYFIRST..=WM_KEYLAST).contains(&msg) || msg == WM_TIMER || msg == WM_HOTKEY || msg == WM_WAKE {
                return LRESULT(0);
            }
        }
        m if m != 0 && (m == TASKBAR_MADE.get() || (m == SHELL_HOOK.get() && wparam.0 == 0x8006)) => INBOX.with(|q| q.borrow_mut().push((msg, wparam, lparam))),
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

/// Where the notch's screen is, in physical pixels, and its scale.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Screen {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    scale: f32,
}

impl Screen {
    fn logical_size(&self) -> Size {
        size((self.right - self.left) as f32 / self.scale, (self.bottom - self.top) as f32 / self.scale)
    }
}

fn primary_screen() -> Option<Screen> {
    unsafe {
        let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(mon, &mut info).as_bool() {
            return None;
        }
        let r = info.rcMonitor;
        // locked or asleep, Windows can report an empty screen: the caller keeps the old place
        if r.right - r.left <= 0 || r.bottom - r.top <= 0 {
            return None;
        }
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        Some(Screen { left: r.left, top: r.top, right: r.right, bottom: r.bottom, scale: (dx.max(96) as f32) / 96.0 })
    }
}

/// The window's box on its screen: centred, moved sideways by `pos` (−1 the left edge … 1 the right edge).
fn place(s: &Screen, win: Size, pos: f64) -> RECT {
    let w = (win.w * s.scale).round() as i32;
    let h = (win.h * s.scale).round() as i32;
    let free = ((s.right - s.left) - w).max(0) as f64;
    let left = s.left + (free / 2.0 + free / 2.0 * pos.clamp(-1.0, 1.0)).round() as i32;
    RECT { left, top: s.top, right: left + w, bottom: s.top + h }
}

// Window messages use logical buttons, GetAsyncKeyState uses physical ones.
fn mouse_button(index: usize) -> bool {
    let vk = match index {
        pixo_ui::MIDDLE => VK_MBUTTON,
        _ if (index == pixo_ui::LEFT) != (unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0) => VK_LBUTTON,
        _ => VK_RBUTTON,
    };
    unsafe { GetAsyncKeyState(vk.0 as i32) < 0 }
}

/// The window as big as the open panel needs at this panel size.
fn window_size(k: f32) -> Size {
    size(shape::WINDOW.w.max((shape::EXPANDED.w * k).ceil() + 120.0), shape::WINDOW.h.max((shape::EXPANDED.h * k).ceil() + 28.0))
}

pub struct Notch {
    hwnd: HWND,
    g: Gfx,
    surface: Surface,
    gpu: Option<std::sync::mpsc::Receiver<pixo_ui::gfx::HardwareDevice>>,
    first_surface: Option<(Surface, Gfx)>,
    gpu_retry_at: Option<f64>,
    display_retry_at: Option<f64>,
    input: Input,
    st: UiState,
    pub view: View,
    start: Instant,
    screen: Screen,
    bounds: RECT,
    win: Size,
    /// The window lets clicks through to what's under it.
    through: bool,
    clip: Option<hit::Clip>,
    closed_hit: Option<(Mode, bool)>,
    trace: bool,
    digitizer: bool,
    wheel_route: wheel::WheelRoute,
    touch_until: f64,
    dirty: bool,
    // ── the pointer
    last_ptr: POINT,
    moved_at: f64,
    interaction_at: f64,
    rest_at: f64,
    still_from: POINT,
    edge_since: Option<f64>,
    outside_since: Option<f64>,
    opened_by_key: bool,
    entered: bool,
    preferences: Option<crate::preferences::Window>,
    chat:crate::chat_panel::SharedChat,
    detached:Option<crate::preferences::Window>,
    search_binding: String,
    desk_keys: desk_keys::Bindings,
    page_keys: crate::page_keys::Bindings,
    search_keys: search_keys::SearchKeys,
    previous_window: Option<HWND>,
    hold_open: bool,
    // ── what's in front
    startup: (bool, bool),
    // Just the toggle state. No global keyboard hook or typed characters.
    caps_on: bool,
    background_at: f64,
    next_reminder: f64,
    fg_checked: f64,
    over_top: bool,
    fullscreen: bool,
    session_locked: bool,
    windows_motion: bool,
    poll_ms: u32,
    tray: crate::tray::Tray,
    services: crate::services::Services,
    device_feedback: crate::device_feedback::DeviceFeedback,
    health: crate::health::Health,
    game: crate::game::Tracker,
    gaming: gaming::Bridge,
    budget: crate::budget::Budget,
    updates: crate::updates::Updates,
    transfers: Option<crate::transfer::Registration>,
    grab: pixo_tools::grab::Grab,
    alerts: Option<crate::alerts::Alerts>,
}

impl Notch {
    pub fn new(settings: Settings, started: Instant) -> windows::core::Result<Notch> {
        let profile = std::env::var_os("PIXO_PROFILE").is_some();
        let elapsed = || started.elapsed().as_micros();
        let settings_us = elapsed();
        let services = crate::services::Services::start(waker(), settings.device_hub);
        let alerts = (!pixo_core::paths::is_test_copy()).then(|| crate::alerts::Alerts::start(waker(), &settings));
        pixo_ai::ledger::set_monthly(settings.ai_month_budget > 0.);
        pixo_sound::configure(crate::feedback::config(&settings));
        let startup = (settings.start_with_windows, settings.keep_running);
        let services_us = elapsed();
        let mut view = View::new(settings);
        let mut clipboard = pixo_page_clipboard::ClipboardPage::new(waker());
        if !pixo_core::paths::is_test_copy() { clipboard.configure(&view.settings); }
        let mut search=crate::search_page::SearchPage::new(waker());
        search.sources(clipboard.history(), clipboard.shelf());
        let chat=search.chat.clone();
        let launcher_index = search.launcher_index.clone();
        let gaming = gaming::Bridge::attach(&mut view,launcher_index.clone());
        chat.borrow_mut().web_link=services.web_link.clone();
        view.set_page(pixo_kit::pages::SEARCH,Box::new(search));
        view.set_page(pixo_kit::pages::TOOLS, Box::new(crate::tools_page::ToolsPage::new(&view.settings)));
        let hardware = pixo_page_hardware::HardwarePage::new(services.hw.clone(), waker());
        let log = hardware.strain_log().expect("live hardware log");
        chat.borrow_mut().pc = Some(crate::chat_panel::Diagnostics::new(&services.hw, &log));
        let health = crate::health::Health::new(log);
        view.set_page(pixo_kit::pages::HARDWARE, Box::new(hardware));
        view.set_page(pixo_kit::pages::HOME, Box::new(services.home(waker())));
        let notify = alerts.as_ref().map(|a| a.service.clone());
        chat.borrow_mut().notifications = notify.as_ref().map(Arc::downgrade);
        let mut flow = pixo_page_flow::FlowPage::new(waker());
        if let Some(n) = &notify { flow = flow.with_notifications(n.clone()); }
        view.set_page(pixo_kit::pages::FLOW, Box::new(flow));
        view.set_page(pixo_kit::pages::AI_USAGE, Box::new(pixo_page_usage::UsagePage::new(waker())));
        view.set_page(pixo_kit::pages::CALLS, Box::new(pixo_page_calls::CallsPage::new(
            waker(), services.audio.clone(), services.focus.clone(), notify, services.media.clone(), launcher_index,
        )));
        view.set_page(pixo_kit::pages::PHONE, Box::new(crate::phone::PhonePage::new(waker())));
        view.set_page(pixo_kit::pages::TERMINAL, Box::new(pixo_page_terminal::TerminalPage::new(waker())));
        view.set_page(pixo_kit::pages::WEATHER, Box::new(pixo_page_weather::WeatherPage::new(waker())));
        view.set_page(pixo_kit::pages::DESKS, Box::new(pixo_page_desks::DesksPage::new(waker())));
        view.set_page(pixo_kit::pages::CLEANUP, Box::new(crate::cleanup::CleanupPage::new(waker()).with_audio(services.audio.clone())));
        view.set_page(pixo_kit::pages::SALAT, Box::new(pixo_page_weather::SalatPage::new(waker())));
        let grab = pixo_tools::grab::Grab::new(waker());
        let device_feedback = crate::device_feedback::DeviceFeedback::new(clipboard.history());
        view.set_page(pixo_kit::pages::CLIPBOARD, Box::new(clipboard));
        view.set_page(pixo_kit::pages::DOWNLOADS, Box::new(pixo_page_downloads::DownloadsPage::with_grab(waker(), grab.clone())));
        view.set_page(pixo_kit::pages::TOOLBOX, Box::new(pixo_page_toolbox::ToolboxPage::new(waker())));
        view.set_page(pixo_kit::pages::CONVERTER, Box::new(pixo_page_converter::ConverterPage::new(waker())));
        view.set_page(pixo_kit::pages::MUSIC, Box::new(pixo_page_music::MusicPage::new(services.media.clone(), services.audio.clone(), waker())));
        view.set_page(pixo_kit::pages::AUDIO, Box::new(crate::studio::Studio::new(Some(services.audio.clone()))));
        let mut preferences = pixo_page_settings::SettingsPage::new(waker());
        preferences.set_asker(crate::chat_panel::settings_asker());
        view.set_page(pixo_kit::pages::SETTINGS, Box::new(preferences));
        view.set_page(pixo_kit::pages::COLORS, Box::new(pixo_page_settings::ColorsPage::new(waker())));
        let pages_us = elapsed();
        let screen = primary_screen().unwrap_or(Screen { right: 1920, bottom: 1080, scale: 1.0, ..Default::default() });
        view.fit_panel(screen.logical_size());
        let win = window_size(view.sizes.k);
        let bounds = place(&screen, win, view.settings.pos_x);
        win::register_class(CLASS, window_proc, crate::tray::app_icon(32));
        let ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT;
        let hwnd = win::create_window(CLASS, "Pixo", ex, WS_POPUP, bounds, None)?;
        unsafe {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
        }
        WINDOW.store(hwnd.0 as isize, Ordering::Relaxed);
        let window_us = elapsed();
        // Present immediately while the display driver starts on a worker.
        let g = Gfx::new(true).or_else(|_| Gfx::new(false))?;
        g.apply_ui_family(&view.settings.notch_font);
        let graphics_us = elapsed();
        let surface = Surface::new(&g, hwnd, (bounds.right - bounds.left) as u32, (bounds.bottom - bounds.top) as u32, screen.scale)?;
        let surface_us = elapsed();
        let mut input = Input::default();
        input.mouse = pixo_ui::pt(-1000.0, -1000.0);
        let mut n = Notch {
            hwnd,
            g,
            surface,
            gpu: None,
            first_surface: None,
            gpu_retry_at: None,
            display_retry_at: None,
            input,
            st: UiState::default(),
            view,
            start: Instant::now(),
            screen,
            bounds,
            win,
            through: true,
            clip: None,
            closed_hit: None,
            trace: std::env::var_os("PIXO_TRACE").is_some(),
            digitizer: win::digitizer(),
            wheel_route: wheel::WheelRoute::new(),
            touch_until: 0.,
            dirty: true,
            last_ptr: POINT::default(),
            moved_at: 0.0,
            interaction_at: 0.0,
            rest_at: 0.0,
            still_from: POINT::default(),
            edge_since: None,
            outside_since: None,
            opened_by_key: false,
            entered: false,
            preferences: None,chat,detached:None,
            search_binding: String::new(),
            desk_keys: Default::default(),
            page_keys: Default::default(),
            search_keys: Default::default(),
            previous_window: None,
            hold_open: false,
            startup,
            caps_on: caps_state(),
            background_at: -1.0,
            next_reminder: 0.,
            fg_checked: -10.0,
            over_top: false,
            fullscreen: false,
            session_locked: false,
            windows_motion: windows_motion_enabled(),
            poll_ms: 0,
            tray: crate::tray::Tray::new(hwnd, WM_TRAY),
            services,
            device_feedback,
            budget: Default::default(),
            updates: Default::default(),
            health,
            game: Default::default(),
            gaming,
            grab,
            transfers: crate::transfer::Registration::new(hwnd, waker()).map_err(|e|log!("drop registration: {e}")).ok(),
            alerts,
        };
        // HSHELL_FLASH is only a hint to re-read Windows. Never synthesize a DM from a flashing window.
        if unsafe { RegisterShellHookWindow(hwnd).as_bool() } { SHELL_HOOK.set(unsafe { RegisterWindowMessageW(windows::core::w!("SHELLHOOK")) }); }
        TASKBAR_MADE.set(unsafe { RegisterWindowMessageW(windows::core::w!("TaskbarCreated")) });
        n.tray.set_locked(n.view.settings.locked);
        unsafe {
            if !pixo_core::paths::is_test_copy() && RegisterHotKey(Some(hwnd), HOTKEY_TOGGLE, MOD_WIN | MOD_ALT | MOD_NOREPEAT, b'N' as u32).is_err() {
                log!("Win+Alt+N is taken by another app");
            }
            if let Err(e) = WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) {
                log!("Windows session notifications unavailable: {e}");
            }
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        if n.view.settings.hide_from_capture { let _ = pixo_notify::shell::hide_from_capture(hwnd.0 as isize, true); }
        n.bind_search();
        n.bind_shortcuts();
        n.sync();
        n.set_poll(180);
        let ready_us = elapsed();
        n.frame();
        n.start_gpu();
        n.sync_monitor();
        if profile {
            let present_us = elapsed();
            log!("startup cumulative us settings={settings_us} services={services_us} pages={pages_us} window={window_us} gfx={graphics_us} surface={surface_us} ready={ready_us} present={present_us}");
        }
        Ok(n)
    }

    fn now(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }

    fn set_poll(&mut self, ms: u32) {
        if ms != self.poll_ms {
            self.poll_ms = ms;
            unsafe { SetTimer(Some(self.hwnd), TIMER_POLL, ms, None) };
        }
    }

    fn surface_size(&self) -> Size {
        let mut win=window_size(self.view.sizes.k);
        // Size once on entering chat. Dragging its grip then needs no swap-chain resize.
        if self.view.full_chat() {
            win.h=win.h.max(((shape::EXPANDED.h+self.view.chat_limit())*self.view.sizes.k).ceil()+28.);
        } else if self.view.shape.h.value+24.>win.h {
            win.h=win.h.max(self.win.h);
        }
        win
    }

    /// Puts the window on its screen again (the screen changed, or the panel size did).
    fn reposition(&mut self) {
        if let Some(s) = primary_screen() {
            self.screen = s;
        }
        self.view.fit_panel(self.screen.logical_size());
        self.win = self.surface_size();
        let b = place(&self.screen, self.win, self.view.settings.pos_x);
        if b != self.bounds || self.surface.scale != self.screen.scale {
            self.bounds = b;
            unsafe {
                let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), b.left, b.top, b.right - b.left, b.bottom - b.top, SWP_NOACTIVATE);
            }
            if let Err(e) = self.surface.resize(&self.g, (b.right - b.left) as u32, (b.bottom - b.top) as u32, self.screen.scale) {
                log!("surface resize: {e}");
            }
        }
        self.dirty = true;
    }

    // ───────────────────────────── opening and closing ─────────────────────────────

    /// The mode the notch rests in right now.
    fn base_mode(&self) -> Mode {
        if self.view.game.is_some() { return Mode::Game; }
        if self.view.notice.is_some() || self.view.caps.is_some() { return Mode::Activity; }
        let line = self.view.sizes.style == ClosedStyle::Line;
        if !line && self.view.live.song.as_ref().is_some_and(|s| s.playing) {
            return Mode::Media;
        }
        shape::resting_mode(&self.view.settings, self.over_top)
    }

    /// The services' state changed: the notch shows the new values, and rests in the mode they call for.
    fn sync_alerts(&mut self) {
        let quiet = self.fullscreen || self.view.game.is_some() || self.gaming.quiet;
        pixo_sound::set_hushed(self.session_locked || quiet || self.services.focus.is_on());
        let Some(alerts) = &mut self.alerts else { return };
        let visible = self.view.notice.as_ref().and_then(|n| n.toast);
        let discord=self.view.notice.as_ref().and_then(|n|match &n.action{
            Some(crate::device_feedback::Action::Reply(id)) if pixo_notify::discord::is_row(id)=>Some(id.as_str()),
            _=>None,
        });
        if alerts.drain(self.services.focus.is_on() || self.gaming.quiet, quiet, self.view.mode == Mode::Expanded, self.view.settings.notification_alerts && !self.session_locked, visible, discord) {
            self.view.notice = None;
            self.dirty = true;
        }
        if self.view.notice.is_none() {
            if let Some(p) = alerts.next() {
                if p.sound && !p.update { pixo_sound::alert(&self.view.settings.alert_sound); }
                let (glyph,title,sub)=crate::alerts::summary(&p);
                self.run(Cmd::Notice { glyph:glyph.into(), title, sub });
                let now=self.now();
                if let Some(n) = self.view.notice.as_mut() {
                    n.companion = p.kind == pixo_notify::center::Kind::Message;
                    if !p.update && !quiet && self.view.shown && self.view.settings.notch_face
                        && (self.view.mode == Mode::Expanded || self.view.settings.closed_face())
                    {
                        self.view.face.react(if n.companion { "Message" } else { "Alert" }, now);
                    }
                    n.toast = p.toast_id;
                    n.app_icon=p.icon.as_deref().and_then(|path|self.g.image_from_file(path,48));
                    n.action = if p.kind == pixo_notify::center::Kind::Call {
                        Some(crate::device_feedback::Action::Page(pixo_kit::pages::CALLS))
                    } else {p.reply_id.map(crate::device_feedback::Action::Reply)};
                    if p.kind == pixo_notify::center::Kind::Script {
                        n.until = now + self.view.settings.alert_duration(p.seconds as f64);
                    }
                }
            } else if self.view.mode == Mode::Activity {
                self.view.set_mode(self.base_mode());
            }
        }
    }

    // Keep hardware device creation off the message loop, including after
    // a display driver reset. At most one creation request can be in flight.
    fn start_gpu(&mut self) {
        if !self.g.hardware && self.gpu.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            let wake = waker();
            if std::thread::Builder::new().name("Pixo GPU".into()).spawn(move || {
                if let Ok(device) = pixo_ui::gfx::HardwareDevice::create() {
                    let _ = tx.send(device);
                }
                drop(tx);
                wake();
            }).is_ok() {
                self.gpu = Some(rx);
            }
        }
    }

    // The windows share one D2D device. Stage all swap chains before
    // switching any of them so a failed allocation cannot mix devices.
    fn switch_secondary(&mut self, g: &Gfx) -> windows::core::Result<()> {
        let chat = self.detached.as_ref().map(|w| w.replacement(g)).transpose()?;
        let prefs = self.preferences.as_ref().map(|w| w.replacement(g)).transpose()?;
        if let (Some(window), Some(surface)) = (&mut self.detached, chat) {
            window.install_surface(surface);
        }
        if let (Some(window), Some(surface)) = (&mut self.preferences, prefs) {
            window.install_surface(surface);
        }
        Ok(())
    }

    fn finish_gpu(&mut self) {
        let Some(rx) = &self.gpu else { return };
        let device = match rx.try_recv() {
            Ok(device) => device,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => { self.gpu = None; return; }
        };
        self.gpu = None;
        let result = device.finish().and_then(|g| {
            g.apply_ui_family(&self.view.settings.notch_font);
            let surface = self.surface.replacement(&g, self.hwnd, self.surface.width, self.surface.height, self.screen.scale)?;
            self.switch_secondary(&g)?;
            Ok((surface, g))
        });
        match result {
            Ok((surface, g)) => {
                self.view.release_graphics();
                self.first_surface = Some((std::mem::replace(&mut self.surface, surface), std::mem::replace(&mut self.g, g)));
                self.dirty = true;
            }
            Err(e) => log!("GPU surface unavailable: {e}"),
        }
    }

    fn sync(&mut self) {
        self.finish_gpu();
        while let Some((page, payload)) = self.transfers.as_ref().and_then(|r| r.rx.try_recv().ok()) {
            if self.session_locked || self.view.settings.locked { continue; }
            self.expand(false);
            let caught_files = self.view.receive_drop(page, payload);
            self.view.face.drag_target(None);
            if caught_files && self.view.settings.notch_face && self.view.shown && !self.fullscreen
                && !self.st.reduce_motion && self.view.notice.is_none()
            {
                self.view.face.react("Catch", self.now());
            }
            if !self.st.reduce_motion { self.view.shape.kick(); }
            self.dirty = true;
        }
        self.view.background();
        if self.gaming.redraw.swap(false, Ordering::AcqRel) && self.view.page == pixo_kit::pages::GAMING && self.view.mode == Mode::Expanded {
            self.dirty = true;
        }
        let finished = self.grab.take_finished();
        let viewing_downloads = self.view.mode == Mode::Expanded && self.view.page == pixo_kit::pages::DOWNLOADS;
        if viewing_downloads && self.view.settings.notch_face && self.view.shown
            && !self.session_locked && !self.fullscreen && self.view.notice.is_none()
            && !self.view.launcher && self.view.update_sheet.is_none()
        {
            // The list already shows the result. One silent reaction per batch.
            let near_end = self.view.take_download_anticipation();
            let cue = download_reaction(finished.iter().map(|j| j.status))
                .or_else(|| (near_end && !self.st.reduce_motion).then_some("Anticipate"));
            if let Some(cue) = cue {
                self.view.face.react(cue, self.now());
                self.dirty = true;
            }
        }
        if self.view.settings.dl_notify && !viewing_downloads {
            if let Some(job) = finished.iter().rev().find(|j| matches!(j.status, pixo_tools::grab::Status::Done | pixo_tools::grab::Status::Failed)) {
                let success = job.status == pixo_tools::grab::Status::Done;
                use crate::device_feedback::{Action, Kind};
                let (kind, action) = if success {
                    (Kind::Download, Some(Action::ShowFile(job.file.clone().into())))
                } else {
                    (Kind::DownloadFailed(job.id), None)
                };
                self.show_timed_notice(Cmd::Notice {glyph: "\u{E896}".into(),
                    title: pixo_core::loc::t(if success {"Download complete"} else {"Download failed"}),
                    sub: if success {job.title.clone()} else {job.error.clone()}},
                    kind, action);
            }
        }
        self.sync_alerts();
        if let Some(warning) = self.health.update(&self.services) {
            self.show_timed_notice(warning, crate::device_feedback::Kind::Strain, None);
        }
        let allowed = self.view.settings.system_alerts && !self.view.settings.locked && self.view.notice.is_none()
            && !self.fullscreen && !self.session_locked && !self.services.focus.is_on()
            && self.view.mode.is_base() && self.view.shown;
        if let Some(notice) = self.device_feedback.poll(&self.services, self.now(), allowed) {
            self.show_device_notice(notice);
        }
        let live = self.services.live(self.view.settings.show_media_activity);
        if self.view.mode == Mode::Slim && self.view.sizes.style == ClosedStyle::Line
            && self.view.settings.line_progress && (self.view.live.song.is_some() || live.song.is_some()) {
            self.dirty=true;
        }
        // Cover images can arrive well after playback starts. Only a changed
        // track identity should animate the face, and only on a visible surface.
        if self.view.settings.notch_face && (self.view.mode == Mode::Expanded || self.view.settings.closed_face()) && self.view.shown && !self.session_locked
            && !self.fullscreen && self.view.notice.is_none()
            && matches!(self.view.mode, Mode::Media | Mode::Expanded)
            && !self.view.launcher && !self.view.full_chat()
            && self.view.live.song.as_ref().zip(live.song.as_ref()).is_some_and(|(old, new)| {
                old.track_serial != 0 && new.track_serial != 0 && old.track_serial != new.track_serial
            })
        {
            self.view.face.react("Excited", self.now());
            self.dirty = true;
        }
        self.dirty |= self.view.update_live(live);
        if self.view.mode.is_base() {
            let base = self.base_mode();
            self.dirty |= base != self.view.mode;
            self.view.set_mode(base);
        }
        if self.dirty && self.view.mode == Mode::Idle {
            self.view.measure_parts(&self.g);
        }
    }

    pub fn expand(&mut self, by_key: bool) {
        if self.view.mode == Mode::Expanded {
            return;
        }
        self.closed_hit = None;
        self.opened_by_key = by_key;
        self.entered = false;
        self.outside_since = None;
        self.edge_since = None;
        self.view.bend.peek = false;
        self.view.dodged = false;
        self.show(true);
        if !by_key && self.view.settings.calls_open_on_call {
            if let Some(start) = self.alerts.as_ref().and_then(|a| {
                a.service.calls(|calls, _| calls.auto_open_start())
            }) {
                self.view.prepare_call_page(start);
            }
        }
        self.view.set_mode(Mode::Expanded);
        self.sync_monitor();
        self.sync_alerts();
        self.dirty = true;
        self.set_poll(60);
    }

    fn sync_monitor(&mut self) {
        let visible = self.view.mode == Mode::Expanded && self.view.update_sheet.is_none() && !self.view.launcher && self.view.page == pixo_kit::pages::HARDWARE;
        self.health.configure(&self.services, &self.view.settings, visible);
        if self.game.observing() && self.services.hw.level() == pixo_hw::Level::Off {
            self.services.hw.set_level(pixo_hw::Level::Light);
        }
    }

    fn cancel_press(&mut self) {
        self.input.direct.reset();
        self.touch_until = 0.;
        self.input.down = [false; 3];
        self.input.pressed = [false; 3];
        self.input.released = [false; 3];
        self.st.release_all();
        unsafe {
            use windows::Win32::UI::Input::KeyboardAndMouse::{GetCapture, ReleaseCapture};
            if GetCapture() == self.hwnd { let _ = ReleaseCapture(); }
        }
        self.dirty = true;
    }

    pub fn collapse(&mut self) {
        if self.view.mode != Mode::Expanded || self.view.update_sheet.is_some() {
            return;
        }
        self.closed_hit = None;
        self.pass_input();
        self.hold_open = false;
        self.st.engaged_editor = 0;
        self.cancel_press();
        self.outside_since = None;
        self.st.focus = 0;
        self.take_keys(false);
        if let Some(previous) = self.previous_window.take() {
            unsafe {
                if GetForegroundWindow() == self.hwnd && IsWindow(Some(previous)).as_bool() {
                    let _ = SetForegroundWindow(previous);
                }
            }
        }
        let base = self.base_mode();
        self.view.set_mode(base);
        // Save once per visit, not on every swipe. Exit also flushes the active page.
        if std::mem::take(&mut self.view.page_changed) { self.view.settings.save(); }
        self.view.measure_parts(&self.g);
        self.sync_alerts();
        self.sync_monitor();
        self.show(self.view.game.is_some() || !self.fullscreen || !self.view.settings.hide_in_fullscreen);
        self.dirty = true;
        unsafe { SetTimer(Some(self.hwnd), TIMER_TIDY, 10_000, None) };
    }

    /// Locked, the notch shows things but doesn't open under the pointer.
    fn set_locked(&mut self, locked: bool) {
        if self.view.settings.locked != locked {
            self.view.settings.locked = locked;
            self.bind_shortcuts();
            self.view.settings.save();
            self.tray.set_locked(locked);
            if locked {
                self.pass_input();
                self.cancel_press();
                self.collapse();
            }
        }
    }

    fn show(&mut self, on: bool) {
        let on = on && !(self.gaming.hide && self.view.mode.is_base());
        let changed = self.view.shown != on;
        if changed {
            self.view.shown = on;
            self.view.dodged = false;
            self.edge_since = None;
            if self.view.bend.peek {
                self.view.bend.peek = false;
                self.view.retarget();
            }
            if !on {
                self.closed_hit = None;
                self.pass_input();
                self.cancel_press();
            }
            self.dirty = true;
        }
        if on && !self.session_locked && visibility::restore(self.hwnd, self.bounds, changed) {
            self.dirty = true;
        }
    }

    fn bind_shortcuts(&mut self) {
        self.bind_desks();
        self.page_keys.sync(self.hwnd, &self.view.settings, self.session_locked);
        if let Some(prefs) = self.preferences.as_mut() { prefs.refresh(); }
    }

    fn bind_search(&mut self) {
        let name = &self.view.settings.search_hotkey;
        if pixo_core::paths::is_test_copy() || self.search_binding == *name { return; }
        let mods = search_modifiers(name);
        let taken = unsafe {
            let _ = UnregisterHotKey(Some(self.hwnd), HOTKEY_SEARCH);
            mods.is_some_and(|mods| RegisterHotKey(Some(self.hwnd), HOTKEY_SEARCH, mods | MOD_NOREPEAT, 0x20).is_err())
        };
        // another app holds it: Pixo still answers it, through a keyboard hook
        self.search_keys.set(mods.filter(|_| taken));
        self.view.shortcut_taken = taken && !self.search_keys.active();
        if taken {
            log!("Search shortcut {name} is held by another app{}", if self.search_keys.active() { ": answered through a keyboard hook" } else { "" });
        }
        self.search_binding.clone_from(name);
    }

    fn toggle_launcher(&mut self) {
        self.launch_search(None);
    }

    fn launch_search(&mut self, file: Option<String>) {
        if self.view.update_sheet.is_some() || self.session_locked { return; }
        if self.view.launcher {
            self.collapse();
            return;
        }
        let previous = unsafe { GetForegroundWindow() };
        self.previous_window = (previous != self.hwnd && !previous.0.is_null()).then_some(previous);
        let capture = self.view.settings.ai_chat && self.view.settings.ai_tools;
        self.chat.borrow_mut().selection_source(self.previous_window.filter(|_| capture));
        // Prepare the overlay first so expand() never starts the saved page's services.
        if let Some(name) = file {
            self.view.find_file(name);
        } else {
            self.view.open_launcher();
        }
        if self.view.mode == Mode::Expanded {
            self.sync_monitor();
        } else {
            self.expand(true);
        }
        self.hold_open = true;
        self.take_keys(true);
        self.dirty = true;
    }

    fn take_keys(&mut self, on: bool) {
        if TAKES_KEYS.get() == on && (!on || self.input.focused) {
            return;
        }
        TAKES_KEYS.set(on);
        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            let bit = WS_EX_NOACTIVATE.0 as isize;
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, if on { ex & !bit } else { ex | bit });
            if on {
                // A non-activating notch can be clicked while another app still owns focus.
                // Only join input queues for the foreground handoff, never while typing.
                if !SetForegroundWindow(self.hwnd).as_bool() {
                    use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
                    let other = GetWindowThreadProcessId(GetForegroundWindow(), None);
                    let me = GetCurrentThreadId();
                    if other != 0 && other != me && AttachThreadInput(me, other, true).as_bool() {
                        let _ = BringWindowToTop(self.hwnd);
                        let _ = SetForegroundWindow(self.hwnd);
                        let _ = AttachThreadInput(me, other, false);
                    }
                }
                if GetForegroundWindow() == self.hwnd {
                    let _ = SetFocus(Some(self.hwnd));
                }
            }
        }
    }

    fn set_through(&mut self, on: bool) {
        if self.through == on {
            return;
        }
        if self.trace {
            log!("through {on}");
        }
        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            let bit = WS_EX_TRANSPARENT.0 as isize;
            let next = if on { ex | bit } else { ex & !bit };
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, next | WS_EX_LAYERED.0 as isize);
            self.through = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) & bit != 0;
        }
        if on && self.input.mouse_in {
            // no more mouse messages from here on: whatever was under the pointer lets go
            self.input.mouse_in = false;
            self.dirty = true;
        }
    }

    // ───────────────────────────── watching the pointer ─────────────────────────────

    /// A missing reading returns to normal fullscreen and pointer policy.
    fn update_game(&mut self) {
        let next = self.game.overlay(&self.view.settings);
        if next == self.view.game { return; }
        let presence_changed = next.is_some() != self.view.game.is_some();
        self.view.game = next;
        if presence_changed { self.sync_alerts(); }
        if let Some(overlay) = next {
            self.view.bend.game = overlay.target(&self.view.settings, &self.view.th, &self.g);
            self.view.dodged = false;
            self.view.bend.peek = false;
        }
        if self.view.mode.is_base() {
            self.view.set_mode(self.base_mode());
            self.view.retarget();
            self.show(next.is_some() || !self.fullscreen || !self.view.settings.hide_in_fullscreen);
            self.dirty = true;
        }
    }

    fn check_foreground(&mut self) {
        let mut candidate = None;
        let (mut over, mut full) = (false, false);
        let mut front_changed = false;
        unsafe {
            let fg = GetForegroundWindow();
            if let Some(a) = &mut self.alerts {
                let mut pid = 0;
                GetWindowThreadProcessId(fg, Some(&mut pid));
                front_changed = a.foreground(pid);
            }
            let mut r = RECT::default();
            if !fg.is_invalid() && fg != self.hwnd && IsWindowVisible(fg).as_bool() && !IsIconic(fg).as_bool() && GetWindowRect(fg, &mut r).is_ok() {
                let mut name = [0u16; 64];
                let n = GetClassNameW(fg, &mut name) as usize;
                let class = String::from_utf16_lossy(&name[..n]);
                if !matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd" | CLASS) {
                    let s = &self.screen;
                    full = visibility::fullscreen(fg, r, s);
                    if !self.session_locked && (self.view.settings.game_stats || self.view.settings.gaming_history || pixo_page_gaming::has_profiles()) {
                        let w = (r.right.min(s.right) - r.left.max(s.left)).max(0) as f64;
                        let h = (r.bottom.min(s.bottom) - r.top.max(s.top)).max(0) as f64;
                        let area = ((s.right-s.left) as f64 * (s.bottom-s.top) as f64).max(1.);
                        let share = w*h/area;
                        if share > 0. {
                            let mut pid = 0;
                            GetWindowThreadProcessId(fg, Some(&mut pid));
                            candidate = Some((pid, full || share >= 0.98, share >= 0.6));
                        }
                    }
                    let cx = (self.bounds.left + self.bounds.right) / 2;
                    let half = ((self.view.sizes.idle.w / 2.0 + 10.0) * s.scale) as i32;
                    over = r.bottom > s.top && r.top <= s.top + (12.0 * s.scale) as i32 && r.left < cx + half && r.right > cx - half;
                }
            }
        }
        if self.game.foreground(candidate, self.now(), &self.services.hw, &self.view.settings) {
            self.sync_monitor();
        }
        let geometry_changed = over != self.over_top || full != self.fullscreen;
        // A game overlay arriving or disappearing uses this same observation.
        self.over_top = over;
        self.fullscreen = full;
        self.update_game();
        self.sync_gaming();
        // A settings change, minimization or shell restart need not change
        // the foreground rectangle. Reconcile even when its geometry matches.
        self.show(visibility::wanted(self.view.mode, self.view.game.is_some(), full, self.view.settings.hide_in_fullscreen));
        if !geometry_changed {
            // Switching between two similarly sized windows can still read a toast.
            if front_changed {
                self.sync_alerts();
            }
            return;
        }
        self.sync_alerts();
        if self.view.mode.is_base() {
            let base = self.base_mode();
            self.view.set_mode(base);
            self.dirty = true;
        }
    }

    fn expire_notice(&mut self, now: f64) {
        if self.view.caps.is_some_and(|c| now >= c.until) {
            self.clear_caps();
        }
        if self.view.notice.as_ref().is_some_and(|n| now >= n.until) {
            self.view.notice = None;
            self.sync_alerts();
            if self.view.mode == Mode::Activity { self.view.set_mode(self.base_mode()); }
            self.dirty = true;
        }
    }

    fn clear_caps(&mut self) {
        if self.view.caps.take().is_some() {
            if self.view.mode == Mode::Activity { self.view.set_mode(self.base_mode()); }
            self.dirty = true;
        }
    }

    fn check_caps(&mut self, now: f64) {
        // Sample on the existing pointer poll, even when suppressed. No extra
        // timer while idle and no queued feedback after a full-screen session.
        let on = caps_state();
        let previous = std::mem::replace(&mut self.caps_on, on);
        if self.session_locked || self.fullscreen || self.gaming.quiet || !self.view.can_show_caps() {
            self.clear_caps();
        } else if on != previous {
            self.view.show_caps(on, now);
            self.dirty = true;
        }
    }

    fn update_effect(&mut self, effect: crate::updates::Effect) {
        use crate::{update_page::Sheet, updates::Effect};
        match effect {
            Effect::Show(sheet) => {
                if self.view.update_sheet.is_none() {
                    self.cancel_press();
                    self.view.menu.close();
                    self.st.focus = 0;
                    self.view.face.react(if sheet == Sheet::Welcome { "Happy" } else { "hello" }, self.now());
                }
                self.view.update_sheet = Some(sheet);
                self.expand(true);
                self.view.retarget();
                self.dirty = true;
            }
            Effect::Close => {
                self.view.update_sheet = None;
                self.collapse();
            }
            Effect::Verified(file) => {
                let busy = self.view.restart_blocked() || self.chat.borrow_mut().working()
                    || self.grab.snapshot().jobs.iter().any(|job| matches!(job.status,
                        pixo_tools::grab::Status::Waiting | pixo_tools::grab::Status::Running))
                    || self.alerts.as_ref().is_some_and(|a| a.service.calls(|calls, _| calls.on_call()));
                if busy {
                    self.update_effect(Effect::Show(Sheet::Busy));
                } else {
                    self.updates.install(file);
                    self.update_effect(Effect::Show(Sheet::Restarting));
                }
            }
            Effect::Quit => self.run(Cmd::Quit),
        }
    }

    fn poll(&mut self) {
        let now = self.now();
        if self.display_retry_at.is_some_and(|at| now >= at) {
            self.display_retry_at = None;
            self.dirty = true;
        }
        if self.gpu_retry_at.is_some_and(|at| now >= at) && !self.session_locked {
            self.gpu_retry_at = None;
            self.start_gpu();
        }
        let mut p = POINT::default();
        unsafe {
            if GetCursorPos(&mut p).is_err() {
                self.closed_hit = None;
                self.pass_input();
                if self.input.down.iter().any(|&d| d) || self.input.direct.busy() { self.cancel_press(); }
                return; // locked: no pointer to follow
            }
        }
        // A button-up may go to another process after a menu or drag.
        if !self.input.direct.busy() && self.input.down.iter().any(|&d| d)
            && !self.input.pressed.iter().any(|&d| d) && !(0..3).any(mouse_button)
        {
            self.cancel_press();
        }
        if p != self.last_ptr {
            self.last_ptr = p;
            self.moved_at = now;
            self.dirty |= self.view.face.set_resting(false, now);
        }
        if now - self.background_at >= 1.0 {
            self.background_at = now;
            if now >= self.next_reminder && self.view.shown && self.view.mode.is_base()
                && self.view.game.is_none() && self.view.notice.is_none() && !self.session_locked
                && !self.view.settings.locked && !self.fullscreen && !self.services.focus.is_on()
            {
                if let Some(due) = crate::reminders::poll_due(pixo_core::time::now_unix()) {
                    self.run(crate::reminders::notice(&due));
                    if let Some(n) = self.view.notice.as_mut() {
                        n.until = now + self.view.settings.alert_duration(10.);
                        n.action = Some(crate::device_feedback::Action::Snooze(due));
                        self.next_reminder = now + pixo_tools::reminders::STAGGER_MS as f64 / 1000.;
                        if self.view.settings.notch_face { self.view.face.react("Alert", now); }
                        pixo_sound::alert(&self.view.settings.alert_sound);
                    }
                }
            }
            let allowed = !self.session_locked && !self.fullscreen && !self.services.focus.is_on()
                && self.view.shown && self.view.mode.is_base() && !self.view.settings.locked;
            let busy = self.view.notice.is_some();
            if let Some(cmd) = self.device_feedback.tick(&self.services, &self.view.settings, now, allowed, busy) {
                let muted = matches!(cmd.kind, crate::device_feedback::Kind::Launch)
                    && (self.view.game.is_some() || self.alerts.as_ref().is_some_and(|a| {
                        a.service.center(|c| !c.launch_allowed(&cmd.title, pixo_core::time::tick_ms()))
                    }));
                if !muted { self.show_device_notice(cmd); }
            }
            let allowed = allowed && !busy;
            if let Some(cmd) = self.budget.poll(&mut self.view.settings, now, allowed && self.view.notice.is_none()) {
                self.run(cmd);
                self.view.settings.save();
            }
            let quiet = allowed && self.view.game.is_none() && self.view.notice.is_none()
                && !self.alerts.as_ref().is_some_and(|a| a.service.calls(|calls, _| calls.on_call()));
            if let Some(effect) = self.updates.poll(self.view.settings.check_updates, now,
                quiet && !self.view.settings.meeting_mode, self.view.update_sheet.as_ref()) {
                self.update_effect(effect);
                if self.view.update_sheet.is_some() { return; }
            }
            // Share the break reminder's input sample. No separate wake or
            // background worker, and no extra query on an active pointer.
            let may_doze = quiet && !self.st.reduce_motion && now - self.moved_at >= 240.
                && self.view.can_doze();
            let idle = (self.view.settings.smart_breaks || may_doze)
                .then(crate::device_feedback::idle_ms).flatten();
            let dozing = may_doze && idle.is_some_and(|ms| (240_000..0x8000_0000).contains(&ms));
            self.dirty |= self.view.face.set_resting(dozing, now);
            if let Some(alert) = self.device_feedback.smart_tick(&mut self.view.settings, now, quiet && self.view.notice.is_none(), idle) {
                self.show_device_notice(alert);
            }
            if let Some(cmd) = self.view.timer_action() { pixo_sound::play("Timer"); self.run(cmd); }
            self.view.background();
            self.dirty |= self.view.refresh_readings(&self.services, now);
        }
        if now - self.fg_checked > 0.25 {
            self.fg_checked = now;
            self.check_foreground();
        } else if self.game.counting() {
            self.update_game();
        }
        self.check_caps(now);
        if self.trace {
            log!("poll {now:.3} every {} ms at {},{} over_top {} full {} shown {}", self.poll_ms, p.x, p.y, self.over_top, self.fullscreen, self.view.shown);
        }
        let s = self.screen;
        let k = s.scale;
        let cx = (self.bounds.left + self.bounds.right) as f32 / 2.0;
        let (dx, dy) = ((p.x as f32 - cx) / k, (p.y - s.top) as f32 / k);
        let on_screen = p.x >= s.left && p.x < s.right && p.y >= s.top && p.y < s.bottom;
        let v = &mut self.view;
        let near = on_screen && dy < 130. && dx.abs() < v.shape.w.value / 2. + 90.;
        let can_rest = (v.mode != Mode::Idle || !shape::custom_size(&v.settings)) && v.settings.compact_when_resting && v.shown && matches!(v.mode,Mode::Idle|Mode::Media) && !v.bend.peek;
        if !can_rest || near { self.rest_at=now; }
        let rest=can_rest && now-self.rest_at>=5.;
        if rest != v.bend.rest { v.bend.rest=rest; v.retarget(); self.dirty=true; }
        let destination = if self.session_locked { None } else { v.drop_destination() };
        let hovering = self.transfers.as_ref().is_some_and(|r| r.route(destination));
        let follow = hovering && v.settings.notch_face && !self.st.reduce_motion && !self.fullscreen
            && v.shown && !v.settings.locked && v.update_sheet.is_none() && !v.launcher && !v.full_chat()
            && (v.mode == Mode::Expanded || v.settings.closed_face());
        self.dirty |= v.face.drag_target(follow.then_some((self.win.w * 0.5 + dx, dy)));
        if hovering && v.mode.is_base() {
            v.bend.peek = false;
            v.bend.drop_hot = true;
            v.dodged = false;
            v.set_mode(Mode::Drop);
            self.dirty = true;
        } else if !hovering && v.mode == Mode::Drop {
            v.bend.drop_hot = false;
            self.view.set_mode(self.base_mode());
            self.dirty = true;
        }
        let v = &mut self.view;
        self.closed_hit = None;
        if v.mode != Mode::Expanded { self.wheel_route.update(false); }
        match v.mode {
            Mode::Expanded => {
                let body = v.body_target(self.win.w);
                let inside = on_screen && dx.abs() <= body.w / 2.0 + 26.0 && dy <= body.bottom() + 16.0;
                let picker = v.picker_open();
                let pinned = v.full_chat() && self.chat.borrow().pinned();
                let foreground = self.input.focused && unsafe { GetForegroundWindow() == self.hwnd };
                let editing = self.hold_open && self.st.engaged_editor != 0 && self.st.engaged_editor == self.st.focus;
                let left_down = mouse_button(pixo_ui::LEFT);
                let contact = self.input.direct.busy();
                let dragging = contact || (self.input.down[0] && left_down);
                // A touchscreen has no resting cursor. Allow time to read between
                // taps, and keep the touch keyboard usable away from the notch.
                let reading = self.input.touch && now < self.touch_until && !left_down;
                let typing = self.input.touch && self.st.engaged_editor != 0;
                let held = picker || pinned || dragging || reading || (foreground && (v.launcher || editing || typing));
                // A click in the transparent hover margin or on a non-activating
                // window need not generate WM_KILLFOCUS. Keep text drags intact.
                let phone_click_away = v.page == pixo_kit::pages::PHONE && !v.launcher
                    && self.st.focus == crate::phone::draft_id()
                    && left_down && !dragging && !picker
                    && (!on_screen || dx.abs() > body.w / 2.0 || dy > body.bottom());
                self.entered |= inside;
                if phone_click_away || leave_due(&mut self.outside_since, now, inside || held, self.opened_by_key && !self.entered) {
                    self.collapse();
                }
                // clicks pass through the clear parts of the window
                if self.view.mode == Mode::Expanded {
                    let body = self.view.body(self.win.w);
                    let over = on_screen && body.contains(pixo_ui::pt(self.win.w * 0.5 + dx, dy));
                    self.wheel_route.update(over && !foreground && !picker && self.view.shown && !self.session_locked);
                }
            }
            mode if mode.is_base() && mode != Mode::Game && v.shown && !self.session_locked => {
                let edge = p.y <= s.top + (k.round() as i32).max(1) - 1 + 1 && p.y >= s.top;
                let half_w = v.shape.w.target / 2.0;
                let half = if self.over_top { half_w.max(40.0) } else { half_w.max(70.0) + 6.0 };
                let left_down = mouse_button(pixo_ui::LEFT);
                // Dragging a window to the top edge must not trigger hover-open.
                let at_edge = on_screen && edge && dx.abs() <= half && v.settings.hover_to_open && !v.settings.locked && !left_down;
                let mut open = false;
                if at_edge {
                    let since = *self.edge_since.get_or_insert_with(|| {
                        self.still_from = p;
                        now
                    });
                    // over a busy top (browser tabs, a title bar) the pointer must come to rest first
                    let rested = !self.over_top || {
                        let far = (p.x - self.still_from.x).abs().max((p.y - self.still_from.y).abs()) as f32 / k;
                        if far >= 6.0 {
                            self.still_from = p;
                            self.edge_since = Some(now);
                        }
                        far < 6.0 && now - self.edge_since.unwrap_or(now) >= 0.09
                    };
                    open = rested && now - since >= if self.over_top { 0.10 } else { 0.11 };
                } else {
                    self.edge_since = None;
                }
                let v = &mut self.view;
                if v.bend.peek != at_edge {
                    v.bend.peek = at_edge;
                    v.retarget();
                    self.dirty = true;
                }
                // right under the closed notch: it turns clear so what's beneath can be seen and clicked
                let face = v.settings.closed_face() && matches!(mode, Mode::Idle | Mode::Media)
                    && on_screen && !edge && !self.fullscreen && !v.settings.locked
                    && crate::face::bounds(v.body(self.win.w)).contains(pixo_ui::pt(self.win.w * 0.5 + dx, dy));
                let actionable = mode == Mode::Activity && !self.session_locked && !v.settings.locked
                    && !self.fullscreen && on_screen
                    && v.notice.as_ref().and_then(|n| n.action.as_ref()).is_some_and(|a| a.available(&v.order))
                    && v.body(self.win.w).contains(pixo_ui::pt(self.win.w * 0.5 + dx, dy));
                let drop_zone = destination.is_some() && on_screen && left_down
                    && v.body(self.win.w).contains(pixo_ui::pt(self.win.w * 0.5 + dx, dy));
                let dodge = !drop_zone && !actionable && !face && !at_edge && on_screen && v.settings.slim_over_windows && !edge
                    && visibility::dodge(self.over_top, v.dodged, v.body(self.win.w),
                        pixo_ui::pt(self.win.w * 0.5 + dx, dy), left_down || now - self.moved_at < 2.);
                if dodge != v.dodged {
                    v.dodged = dodge;
                    self.dirty = true;
                }
                // Touch and pen need a target before their first contact.
                let tappable = self.digitizer && !self.fullscreen && !v.settings.locked && !v.dodged;
                if actionable || drop_zone || tappable || face {
                    self.closed_hit = Some((mode, face && !actionable && !drop_zone && !tappable));
                }
                if open && !actionable && !drop_zone {
                    self.expand(false);
                }
            }
            _ => {}
        }
        self.sync_hit();
        // how soon to look again: often while the pointer is near, rarely while it's far or resting
        let still = now - self.moved_at > 2.0;
        let ms = if self.view.mode == Mode::Game { 50 }
        else if self.game.counting() { 200 }
        else if !self.view.shown {
            350
        } else if follow {
            33
        } else if self.view.mode == Mode::Expanded || self.view.caps.is_some() {
            // A second press should reverse the current cue promptly, even
            // when the mouse hasn't moved for a while.
            60
        } else if still {
            if dy < 160.0 {
                120
            } else {
                400
            }
        } else if dy < 90.0 {
            30
        } else {
            60
        };
        self.set_poll(ms);
    }

    // ───────────────────────────── the loop ─────────────────────────────

    fn drain(&mut self) {
        let inbox = INBOX.with(|q| std::mem::take(&mut *q.borrow_mut()));
        for (msg, wparam, lparam) in inbox {
            if matches!(msg, WM_MOUSEFIRST..=WM_MOUSELAST | WM_POINTERDOWN | WM_POINTERUPDATE
                | WM_POINTERUP | WM_KEYFIRST..=WM_KEYLAST | WM_HOTKEY | WM_TRAY)
            {
                self.interaction_at = self.now();
            }
            if matches!(msg, WM_DEVICECHANGE | WM_SETTINGCHANGE) { self.digitizer = win::digitizer(); }
            if matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN) && wparam.0 == VK_CAPITAL.0 as usize {
                self.check_caps(self.now());
            }
            if msg == WM_POINTERDOWN && (wparam.0 >> 16) as u32 & POINTER_MESSAGE_FLAG_PRIMARY != 0 {
                self.touch_until = self.now() + 12.;
                if self.view.mode.is_base() && self.view.shown && !self.session_locked
                    && !self.fullscreen && !self.view.settings.locked && self.view.mode != Mode::Activity {
                    // Consume the opening contact, including its lift, so it cannot
                    // click the control that appears under the finger.
                    self.input.touch = true;
                    self.expand(true);
                    continue;
                }
            }
            match msg {
                WM_WTSSESSION_CHANGE if matches!(wparam.0 as u32, WTS_SESSION_LOCK | WTS_SESSION_UNLOCK) => {
                    let locked = wparam.0 as u32 == WTS_SESSION_LOCK;
                    if locked {
                        self.closed_hit = None;
                        self.pass_input();
                        self.cancel_press();
                        self.chat.borrow_mut().stop_voice();
                        self.chat.borrow_mut().selection_source(None);
                    }
                    if self.session_locked != locked {
                        self.session_locked = locked;
                        self.caps_on = caps_state();
                        self.clear_caps();
                        self.bind_shortcuts();
                        if locked {
                            self.game.suspend();
                            self.sync_gaming();
                            self.game.foreground(None, self.now(), &self.services.hw, &self.view.settings);
                            self.update_game();
                            self.sync_monitor();
                        }
                        if !locked {
                            self.device_feedback.resume(self.now());
                            self.reposition();
                            self.check_foreground();
                        }
                        if let Some(a) = &mut self.alerts {
                            a.service.session_locked(locked);
                        }
                        self.view.notice = None;
                        self.sync_alerts();
                        self.dirty = true;
                    }
                }
                WM_DEVICECHANGE if matches!(wparam.0, 0x0007 | 0x8000 | 0x8004) => self.services.devices.device_arrived(),
                WM_POWERBROADCAST if wparam.0 as u32 == PBT_APMSUSPEND => {
                    self.closed_hit = None;
                    self.pass_input();
                    self.cancel_press();
                    self.game.suspend();
                    self.sync_gaming();
                    self.services.hw.set_suspended(true);
                }
                WM_POWERBROADCAST if matches!(wparam.0 as u32, PBT_APMRESUMESUSPEND | PBT_APMRESUMEAUTOMATIC) => {
                    self.caps_on = caps_state();
                    self.clear_caps();
                    self.services.hw.set_suspended(false);
                    if let Some(a) = &mut self.alerts { a.resume(); }
                    self.device_feedback.resume(self.now());
                    self.services.bluetooth.resync();
                    self.health.on_resume(&self.services);
                    pixo_sound::resume_output();
                    self.view.notice = None;
                    self.reposition();
                    self.check_foreground();
                    self.sync();
                }
                WM_TIMER if wparam.0 == TIMER_POLL => self.poll(),
                WM_TIMER if wparam.0 == TIMER_WAKE => {
                    unsafe {
                        let _ = KillTimer(Some(self.hwnd), TIMER_WAKE);
                    }
                    self.dirty = true;
                }
                WM_TIMER if wparam.0 == TIMER_TIDY => {
                    // closed and at rest for a while: what opening needed is given back
                    unsafe {
                        let _ = KillTimer(Some(self.hwnd), TIMER_TIDY);
                    }
                    if self.view.mode != Mode::Expanded {
                        // Even if a face or media animation happens to be playing
                        // at this instant, discard the inactive pages' resources.
                        if self.st.animating {
                            self.view.release_page_graphics();
                            self.g.trim_inactive();
                            continue;
                        }
                        // Release real resources. Forcing Windows to empty the working
                        // set would fault these pages back in during the next animation.
                        self.view.release_graphics();
                        self.g.trim();
                    }
                }
                WM_TIMER => {}
                WM_HOTKEY if wparam.0 as i32 == HOTKEY_STOP_AI => {
                    self.chat.borrow_mut().emergency_stop();
                    if let Some(chat)=self.detached.as_mut(){chat.refresh();}
                    self.dirty=true;
                }
                WM_HOTKEY if self.view.update_sheet.is_some() => continue,
                WM_HOTKEY if wparam.0 as i32 == HOTKEY_SEARCH => self.toggle_launcher(),
                WM_CAPTURECHANGED | WM_CANCELMODE => {
                    // A normal button-up releases capture too. Preserve that completed click.
                    if msg == WM_CANCELMODE || self.input.down.iter().any(|d| *d) { self.cancel_press(); }
                }
                WM_KILLFOCUS => {
                    // The queue can contain both a loss and a later reacquisition.
                    if unsafe { GetForegroundWindow() } != self.hwnd {
                        self.input.focused = false;
                        self.st.engaged_editor = 0;
                        let pinned = self.view.full_chat() && self.chat.borrow().pinned();
                        if !pinned && !self.view.picker_open() { self.collapse(); }
                        self.dirty = true;
                    }
                }
                WM_HOTKEY if wparam.0 as i32 == HOTKEY_TOGGLE => {
                    if self.view.mode == Mode::Expanded {
                        self.collapse();
                    } else {
                        self.set_locked(false);
                        self.expand(true);
                    }
                }
                WM_HOTKEY => {
                    if let Some(page) = self.page_keys.target(wparam.0, lparam.0) {
                        if self.session_locked || self.view.settings.locked || self.view.mode == Mode::Drop
                            || self.view.picker_open() { continue; }
                        if self.view.launcher { self.collapse(); }
                        if self.view.open_shortcut_page(page) {
                            self.expand(true);
                            self.sync_monitor();
                            self.dirty = true;
                        }
                    } else if let Some(slot) = self.desk_keys.slot(wparam.0) {
                        if !self.session_locked && !self.view.settings.locked && self.view.restore_desk(slot) {
                            self.expand(true);
                            self.sync_monitor();
                            self.dirty = true;
                        }
                    }
                }
                WM_TRAY => {
                    use crate::tray::TrayAsk;
                    match self.tray.on_message(lparam, self.view.settings.locked, None) {
                        Some(TrayAsk::Open) => {
                            // a click on the icon is how a locked notch comes back
                            if self.view.settings.locked {
                                self.set_locked(false);
                            } else {
                                self.expand(true);
                            }
                        }
                        Some(TrayAsk::Settings) => self.run(Cmd::OpenPrefs(String::new())),
                        Some(TrayAsk::Updates) => self.run(Cmd::OpenPrefs("updates".into())),
                        Some(TrayAsk::ToggleLock) => self.set_locked(!self.view.settings.locked),
                        Some(TrayAsk::Exit) => self.run(Cmd::Quit),
                        None => {}
                    }
                }
                m if m == TASKBAR_MADE.get() && m != 0 => {
                    if SHELL_HOOK.get() != 0 { unsafe { let _ = RegisterShellHookWindow(self.hwnd); } }
                    self.tray.add()
                }
                m if m == SHELL_HOOK.get() && m != 0 => {
                    if let Some(alerts) = &self.alerts { alerts.service.taskbar_attention(); }
                }
                WM_WAKE => {
                    if let Some(chat)=self.detached.as_mut(){chat.refresh();}
                    WAKE_SENT.store(false, Ordering::Release);
                    self.sync();
                }
                WM_SETTINGCHANGE => {
                    self.wheel_route = wheel::WheelRoute::new();
                    self.windows_motion = windows_motion_enabled();
                    self.reposition();
                    self.dirty = true;
                }
                WM_DISPLAYCHANGE | WM_DPICHANGED => {
                    self.reposition();
                    self.check_foreground();
                }
                _ => {
                    if win::feed(&mut self.input, self.hwnd, msg, wparam, lparam) {
                        self.dirty = true;
                    }
                }
            }
        }
    }

    fn secondary_animating(&self) -> bool {
        self.preferences.as_ref().is_some_and(|w| w.animating())
            || self.detached.as_ref().is_some_and(|w| w.animating())
    }

    fn wants_frame(&self) -> bool {
        self.display_retry_at.is_none() && (self.dirty || self.st.animating)
    }

    fn frame(&mut self) {
        self.dirty = false;
        let now = self.now();
        if self.trace {
            log!("frame at {now:.3} animating {} mode {:?} mouse_in {} at {:.0},{:.0}", self.st.animating, self.view.mode, self.input.mouse_in, self.input.mouse.x, self.input.mouse.y);
        }
        if self.surface_size().h != self.win.h { self.reposition(); }
        let was_seen = self.view.shown;
        let cv = match self.surface.begin(&self.g) {
            Ok(cv) => cv,
            Err(e) => return self.lost(e),
        };
        self.st.reduce_motion = self.view.reduce_motion(self.windows_motion);
        if self.view.mode == Mode::Media {
            self.view.live.level = if self.view.meter_active(self.st.reduce_motion) {
                self.services.audio.peaks().map_or(0.0, |(l, r)| l.max(r))
            } else {
                0.0
            };
        }
        self.view.line_progress = None;
        if self.view.mode == Mode::Slim && self.view.sizes.style == ClosedStyle::Line && self.view.settings.line_progress && self.view.live.song.is_some() {
            let track = self.services.media.snapshot();
            if track.playing && track.has_timeline && !track.duration.is_zero() {
                let fraction = self.view.line_head.fraction(&track, track.position_now().as_secs_f64(), now);
                let delay = pixo_media::playhead::line_delay(self.view.sizes.slim.w * self.screen.scale,
                    track.duration.as_secs_f64(), track.rate, self.st.reduce_motion);
                self.view.line_progress = Some((fraction, delay));
            }
        }
        if self.view.line_progress.is_none() { self.view.line_head = Default::default(); }
        let previous_page = self.view.page;
        let mut ui = Ui::begin(cv, &mut self.input, &mut self.st, now);
        let _ = pixo_sound::take_ui_cue();
        let wheel = ui.input.wheel;
        self.view.draw(&mut ui, self.win);
        let changed_page = previous_page != self.view.page;
        if changed_page {
            ui.st.control_cue = Some("Page");
            // Let the actual slide (including mid-slide reversals) guide the
            // glance, independent of whether the user muted UI sounds.
            if self.view.settings.notch_face && self.view.shown && !self.fullscreen
                && !self.session_locked && !ui.st.reduce_motion && self.view.notice.is_none()
                && self.view.mode == Mode::Expanded && !self.view.launcher && !self.view.full_chat()
            {
                self.view.face.react(self.view.page_glance(), now);
            }
        }
        if let Some(cue)=crate::feedback::finish(&mut ui) {
            if self.view.settings.notch_face && !(changed_page && cue == "Page") {
                let reaction = if self.view.page == pixo_kit::pages::CLEANUP && cue == "Done" { "Cleaned" } else { cue };
                self.view.face.react(reaction, now);
            }
            ui.animate();
        } else if wheel != 0. && ui.input.wheel == 0. {
            self.view.face.react("Scroll",now);
            pixo_sound::scroll_tick(if wheel>0. {0.65} else {0.35});
            ui.animate();
        }
        let cv = ui.end();
        if let Err(e) = self.surface.present(&self.g, cv) {
            return self.lost(e);
        }
        self.sync_hit();
        if self.first_surface.take().is_some() && std::env::var_os("PIXO_PROFILE").is_some() {
            log!("first hardware frame {:.1} ms after surface setup", self.now() * 1000.);
        }
        if previous_page != self.view.page {
            self.sync_monitor();
        }
        let direct_edit = self.input.pressed[0] && self.st.engaged_editor != 0;
        let touch_edit = direct_edit && self.input.touch;
        let keyboard_handled = direct_edit && self.view.cmds.iter().any(|c| matches!(c, Cmd::WantKeyboard(_)));
        self.input.end_frame();
        CURSOR.set(self.st.cursor);
        if self.input.mouse_in {
            win::set_cursor(self.st.cursor);
        }
        // faded out behind a fullscreen app: the window itself goes, so it costs nothing at all
        if !was_seen && !self.view.shown && !self.st.animating {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
        if self.view.notice.as_ref().is_some_and(|n| n.clicked) {
            self.activate_notice();
        }
        if let Some(action) = self.view.update_action.take() {
            if let Some(sheet) = &self.view.update_sheet {
                let effect = self.updates.action(action, sheet, now);
                self.update_effect(effect);
            }
        }
        for cmd in std::mem::take(&mut self.view.cmds) {
            self.run(cmd);
        }
        // A visible editor can already be selected while another window has OS
        // focus. A new press should recover typing even on pages that only
        // request activation when the selected editor changes.
        if direct_edit && self.view.mode == Mode::Expanded && self.st.focus == self.st.engaged_editor && self.st.focus != 0 {
            if !keyboard_handled { self.take_keys(true); }
            if touch_edit && TAKES_KEYS.get() {
                let _ = win::show_touch_keyboard(self.hwnd);
            }
        }
        if !self.st.animating {
            let deadline = self.view.notice.as_ref().map(|n| n.until).or_else(|| self.view.caps.map(|c| c.until));
            if let Some(at) = next_wake(self.st.wake_at, deadline) {
                let ms = ((at - self.now()).max(0.0) * 1000.0).ceil() as u32;
                unsafe { SetTimer(Some(self.hwnd), TIMER_WAKE, ms.max(1), None) };
            }
        }
    }

    fn lost(&mut self, e: windows::core::Error) {
        // the graphics card was reset or changed: everything is made again
        log!("graphics lost: {e}");
        self.closed_hit = None;
        self.pass_input();
        self.cancel_press();
        self.view.release_graphics();
        let fallback = self.first_surface.take().map(Ok).unwrap_or_else(|| {
            let g = Gfx::new(true)?;
            let surface = self.surface.replacement(&g, self.hwnd,
                (self.bounds.right - self.bounds.left) as u32,
                (self.bounds.bottom - self.bounds.top) as u32, self.screen.scale)?;
            Ok::<_, windows::core::Error>((surface, g))
        });
        let recovered = fallback.and_then(|(surface, g)| {
            g.apply_ui_family(&self.view.settings.notch_font);
            self.switch_secondary(&g)?;
            self.surface = surface;
            self.g = g;
            Ok(())
        });
        if let Err(err) = recovered {
            // Never spin the render loop against an unavailable display.
            pixo_core::log_err!("Display recovery deferred: {err}");
            self.st.animating = false;
            self.dirty = false;
            self.display_retry_at = Some(self.now() + 1.);
        } else {
            self.dirty = true;
            self.gpu_retry_at = Some(self.now() + 3.);
        }
    }

    fn drag(&mut self, payload: crate::transfer::Payload) {
        if let Err(e) = payload.drag(self.hwnd) { log!("drag: {e}"); }
        // OLE owns input during DoDragDrop, including the terminating mouse-up.
        self.cancel_press();
    }

    fn show_device_notice(&mut self, alert:crate::device_feedback::DeviceNotice) {
        self.show_timed_notice(Cmd::Notice{title:alert.title,sub:alert.sub,glyph:alert.glyph},alert.kind,None);
    }

    fn show_timed_notice(&mut self, cmd: Cmd, kind: crate::device_feedback::Kind, target: Option<crate::device_feedback::Action>) {
        if self.session_locked || self.view.settings.locked {return;}
        if let (Some(alerts), Some(key), Cmd::Notice{title,sub,..}) = (&self.alerts,kind.history_kind(),&cmd) {
            let file = match &target {
                Some(crate::device_feedback::Action::ShowFile(path)) => Some(path.as_path()),
                _ => None,
            };
            let decision=alerts.service.alert_with_file(pixo_notify::center::OwnAlert{
                kind:key.into(),title:title.clone(),body:sub.clone(),force:false,
            }, file);
            if !decision.is_pop() {return;}
        }
        if self.gaming.quiet || self.view.game.is_some() || self.view.notice.is_some()
            || self.fullscreen || self.services.focus.is_on() || !self.view.shown {return;}
        let (duration,default_action) = kind.presentation(&self.view.settings);
        let action=target.or(default_action);
        self.run(cmd);
        let now = self.now();
        let until=now+duration;
        if self.view.settings.notch_face && self.view.notice.is_some() {
            use crate::device_feedback::Kind;
            let reaction = match kind {
                Kind::Strain => "Strain",
                Kind::BatteryLow => "LowBattery",
                Kind::SmartDrain => "Tired",
                Kind::Full => "Happy",
                Kind::Download => "Done",
                Kind::DownloadFailed(_) => "Oops",
                Kind::Copy => "Copy",
                _ => "Alert",
            };
            self.view.face.react(reaction, now);
        }
        if let Some(n)=self.view.notice.as_mut() {
            n.companion = matches!(kind, crate::device_feedback::Kind::BatteryLow | crate::device_feedback::Kind::SmartDrain);
            n.until=until;
            n.action=action;
        }
    }

    fn activate_notice(&mut self) {
        use crate::device_feedback::Action;
        // Recheck a withdrawal, replacement, mute or lock between press and release.
        self.sync_alerts();
        let now=self.now();
        let Some(n)=self.view.notice.as_mut() else {return;};
        if !std::mem::take(&mut n.clicked) || n.until<=now || self.view.mode!=Mode::Activity
            || self.session_locked || self.view.settings.locked || self.fullscreen
            || self.services.focus.is_on() || !self.view.shown { return; }
        let Some(action)=n.action.take().filter(|a| a.available(&self.view.order)) else {return;};
        self.view.notice=None;
        self.closed_hit = None;
        self.pass_input();
        self.dirty=true;
        match action {
            Action::Snooze(due) => {
                let at = crate::reminders::store().snooze(&due, pixo_core::time::now_unix());
                self.run(crate::reminders::confirmation("Snoozed", at));
            }
            Action::DownloadsFolder => {
                self.view.set_mode(self.base_mode());
                std::thread::spawn(crate::device_feedback::open_downloads);
            }
            Action::DownloadIssue(id) => {
                if self.view.prepare_alert_page(pixo_kit::pages::DOWNLOADS) {
                    self.expand(true);
                    self.view.show_download_issue(id);
                }
            }
            Action::ShowFile(path)=>{
                self.view.set_mode(self.base_mode());
                // Reveal in Explorer, never execute a download from an alert.
                pixo_tools::grab::open_result(&path, true);
            }
            Action::Settings(_) | Action::TaskManager=>{
                self.view.set_mode(self.base_mode());
                let target=if let Action::Settings(uri)=action {uri}else{"taskmgr.exe"};
                if !crate::search_page::launch(target) {
                    self.run(Cmd::Notice{glyph:String::new(),title:"Could not open Windows utility".into(),sub:String::new()});
                }
            }
            Action::Page(page)=>{
                if self.view.prepare_alert_page(page) {self.expand(true);}
            }
            Action::Reply(target)=>{
                if self.view.reply_page() {
                    self.expand(true);
                    if !self.view.focus_reply(&target) {
                        self.run(Cmd::Notice { glyph:String::new(), title:"Message no longer available".into(), sub:String::new() });
                    }
                }
            }
        }
    }

    fn run(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::OpenBattery => {
                if self.view.open_battery() {
                    self.sync_monitor();
                    self.dirty = true;
                } else {
                    self.run(Cmd::OpenPowerSettings);
                }
            }
            Cmd::OpenPowerSettings => {
                self.collapse();
                crate::search_page::launch("ms-settings:powersleep");
            }
            Cmd::ToggleEnergySaver => {
                self.collapse();
                pixo_page_home::toggle_energy_saver(self.services.power.clone());
            }
            Cmd::GoPage(p) => {
                self.view.go_page(p);
                self.sync_monitor();
            }
            Cmd::TrimGraphics => {
                self.view.release_graphics();
                self.g.trim();
                if self.view.settings.notch_face && self.view.page == pixo_kit::pages::CLEANUP {
                    self.view.face.react("Cleaned", self.now());
                }
                self.dirty = true;
            }
            Cmd::StartTimer(seconds) => {
                if !self.view.start_timer(seconds) {
                    self.run(Cmd::Notice{ glyph:"\u{E916}".into(),title:"Timer already running".into(),sub:"Check Tools".into() });
                }
            }
            Cmd::ChangeVolume { relative,percent } => {
                let base=if relative {self.services.audio.snapshot().volume} else {0.};
                self.services.audio.set_volume((base+percent as f32/100.).clamp(0.,1.));
            }
            Cmd::SetRadio { kind, on } => {
                let radio = &self.services.radio;
                let s = radio.snapshot();
                match kind {
                    "wifi" => radio.set_wifi(on.unwrap_or(!s.wifi_on)),
                    "bluetooth" => radio.set_bluetooth(on.unwrap_or(!s.bluetooth_on)),
                    "airplane" => radio.set_airplane(on.unwrap_or(!s.airplane_on)),
                    _ => {}
                }
            }
            Cmd::SetDesktopIcons(show) => {
                if pixo_notify::shell::desktop_icons_shown() == Some(!show) {
                    let _ = pixo_notify::shell::toggle_desktop_icons();
                }
            }
            Cmd::AdjustBrightness { relative, percent } => pixo_power::brightness::adjust_panel(relative, percent),
            Cmd::RestoreDesk(name) => {
                if !self.session_locked && !self.view.settings.locked && self.view.settings.ai_tools
                    && self.view.restore_chat_desk(&name) {
                    self.expand(true);
                    self.dirty = true;
                }
            }
            Cmd::ShowPixoPage(page) => {
                if self.view.open_assistant_page(page) {
                    self.expand(true);
                    self.sync_monitor();
                    self.dirty = true;
                }
            }
            Cmd::SetMute(on) => {
                self.services.audio.set_muted(on);
                if self.view.settings.notch_face {
                    self.view.face.react(if on { "Hush" } else { "Happy" }, self.now());
                    self.dirty = true;
                }
            }
            Cmd::Focus(on)=>self.services.focus.set(on.unwrap_or_else(||!self.services.focus.is_on())),
            Cmd::Media(op)=>{
                let m=&self.services.media;
                let ok=match op {
                    "play"=>m.set_playing(true),"pause"=>m.set_playing(false),"toggle"=>m.toggle_play_pause(),
                    "next"=>m.next(),"prev"=>m.previous(),_=>false
                };
                if !ok {self.run(Cmd::Notice{glyph:"\u{E8D6}".into(),title:"No available player".into(),sub:String::new()});}
            }
            Cmd::PopChat=>{
                if let Some(win)=&mut self.detached {win.show("");}
                else {
                    match crate::preferences::Window::open_chat(&self.g,self.chat.clone(),&self.view.settings){
                        Ok(win)=>{self.chat.borrow_mut().popped=true;self.detached=Some(win);}
                        Err(e)=>{log!("Chat window: {e}");return;}
                    }
                }
                self.collapse();
            }
            Cmd::DockChat=>self.close_chat(true),
            Cmd::OpenLauncher => self.toggle_launcher(),
            Cmd::FindFile(name) => self.launch_search(Some(name)),
            Cmd::PlaySpotify { title, artist } => crate::chat_panel::spotify::recognized(title, artist),
            Cmd::AskContext(draft) => {
                if self.session_locked || self.view.mode != Mode::Expanded { return; }
                let issue = if !self.view.settings.ai_chat {
                    Some("Enable Ask Pixo in Settings")
                } else if self.detached.is_some() {
                    Some("Dock Ask Pixo first")
                } else if !self.chat.borrow_mut().prepare_draft(draft) {
                    Some("Finish your current chat draft first")
                } else {
                    None
                };
                if let Some(title) = issue {
                    self.run(Cmd::Notice { glyph: String::new(), title:title.into(), sub:String::new() });
                } else {
                    self.view.resume_chat();
                    self.hold_open = true;
                    self.take_keys(true);
                }
            }
            Cmd::LockNotch => self.set_locked(true),
            Cmd::Close => self.collapse(),
            Cmd::SettingsChanged => {
                // The quick bar and compact controls can change a profile
                // without any input reaching the Preferences window.
                if let Some(prefs) = &mut self.preferences { prefs.refresh(); }
                self.bind_search();
                self.bind_shortcuts();
                pixo_core::loc::set_language(&self.view.settings.language);
                let _ = pixo_notify::shell::hide_from_capture(self.hwnd.0 as isize, self.view.settings.hide_from_capture);
                if let Some(chat)=&mut self.detached {chat.apply_topmost(self.view.settings.ai_pop_topmost);chat.refresh();}
                let startup = (self.view.settings.start_with_windows, self.view.settings.keep_running);
                if startup != self.startup {
                    self.startup = startup;
                    pixo_power::keepalive::sync(startup.0, startup.1);
                }
                pixo_ai::ledger::set_monthly(self.view.settings.ai_month_budget > 0.);
                pixo_sound::configure(crate::feedback::config(&self.view.settings));
                self.services.devices.set_hub_enabled(self.view.settings.device_hub);
                self.view.settings.save();
                self.g.apply_ui_family(&self.view.settings.notch_font);
                self.view.apply_settings();
                self.check_foreground();
                if let Some(overlay) = self.view.game {
                    self.view.bend.game = overlay.target(&self.view.settings, &self.view.th, &self.g);
                    self.view.retarget();
                }
                self.view.measure_parts(&self.g);
                self.sync_monitor();
                if let Some(a) = &mut self.alerts { a.configure(&self.view.settings); }
                self.sync_alerts();
                self.sync();
                self.reposition();
            }
            Cmd::SettingsPreview => self.view.apply_settings(),
            Cmd::HoldOpen(on) => self.hold_open = on,
            Cmd::WantKeyboard(on) => self.take_keys(on),
            Cmd::DragFiles(paths) => self.drag(crate::transfer::Payload::Files(paths)),
            Cmd::DragText(text) => self.drag(crate::transfer::Payload::Text(text)),
            Cmd::Quit => unsafe {
                pixo_power::keepalive::mark_user_exit();
                let _ = DestroyWindow(self.hwnd);
            },
            Cmd::EditProfile(i) => {
                self.run(Cmd::OpenPrefs("Profiles".into()));
                if let (Some(window), Some(profile)) = (self.preferences.as_mut(), self.view.settings.profiles.items().get(i)) {
                    window.edit_profile(profile);
                }
            }
            Cmd::OpenPrefs(section) => {
                self.collapse();
                if let Some(prefs) = self.preferences.as_mut() {
                    prefs.show(&section);
                } else {
                    match crate::preferences::Window::open(&self.g, &section) {
                        Ok(prefs) => self.preferences = Some(prefs),
                        Err(e) => {
                            log!("Preferences window: {e}");
                            self.expand(true);
                            self.view.open_preferences(&section);
                        }
                    }
                }
            }
            Cmd::Notice { .. } if self.session_locked || self.view.game.is_some() => return,
            Cmd::Notice { glyph, title, sub } => {
                self.view.caps = None;
                let duration = self.view.settings.alert_duration(4.);
                self.view.notice = Some(crate::view::Notice { app_icon:None, companion:false, glyph, title, sub, until: self.now() + duration, toast: None, action: None, clicked: false });
                if self.view.mode.is_base() { self.view.set_mode(Mode::Activity); }
            }
        }
        self.dirty = true;
    }

    fn close_chat(&mut self,return_to_notch:bool){
        if let Some(window)=self.detached.take(){
            window.remember(&mut self.view.settings);
            drop(window);
            self.chat.borrow_mut().popped=false;
            if !return_to_notch {self.chat.borrow_mut().stop_voice();}
            self.run(Cmd::SettingsChanged);
            if return_to_notch {
                self.expand(true);
                self.view.resume_chat();
                self.hold_open=true;
                self.take_keys(true);
                self.dirty=true;
            }
        }
    }
    fn pump_chat(&mut self,now:f64){
        let Some(window)=self.detached.as_mut() else{return};
        window.set_reduced_motion(self.view.reduce_motion(self.windows_motion));
        match window.pump(&self.g, &mut self.view.settings, now, false, 0, 0) {
            Ok(Some(_))=>{
                for cmd in window.chat_commands(){
                    match cmd {
                        Cmd::SettingsChanged|Cmd::OpenPrefs(_)|Cmd::DockChat|
                        Cmd::SetRadio{..}|Cmd::SetDesktopIcons(_)|Cmd::AdjustBrightness{..}|Cmd::ShowPixoPage(_)|Cmd::RestoreDesk(_)|
                        Cmd::ChangeVolume{..}|Cmd::SetMute(_)|Cmd::Focus(_)|Cmd::Media(_)|Cmd::StartTimer(_)=>self.run(cmd),
                        _=>{}
                    }
                }
            }
            Ok(None)=>self.close_chat(false),
            Err(e)=>{log!("Detached chat: {e}");self.close_chat(false);}
        }
    }
    /// Runs until the window is destroyed.
    pub fn run_loop(mut self) {
        if pixo_core::paths::is_test_copy() && std::env::args_os().any(|a|a=="--preferences") {
            self.run(Cmd::OpenPrefs(String::new()));
        }
        let mut stop_key = None;
        let allow_hotkey = !pixo_core::paths::is_test_copy();
        struct StopQueue(pixo_tools::grab::Grab);
        impl Drop for StopQueue {
            fn drop(&mut self) {
                self.0.stop_all();
                self.0.save_now();
            }
        }
        let _queue = StopQueue(self.grab.clone());
        let mut msg = MSG::default();
        unsafe {
            loop {
                let working = allow_hotkey && self.chat.borrow_mut().working();
                if working && stop_key.is_none() {
                    let ok = RegisterHotKey(Some(self.hwnd), HOTKEY_STOP_AI, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 0x08).is_ok();
                    if !ok { log!("Assistant stop shortcut busy. Use Escape in chat."); }
                    stop_key = Some(ok);
                } else if !working && stop_key.take()==Some(true) {
                    let _ = UnregisterHotKey(Some(self.hwnd),HOTKEY_STOP_AI);
                }
                if !self.wants_frame() && !self.secondary_animating() {
                    if !GetMessageW(&mut msg, None, 0, 0).as_bool() {
                        break;
                    }
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                // Give rendering a turn even if producers continuously post messages.
                for _ in 0..64 {
                    if !PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                        break;
                    }
                    if msg.message == WM_QUIT {
                        self.view.settings.save_now();
                        crate::reminders::flush();
                        return;
                    }
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                self.drain();
                let now=self.now();
                self.expire_notice(now);
                self.pump_chat(now);
                if let Some(prefs) = self.preferences.as_mut() {
                    prefs.set_reduced_motion(self.view.reduce_motion(self.windows_motion));
                    match prefs.pump(&self.g, &mut self.view.settings, now, self.view.shortcut_taken, self.desk_keys.conflicts(), self.page_keys.conflicts) {
                        Ok(Some(true)) if prefs.resizing => {
                            self.view.preview_dimensions();
                            let b = place(&self.screen, self.win, self.view.settings.pos_x);
                            if b != self.bounds { self.reposition(); }
                            self.dirty = true;
                        }
                        Ok(Some(true)) if prefs.pending_drag => {
                            pixo_sound::configure(crate::feedback::config(&self.view.settings));
                            self.run(Cmd::SettingsPreview);
                        }
                        Ok(Some(true)) => self.run(Cmd::SettingsChanged),
                        Ok(Some(false)) => {},
                        closed => {
                            if let Err(e) = closed { log!("Preferences draw: {e}"); }
                            let finish = prefs.pending_drag;
                            self.preferences = None;
                            if finish { self.run(Cmd::SettingsChanged); }
                        }
                    }
                }
                if self.wants_frame() {
                    self.frame();
                }
                // Pace all three windows together without redrawing an idle notch.
                let secondary = self.secondary_animating();
                if self.st.animating || secondary {
                    let failed = windows::Win32::Graphics::Dwm::DwmFlush().is_err();
                    let shape = &self.view.shape;
                    let passive = self.st.animating && !secondary && self.view.mode == Mode::Expanded
                        && !self.dirty && !self.input.down.iter().any(|&v| v)
                        && shape.w.settled() && shape.h.settled() && shape.r.settled();
                    let wait = if passive {
                        let now = self.now();
                        passive_wait_ms(now - self.st.time, now - self.interaction_at)
                    } else { 0 };
                    // Unlike sleep, queued keyboard, pointer and timer messages
                    // interrupt this immediately, including a new swipe.
                    let wait = wait.max(if failed { 7 } else { 0 });
                    if wait > 0 && INBOX.with(|q| q.borrow().is_empty()) {
                        let _ = MsgWaitForMultipleObjectsEx(None, wait, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                    }
                }
            }
        }
        self.view.settings.save_now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passive_graphs_share_the_frame_budget_with_dwm() {
        assert_eq!(passive_wait_ms(1. / 144., 1.), 9);
        assert_eq!(passive_wait_ms(1. / 60., 1.), 0);
        assert_eq!(passive_wait_ms(0.040, 1.), 0);
        assert_eq!(passive_wait_ms(0.004, 0.49), 0);
    }

    #[test]
    fn notice_deadline_wakes_an_idle_notch_without_delaying_other_frames() {
        assert_eq!(next_wake(None, Some(0.1)), Some(0.1));
        assert_eq!(next_wake(Some(1.), Some(0.1)), Some(0.1));
        assert_eq!(next_wake(Some(0.2), Some(5.)), Some(0.2));
        assert_eq!(next_wake(Some(0.2), None), Some(0.2));
        assert_eq!(next_wake(None, None), None);
    }

    #[test]
    fn autofocus_has_no_hold_until_the_user_edits_and_hidden_fields_release_it() {
        use pixo_ui::{id, rect, EditStyle};
        win::init_com();
        let gfx = Gfx::new(true).unwrap();
        let surface = gfx.offscreen(250, 36, 1.).unwrap();
        let mut state = UiState::default();
        let mut input = Input::default();
        input.focused = true;
        let key = id("search.query");
        let style = EditStyle::new(pixo_kit::Theme::for_key("mono", 12).text(12.));
        let mut draft = String::new();
        for i in 0..4 {
            if i == 1 { input.text.push_str("draft"); }
            let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, i as f64);
            if i == 0 { ui.set_focus(key); }
            if i != 3 { ui.edit(key, rect(0., 0., 240., 32.), &mut draft, &style); }
            surface.end(&gfx, ui.end()).unwrap();
            assert_eq!(state.engaged_editor, if matches!(i, 1 | 2) { key } else { 0 });
            input.end_frame();
        }
        assert_eq!(draft, "draft");
    }

    #[test]
    fn leave_grace_only_counts_uninterrupted_time_outside() {
        let mut since = None;
        assert!(!leave_due(&mut since, 1., false, false));
        assert!(!leave_due(&mut since, 1.2, false, false));
        assert!(!leave_due(&mut since, 1.4, true, false));
        assert!(!leave_due(&mut since, 6., false, false));
        assert!(leave_due(&mut since, 6.31, false, false));
        since = None;
        assert!(!leave_due(&mut since, 7., false, true));
        assert!(!leave_due(&mut since, 11.9, false, true));
        assert!(leave_due(&mut since, 12., false, true));
    }

    #[test]
    fn launcher_shortcuts_match_the_saved_windows_bindings() {
        assert_eq!(search_modifiers("off"), None);
        assert_eq!(search_modifiers("alt-space"), Some(MOD_ALT));
        assert_eq!(search_modifiers("ctrl-space"), Some(MOD_CONTROL));
        assert_eq!(search_modifiers("ctrl-alt-space"), Some(MOD_CONTROL | MOD_ALT));
        assert_eq!(search_modifiers("win-alt-space"), Some(MOD_WIN | MOD_ALT));
    }

    #[test]
    fn the_window_is_centred_and_follows_its_offset() {
        let s = Screen { left: 0, top: 0, right: 1920, bottom: 1080, scale: 1.0 };
        let r = place(&s, size(560.0, 420.0), 0.0);
        assert_eq!((r.left, r.right, r.top), (680, 1240, 0));
        assert_eq!(place(&s, size(560.0, 420.0), -1.0).left, 0);
        assert_eq!(place(&s, size(560.0, 420.0), 1.0).right, 1920);
        // a second screen to the left, at 150 %
        let s = Screen { left: -2560, top: 0, right: 0, bottom: 1440, scale: 1.5 };
        let r = place(&s, size(560.0, 420.0), 0.0);
        assert_eq!(r.right - r.left, 840);
        assert_eq!(r.left, -2560 + (2560 - 840) / 2);
    }

    #[test]
    fn a_bigger_panel_gets_a_bigger_window() {
        assert_eq!(window_size(1.0), shape::WINDOW);
        assert!(window_size(1.2).w >= 440.0 * 1.2 + 120.0);
    }
}
