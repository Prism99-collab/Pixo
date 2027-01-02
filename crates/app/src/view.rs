//! What the notch shows: its body, and inside it the status line, the pages and the page bar.

use pixo_core::settings::Settings;
use pixo_core::time::{local_now, LocalTime};
use pixo_kit::{pages, Cmd, Cx, Page, Theme, PAGE_H, PAGE_W};
use pixo_ui::{id, mix, pt, rect, stop, white, Color, Cursor, Ease, Paint, Rect, Size, Spring, SpringStyle, Stroke, TextStyle, Ui, LEFT};

use crate::shape::{self, Bend, ClosedStyle, Mode, Shape, Sizes};

use crate::island::Style as Island;

mod navigation;
mod notice;
mod caps;
pub(crate) mod line;

const STATUS_H: f32 = 34.0;

#[derive(Default)]
struct PageWheel {
    last: f64,
    sum: f32,
    stepped: bool,
    vertical: bool,
}
impl PageWheel {
    fn step(&mut self, delta: f32, now: f64) -> Option<i32> {
        self.advance(delta, now, false)
    }

    fn advance(&mut self, delta: f32, now: f64, vertical: bool) -> Option<i32> {
        if delta == 0. || !delta.is_finite() { return None; }
        // Physical wheel detents are separate gestures. Collapse a backlog
        // into one visible change instead of replaying stale frames.
        if vertical && delta.abs() >= 1. {
            *self = Self::default();
            return Some(delta.signum() as i32);
        }
        if now - self.last > 0.22 || self.vertical != vertical || self.sum * delta < 0. {
            self.sum = 0.;
            self.stepped = false;
        }
        self.last = now;
        self.vertical = vertical;
        if self.stepped && !vertical { return None; }
        self.sum += delta;
        if self.sum.abs() < 100. / 120. { return None; }
        let direction = self.sum.signum();
        if vertical {
            self.sum = direction * (self.sum.abs() - 1.).max(0.);
        } else {
            self.stepped = true;
        }
        Some(direction as i32)
    }
}

#[test]
fn wheel_keeps_one_step_per_gesture_and_reverses_immediately() {
    let mut wheel = PageWheel::default();
    assert_eq!(wheel.step(0.45, 0.), None);
    assert_eq!(wheel.step(0.45, 0.1), Some(1));
    assert_eq!(wheel.step(1., 0.2), None);
    assert_eq!(wheel.step(1., 0.35), None);
    assert_eq!(wheel.step(-1., 0.4), Some(-1));
    assert_eq!(wheel.step(-1., 0.65), Some(-1));
}
const EAR: f32 = 10.0;
const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// A page nobody has built yet: its name, so the shell can be used whole.
struct Blank(usize);

impl Page for Blank {
    fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        ui.cv.text(pages::GLYPHS[self.0], rect(r.x, r.cy() - 30.0, r.w, 30.0), &TextStyle::icon(22.0, cx.th.faint));
        let name = if self.0 == 0 { "Home" } else { pages::NAMES[self.0] };
        ui.cv.text(name, rect(r.x, r.cy() + 4.0, r.w, 18.0), &cx.th.text_dim(12.0).center());
    }
}

/// What the notch shows from the PC, read from the services by the shell (plain data: a picture of the
/// notch can be drawn from made-up values).
#[derive(Clone, Debug, Default)]
pub struct Live {
    pub saver: bool,
    /// 0..1 and whether it charges; None on a PC without a battery.
    pub battery: Option<(f32, bool)>,
    pub cpu: Option<f32>,
    pub song: Option<Song>,
    /// How loud the PC plays right now, 0..1 (drives the little bars beside the song).
    pub level: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Song {
    pub playing: bool,
    pub art: Option<std::sync::Arc<Vec<u8>>>,
    pub art_serial: u64,
    pub track_serial: u64,
    pub accent: [u8; 3],
}

pub struct Notice {
    pub app_icon: Option<pixo_ui::Image>,
    pub companion: bool,
    pub glyph: String,
    pub title: String,
    pub sub: String,
    pub until: f64,
    pub toast: Option<u32>,
    pub action: Option<crate::device_feedback::Action>,
    pub clicked: bool,
}

// Preserve the sender's icon and the reply target. On narrow alerts the
// conversation takes priority over the second, decorative face.
fn alert_face_offset(glyph: &str, app_icon: bool, companion: bool, width: f32) -> Option<f32> {
    if companion { return (width >= 224.).then_some(26.); }
    match glyph {
        "" | "\u{E715}" | "\u{E896}" | "\u{E7BA}" if !app_icon => Some(0.),
        _ => None,
    }
}

pub struct View {
    pub notice: Option<Notice>,
    pub(crate) caps: Option<caps::Cue>,
    pub settings: Settings,
    pub th: Theme,
    pub sizes: Sizes,
    pub mode: Mode,
    pub bend: Bend,
    pub shape: Shape,
    pub live: Live,
    pub line_progress: Option<(f32, f64)>,
    pub line_head: pixo_media::playhead::Playhead,
    pub game: Option<crate::game::Overlay>,
    art: Option<(u64, Option<pixo_ui::Image>)>,
    meter_bars: [Spring; 5],
    meter_time: Option<f64>,
    ambient_motion: crate::ambient::Motion,
    ambient_key: Option<&'static str>,
    pub face: crate::face::Reactions,
    greeting: Option<(i32, u32, u32, f64)>,
    pub idle: crate::idle::Data,
    pages: Vec<Box<dyn Page>>,
    /// The pages you can reach, in your order (page numbers).
    pub order: Vec<usize>,
    bar: Vec<usize>,
    picker: pixo_page_settings::PagePicker,
    update_from_closed: bool,
    pub update_sheet: Option<crate::update_page::Sheet>,
    pub update_action: Option<crate::update_page::Action>,
    pub launcher: bool,
    closing_launcher: bool,
    grip_origin: Option<f32>,
    pub shortcut_taken: bool,
    quick: crate::quick_bar::QuickBar,
    /// The page shown (a page number).
    pub page: usize,
    pub page_changed: bool,
    // Call timestamps and manual navigation both use Windows uptime. Reading
    // on_call alone on every hover would repeatedly hijack the user's page.
    last_manual_ms: u64,
    offered_call_ms: Option<u64>,
    page_from: usize,
    // On a third selection keep the outgoing strip intact until its trailing
    // edge leaves the viewport. Only two pages are ever visible or drawn.
    page_tail: usize,
    page_dir: f32,
    page_progress: Spring,
    wheel_gesture: PageWheel,
    mouse_origin: Option<pixo_ui::Point>,
    bar_down: bool,
    pub cmds: Vec<Cmd>,
    pub menu: pixo_kit::Menu,
    /// 1 while the closed notch floats under the screen's edge, 0 joined to it.
    float: Spring,
    /// Time scale only for the shell opening or closing. The original spring
    /// constants and the rest of the page's animation clock stay untouched.
    shell_speed: f32,
    /// 0 when the notch has stepped out of the way (a fullscreen app), 1 when shown.
    pub shown: bool,
    /// The pointer is right under the closed notch: it turns nearly clear so what's beneath can be clicked.
    pub dodged: bool,
    /// A sideways nudge of the whole notch, in pixels (a shake, a bump at the last page).
    pub nudge: Spring,
    theme_hour: u32,
    display: Size,
}

impl View {
    pub fn new(mut settings: Settings) -> View {
        let now = local_now();
        let th = Theme::from_settings(&settings, now.hour);
        let sizes = Sizes::from(&settings);
        let bend = Bend { parts_w: if settings.idle_info() {sizes.idle.w} else {0.}, ..Default::default() };
        let mode = base_style_mode(&sizes);
        let (t, _) = shape::target(mode, &sizes, &bend);
        let island=shell_style(&settings, mode);
        let t=island.footprint(mode,&bend,t);
        let order = visible_order(&settings);
        if !order.contains(&settings.last_page) { settings.last_page = pages::HOME; }
        let page = settings.last_page;
        let floating = sizes.style != ClosedStyle::Notch && island == Island::Classic;
        View {
            display: pixo_ui::size(0., 0.),
            bar: pixo_page_settings::bar_pages(&settings, th.is_neon()),
            picker: Default::default(),
            update_from_closed: false,
            update_sheet: None,
            update_action: None,
            launcher: false,
            closing_launcher: false,
            grip_origin: None,
            shortcut_taken: false,
            quick: Default::default(),
            pages: (0..pages::COUNT).map(|n| Box::new(Blank(n)) as Box<dyn Page>).collect(),
            settings,
            th,
            sizes,
            mode,
            bend,
            shape: Shape::new(t),
            notice: None,
            caps: None,
            live: Live::default(),
            line_progress: None,
            line_head: Default::default(),
            game: None,
            art: None,
            meter_bars: [Spring::new(3.); 5],
            meter_time: None,
            ambient_key: None,
            ambient_motion: Default::default(),
            face: Default::default(),
            greeting: None,
            idle: Default::default(),
            page_changed: false,
            last_manual_ms: 0,
            offered_call_ms: None,
            page_from: page,
            page_tail: page,
            page_dir: 1.,
            page_progress: Spring::new(1.0),
            wheel_gesture: PageWheel::default(),
            mouse_origin: None,
            bar_down: false,
            order,
            page,
            cmds: Vec::new(),
            menu: pixo_kit::Menu::default(),
            shell_speed: 1.,
            float: Spring::new(if floating { 1.0 } else { 0.0 }),
            shown: true,
            dodged: false,
            nudge: Spring::new(0.0),
            theme_hour: now.hour,
        }
    }

    /// Puts a real page in place of the blank one.
    // A closed notch always targets the shelf, even if it remembers Toolbox.
    pub fn drop_destination(&self) -> Option<usize> {
        if self.update_sheet.is_some() || !self.shown || self.settings.locked || self.mode == Mode::Game { return None; }
        if self.mode == Mode::Expanded && !self.launcher
            && matches!(self.page, pages::TOOLBOX | pages::PHONE | pages::FLOW | pages::CLIPBOARD | pages::AUDIO | pages::GAMING)
        {
            return self.order.contains(&self.page).then_some(self.page);
        }
        (self.settings.shelf_drop && self.order.contains(&pages::CLIPBOARD)).then_some(pages::CLIPBOARD)
    }

    pub fn receive_drop(&mut self, page: usize, payload: crate::transfer::Payload) -> bool {
        if !self.go_page(page) { return false; }
        match payload {
            crate::transfer::Payload::Files(files) => {
                let has_files = !files.is_empty();
                self.pages[page].drop_files(files, None);
                has_files
            }
            crate::transfer::Payload::Text(text) => {
                self.pages[page].drop_files(Vec::new(), Some(text));
                false
            }
        }
    }

    /// Service wakes also arrive for background tasks with no visible effect.
    pub fn update_live(&mut self, next: Live) -> bool {
        let previous = std::mem::replace(&mut self.live, next);
        if self.live.song.is_none() { self.art = None; }
        // Keep the snapshot current, but don't wake the renderer for a hidden
        // surface. Revealing it always schedules a frame with the latest data.
        if !self.shown { return false; }
        if previous.saver != self.live.saver && self.settings.eco_on_battery { return true; }
        let readings_changed = || self.show_readings() && (
            ((previous.battery != self.live.battery || previous.saver != self.live.saver) && self.settings.idle_part("battery"))
            || (previous.cpu.map(f32::round) != self.live.cpu.map(f32::round) && self.settings.idle_part("cpu"))
        );
        match self.mode {
            Mode::Expanded | Mode::Drop | Mode::Osd => true,
            Mode::Activity | Mode::Slim | Mode::Game => false,
            Mode::Media => {
                let key = |song: &Song| (song.playing, song.art_serial, song.track_serial, song.accent);
                previous.song.as_ref().map(key) != self.live.song.as_ref().map(key) || readings_changed()
            }
            Mode::Idle => readings_changed(),
        }
    }

    fn show_readings(&self) -> bool {
        (self.mode == Mode::Idle || (self.mode == Mode::Media && !self.settings.hide_media_info))
            && self.settings.idle_info()
    }

    // Split media silhouettes leave no continuous surface behind the readings.
    fn resting_style(&self) -> Island {
        if self.mode == Mode::Media && self.show_readings() { Island::Classic }
        else { shell_style(&self.settings, self.mode) }
    }

    pub fn release_graphics(&mut self) {
        self.art = None;
        if let Some(n)=&mut self.notice {n.app_icon=None;}
        self.release_page_graphics();
    }

    pub fn release_page_graphics(&mut self) {
        for page in &mut self.pages {
            page.release_graphics();
        }
    }

    pub fn start_timer(&mut self, seconds:u64)->bool {self.pages[pages::TOOLS].start_timer(seconds)}
    pub fn timer_action(&mut self) -> Option<Cmd> { self.pages[pages::TOOLS].timed_action(&self.settings) }

    pub fn restart_blocked(&self) -> bool {
        self.pages.iter().any(|page| page.restart_blocked())
    }

    pub fn background(&mut self) {
        for page in &mut self.pages {
            page.background(&mut self.settings);
        }
    }

    pub fn open_assistant_page(&mut self, page: usize) -> bool {
        if !self.order.contains(&page) || self.mode == Mode::Drop || self.picker_open() {
            return false;
        }
        // Alt+Space temporarily draws Search over the selected page. Navigate
        // from the visible page so hidden/shown run exactly once.
        let from_launcher = std::mem::take(&mut self.launcher);
        if from_launcher {
            self.closing_launcher = false;
            self.snap_page(pages::SEARCH);
        }
        let opened = self.open_shortcut_page(page);
        if from_launcher {
            self.snap_page(page);
            self.retarget();
        }
        opened
    }

    pub fn restore_chat_desk(&mut self, name: &str) -> bool {
        if !self.open_assistant_page(pages::DESKS) { return false; }
        self.pages[pages::DESKS].open_section(&format!("chat-desk:{name}"), &self.settings);
        true
    }

    /// Shortcut restores are transient when the notch was closed. Leave the
    /// user's last regular page intact and never redirect an active text picker.
    pub fn restore_desk(&mut self, slot: usize) -> bool {
        let Some(section) = ["restore-1", "restore-2", "restore-3"].get(slot) else { return false };
        if self.launcher || self.picker_open() || self.mode == Mode::Drop { return false; }
        if self.mode.is_base() {
            if !self.prepare_alert_page(pages::DESKS) { return false; }
        } else if !self.go_page(pages::DESKS) {
            return false;
        }
        self.picker.close();
        self.menu.close();
        self.pages[pages::DESKS].open_section(section, &self.settings);
        true
    }

    /// A user-selected page is remembered just like a click in the footer.
    pub fn open_shortcut_page(&mut self, page: usize) -> bool {
        if !self.order.contains(&page) || self.mode == Mode::Drop || self.launcher || self.picker_open() {
            return false;
        }
        self.menu.close();
        self.picker.close();
        if self.mode != Mode::Expanded { self.snap_page(page); }
        self.go_page(page)
    }

    pub fn open_battery(&mut self) -> bool {
        if !self.order.contains(&pages::HARDWARE) { return false; }
        // Select before shown() so a previously open alert log isn't marked read.
        self.pages[pages::HARDWARE].open_section("battery", &self.settings);
        self.go_page(pages::HARDWARE)
    }

    pub fn open_preferences(&mut self, section: &str) {
        if self.go_page(pages::SETTINGS) {
            self.pages[pages::SETTINGS].open_section(section, &self.settings);
        }
    }

    pub fn set_page(&mut self, number: usize, page: Box<dyn Page>) {
        if number < self.pages.len() {
            self.pages[number] = page;
        }
    }

    pub fn preview_dimensions(&mut self) {
        let k = self.sizes.k;
        self.sizes = Sizes::from(&self.settings);
        self.sizes.k = k;
        self.bend.parts_w = if self.settings.idle_info() { self.sizes.idle.w } else { 0. };
        if matches!(self.mode, Mode::Slim | Mode::Idle) {
            self.mode = base_style_mode(&self.sizes);
            self.bend.rest = false;
            self.bend.peek = false;
            self.retarget();
            let (t, _) = shape::target(self.mode, &self.sizes, &self.bend);
            self.shape.snap(t);
            self.float.snap(self.float.target);
        }
    }

    /// Settings changed: the theme, the sizes and the pages follow.
    pub fn apply_settings(&mut self) {
        self.theme_hour = local_now().hour;
        self.th = Theme::from_settings(&self.settings, self.theme_hour);
        self.sizes = Sizes::from(&self.settings);
        if shape::custom_size(&self.settings) && self.mode.is_base() { self.bend.rest = false; }
        self.bend.parts_w = if self.settings.idle_info() { self.sizes.idle.w } else { 0. };
        self.fit_panel(self.display);
        self.order = visible_order(&self.settings);
        self.bar = pixo_page_settings::bar_pages(&self.settings, self.th.is_neon());
        if !self.order.contains(&self.settings.last_page) {
            self.settings.last_page = pages::HOME;
            self.page_changed = true;
        }
        if !self.order.contains(&self.page) {
            self.go_page(self.settings.last_page);
        }
        if !self.order.contains(&self.page_from) || !self.order.contains(&self.page_tail) {
            self.snap_page(self.page);
        }
        if self.mode == Mode::Idle || self.mode == Mode::Slim {
            self.mode = base_style_mode(&self.sizes);
        }
        self.retarget();
    }

    pub fn fit_panel(&mut self, display: Size) {
        self.display = display;
        let k = pixo_page_settings::shape_prefs::panel_scale(&self.settings.panel_size,
            display.w as f64, display.h as f64, (shape::EXPANDED.w as f64, shape::EXPANDED.h as f64)) as f32;
        if self.sizes.k != k {
            self.sizes.k = k;
            self.retarget();
        }
    }

    fn begin_launcher(&mut self) {
        if !self.launcher && self.mode == Mode::Expanded && self.page != pages::SEARCH {
            self.pages[self.page].hidden();
        }
        self.picker.close();
        self.menu.close();
        self.launcher = true;
        self.closing_launcher = false;
    }

    pub fn resume_chat(&mut self){
        self.begin_launcher();
        let mut cx=Cx{th:&self.th,settings:&mut self.settings,cmds:&mut self.cmds,menu:&mut self.menu,current:true};
        self.pages[pages::SEARCH].resume_chat(&mut cx);
        self.retarget();
    }
    pub fn open_launcher(&mut self) {
        self.launch_query(None);
    }

    pub fn find_file(&mut self, name: String) {
        self.launch_query(Some(name));
    }

    fn launch_query(&mut self, name: Option<String>) {
        self.begin_launcher();
        let mut cx = Cx { th: &self.th, settings: &mut self.settings, cmds: &mut self.cmds, menu: &mut self.menu, current: true };
        if let Some(name) = name {
            self.pages[pages::SEARCH].find_file(name, &mut cx);
        } else {
            self.pages[pages::SEARCH].launch_search(&mut cx);
        }
        self.retarget();
    }

    /// Automatic call routing is temporary. A manual choice in this session still wins.
    pub fn prepare_call_page(&mut self, started_ms: u64) {
        if self.mode == Mode::Expanded || !self.settings.calls_open_on_call
            || !self.order.contains(&pages::CALLS)
            || started_ms <= self.last_manual_ms
            || self.offered_call_ms == Some(started_ms)
        {
            return;
        }
        self.offered_call_ms = Some(started_ms);
        self.snap_page(pages::CALLS);
    }

    /// A toast opens a temporary page. Preserve the user's last manual page.
    pub fn prepare_alert_page(&mut self, page:usize) -> bool {
        if !self.order.contains(&page) || !self.mode.is_base() { return false; }
        self.snap_page(page);
        if page == pages::GAMING { self.pages[page].open_section("report", &self.settings); }
        true
    }

    /// Reply on a toast is the user's own click: with the notch already open it goes to Flow like any page change
    /// (before, the click did nothing there).
    pub fn reply_page(&mut self) -> bool {
        if self.mode.is_base() { self.prepare_alert_page(pages::FLOW) } else { self.go_page(pages::FLOW) }
    }

    pub fn take_download_anticipation(&mut self) -> bool {
        self.pages[pages::DOWNLOADS].take_download_anticipation()
    }

    pub fn can_doze(&self) -> bool {
        self.mode == Mode::Idle && self.settings.closed_face() && self.settings.face_frequency > 0
            && !self.dodged && !self.bend.peek
            && self.notice.is_none() && self.update_sheet.is_none()
            && !self.live.song.as_ref().is_some_and(|song| song.playing)
            && self.pages[pages::TOOLS].running_seconds().is_none()
    }

    pub fn show_download_issue(&mut self, id: u64) -> bool {
        self.page == pages::DOWNLOADS && self.pages[pages::DOWNLOADS].show_download_issue(id)
    }

    pub fn focus_reply(&mut self, entry_id:&str)->bool {
        self.page == pages::FLOW && self.pages[pages::FLOW].open_reply(entry_id)
    }

    pub(crate) fn snap_page(&mut self, page: usize) {
        self.page = page;
        self.page_from = page;
        self.page_tail = page;
        self.page_progress.snap(1.0);
    }

    pub fn set_mode(&mut self, mode: Mode) {
        if mode == self.mode {
            return;
        }
        let was_open = self.mode == Mode::Expanded;
        self.mode = mode;
        if was_open {
            self.wheel_gesture = PageWheel::default();
            self.bar_down = false;
            self.mouse_origin = None;
            self.closing_launcher = std::mem::take(&mut self.launcher);
            self.picker.close();
            self.menu.close();
            if std::mem::take(&mut self.update_from_closed) {
                // No page was activated under a cold-start sheet.
                self.closing_launcher = true;
            } else {
                self.pages[if self.closing_launcher { pages::SEARCH } else { self.page }].hidden();
            }
            self.snap_page(self.settings.last_page);
        }
        if mode == Mode::Expanded && self.update_sheet.is_some() {
            self.update_from_closed = true;
            self.closing_launcher = false;
        }
        if mode == Mode::Expanded && !self.launcher && self.update_sheet.is_none() {
            self.closing_launcher = false;
            let mut cx = Cx { th: &self.th, settings: &mut self.settings, cmds: &mut self.cmds, menu: &mut self.menu, current: true };
            self.pages[self.page].shown(&mut cx);
        }
        self.retarget();
        if was_open || mode == Mode::Expanded {
            // Playback rate relative to the original motion at the General defaults.
            let (reference, seconds) = if mode == Mode::Expanded {
                (0.35, self.settings.notch_open_seconds)
            } else {
                (0.25, self.settings.notch_close_seconds)
            };
            self.shell_speed = (reference / seconds.clamp(0.1, 2.)) as f32;
        }
    }

    fn advance_shell(&mut self, dt: f32) -> bool {
        let scaled = dt * self.shell_speed;
        let moving = self.shape.step(scaled) | !self.float.step_fine(scaled);
        if !moving {
            self.shell_speed = 1.;
        }
        moving
    }

    /// Aims the body at what the mode and the pointer ask for now.
    pub fn retarget(&mut self) {
        self.bend.open_h = if self.mode != Mode::Expanded { 0. }
            else if self.update_sheet.is_some() { shape::EXPANDED.h }
            else if self.full_chat() { shape::EXPANDED.h + self.chat_extra() }
            else if self.launcher { shape::EXPANDED.h }
            else { STATUS_H + self.pages[self.page].height() + (shape::EXPANDED.h - STATUS_H - PAGE_H) };
        let (t, style) = shape::target(self.mode, &self.sizes, &self.bend);
        let island=self.resting_style();
        let t=island.footprint(self.mode,&self.bend,t);
        self.shape.go(self.mode, t, style, self.th.quiet);
        if self.mode == Mode::Activity {
            // Keep the entire banner in step, even from a very short line or
            // when an alert arrives while the previous one is retracting.
            self.shell_speed = 1.;
            let damping = if self.th.quiet { 1. } else { 0.88 };
            self.shape.w.configure(0.15, damping);
            self.shape.h.configure(0.15, damping);
            self.shape.r.configure(0.15, damping);
        }
        let floats = island==Island::Classic && self.sizes.style != ClosedStyle::Notch && !matches!(self.mode, Mode::Expanded | Mode::Drop);
        self.float.style(SpringStyle::Close);
        self.float.target = if floats { 1.0 } else { 0.0 };
    }

    pub fn picker_open(&self) -> bool {
        self.mode == Mode::Expanded && !self.launcher && self.pages[self.page].picker_open()
    }

    pub fn full_chat(&self) -> bool {
        self.mode==Mode::Expanded && (self.launcher || self.page==pages::SEARCH)
            && self.pages[pages::SEARCH].full_chat()
    }

    pub fn chat_limit(&self) -> f32 {
        (self.display.h * 0.60 / self.sizes.k.max(0.1) - shape::EXPANDED.h).max(0.)
    }

    fn chat_extra(&self) -> f32 {
        (self.settings.ai_chat_extra as f32).clamp(0.,self.chat_limit())
    }

    fn chat_grip(&mut self,ui:&mut Ui,panel:Rect) {
        let area=rect(panel.cx()-45.,panel.bottom()-13.,90.,12.);
        let hit=ui.drag_interact(id("chat.height"),area);
        let lit=hit.hovered || hit.held;
        if lit { ui.cursor(pixo_ui::Cursor::SizeNS); }
        ui.tip(&hit,area,"Drag to resize · Double-click to reset");
        ui.cv.fill_rrect(rect(area.cx()-20.,area.cy()-2.,40.,4.),2.,
            if lit {self.th.accent}else{self.th.ink.a(0.27)});
        if hit.double_clicked {
            self.grip_origin=None;
            self.settings.ai_chat_extra=0.;
            self.cmds.push(Cmd::SettingsChanged);
            self.retarget();
            ui.animate();
        } else if hit.pressed {
            self.grip_origin=Some(self.chat_extra());
        }
        if let Some(start)=self.grip_origin {
            if hit.held || hit.released {
                let extra=(start+hit.drag_total.y).round().clamp(0.,self.chat_limit());
                if extra != self.chat_extra() {
                    self.settings.ai_chat_extra=extra as f64;
                    self.retarget();
                    self.shape.h.snap(self.shape.h.target);
                    ui.animate();
                }
            }
            if !hit.held {
                self.grip_origin=None;
                if self.chat_extra()!=start { self.cmds.push(Cmd::SettingsChanged); }
            }
        }
    }

    fn page_layers(&self) -> [(usize, f32); 2] {
        let p = self.page_progress.value.clamp(-1.0, 1.0);
        let dir = self.page_dir;
        if p < 0. {
            [(self.page_tail, -(1. + p) * dir), (self.page_from, -p * dir)]
        } else {
            [(self.page_from, -p * dir), (self.page, (1. - p) * dir)]
        }
    }

    fn start_page_motion(&mut self, target: usize) {
        let [a, b] = self.page_layers();
        let dir = if self.pos_of(target) > self.pos_of(self.page) { 1. } else { -1. };
        let (from, tail, progress, direction) = if a.1.abs() >= 1. || b.1.abs() >= 1. {
            let visible = if a.1.abs() < 1. { a.0 } else { b.0 };
            (visible, visible, if visible == target { 1. } else { 0. }, dir)
        } else if target == a.0 || target == b.0 {
            // Reverse toward the actual location, even when the original
            // jump skipped pages or the bar order changed in flight.
            let (to, other) = if target == a.0 { (a, b) } else { (b, a) };
            (other.0, other.0, 1. - to.1.abs(), to.1.signum())
        } else {
            let (lead, trail) = if a.1 * dir > 0. { (a, b) } else { (b, a) };
            (lead.0, trail.0, -lead.1.abs(), dir)
        };
        let speed = self.page_progress.velocity * self.page_dir * direction;
        self.page_from = from;
        self.page_tail = tail;
        self.page_dir = direction;
        // Keep visible edges continuous, but discard momentum away from the new target.
        self.page_progress.configure(0.25, 1.);
        self.page_progress.value = progress;
        self.page_progress.velocity = if progress == 0. || progress == 1. { 0. } else {
            speed.clamp(0., 24. * (1. - progress))
        };
        self.page_progress.target = 1.;
    }

    pub fn page_glance(&self) -> &'static str {
        if self.page_dir > 0. { "PageRight" } else { "PageLeft" }
    }

    fn pos_of(&self, page: usize) -> usize {
        self.order.iter().position(|p| *p == page).unwrap_or(0)
    }

    /// Shows a page (by number). `false` if it isn't one you can reach.
    pub fn go_page(&mut self, page: usize) -> bool {
        if !self.order.contains(&page) { return false; }
        self.last_manual_ms = pixo_core::time::tick_ms();
        if self.settings.last_page != page {
            self.settings.last_page = page;
            self.page_changed = true;
        }
        if page == self.page { return true; }
        self.mouse_origin = None;
        self.pages[self.page].hidden();
        self.cmds.push(Cmd::HoldOpen(false));
        self.cmds.push(Cmd::WantKeyboard(false));
        self.start_page_motion(page);
        self.page = page;
        if self.mode == Mode::Expanded {
            let mut cx = Cx { th: &self.th, settings: &mut self.settings, cmds: &mut self.cmds, menu: &mut self.menu, current: true };
            self.pages[page].shown(&mut cx);
        }
        self.retarget();
        true
    }

    /// The next (+1) or previous (−1) page; a small bump at either end.
    pub fn turn_page(&mut self, dir: i32) {
        let at = self.pos_of(self.page) as i32 + dir;
        if at < 0 || at >= self.order.len() as i32 {
            self.nudge.style(SpringStyle::Pop);
            self.nudge.velocity += -(dir as f32) * 120.0;
            return;
        }
        self.go_page(self.order[at as usize]);
    }

    /// The body's box in the window right now (window width `win_w`).
    pub fn body(&self, win_w: f32) -> Rect {
        let (w, h) = (self.shape.w.value, self.shape.h.value);
        rect(win_w / 2.0 - w / 2.0 + self.nudge.value, self.sizes.gap * self.float.value, w, h)
    }

    /// Outer shape used by the native window region. Preserve the flared
    /// shoulder at the screen edge and the custom closed island outlines.
    pub fn shell_clip(&self, body: Rect) -> (f32, f32) {
        let custom = self.resting_style() != Island::Classic
            && body.h < 64. && body.w < 350.;
        if custom { return (0., 0.); }
        let ears = self.float.value < 1. && !self.th.is_neon()
            && ((self.mode != Mode::Slim && self.sizes.style == ClosedStyle::Notch)
                || matches!(self.mode, Mode::Expanded | Mode::Drop));
        let radius = self.shape.r.value.min(body.h / 2.).min(body.w / 2.);
        (radius, if ears { EAR.min(body.h / 2.) } else { 0. })
    }

    /// Where the body is heading (hover tests use this, so they don't chase a moving shape).
    pub fn body_target(&self, win_w: f32) -> Rect {
        let (w, h) = (self.shape.w.target, self.shape.h.target);
        rect(win_w / 2.0 - w / 2.0, self.sizes.gap * self.float.target, w, h)
    }

    pub fn reduce_motion(&self, windows_motion: bool) -> bool {
        !windows_motion || (self.settings.eco_on_battery && self.live.saver)
    }

    pub fn meter_active(&self, reduced: bool) -> bool {
        self.mode == Mode::Media && self.shown && !reduced && self.settings.animated_visualizer
            && self.live.song.as_ref().is_some_and(|s| s.playing)
    }

    pub fn draw(&mut self, ui: &mut Ui, win: Size) {
        if self.mode == Mode::Activity {
            if let Some(cue) = self.caps {
                let target = cue.size(self.sizes.style);
                if self.sizes.activity != target {
                    self.sizes.activity = target;
                    self.retarget();
                }
            } else {
                self.fit_notice(ui.cv.g);
            }
        }
        self.face.configure(&self.settings);
        if self.mode != Mode::Idle {
            self.face.set_resting(false, ui.st.time);
        }
        if ui.st.reduce_motion {
            self.shape.snap(shape::Target { w: self.shape.w.target, h: self.shape.h.target, r: self.shape.r.target });
            self.float.snap(self.float.target);
            self.nudge.snap(0.0);
            self.page_progress.snap(1.0);
        }
        let dt = ui.st.dt;
        let speed = self.shell_speed;
        let moving = self.advance_shell(dt) | !self.nudge.step(dt);
        if moving {
            ui.animate();
        }
        let now = local_now();
        if now.hour != self.theme_hour && self.th.brew.is_some() {
            // Coffee: the brew of the hour
            self.theme_hour = now.hour;
            self.th = Theme::from_settings(&self.settings, now.hour);
        }
        let seen = ui.fade(id("notch.seen"), self.shown, 0.16);
        let clear = ui.tween(id("notch.dodge"), if self.dodged { 0.06 } else { 1.0 }, if self.dodged { 0.14 } else { 0.24 }, Ease::OutCubic);
        if seen <= 0.004 {
            return;
        }
        ui.push_alpha(seen * clear);
        let body = self.body(win.w);
        let r = self.shape.r.value.min(body.h / 2.0).min(body.w / 2.0);
        let float = self.float.value;
        // The shell, rim and animated content must share the same silhouette.
        let top_r = r * float.clamp(0., 1.);
        let radii = [top_r, top_r, r, r];
        let th = &self.th;
        let opacity = (self.settings.body_opacity.clamp(40, 100) as f32) / 100.0;

        let island = self.resting_style();
        let styled = island != Island::Classic && body.h < 64. && body.w < 350.;
        let line = if self.sizes.style == ClosedStyle::Line
            && matches!(self.mode, Mode::Slim | Mode::Activity | Mode::Expanded | Mode::Drop) {
            // Use the same blend in either direction, including interrupted transitions.
            // Allow for the 1.5 px lift on hover without flashing the panel rim.
            let distance = (body.h - self.sizes.slim.h - 2.).max(0.);
            (1. - distance / 7.).clamp(0., 1.)
        } else { 0. };
        if line >= 1. {
            line::draw(&mut ui.cv, th, body, opacity, self.line_progress.map(|(f, _)| f));
        } else if styled {
            let accent = self.live.song.as_ref().filter(|_|self.mode==Mode::Media)
                .map(|song|th.c(rgb_of(song.accent))).unwrap_or(th.accent);
            ui.cv.push_alpha(opacity);
            island.draw(ui, th, body, self.mode, accent, self.live.level, self.meter_active(ui.st.reduce_motion));
            ui.cv.pop();
        } else {
            // the ears: the body flows out of the screen's edge
            let ears = ui.fade(id("notch.ears"), self.mode != Mode::Slim && self.sizes.style == ClosedStyle::Notch || matches!(self.mode, Mode::Expanded | Mode::Drop), 0.16) * (1.0 - float);
            if ears > 0.01 && !th.is_neon() {
                let e = EAR.min(body.h / 2.0);
                let k = e / EAR;
                ui.cv.push_alpha(ears * opacity);
                ui.cv.fill_path("M0,0 L10,0 L10,10 A10,10 0 0 0 0,0 Z", pt(body.x - e, body.y), k, th.top);
                ui.cv.fill_path("M10,0 L0,0 L0,10 A10,10 0 0 1 10,0 Z", pt(body.right(), body.y), k, th.top);
                ui.cv.pop();
            }

            ui.cv.push_alpha(opacity);
            ui.cv.fill_rrect4(body, radii, &th.body);
            ui.cv.pop();
            // the rim: a thin line of the theme's colour along the sides and the bottom
            let open = ((body.h - 40.0) / (shape::EXPANDED.h - 40.0)).clamp(0.0, 1.0);
            let rim = th.rim.a(th.rim.a * (1. - line) * (th.rim_idle * (1.0 - open) + (th.rim_idle * 0.75) * open));
            ui.cv.push_clip(rect(body.x - 1.0, body.y + (1.0 - float) * 1.0, body.w + 2.0, body.h + 1.0));
            ui.cv.stroke_rrect4(body.inset(0.5), radii.map(|v| (v - 0.5).max(0.0)), Paint::vertical(&[stop(0.0, rim.a(rim.a * float)), stop(1.0, rim)]), 1.0);
            ui.cv.pop();
            if line > 0. {
                line::draw(&mut ui.cv, th, body, opacity * line, self.line_progress.map(|(f, _)| f));
            }
        }
        ui.mark_solid(body);

        // inside
        let show_open = ui.fade(id("notch.open"), self.mode == Mode::Expanded, (if self.mode == Mode::Expanded { 0.18 } else { 0.09 }) / speed);
        // A shortcut never draws the saved page, even for one closing frame.
        if !self.closing_launcher && (show_open > 0.01 || self.launcher) {
            let grow = ui.tween(id("notch.open.zoom"), if self.mode == Mode::Expanded { 1.0 } else { 0.93 }, 0.3 / speed, Ease::Spring(0.72));
            ui.push_clip_rrect4(body, radii);
            ui.push_alpha(show_open);
            // During an open resize the contents travel with the panel edge.
            let k = (body.w / shape::EXPANDED.w).clamp(0.9, 1.2) * grow;
            ui.push_zoom(k, pt(body.cx(), body.y));
            let panel = rect(body.cx() - shape::EXPANDED.w / 2.0, body.y, shape::EXPANDED.w, body.h / k.max(0.01));
            let replay = self.ambient_key.replace(self.th.key) != Some(self.th.key);
            let dim = self.launcher || self.update_sheet.is_some();
            if dim { ui.push_alpha(0.32); }
            let particles = match self.th.key {
                "mono" => &self.settings.mono_particles,
                "neon" => &self.settings.neon_particles,
                _ => &self.settings.particles,
            };
            crate::ambient::draw(ui, &self.th, particles, &mut self.ambient_motion, panel, replay, self.page, self.mode == Mode::Expanded && self.shown && !self.dodged);
            if dim { ui.pop(); }
            // A closing page is still visible for a few frames. It must not
            // accept footer clicks or gestures intended for the closed notch.
            ui.push_disabled(self.mode != Mode::Expanded || self.menu.is_open_for(id("header.profiles")));
            self.menu.capture_wheel(ui);
            self.draw_open(ui, panel, &now);
            ui.pop();
            ui.pop();
            ui.pop();
            ui.pop();
        }
        if show_open <= 0.01 { self.ambient_key = None; }
        if show_open < 0.99 {
            ui.push_alpha(1.0 - show_open);
            self.draw_closed(ui, body, &now);
            ui.pop();
        }
        ui.pop();
        let inside = self.body(win.w);
        self.menu.draw(ui, &self.th, inside);
        self.quick.finish(&mut self.menu, &mut self.settings, &mut self.cmds);
        if self.settings.hover_hints { self.draw_tip(ui, win); }
    }

    // Arm only after the page has registered all its controls. Once armed,
    // crossing a slider or the window edge must not interrupt the drag.
    fn mouse_turn(&mut self, ui: &Ui, area: Rect) -> Option<i32> {
        if ui.input.touch || ui.input.direct.busy() || ui.st.active != 0
            || (!ui.input.down[LEFT] && !ui.input.released[LEFT])
        {
            self.mouse_origin = None;
            return None;
        }
        let p = ui.mouse();
        if ui.input.pressed[LEFT] {
            self.mouse_origin = (ui.contains_mouse(area) && !ui.st.pointer_claimed())
                .then_some(p);
        }
        let origin = self.mouse_origin?;
        let dx = p.x - origin.x;
        let dy = p.y - origin.y;
        if ui.input.released[LEFT] || dx.abs().max(dy.abs()) >= 9. && dx.abs() <= dy.abs() * 1.25 {
            self.mouse_origin = None;
        }
        if dx.abs() >= 44. && dx.abs() > dy.abs() * 1.25 {
            self.mouse_origin = None;
            return Some(if dx < 0. { 1 } else { -1 });
        }
        None
    }

    fn draw_panel(&mut self, ui: &mut Ui, page: usize, r: Rect, current: bool) {
        // push_disabled only guards widget hit testing. Pages also read raw keys,
        // text and gestures. Only the foreground page may consume those events.
        let interactive = current && self.mode == Mode::Expanded
            && !self.menu.is_open_for(id("header.profiles"));
        let suspended = (!interactive).then(|| {
            (std::mem::take(ui.input), std::mem::take(&mut ui.st.focus))
        });
        let ink = crate::ambient::page_ink(&self.th, page);
        self.th.with_circuit(ink, |th| {
            let mut cx = Cx { th, settings: &mut self.settings, cmds: &mut self.cmds, menu: &mut self.menu, current };
            self.pages[page].draw(ui, &mut cx, r);
        });
        if let Some((input, focus)) = suspended {
            *ui.input = input;
            ui.st.focus = focus;
        }
    }

    fn draw_open(&mut self, ui: &mut Ui, panel: Rect, now: &LocalTime) {
        if let Some(sheet) = &self.update_sheet {
            let hat = crate::outfit::current(&self.settings.face_outfit, now.month, now.day);
            self.update_action = sheet.draw(ui, &self.th, panel, &mut self.face, hat);
            return;
        }
        let chat=self.full_chat();
        let blocked = self.launcher || chat || self.menu.is_open() || self.picker.is_open() || self.picker_open();
        if blocked {
            self.bar_down = false;
            self.mouse_origin = None;
        }
        if (self.launcher || chat) && self.mode == Mode::Expanded {
            let height=if chat { (panel.h-20.).max(252.) } else { shape::EXPANDED.h - 20. };
            self.draw_panel(ui, pages::SEARCH, rect(panel.x, panel.y + 10., PAGE_W, height), true);
            if chat!=self.full_chat(){
                self.grip_origin=None;
                self.retarget();
                ui.animate();
            } else if chat && self.chat_limit()>0. {
                self.chat_grip(ui,panel);
            }
            return;
        }
        if self.picker.is_open() {
            if ui.take_key(pixo_ui::vk::ESCAPE, false, false) {
                self.picker.close();
            } else {
                let mut cx = Cx { th: &self.th, settings: &mut self.settings, cmds: &mut self.cmds, menu: &mut self.menu, current: true };
                self.picker.draw(ui, &mut cx, panel, self.page);
                return;
            }
        }
        // Reserve horizontal travel before a tab strip, converter or slider
        // consumes it. Vertical travel remains local to the hovered control.
        // Consume footer input before advancing the page spring. Otherwise
        // even a correctly detected reversal paints one more forward frame.
        let pager = rect(panel.x, panel.y + STATUS_H, PAGE_W, (panel.h - STATUS_H - (shape::EXPANDED.h - STATUS_H - PAGE_H)).max(0.0));
        let footer = rect(panel.x, pager.bottom(), panel.w, panel.bottom() - pager.bottom());
        if self.mode == Mode::Expanded && !blocked && !ui.input.down[LEFT] {
            if let Some((delta, detents)) = ui.navigation_wheel(footer) {
                if let Some(dir) = self.wheel_gesture.advance(delta, ui.st.time, detents) {
                    self.turn_bar(ui, dir);
                    ui.animate();
                }
            }
        }
        let mut sideways = 0.;
        let mut swipe = 0;
        let can_turn = self.mode == Mode::Expanded && !self.menu.is_open() && !self.picker_open() && ui.contains_mouse(panel);
        let local_scroll = can_turn && self.pages[self.page]
            .horizontal_region(rect(panel.x, panel.y + STATUS_H, PAGE_W, PAGE_H))
            .is_some_and(|area| ui.contains_mouse(area));
        if can_turn && !local_scroll {
            swipe = ui.input.take_swipe();
            // Preserve local Shift+wheel shortcuts such as Converter's ten-unit step.
            if !ui.input.shift { sideways = std::mem::take(&mut ui.input.wheel_h); }
            if sideways.abs() > ui.input.wheel.abs() {
                ui.input.wheel = 0.;
            } else {
                sideways = 0.;
            }
        }
        // ── status line: the clock, the page's name, the battery
        crate::ambient::page_header(ui, &self.th, rect(panel.x, panel.y, panel.w, STATUS_H), self.page_progress.value, self.page);
        let status = rect(panel.x + 24.0, panel.y, panel.w - 48.0, STATUS_H);
        let clock = format!("{:02}:{:02}", now.hour, now.minute);
        ui.wake_in(60.0 - now.second as f64 + 0.05);
        let cs = self.th.number(13.0).color(self.th.clock).middle();
        let cw = ui.cv.measure(&clock, &cs, f32::INFINITY).w;
        ui.cv.text(&clock, status, &cs);
        let date = format!("{} {} {}", DAYS[now.weekday as usize % 7], now.day, MONTHS[(now.month as usize + 11) % 12]);
        let ds = self.th.text_dim(12.0).middle();
        let dw = ui.cv.measure(&date, &ds, f32::INFINITY).w;

        let mut right_w = 0.0;
        if let Some((level, charging)) = self.live.battery {
            let text = format!("{}%", (level * 100.0).round() as i32);
            let ts = TextStyle::new(12.0, self.th.ink.fade(0.85)).tabular().middle().right();
            let tw = ui.cv.measure(&text, &ts, f32::INFINITY).w;
            let icon = rect(status.right() - 24.0, status.cy() - 5.5, 24.0, 11.0);
            battery_icon(ui, &self.th, icon, level, charging, self.live.saver);
            if self.notice.is_none() {
                let area = icon.inset_xy(-2., -5.);
                let hit = ui.interact(id("status.battery"), area);
                ui.tip(&hit, area, pixo_core::loc::tr(if self.live.saver { "Battery details · Ctrl+click to turn off energy saver" } else { "Battery details · Ctrl+click to turn on energy saver" }));
                if hit.hovered { ui.cursor(pixo_ui::Cursor::Hand); }
                if hit.right_clicked {
                    self.cmds.push(Cmd::OpenPowerSettings);
                } else if hit.clicked {
                    self.cmds.push(Cmd::battery_click(ui.input.ctrl));
                }
            }
            ui.cv.text(&text, rect(icon.x - 6.0 - tw, status.y, tw, STATUS_H), &ts);
            right_w = 24.0 + 6.0 + tw;
        }
        if self.notice.is_none() {
            right_w += self.quick.draw(ui, &self.th, status, right_w, self.page == pages::HOME,
                &mut self.settings, &mut self.cmds, self.shortcut_taken, &mut self.menu);
        }
        // ── the pages: the one in view and, while they slide, its neighbour
        let starting = self.page_progress.value == 0. && self.page_progress.velocity == 0.;
        if ui.st.reduce_motion {
            // A wheel event can select a page after the frame's initial snap.
            self.page_progress.snap(1.);
        } else if !self.page_progress.step_fine(pixo_ui::ui::interaction_delta(ui.st.dt, starting)) {
            ui.animate();
        }
        ui.push_clip(pager);
        for (number, offset) in self.page_layers() {
            if offset.abs() >= 1.0 { continue; }
            let dx = offset * PAGE_W;
            let current = number == self.page;
            let slide = self.settings.page_slide;
            let r = rect(pager.x + if slide { dx } else { 0.0 }, pager.y, PAGE_W, self.pages[number].height());
            let alpha = if slide { 1.0 } else { 1.0 - offset.abs() };
            if alpha <= 0.01 {
                continue;
            }
            ui.push_alpha(alpha);
            ui.push_disabled(!current);
            self.draw_panel(ui, number, r, current);
            ui.pop();
            ui.pop();
        }
        ui.pop();

        if self.full_chat() {
            self.retarget();
            ui.animate();
        }
        // Home refreshes its device snapshot in draw(). Render outside the pager clip.
        let start = status.x + cw + 7.0;
        let available = status.right() - right_w - 12.0 - start;
        let used = if self.notice.is_none() && self.caps.is_none() {
            self.pages[self.page].draw_status(ui, &self.th, rect(start, status.y, available, STATUS_H))
        } else { 0.0 };
        if used == 0.0 {
            ui.cv.text(&date, rect(start, status.y + 0.5, 120.0, STATUS_H), &ds);
        } else {
            let hit = rect(status.x, status.y, cw, STATUS_H);
            let response = ui.interact(id("status.clock"), hit);
            ui.tip(&response, hit, &date);
        }
        let side = (cw + 7.0 + if used > 0.0 { used } else { dw }).max(right_w) + 12.0;
        let title = self.notice.as_ref().map_or(pages::NAMES[self.page], |n| n.title.as_str());
        let home = self.page == pages::HOME && self.notice.is_none();
        if !title.is_empty() || (home && self.settings.notch_face) || self.caps.is_some() {
            let room = rect(status.x + side, status.y, (status.w - 2.0 * side).max(0.0), STATUS_H);
            let style = self.th.text_dim(12.0).semibold().center().middle().trim();
            let width = if home { 0. } else { ui.cv.measure(title, &style, f32::INFINITY).w };
            let left = start + if used>0. {used} else {dw} + 4.;
            let right = status.right() - right_w - 4.;
            if let Some(cue) = self.caps.filter(|_| self.mode == Mode::Expanded && right-left >= 72.) {
                let cx = status.cx().clamp(left + 36., right - 36.);
                cue.draw(ui, &self.th, rect(cx - 42., status.y, 84., STATUS_H));
            } else if self.settings.notch_face && self.notice.as_ref().is_none_or(|n| n.companion || matches!(n.glyph.as_str(), "\u{E896}" | "\u{E7BA}")) && right-left >= width+32. {
                let ideal = if home { status.cx() } else { room.cx()-width*0.5-16. };
                let center = ideal.clamp(left+15.,(right-width-17.).max(left+15.));
                let slot = rect(center-21.,status.cy()-12.,42.,24.);
                let hit=ui.interact(id("header.face"),crate::face::bounds(slot));
                self.face.interact(ui,&hit);
                let hat=if self.page == pages::GAMING { "gaming" } else { crate::outfit::current(&self.settings.face_outfit,now.month,now.day) };
                let current = &self.pages[self.page];
                self.face.file_search(self.page == pages::SEARCH && current.file_search_pending(), ui.st.time);
                let scene = self.notice.is_none().then(|| crate::face::Scene {
                    page: self.page, signal: current.face_signal(),
                });
                let playing = scene.is_some() && matches!(self.page, pages::MUSIC | pages::HOME)
                    && self.settings.animated_visualizer
                    && self.live.song.as_ref().is_some_and(|s| s.playing);
                let beat = if playing { current.music_beat() } else { 0. };
                self.face.header(ui, &self.th, slot, playing, beat, hat, scene);
                if !home { ui.cv.text(title,rect(center+16.,room.y,width+1.,room.h),&style); }
            } else {
                // Prefer a shifted title to a zero-width slot beside the quick controls.
                let room = if room.w < width && right > left {
                    rect(left, status.y, right-left, STATUS_H)
                } else { room };
                ui.cv.text(title, room, &style);
            }
        }

        // sideways wheel (or Shift + wheel) turns the page, one page per gesture
        if self.mode != Mode::Expanded {
            self.bar_down = false;
            self.draw_bar(ui, footer);
            return;
        }
        if can_turn && !local_scroll && ui.input.shift { sideways = std::mem::take(&mut ui.input.wheel_h); }
        let delta = if sideways != 0. { sideways } else if !blocked { -ui.wheel_over(status) } else { 0. };
        let drag = if blocked || self.menu.is_open() || self.picker_open() || self.full_chat() {
            self.mouse_origin = None;
            None
        } else {
            self.mouse_turn(ui, rect(panel.x, panel.y, panel.w, pager.bottom() - panel.y - 2.))
        };
        let turn = if swipe != 0 { Some(swipe) } else { drag.or_else(|| self.wheel_gesture.step(delta, ui.st.time)) };
        if let Some(dir) = turn {
            self.turn_page(dir);
            ui.animate();
        }

        self.draw_bar(ui, footer);
    }

    // The bar follows the visible icons, including user-defined pin order.
    // Full-page swipes still reach every enabled page.
    fn turn_bar(&mut self, ui: &mut Ui, dir: i32) {
        // Unpinned pages light up the final "All pages" slot.
        let previous = self.page;
        let index = self.bar.iter().position(|&p| p == previous).unwrap_or(self.bar.len());
        let Some(&next) = index.checked_add_signed(dir as isize).and_then(|i| self.bar.get(i)) else { return };
        if !self.go_page(next) { return; }

        // A third pick can leave A → B on screen with C still queued. Then
        // reversing to B would keep moving forward. Limit wheel travel to
        // the last pair of icons, retaining the current slide on a reversal.
        if self.page_progress.value < 0. || self.page_dir != dir as f32 {
            self.page_from = previous;
            self.page_tail = previous;
            self.page_progress.value = 0.;
            self.page_progress.velocity = if self.page_dir == dir as f32 {
                self.page_progress.velocity.min(24.)
            } else { 0. };
            self.page_dir = dir as f32;
            ui.spring_snap(id("bar.position"), index as f32);
        }
    }

    /// The page bar: one icon per page, a sliding marker under the one in view.
    fn draw_bar(&mut self, ui: &mut Ui, bar: Rect) {
        let neon = self.th.is_neon();
        let n = self.bar.len() + 1;
        if n < 2 { return; }
        // Leave space at both rounded corners even with every page pinned.
        let dot_w = ((bar.w - 40.) / n as f32).floor().min(if neon {28.} else {42.});
        let row = rect(bar.cx() - dot_w * n as f32 * 0.5, bar.cy() - 10., dot_w * n as f32, 18.);
        let accent = self.th.accent;
        // The final slot always opens All pages, including on Neon.
        let selected = self.bar.iter().position(|&p| p == self.page);
        {
            let index = selected.unwrap_or(n - 1);
            let end = index as f32;
            let pos = ui.selection(id("bar.position"), end).clamp(0., (n - 1) as f32);
            let center = row.x + (pos + 0.5) * dot_w;
            let width = (dot_w - 2.).min(30.);
            let lit = rect(center - width * 0.5, row.cy() - 8.5, width, 17.);
            let tint = accent.mix(self.th.ink, if accent.luma() < 0.3 { 0.48 } else { 0.22 });
            if neon && !ui.st.reduce_motion {
                // A tiny split in the travelling underline, never in the icon itself.
                let shift = ((pos - end) * dot_w * 0.4).clamp(-4., 4.);
                let alpha = shift.abs() * 0.13;
                if alpha > 0.01 {
                    ui.cv.fill_rect(rect(center - width * 0.3 + shift, lit.bottom() - 2., width * 0.6, 1.),
                        self.th.rim.a(alpha));
                    ui.cv.fill_rect(rect(center - width * 0.3 - shift, lit.bottom(), width * 0.6, 1.),
                        pixo_ui::rgb(0xff398d).a(alpha));
                }
            }
            ui.cv.fill_rrect(lit, 4., tint.a(0.19));
            let mark = width * 0.59 + ((pos - end).abs() * 3.).min(3.);
            ui.cv.fill_rrect(rect(center - mark * 0.5, lit.bottom() - 0.5, mark, 2.), 1., tint);
        }
        let mut go = None;
        if !ui.input.down[LEFT] || ui.st.active == 0 {
            self.bar_down = false;
        }
        for (at, number) in self.bar.iter().enumerate() {
            let cell = rect(row.x + at as f32 * dot_w, row.y, dot_w, 18.0);
            let resp = ui.interact(mix(id("bar"), *number as u64), cell.inset_xy(0.0, -2.0));
            if resp.hovered {
                ui.cursor(Cursor::Hand);
            }
            let on = *number == self.page;
            let hot = ui.feedback(resp.id, &resp, 0.72);
            let active = ui.fade(mix(id("bar.hot"), *number as u64), on, 0.09);
            let color = self.th.ink.mix(accent, active * if neon { 0.42 } else { 0.18 });
            let ink = color.fade(0.84 + 0.16 * active.max(hot));
            let lift = if ui.st.reduce_motion { 0. } else { hot * 0.85 };
            ui.cv.text(pages::GLYPHS[*number], cell.offset(0., -lift), &TextStyle::icon(12.5, ink));
            let name = if *number == 0 { "Home" } else { pages::NAMES[*number] };
            ui.tip(&resp, cell, pixo_core::loc::tr(name));
            if resp.pressed {
                self.bar_down = true;
            }
            // press and slide along the bar: the pages follow the pointer
            let mx = ui.mouse().x;
            if !on && (resp.clicked || (self.bar_down && ui.contains_mouse(bar)
                && mx >= cell.x && mx < cell.right())) {
                go = Some(*number);
            }
        }
        {
            let more = rect(row.right()-dot_w,row.y,dot_w,row.h);
            let resp = ui.interact(id("bar.all"),more.inset_xy(0.,-2.));
            if resp.hovered { ui.cursor(Cursor::Hand); }
            let hot = ui.feedback(resp.id, &resp, 0.72);
            let active = ui.fade(id("bar.more.active"), selected.is_none(), 0.09);
            let alpha = 0.84 + 0.16 * active.max(hot);
            ui.cv.text("\u{E712}", more, &TextStyle::icon(14.,self.th.ink.fade(alpha)));
            ui.tip(&resp, more, pixo_core::loc::tr("All pages"));
            if resp.clicked || resp.right_clicked {
                self.picker.show(resp.right_clicked && !neon);
                ui.animate();
            }
        }
        if let Some(p) = go {
            if self.go_page(p) {
                ui.animate();
            }
        }
    }

    /// The closed notch's content: the song, or the small readings you chose (clock, battery…).
    fn draw_closed(&mut self, ui: &mut Ui, body: Rect, now: &LocalTime) {
        if self.mode == Mode::Drop {
            if body.h >= 38. {
                let mut label = body.inset_xy(12., 0.);
                if self.settings.closed_face() && body.h >= 62. {
                    let slot = rect(body.cx() - 21., body.cy() - 27., 42., 30.);
                    let hat = crate::outfit::current(&self.settings.face_outfit, now.month, now.day);
                    crate::face::draw(ui, &self.th, slot, false, 0., hat, &self.face);
                    label = rect(label.x, body.cy() + 3., label.w, 24.);
                }
                ui.cv.text(&pixo_core::loc::t("Drop here to save to Clipboard"), label, &self.th.text(14.).semibold().center().middle().trim());
            }
            return;
        }
        if self.mode == Mode::Game {
            if let Some(game) = self.game { game.draw(ui, body, &self.settings, &self.th); }
            return;
        }
        if let Some((f, delay)) = self.line_progress {
            if f < 1. { ui.wake_in(delay); }
        }
        if self.settings.closed_face() && self.shown && matches!(self.mode, Mode::Idle | Mode::Media) {
            let music = self.mode == Mode::Media && self.live.song.as_ref().is_some_and(|s| s.playing);
            let hit = ui.interact(id("closed.face"), crate::face::bounds(body));
            self.face.interact(ui, &hit);
            if body.h >= 18. && !self.settings.locked && self.greeting.is_none_or(|(y,m,d,_)| (y,m,d) != (now.year,now.month,now.day)) {
                let today = format!("{:04}-{:02}-{:02}", now.year, now.month, now.day);
                let start = if today == self.settings.face_hello_day { -1. } else { ui.st.time };
                if start >= 0. && !pixo_sound::greeting_ready() { pixo_sound::wake(); }
                self.greeting = Some((now.year, now.month, now.day, start));
            }
            if let Some((_,_,_,start)) = self.greeting.filter(|v| v.3 >= 0.) {
                let age = ui.st.time - start;
                if age < 0.7 { ui.wake_in(0.7-age); }
                else if age < 2.8 && !pixo_sound::greeting_ready() { ui.wake_in(0.095); }
                else if !hit.pressed && body.h >= 18. && !self.settings.locked {
                    self.settings.face_hello_day = format!("{:04}-{:02}-{:02}",now.year,now.month,now.day);
                    self.greeting = Some((now.year,now.month,now.day,-1.));
                    self.cmds.push(Cmd::SettingsChanged);
                    self.face.react("hello",ui.st.time);
                    if pixo_sound::greeting_ready() { pixo_sound::face("hello"); }
                }
            }
            let mut hat = crate::outfit::current(&self.settings.face_outfit, now.month, now.day);
            if hit.right_clicked {
                hat = crate::outfit::next(hat);
                self.settings.face_outfit = hat.to_owned();
                self.cmds.push(Cmd::SettingsChanged);
                pixo_sound::play("Pick");
            }
            crate::face::draw(ui, &self.th, body, music, self.live.level, hat, &self.face);
        }
        match self.mode {
            Mode::Activity => match self.caps {
                Some(cue) => cue.draw(ui, &self.th, body),
                None => self.draw_notice(ui, body, now),
            },
            Mode::Media if self.resting_style()==Island::Eclipse => {}
            Mode::Media => {
                let Some(song) = self.live.song.clone() else { return };
                if self.art.as_ref().map(|a| a.0) != Some(song.art_serial) {
                    let img = song.art.as_ref().and_then(|b| ui.cv.g.image_from_bytes(b, 96));
                    self.art = Some((song.art_serial, img));
                }
                let show = ui.fade(id("closed.media"), true, 0.18);
                ui.push_alpha(show);
                let art = rect(body.x + 13.0, body.cy() - 10.0, 20.0, 20.0);
                let rad = if self.th.is_neon() { 0.0 } else { 6.0 };
                match self.art.as_ref().and_then(|a| a.1.as_ref()) {
                    Some(img) => ui.cv.image(img, art, rad, 1.0, pixo_ui::Fit::Cover),
                    None => {
                        ui.cv.fill_rrect(art, rad, rgb_of([0x1E, 0x1E, 0x21]));
                        ui.cv.text("\u{E8D6}", art, &TextStyle::icon(10.0, self.th.faint));
                    }
                }
                // five bars moving with the sound; resting low while paused
                let color = self.th.c(rgb_of(song.accent));
                let active = self.meter_active(ui.st.reduce_motion);
                let level = if active { self.live.level.clamp(0.0, 1.0).sqrt() } else { 0.0 };
                if active {
                    ui.wake_in(1.0 / 30.0);
                }
                let t = ui.st.time as f32;
                // Follow the meter's own 30 Hz timer. A regular UI spring would
                // ask for a full display-rate redraw between every audio sample.
                let elapsed = self.meter_time.map(|at| (ui.st.time - at) as f32);
                self.meter_time = active.then_some(ui.st.time);
                let right = body.right() - 15.0;
                for i in 0..5 {
                    let wob = 0.55 + 0.45 * (t * (5.3 + i as f32 * 1.7) + i as f32 * 1.9).sin();
                    let want = 3.0 + 11.0 * level * wob;
                    let h = if active {
                        let bar = &mut self.meter_bars[i];
                        if let Some(dt) = elapsed.filter(|dt| (0.0..0.15).contains(dt)) {
                            bar.target = want;
                            bar.step(dt);
                        } else {
                            bar.configure(0.16, 0.8);
                            bar.snap(want);
                        }
                        bar.value
                    } else { [4., 8., 12., 6., 4.][i] };
                    let x = right - (5 - i) as f32 * 4.6 + 2.0;
                    ui.cv.fill_rrect(rect(x, body.cy() - h / 2.0, 2.6, h), if self.th.is_neon() { 0.0 } else { 1.3 }, color);
                }
                ui.pop();
            }
            _ => {}
        }
        let media = self.mode == Mode::Media;
        if self.show_readings() {
            crate::idle::draw(ui, &self.th, body, &self.settings, now, &self.live, &self.idle,
                self.pages[pages::TOOLS].running_seconds(), media);
        }
    }

    pub fn measure_parts(&mut self, _g: &pixo_ui::Gfx) {
        let w = if self.settings.idle_info() { self.sizes.idle.w } else { 0. };
        if self.bend.parts_w != w {
            self.bend.parts_w = w;
            self.retarget();
        }
    }

    pub fn refresh_readings(&mut self, services: &crate::services::Services, now: f64) -> bool {
        let readings = self.idle.refresh(&self.settings, services, now);
        let weather = if self.settings.idle_part("weather") {
            self.pages[pages::WEATHER].outside_temperature()
        } else { None };
        let changed = self.idle.weather != weather;
        self.idle.weather = weather;
        self.shown && (changed || readings) && self.show_readings()
    }

    /// The hint for what's under the pointer, drawn over everything.
    fn draw_tip(&mut self, ui: &mut Ui, win: Size) {
        let Some((tip, level)) = ui.visible_hint() else { return };
        let tip = tip.clone();
        let th = &self.th;
        let body = self.body(win.w);
        if body.w < 64. || body.h < 38. { return; }
        if level < 1. { ui.animate(); }
        let preview = self.navigation_hint(tip.id, body);
        let st = if preview.is_some() { th.text(12.).semibold().middle().trim() }
            else { th.text(11.5).line_height(16.).wrap() };
        let extra = preview.as_ref().map_or(0., |hint| hint.width(ui, th));
        let m = ui.cv.measure(&tip.text, &st, (body.w - 44. - extra).clamp(1., 280.));
        let w = (m.w.ceil() + 20. + extra).min(body.w - 24.);
        let h = if preview.is_some() { 31. } else { (m.h.ceil() + 13.).min(body.h - 10.) };
        let (left, top) = (body.x + 12., body.y + 4.);
        let x = (tip.anchor.cx() - w / 2.).clamp(left, (body.right() - w - 12.).max(left));
        let above = tip.anchor.y - h - 6.;
        let below = tip.anchor.bottom() + 6.;
        let y = if above >= top { above } else { below.min(body.bottom() - h - 6.).max(top) };
        let r = rect(x.round(), y.round(), w, h);
        ui.push_alpha(level);
        let rad = if th.is_neon() { 4.0 } else { th.radius(8.0) };
        ui.cv.fill_rrect(r, rad, th.sheet);
        ui.cv.stroke_rrect(r, rad, th.sheet_edge, 1.0);
        let mut text = r.inset_xy(10., 6.);
        if let Some(hint) = preview {
            text = hint.draw(ui, th, r, extra);
        }
        ui.push_clip(text);
        ui.cv.text(&tip.text, text, &st);
        ui.pop();
        ui.pop();
    }
}

fn rgb_of(c: [u8; 3]) -> Color {
    Color::rgba(c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0, 1.0)
}

// Decorative silhouettes have fixed footprints. Preserve the user's geometry
// instead when the closed body is explicitly sized or carrying readings.
fn shell_style(s: &Settings, mode: Mode) -> Island {
    if (mode == Mode::Idle && (shape::custom_size(s) || s.idle_info()))
        || (mode == Mode::Slim && s.closed_style == "line") {
        Island::Classic
    } else {
        Island::of(&s.island_style, mode)
    }
}

fn base_style_mode(z: &Sizes) -> Mode {
    if z.style == ClosedStyle::Line {
        Mode::Slim
    } else {
        Mode::Idle
    }
}

/// The pages you can reach: your order, without the ones you hid (Home and Settings can't be hidden).
fn visible_order(s: &Settings) -> Vec<usize> {
    let mut order = pages::order(&s.page_order);
    order.retain(|p| *p == pages::HOME || *p == pages::SETTINGS || !s.hidden_pages.contains(&(*p as i32)));
    order
}

/// The battery as a small drawing: a shell, its level, a cap; green while it charges, red when nearly empty.
pub fn battery_icon(ui: &mut Ui, th: &Theme, r: Rect, level: f32, charging: bool, saver: bool) {
    let shell = rect(r.x, r.y, r.w - 2.5, r.h);
    let neon = th.is_neon();
    let rad = if neon { 0.0 } else { 3.2 };
    ui.cv.stroke_rrect(shell, rad, th.ink.fade(0.42), 1.0);
    ui.cv.fill_rrect(rect(shell.right() + 1.0, r.cy() - 2.0, 1.5, 4.0), if neon { 0.0 } else { 0.75 }, th.ink.fade(0.42));
    let level = level.clamp(0.0, 1.0);
    let color = if saver {
        pixo_ui::rgb(0xFFCC20)
    } else if charging {
        th.c(pixo_kit::sys::GREEN)
    } else if level <= 0.2 {
        th.c(pixo_kit::sys::RED)
    } else {
        th.ink
    };
    let inner = shell.inset(2.0);
    let fill = rect(inner.x, inner.y, (inner.w * level).max(1.5), inner.h);
    ui.cv.fill_rrect(fill, if neon { 0.0 } else { 1.6 }, color);
    if charging {
        // a bolt over the level
        let c = shell.center();
        const BOLT: &str = "M0.8,-4.2 L-2.6,0.7 L-0.2,0.7 L-0.8,4.2 L2.6,-0.7 L0.2,-0.7 Z";
        ui.cv.stroke_path(BOLT, c, 1.0, th.top, &Stroke::round(1.6));
        ui.cv.fill_path(BOLT, c, 1.0, white(1.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alert_companion_reserves_space_without_displacing_the_senders_icon() {
        assert_eq!(alert_face_offset("\u{E716}", true, true, 220.), None);
        assert_eq!(alert_face_offset("\u{E716}", true, true, 260.), Some(26.));
        assert_eq!(alert_face_offset("\u{E850}", false, false, 260.), None);
        assert_eq!(alert_face_offset("\u{E896}", false, false, 260.), Some(0.));
    }

    #[test]
    fn face_can_only_doze_in_an_unoccupied_idle_notch() {
        let mut v = View::new(Settings { notch_face: true, hide_closed_face: false, ..Default::default() });
        v.set_mode(Mode::Idle);
        assert!(v.can_doze());
        v.live.song = Some(Song { playing: true, ..Default::default() });
        assert!(!v.can_doze());
        v.live.song = None;
        v.bend.peek = true;
        assert!(!v.can_doze());
        v.bend.peek = false;
        v.set_mode(Mode::Expanded);
        assert!(!v.can_doze());
    }

    #[test]
    fn mouse_swipe_only_from_blank_space_once_in_either_direction() {
        use pixo_ui::{win, Gfx, Input, UiState};
        win::init_com();
        let gfx = Gfx::new(true).unwrap();
        let surface = gfx.offscreen(440, 280, 1.).unwrap();
        let mut view = View::new(Settings::default());
        let mut frame = 0;
        for (start, mid, end, expected) in [
            (pt(260., 50.), pt(250., 52.), pt(180., 50.), Some(1)),
            (pt(150., 50.), pt(160., 50.), pt(230., 50.), Some(-1)),
            (pt(200., 50.), pt(210., 50.), pt(300., 50.), None),
            (pt(260., 50.), pt(263., 66.), pt(180., 55.), None),
            (pt(260., 50.), pt(250., 52.), pt(218., 50.), None),
            (pt(260., 260.), pt(250., 250.), pt(180., 250.), None),
        ] {
            let mut st = UiState::default();
            let mut input = Input::default();
            input.mouse_in = true;
            input.down[LEFT] = true;
            for (i, p) in [start, mid, end, end].into_iter().enumerate() {
                frame += 1;
                input.pressed[LEFT] = i == 0;
                input.mouse = p;
                let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut st, frame as f64 * 0.02);
                ui.interact(id("slider"), rect(175., 30., 60., 40.));
                assert_eq!(view.mouse_turn(&ui, rect(0., 0., 440., 240.)),
                    if i == 2 { expected } else { None });
                surface.end(&gfx, ui.end()).unwrap();
                input.end_frame();
            }
        }
    }

    #[test]
    fn horizontal_scrolling_stays_in_desks_only_over_the_cards() {
        use pixo_ui::{win, Gfx, Input, UiState};
        win::init_com();
        let gfx = Gfx::new(true).unwrap();
        let surface = gfx.offscreen(440, 280, 1.).unwrap();
        let mut view = View::new(Settings::default());
        view.set_page(pages::DESKS, Box::new(pixo_page_desks::DesksPage::sample()));
        view.snap_page(pages::DESKS);
        view.set_mode(Mode::Expanded);
        let mut st = UiState::default();
        let mut input = Input::default();
        input.mouse_in = true;
        for (i, y) in [110., 162., 14.].into_iter().enumerate() {
            input.mouse = pt(210., y);
            input.wheel_h = 1.;
            let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut st, i as f64 * 0.04);
            view.draw_open(&mut ui, rect(0., 0., 440., 280.), &local_now());
            surface.end(&gfx, ui.end()).unwrap();
            assert_eq!(view.page == pages::DESKS, i < 2);
            input.end_frame();
        }
    }

    #[test]
    fn footer_drag_does_not_scrub_pages_above_the_bar() {
        use pixo_ui::{win, Gfx, Input, UiState};
        win::init_com();
        let gfx = Gfx::new(true).unwrap();
        let surface = gfx.offscreen(440, 280, 1.).unwrap();
        let mut view = View::new(Settings::default());
        view.set_mode(Mode::Expanded);
        view.bar = vec![pages::HOME, pages::MUSIC, pages::HARDWARE];
        let mut state = UiState::default();
        let mut input = Input::default();
        input.mouse_in = true;
        let step = if view.th.is_neon() {28.} else {42.};
        for (frame, (index, y, expected)) in [(0.,264.,pages::HOME), (0.,264.,pages::HOME),
            (2.,110.,pages::HOME), (1.,264.,pages::MUSIC), (2.,110.,pages::MUSIC)].into_iter().enumerate() {
            input.mouse = pt(220. + (index - 1.5) * step, y);
            input.pressed[LEFT] = frame == 1;
            input.down[LEFT] = (1..4).contains(&frame);
            input.released[LEFT] = frame == 4;
            let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, frame as f64 * 0.02);
            view.draw_bar(&mut ui, rect(0.,250.,440.,30.));
            surface.end(&gfx, ui.end()).unwrap();
            assert_eq!(view.page, expected, "frame {frame}");
            input.end_frame();
        }
    }

    #[test]
    fn footer_detents_reverse_even_before_the_slide_settles() {
        use pixo_ui::{win, Gfx, Input, UiState};
        win::init_com();
        let gfx = Gfx::new(true).unwrap();
        let surface = gfx.offscreen(440, 280, 1.).unwrap();
        let mut view = View::new(Settings::default());
        view.set_mode(Mode::Expanded);
        view.bar = vec![pages::HOME, pages::MUSIC, pages::HARDWARE];
        let mut st = UiState::default();
        let mut input = Input::default();
        input.mouse_in = true;
        input.mouse = pt(210., 266.);
        let mut before = 0.;
        for (i, (wheel, slot)) in [(0.,0),(-1.,1),(0.,1),(1.,0),(-1.,1),(-1.,2),(-1.,2),(1.,1),(1.,0),(1.,0)].into_iter().enumerate() {
            input.wheel = wheel;
            let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut st, i as f64 * 0.025);
            view.draw_open(&mut ui, rect(0., 0., 440., 280.), &local_now());
            surface.end(&gfx, ui.end()).unwrap();
            assert_eq!(view.page,view.bar[slot], "frame {i}");
            assert_eq!(input.wheel,0.);
            assert_eq!(view.nudge.velocity,0.);
            if i == 2 { before = view.page_layers()[0].1.abs(); }
            if i == 3 { assert!(view.page_layers()[1].1.abs() < before); }
            input.end_frame();
        }
    }

    #[test]
    fn footer_reverses_the_visible_slide_after_two_quick_turns() {
        use pixo_ui::{win, Gfx, Input, UiState};
        win::init_com();
        let gfx = Gfx::new(true).unwrap();
        let surface = gfx.offscreen(440, 280, 1.).unwrap();
        for dir in [1., -1.] {
            let mut view = View::new(Settings::default());
            view.bar = vec![pages::HOME, pages::MUSIC, pages::HARDWARE];
            view.snap_page(if dir > 0. { view.bar[0] } else { view.bar[2] });
            view.set_mode(Mode::Expanded);
            let mut st = UiState::default();
            let mut input = Input::default();
            input.mouse_in = true;
            input.mouse = pt(210., 266.);
            let mut before = 0.;
            let mut marker = 0.;
            for (i, wheel) in [0., -dir, -dir, dir].into_iter().enumerate() {
                // The last frame reverses within a batch of wheel messages.
                input.wheel = if i == 3 { -dir } else { wheel };
                input.page_wheel = wheel;
                input.wheel_h = wheel * 0.1;
                let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut st, i as f64 * 0.016);
                view.draw_open(&mut ui, rect(0., 0., 440., 280.), &local_now());
                // Read the marker without stepping it for a second frame.
                ui.st.dt = 0.;
                let slot = view.bar.iter().position(|&p| p == view.page).unwrap();
                let current = ui.selection(id("bar.position"), slot as f32);
                surface.end(&gfx, ui.end()).unwrap();
                assert_eq!((input.wheel, input.page_wheel, input.wheel_h), (0., 0., 0.));
                let position = view.page_layers().into_iter().map(|(page, offset)| {
                    let slot = view.bar.iter().position(|&p| p == page).unwrap();
                    slot as f32 * (1. - offset.abs())
                }).sum::<f32>();
                if i == 3 {
                    assert_eq!(view.page, view.bar[1]);
                    assert!((position - before) * dir < 0., "slide went from {before} to {position}");
                    assert!((current - marker) * dir < 0., "marker went from {marker} to {current}");
                    assert_eq!(view.page_dir, -dir);
                }
                before = position;
                marker = current;
                input.end_frame();
            }
        }
    }

    #[test]
    fn partial_ticks_change_direction_without_working_off_old_distance() {
        for vertical in [false, true] {
            let mut w = PageWheel::default();
            assert_eq!(w.advance(0.7,0.,vertical), None);
            assert_eq!(w.advance(-0.45,0.03,vertical), None);
            assert_eq!(w.advance(-0.45,0.06,vertical), Some(-1));
            assert_eq!(w.advance(1.,0.09,vertical), Some(1));
            assert_eq!(w.advance(-0.5,0.12,vertical), None);
            assert_eq!(w.advance(-0.5,0.42,vertical), None);
            assert_eq!(w.advance(-0.5,0.45,vertical), Some(-1));
        }
    }

    #[test]
    fn touchpad_turns_from_header_page_and_footer_without_hover_warmup() {
        use pixo_ui::{win, Gfx, Input, UiState};
        win::init_com();
        let gfx = Gfx::new(true).unwrap();
        let surface = gfx.offscreen(440, 280, 1.).unwrap();
        for y in [14., 82., 148., 266.] {
            let mut view = View::new(Settings::default());
            view.set_mode(Mode::Expanded);
            let mut st = UiState::default();
            let mut input = Input::default();
            input.mouse_in = true;
            input.mouse = pt(210., y);
            for i in 0..4 {
                input.wheel_h = 0.48;
                input.wheel = -0.06;
                let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut st, i as f64 * 0.04);
                view.draw_open(&mut ui, rect(0., 0., 440., 280.), &local_now());
                surface.end(&gfx, ui.end()).unwrap();
                assert_eq!(input.wheel, 0.);
                assert_eq!(view.page, view.order[usize::from(i > 0)], "y={y} frame {i}");
                input.end_frame();
            }
        }
    }

    #[test]
    fn replacement_during_pointer_press_cannot_inherit_a_notice_click() {
        use crate::device_feedback::Action;
        pixo_ui::win::init_com();
        let gfx = pixo_ui::Gfx::new(true).unwrap();
        let surface = gfx.offscreen(300,64,1.0).unwrap();
        let mut st = pixo_ui::UiState::default();
        let mut input = pixo_ui::Input::default();
        input.mouse_in = true;
        input.mouse = pt(21., 20.); // The decorative alert face must not steal the action.
        let mut view = View::new(Settings::default());
        view.settings.notch_face = true;
        view.set_mode(Mode::Activity);
        view.notice = Some(Notice {
            glyph:String::new(), title:"Copied".into(), sub:"File".into(),
            app_icon:None, companion:false, until: 10., toast:None, action:Some(Action::Page(pages::CLIPBOARD)), clicked:false
        });
        for i in 0..6 {
            if i==2 {
                let n = view.notice.as_mut().unwrap();
                n.until = 12.;
                n.action = Some(Action::Page(pages::HARDWARE));
            }
            input.pressed[0] = i%3==1;
            input.down[0] = input.pressed[0];
            input.released[0] = i%3==2;
            let mut ui = Ui::begin(surface.begin(&gfx),&mut input,&mut st,i as f64 * 0.02);
            view.draw_closed(&mut ui,rect(0.,0.,280.,40.),&local_now());
            surface.end(&gfx,ui.end()).unwrap();
            assert_eq!(view.notice.as_ref().unwrap().clicked,i==5,"frame {i}");
            input.end_frame();
        }
    }

    #[test]
    fn alert_navigation_never_changes_the_manual_page_or_opens_hidden_pages() {
        let mut settings = Settings::default();
        settings.hidden_pages = vec![pages::CLIPBOARD as i32];
        let mut view = View::new(settings);
        view.go_page(pages::MUSIC);
        view.set_mode(Mode::Activity);
        assert!(!view.prepare_alert_page(pages::CLIPBOARD));
        assert!(view.prepare_alert_page(pages::HARDWARE));
        view.set_mode(Mode::Expanded);
        assert_eq!(view.page,pages::HARDWARE);
        assert!(!view.prepare_alert_page(pages::HOME));
        view.set_mode(Mode::Idle);
        assert_eq!(view.page,pages::MUSIC);
        // the user's own Reply click works with the notch open too
        view.set_mode(Mode::Expanded);
        assert!(view.reply_page());
        assert_eq!(view.page,pages::FLOW);
    }

    #[test]
    fn failed_download_notice_reviews_only_the_failed_job_then_restores_manual_page() {
        let mut view = View::new(Settings::default());
        view.set_page(pages::DOWNLOADS, Box::new(pixo_page_downloads::DownloadsPage::sample()));
        assert!(view.go_page(pages::MUSIC));
        view.set_mode(Mode::Activity);
        assert!(view.prepare_alert_page(pages::DOWNLOADS));
        view.set_mode(Mode::Expanded);
        assert!(!view.show_download_issue(1)); // running
        assert!(!view.show_download_issue(2)); // complete
        assert!(!view.show_download_issue(99)); // already removed
        assert!(view.show_download_issue(3));
        view.set_mode(Mode::Idle);
        assert_eq!(view.page, pages::MUSIC);
        assert!(!view.show_download_issue(3));
    }

    #[test]
    fn reply_lands_in_the_exact_draft_and_returns_to_the_manual_page() {
        use pixo_notify::notif_history::History;
        pixo_ui::win::init_com();
        let dir = std::env::temp_dir().join(format!("pixo-test-reply-{}-{}",std::process::id(),pixo_core::time::tick_ms()));
        let h = std::sync::Arc::new(History::in_folder(&dir));
        let now = pixo_core::time::now_unix()*1000;
        h.add(now-1000,"Discord","Sam","Hello");
        let target = h.recent()[0].id.clone();
        h.add(now,"Discord","Alex","Hi!");
        let mut view = View::new(Settings::default());
        view.set_page(pages::FLOW, Box::new(pixo_page_flow::FlowPage::sample().with_history(h.clone())));
        view.go_page(pages::MUSIC);
        view.set_mode(Mode::Activity);
        assert!(view.prepare_alert_page(pages::FLOW));
        view.set_mode(Mode::Expanded);
        assert!(view.focus_reply(&target));
        let gfx = pixo_ui::Gfx::new(true).unwrap();
        let surface = gfx.offscreen(440,300,1.0).unwrap();
        let mut st = pixo_ui::UiState::default();
        let mut input = pixo_ui::Input::default();
        input.focused = true;
        let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut st, 1.);
        view.draw_open(&mut ui, rect(0.,0.,440.,280.), &local_now());
        surface.end(&gfx,ui.end()).unwrap();
        assert_eq!(st.focus, id("flow.reply.discord|sam"));
        view.set_mode(Mode::Idle);
        assert_eq!(view.page,pages::MUSIC);
        assert!(h.flush(2000));
        drop(view);
        drop(h);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn full_chat_height_is_clamped_and_leaving_restores_the_regular_panel() {
        let mut s = Settings::default();
        s.ai_chat_extra=240.;
        let mut view=View::new(s);
        view.set_page(pages::SEARCH,Box::new(crate::search_page::SearchPage::default()));
        for (w,h) in [(1280.,720.),(1920.,1080.),(2560.,1440.)] {
            view.fit_panel(pixo_ui::size(w,h));
            view.set_mode(Mode::Expanded);
            view.resume_chat();
            assert!(view.full_chat());
            assert!(view.shape.h.target<=h*0.6+0.1);
            assert!(view.shape.h.target>shape::EXPANDED.h*view.sizes.k);
            view.open_launcher();
            assert!(!view.full_chat());
            assert_eq!(view.shape.h.target,shape::EXPANDED.h*view.sizes.k);
            view.set_mode(Mode::Idle);
            assert_eq!(view.settings.ai_chat_extra,240.);
        }
    }

    #[test]
    fn welcome_consumes_the_click_and_preserves_the_saved_page_at_every_size() {
        use crate::update_page::{Action, Sheet};
        struct Saved;
        impl Page for Saved {
            fn shown(&mut self, _: &mut Cx) { panic!("opened under welcome"); }
            fn hidden(&mut self) { panic!("closed an inactive page"); }
            fn draw(&mut self, _: &mut Ui, _: &mut Cx, _: Rect) { panic!("page flashed"); }
        }
        pixo_ui::win::init_com();
        let gfx = pixo_ui::Gfx::new(true).unwrap();
        let surface = gfx.offscreen(640, 360, 1.).unwrap();
        for (size, _, k) in pixo_page_settings::shape_prefs::PANEL_SIZES {
            let mut v = View::new(Settings { panel_size: size.into(), ..Default::default() });
            v.set_page(pages::HOME, Box::new(Saved));
            v.update_sheet = Some(Sheet::Welcome);
            v.set_mode(Mode::Expanded);
            assert_eq!(v.shape.h.target, shape::EXPANDED.h * k as f32);
            let mut st = pixo_ui::UiState::default();
            let mut input = pixo_ui::Input::default();
            for i in 0..8 {
                v.shape.snap(shape::Target{ w:v.shape.w.target,h:v.shape.h.target,r:v.shape.r.target });
                input.mouse_in = true;
                input.mouse = pt(320.,v.body(640.).y+235.*k as f32);
                input.down[0]=i==6;
                input.pressed[0]=i==6;
                input.released[0]=i==7;
                let mut ui=Ui::begin(surface.begin(&gfx), &mut input,&mut st,i as f64*0.4);
                v.draw(&mut ui, pixo_ui::size(640.,360.));
                surface.end(&gfx,ui.end()).unwrap();
                st.settle();
                input.end_frame();
            }
            assert!(matches!(v.update_action,Some(Action::Dismiss)), "{size}");
            v.update_sheet=None;
            v.set_mode(Mode::Idle);
            assert_eq!(v.settings.last_page,pages::HOME);
        }
    }

    #[test]
    fn launcher_from_closed_never_wakes_or_flashes_the_saved_page() {
        struct Saved;
        impl Page for Saved {
            fn shown(&mut self, _: &mut Cx) { panic!("background page started"); }
            fn hidden(&mut self) { panic!("background page stopped"); }
            fn draw(&mut self, _: &mut Ui, _: &mut Cx, _: Rect) { panic!("background page flashed"); }
        }
        pixo_ui::win::init_com();
        let gfx = pixo_ui::Gfx::new(true).unwrap();
        let surface = gfx.offscreen(640, 340, 1.).unwrap();
        for (size, _, k) in pixo_page_settings::shape_prefs::PANEL_SIZES {
            let mut view = View::new(Settings { panel_size: size.into(), ..Default::default() });
            view.set_page(pages::HOME, Box::new(Saved));
            view.set_page(pages::SEARCH, Box::new(crate::search_page::SearchPage::default()));
            view.open_launcher();
            view.set_mode(Mode::Expanded);
            assert_eq!(view.shape.w.target, shape::EXPANDED.w * k as f32);
            assert_eq!(view.shape.h.target, shape::EXPANDED.h * k as f32);
            let mut state = pixo_ui::UiState::default();
            let mut input = pixo_ui::Input::default();
            for i in 0..3 {
                if i == 2 { view.set_mode(Mode::Idle); }
                let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, i as f64 / 60.);
                view.draw(&mut ui, pixo_ui::size(640., 340.));
                surface.end(&gfx, ui.end()).unwrap();
                state.settle();
                input.end_frame();
            }
            assert!(!view.launcher);
            assert_eq!(view.settings.last_page, pages::HOME);
        }
    }

    #[test]
    fn assistant_commands_exit_launcher_even_when_the_target_was_underneath() {
        let mut v = View::new(Settings::default());
        v.set_mode(Mode::Expanded);
        assert!(v.go_page(pages::DESKS));
        v.open_launcher();
        assert!(v.restore_chat_desk("Editing"));
        assert!(!v.launcher);
        assert_eq!(v.page, pages::DESKS);
        v.open_launcher();
        assert!(v.open_assistant_page(pages::HARDWARE));
        assert!(!v.launcher);
        assert_eq!(v.settings.last_page, pages::HARDWARE);
    }

    #[test]
    fn launcher_starts_in_search_and_tab_opens_ai_without_changing_saved_notes_tab() {
        pixo_ui::win::init_com();
        let mut s = Settings::default();
        s.search_page_notes = true;
        s.hidden_pages = vec![pages::SEARCH as i32];
        let mut view = View::new(s);
        view.set_page(pages::SEARCH, Box::new(crate::search_page::SearchPage::default()));
        view.set_mode(Mode::Expanded);
        view.open_launcher();
        let gfx = pixo_ui::Gfx::new(true).unwrap();
        let surface = gfx.offscreen(440, 300, 1.0).unwrap();
        let mut st = pixo_ui::UiState::default();
        let mut input = pixo_ui::Input::default();
        input.focused = true;
        for (i, field) in ["search.query", "chat.prompt", "note.find", "search.query"].iter().enumerate() {
            if i != 0 {
                input.keys.push(pixo_ui::KeyPress { vk: 9, ctrl: i > 1, shift: false, alt: false, repeat: false });
            }
            let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut st, i as f64);
            view.draw_open(&mut ui, rect(0., 0., 440., 280.), &local_now());
            surface.end(&gfx, ui.end()).unwrap();
            assert_eq!(st.focus, id(field));
            assert_eq!(view.full_chat(), i == 1);
            assert!(view.settings.search_page_notes);
            assert!(!view.settings.search_page_ai);
            input.end_frame();
        }
        view.set_mode(Mode::Idle);
        assert!(!view.launcher);
        assert_eq!(view.page, pages::HOME);
    }

    #[test]
    fn home_header_exposes_both_receiver_readings_after_drawing_the_page() {
        let mut view = View::new(Settings::default());
        let home = pixo_page_home::HomePage::sample(pixo_page_home::Sample::Playing);
        view.set_page(pages::HOME, Box::new(home));
        view.go_page(pages::HOME);
        view.set_mode(Mode::Expanded);
        pixo_ui::win::init_com();
        let gfx = pixo_ui::Gfx::new(true).unwrap();
        let surface = gfx.offscreen(440, 300, 1.0).unwrap();
        let now = pixo_core::time::local_now();
        let mut st = pixo_ui::UiState::default();
        let mut input = pixo_ui::Input::default();
        input.mouse_in = true;
        let clock = format!("{:02}:{:02}", now.hour, now.minute);
        for (i, expected) in ["G Pro X Superlight · 64%", "WH-1000XM4 · 80%"].iter().enumerate() {
            for frame in 0..3 {
                let cv = surface.begin(&gfx);
                let style = view.th.number(13.0).middle();
                let cw = cv.measure(&clock, &style, f32::INFINITY).w;
                input.mouse = pt(24.0 + cw + 7.0 + 8.5 + i as f32 * 21.0, STATUS_H / 2.0);
                let mut ui = Ui::begin(cv, &mut input, &mut st, (3 * i + frame) as f64);
                view.draw_open(&mut ui, rect(0., 0., 440., 280.), &now);
                surface.end(&gfx, ui.end()).unwrap();
            }
            assert!(st.tip.as_ref().is_some_and(|tip| tip.text.contains(expected)), "missing {expected}");
        }
    }

    #[test]
    fn drop_target_respects_visibility_and_never_uses_a_remembered_page_while_closed() {
        let mut v = View::new(Settings::default());
        v.shown = true;
        v.settings.shelf_drop = true;
        v.order = vec![pages::CLIPBOARD, pages::TOOLBOX, pages::FLOW];
        v.page = pages::TOOLBOX;
        v.mode = Mode::Idle;
        assert_eq!(v.drop_destination(), Some(pages::CLIPBOARD));
        v.settings.shelf_drop = false;
        assert_eq!(v.drop_destination(), None);
        v.mode = Mode::Expanded;
        assert_eq!(v.drop_destination(), Some(pages::TOOLBOX));
        v.page = pages::FLOW;
        assert_eq!(v.drop_destination(), Some(pages::FLOW));
        v.launcher = true;
        assert_eq!(v.drop_destination(), None);
        v.launcher = false;
        v.settings.locked = true;
        assert_eq!(v.drop_destination(), None);
    }

    #[test]
    fn closed_notch_and_other_pages_leave_home_services_dormant() {
        let mut v = View::new(Settings::default());
        let home = pixo_page_home::HomePage::deferred(pixo_core::no_wake(), || {
            panic!("Home services started before visiting the page")
        });
        v.set_page(pages::HOME, Box::new(home));
        v.set_mode(Mode::Idle);
        assert!(v.go_page(pages::SETTINGS));
        v.set_mode(Mode::Expanded);
        v.set_mode(Mode::Idle);
        assert!(v.go_page(pages::HOME));
    }

    #[test]
    fn closed_bars_move_on_timer_without_forcing_display_rate_frames() {
        pixo_ui::win::init_com();
        let gfx = pixo_ui::Gfx::new(true).unwrap();
        let surface = gfx.offscreen(240, 42, 1.).unwrap();
        let mut v = View::new(Settings::default());
        v.set_mode(Mode::Media);
        v.settings.island_style = "classic".into();
        v.settings.notch_face = false;
        v.live.song = Some(Song { playing: true, ..Default::default() });
        let mut st = pixo_ui::UiState::default();
        let mut input = pixo_ui::Input::default();
        let now = local_now();
        for frame in 0..3 {
            let time = 1. + frame as f64 / 30.;
            v.live.level = if frame == 0 { 0. } else { 0.8 };
            let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut st, time);
            v.draw_closed(&mut ui, rect(0., 0., 240., 42.), &now);
            surface.end(&gfx, ui.end()).unwrap();
            assert!(!st.animating);
            assert!(st.wake_at.is_some_and(|at| at > time && at <= time + 0.034));
        }
        assert!(v.meter_bars.iter().all(|s| s.value > 3.));
    }

    #[test]
    fn media_meter_respects_visibility_saver_and_both_motion_controls() {
        let mut v = View::new(Settings::default());
        v.set_mode(Mode::Media);
        v.live.song = Some(Song { playing: true, ..Default::default() });
        assert!(v.meter_active(v.reduce_motion(true)));
        assert!(!v.meter_active(v.reduce_motion(false)));
        v.live.saver = true;
        assert!(v.settings.page_slide);
        assert!(Island::of(&v.settings.island_style, Mode::Media) == Island::Classic);
        assert!(v.meter_active(v.reduce_motion(true)));
        assert!(!v.meter_active(v.reduce_motion(false)));
        v.settings.eco_on_battery = true;
        assert!(!v.meter_active(v.reduce_motion(true)));
        v.settings.eco_on_battery = false;
        assert!(v.meter_active(v.reduce_motion(true)));
        v.settings.animated_visualizer = false;
        assert!(!v.meter_active(false));
        v.settings.animated_visualizer = true;
        v.shown = false;
        assert!(!v.meter_active(false));
    }

    #[test]
    fn outgoing_page_cannot_steal_input_or_reset_the_new_pages_focus() {
        struct Probe;
        impl Page for Probe {
            fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, _: Rect) {
                assert_eq!(ui.take_key(13, false, false), cx.current);
                assert_eq!(ui.input.text, if cx.current { "abc" } else { "" });
                assert_eq!(ui.input.wheel, if cx.current { 1. } else { 0. });
                ui.input.text.clear();
                ui.set_focus(if cx.current { 22 } else { 11 });
            }
        }
        pixo_ui::win::init_com();
        let gfx = pixo_ui::Gfx::new(true).unwrap();
        let surface = gfx.offscreen(440, 280, 1.).unwrap();
        let mut v = View::new(Settings::default());
        v.set_page(pages::MUSIC, Box::new(Probe));
        v.set_mode(Mode::Expanded);
        let mut input = pixo_ui::Input::default();
        input.keys.push(pixo_ui::KeyPress { vk: 13, ctrl: false, shift: false, alt: false, repeat: false });
        input.text.push_str("abc");
        input.wheel = 1.;
        let mut state = pixo_ui::UiState::default();
        let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, 1.);
        ui.set_focus(33);
        for (current, focus) in [(false, 33), (true, 22), (false, 22)] {
            v.draw_panel(&mut ui, pages::MUSIC, rect(0., 0., PAGE_W, PAGE_H), current);
            assert_eq!(ui.st.focus, focus);
        }
        surface.end(&gfx, ui.end()).unwrap();
    }

    #[test]
    fn first_page_change_slides_by_default_even_on_battery() {
        use std::{cell::Cell, rc::Rc};
        struct Probe(Rc<Cell<Option<f32>>>);
        impl Page for Probe {
            fn draw(&mut self, _: &mut Ui, _: &mut Cx, r: Rect) { self.0.set(Some(r.x)); }
        }
        pixo_ui::win::init_com();
        let gfx = pixo_ui::Gfx::new(true).unwrap();
        let surface = gfx.offscreen(440, 280, 1.).unwrap();
        for (json, sliding) in [(r#"{}"#, true), (r#"{"PageSlide":false}"#, false)] {
            let mut v = View::new(serde_json::from_str(json).unwrap());
            v.live.saver = true;
            let x = Rc::new(Cell::new(None));
            v.set_page(pages::MUSIC, Box::new(Probe(x.clone())));
            v.set_mode(Mode::Expanded);
            assert!(v.go_page(pages::MUSIC));
            let mut input = pixo_ui::Input::default();
            let mut state = pixo_ui::UiState::default();
            state.reduce_motion = v.reduce_motion(true);
            let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, 1.);
            v.draw_open(&mut ui, rect(0., 0., 440., 272.), &local_now());
            surface.end(&gfx, ui.end()).unwrap();
            let x = x.get().expect("the incoming page draws on the first frame");
            assert!(if sliding { x > 0. && x < PAGE_W } else { x == 0. });
        }
    }

    #[test]
    fn distant_jumps_only_draw_the_endpoints_and_reverse_continuously() {
        let mut v = View::new(Settings::default());
        v.set_mode(Mode::Expanded);
        assert!(v.go_page(pages::SETTINGS));
        v.page_progress.value = 0.25;
        let [old, new] = v.page_layers();
        assert_eq!(old, (pages::HOME, -0.25));
        assert_eq!(new, (pages::SETTINGS, 0.75));
        assert!(v.go_page(pages::HOME));
        assert_eq!(v.page_layers(), [new, old]);
    }

    #[test]
    fn quick_third_pick_preserves_both_visible_edges_and_reverses() {
        for progress in [0.2, 0.5, 0.85] {
            let mut v = View::new(Settings::default());
            v.set_mode(Mode::Expanded);
            v.go_page(pages::MUSIC);
            v.page_progress.value = progress;
            v.page_progress.velocity = 3.;
            let before = v.page_layers();
            for page in [pages::SETTINGS, pages::HOME, pages::FLOW, pages::MUSIC] {
                v.go_page(page);
                for (number, offset) in v.page_layers() {
                    assert!(before.iter().any(|(n, x)| number == *n && (offset - x).abs() < 1e-5));
                }
            }
            v.go_page(pages::SETTINGS);
            for _ in 0..60 {
                if v.page_progress.step_fine(1. / 60.) { break; }
                let [left, right] = v.page_layers();
                assert!(((left.1 - right.1).abs() - 1.).abs() < 1e-5);
            }
            assert_eq!(v.page_layers()[1], (pages::SETTINGS, 0.));
            assert_eq!(v.settings.last_page, pages::SETTINGS);
        }
    }

    #[test]
    fn pages_turn_and_stop_at_the_ends() {
        let mut s = Settings::default();
        s.page_order.clear();
        s.hidden_pages.clear();
        let mut v = View::new(s);
        assert_eq!(v.page, pages::HOME);
        v.turn_page(-1);
        assert_eq!(v.page, pages::HOME, "nothing before the first page");
        v.turn_page(1);
        assert_eq!(v.page, pages::MUSIC);
        assert_eq!(v.page_glance(), "PageRight");
        v.page_progress.value = 0.4;
        v.turn_page(-1);
        assert_eq!(v.page_glance(), "PageLeft");
        assert!(v.go_page(pages::SETTINGS));
        v.turn_page(1);
        assert_eq!(v.page, pages::SETTINGS, "nothing after the last page");
    }

    #[test]
    fn page_shortcuts_open_the_selected_page_and_remember_it() {
        let mut v = View::new(Settings { hidden_pages: vec![pages::WEATHER as i32], ..Default::default() });
        assert!(!v.open_shortcut_page(pages::WEATHER));
        assert!(v.open_shortcut_page(pages::MUSIC));
        v.set_mode(Mode::Expanded);
        assert_eq!(v.page, pages::MUSIC);
        assert!(v.open_shortcut_page(pages::HARDWARE));
        v.set_mode(Mode::Idle);
        assert_eq!((v.page, v.settings.last_page), (pages::HARDWARE, pages::HARDWARE));
        v.set_mode(Mode::Drop);
        assert!(!v.open_shortcut_page(pages::HOME));
    }

    #[test]
    fn desk_hotkeys_respect_page_visibility_and_preserve_the_previous_page() {
        let mut v = View::new(Settings::default());
        v.set_mode(Mode::Expanded);
        v.go_page(pages::MUSIC);
        v.set_mode(Mode::Idle);
        assert!(!v.restore_desk(3));
        assert!(v.restore_desk(1));
        assert_eq!(v.page, pages::DESKS);
        v.set_mode(Mode::Expanded);
        v.set_mode(Mode::Idle);
        assert_eq!(v.page, pages::MUSIC);
        v.settings.hidden_pages.push(pages::DESKS as i32);
        v.apply_settings();
        assert!(!v.restore_desk(0));
        assert_eq!(v.page, pages::MUSIC);
    }

    #[test]
    fn last_page_survives_collapse_launcher_auto_calls_and_restart() {
        let mut v = View::new(Settings::default());
        v.set_mode(Mode::Expanded);
        assert!(v.go_page(pages::MUSIC));
        v.set_mode(Mode::Idle);
        v.set_mode(Mode::Expanded);
        assert_eq!(v.page, pages::MUSIC);
        assert_eq!(v.page_progress.value, 1.);
        v.open_launcher();
        v.set_mode(Mode::Idle);
        v.prepare_call_page(v.last_manual_ms + 1);
        v.set_mode(Mode::Expanded);
        assert_eq!(v.page, pages::CALLS);
        assert_eq!(v.settings.last_page, pages::MUSIC);
        v.set_mode(Mode::Media);
        assert_eq!(v.page, pages::MUSIC);
        let mut next = View::new(v.settings);
        assert_eq!(next.page, pages::MUSIC);
        next.prepare_call_page(1);
        next.set_mode(Mode::Expanded);
        assert!(next.go_page(pages::CALLS));
        next.set_mode(Mode::Idle);
        assert_eq!(next.page, pages::CALLS);
    }

    #[test]
    #[ignore = "writes to a fresh isolated PIXO_DATA profile"]
    fn persisted_flow_survives_restarting_during_the_same_call() {
        use pixo_notify::calls::Calls;
        assert!(pixo_core::paths::is_test_copy());
        assert!(!pixo_core::paths::data("settings.json").exists());
        let apps = [r"C:\Example\Discord.exe".to_owned()];
        let mut calls = Calls::new(0);
        calls.on_toast(24_000, "Discord", "Sam", "Incoming call", true);
        for ms in [25_000, 26_000] {
            calls.on_capture(ms, &apps, &|_| true);
        }
        let mut view = View::new(Settings::default());
        view.prepare_call_page(calls.auto_open_start().unwrap());
        view.set_mode(Mode::Expanded);
        assert_eq!(view.page, pages::CALLS);
        assert!(view.go_page(pages::FLOW));
        view.set_mode(Mode::Idle);
        assert!(view.settings.save_now());
        let mut resumed = View::new(Settings::load());
        let mut detector = Calls::new(30_000);
        for ms in [31_000, 32_000, 55_000] {
            detector.on_capture(ms, &apps, &|_| true);
            if let Some(start) = detector.auto_open_start() {
                resumed.prepare_call_page(start);
            }
            resumed.set_mode(Mode::Expanded);
            assert_eq!(resumed.page, pages::FLOW);
            resumed.set_mode(Mode::Idle);
        }
        assert!(detector.on_call());
        assert!(resumed.settings.calls_open_on_call);
        // Home is intentionally omitted from JSON when selected. It must
        // override the older saved Flow page even after the process exits.
        resumed.set_mode(Mode::Expanded);
        assert!(resumed.go_page(pages::HOME));
        assert!(resumed.settings.save_now());
        let mut home = View::new(Settings::load());
        for ms in [60_000, 61_000] { detector.on_capture(ms, &[], &|_| true); }
        for ms in [62_000, 63_000] { detector.on_capture(ms, &apps, &|_| true); }
        if let Some(start) = detector.auto_open_start() { home.prepare_call_page(start); }
        home.set_mode(Mode::Expanded);
        assert_eq!(home.page, pages::HOME);
    }

    #[test]
    fn one_call_cannot_keep_stealing_the_page_on_hover() {
        let mut v = View::new(Settings::default());
        v.settings.calls_open_on_call = true;
        v.prepare_call_page(1);
        v.set_mode(Mode::Expanded);
        assert_eq!(v.page, pages::CALLS);
        assert!(v.go_page(pages::FLOW));
        for closed in [Mode::Idle, Mode::Media, Mode::Slim] {
            v.set_mode(closed);
            v.prepare_call_page(1);
            v.set_mode(Mode::Expanded);
            assert_eq!((v.page, v.settings.last_page), (pages::FLOW, pages::FLOW));
        }
        v.set_mode(Mode::Idle);
        // A distinct call in the same app can offer Calls once again.
        let new_call = v.last_manual_ms + 10;
        v.prepare_call_page(new_call);
        assert_eq!(v.page, pages::CALLS);
        v.set_mode(Mode::Expanded);
        v.set_mode(Mode::Idle);
        v.prepare_call_page(new_call);
        assert_eq!(v.page, pages::FLOW);
        v.settings.calls_open_on_call = false;
        v.prepare_call_page(new_call + 1);
        assert_eq!(v.page, pages::FLOW);
    }

    #[test]
    fn a_manual_choice_after_call_start_beats_the_first_hover() {
        let mut v = View::new(Settings::default());
        v.set_mode(Mode::Expanded);
        assert!(v.go_page(pages::MUSIC));
        v.set_mode(Mode::Idle);
        v.prepare_call_page(v.last_manual_ms);
        assert_eq!(v.page, pages::MUSIC);
    }

    #[test]
    fn last_page_rejects_hidden_and_unknown_ids() {
        let mut s = Settings::default();
        s.last_page = usize::MAX;
        assert_eq!(View::new(s.clone()).page, pages::HOME);
        s.last_page = pages::MUSIC;
        s.hidden_pages = vec![pages::MUSIC as i32, pages::CALLS as i32];
        let mut v = View::new(s);
        v.prepare_call_page(1);
        assert_eq!(v.page, pages::HOME);
        assert!(v.go_page(pages::TOOLS));
        v.settings.hidden_pages.push(pages::TOOLS as i32);
        v.apply_settings();
        assert_eq!((v.page, v.settings.last_page), (pages::HOME, pages::HOME));
    }

    #[test]
    fn hidden_pages_cannot_be_reached() {
        let mut s = Settings::default();
        s.page_order.clear();
        s.hidden_pages = vec![pages::MUSIC as i32, pages::HOME as i32, pages::SETTINGS as i32];
        let mut v = View::new(s);
        assert!(!v.order.contains(&pages::MUSIC));
        assert!(v.order.contains(&pages::HOME) && v.order.contains(&pages::SETTINGS));
        assert!(!v.go_page(pages::MUSIC));
    }

    #[test]
    fn panel_scale_changes_only_the_open_panel_and_obeys_display_limits() {
        let mut view = View::new(Settings::default());
        let closed = view.sizes.idle;
        view.fit_panel(pixo_ui::size(1920.,1080.));
        view.set_mode(Mode::Expanded);
        for (name, factor) in [("compact", 0.9), ("standard", 1.), ("large", 1.1), ("xl", 1.2)] {
            view.settings.panel_size = name.into();
            view.apply_settings();
            assert_eq!(view.shape.w.target, 440. * factor);
            assert_eq!(view.shape.h.target, 272. * factor);
            assert_eq!(view.sizes.idle.w, closed.w);
            assert_eq!(view.sizes.idle.h, closed.h);
        }
        view.fit_panel(pixo_ui::size(1280.,560.));
        assert_eq!(view.sizes.k, 1.132);
        view.fit_panel(pixo_ui::size(1920.,1080.));
        assert_eq!(view.sizes.k, 1.2);
    }

    #[test]
    fn timed_notch_motion_replays_the_original_springs_at_the_selected_speed() {
        for seconds in [0.1, 0.25, 0.35, 2.] {
            let mut settings = Settings::default();
            settings.closed_style = "capsule".into();
            settings.notch_open_seconds = seconds;
            settings.notch_close_seconds = seconds;
            let mut v = View::new(settings);
            for (mode, reference) in [(Mode::Expanded, 0.35), (Mode::Idle, 0.25)] {
                let before = v.shape.h.value;
                v.set_mode(mode);
                assert_eq!(v.shape.h.value, before);
                let speed = (reference / seconds) as f32;
                assert_eq!(v.shell_speed, speed);
                let (mut w, mut h, mut r, mut gap) = (v.shape.w, v.shape.h, v.shape.r, v.float);
                for _ in 0..1200 {
                    let moving = v.advance_shell(1. / 120.);
                    let dt = (1. / 120.) * speed;
                    w.step(dt);
                    h.step(dt);
                    r.step(dt);
                    gap.step_fine(dt);
                    assert_eq!((v.shape.w.value, v.shape.h.value, v.shape.r.value, v.float.value),
                               (w.value, h.value, r.value, gap.value));
                    if !moving { break; }
                }
                assert_eq!(v.shape.h.value, h.target);
                assert_eq!(v.shell_speed, 1.);
            }
            v.set_mode(Mode::Expanded);
            v.advance_shell(1. / 120.);
            let current = v.shape.h.value;
            v.set_mode(Mode::Idle);
            assert_eq!(v.shape.h.value, current);
        }
    }

    #[test]
    fn custom_geometry_wins_over_auto_slim_and_fixed_silhouettes() {
        for style in ["capsule", "notch", "line"] {
            let mut s = Settings { closed_style: style.into(), hide_closed_face: true,
                minimal_when_idle: true, slim_over_windows: true, hide_idle_info: true,
                island_style: "mercury".into(), ..Default::default() };
            assert_eq!(shape::resting_mode(&s, true), Mode::Slim);
            s.notch_width = 44.;
            s.notch_height = 44.;
            s.line_length = 246.;
            s.line_thickness = 7.5;
            let mut v = View::new(s);
            v.mode = Mode::Slim;
            v.bend.rest = true;
            v.preview_dimensions();
            assert!(!v.bend.rest);
            assert_eq!(v.mode, shape::resting_mode(&v.settings, true));
            let expected = if style == "line" { (246.,7.5) } else { (44.,44.) };
            assert_eq!((v.shape.w.value, v.shape.h.value), expected);
            for over in [true, false] {
                let mode = shape::resting_mode(&v.settings, over);
                v.set_mode(Mode::Expanded);
                v.set_mode(mode);
                assert_eq!((v.shape.w.target, v.shape.h.target), expected);
            }
        }
    }

    #[test]
    fn closed_styles_return_to_their_own_shape_after_opening() {
        for (style, mode, gap) in [("notch", Mode::Idle, 0.), ("capsule", Mode::Idle, 8.), ("line", Mode::Slim, 5.)] {
            let mut settings = Settings::default();
            settings.closed_style = style.into();
            settings.edge_gap = 8.;
            settings.line_gap = 5.;
            let mut view = View::new(settings);
            assert_eq!(view.mode, mode);
            assert_eq!(view.sizes.gap, gap);
            let base = if mode == Mode::Slim { view.sizes.slim } else { view.sizes.idle };
            for state in [Mode::Expanded, mode] {
                view.set_mode(state);
                for _ in 0..120 {
                    if !view.shape.step(1. / 120.) { break; }
                }
                assert_eq!(view.shape.w.value, view.shape.w.target);
                assert_eq!(view.shape.h.value, view.shape.h.target);
            }
            assert_eq!((view.shape.w.value, view.shape.h.value), (base.w, base.h));
        }
    }

    #[test]
    fn background_updates_redraw_only_visible_readings() {
        let mut v = View::new(Settings::default());
        v.mode = Mode::Idle;
        v.settings.closed_parts = vec!["clock".into()];
        let cpu = |value| Live { cpu: Some(value), ..Default::default() };
        assert!(!v.update_live(cpu(14.)));
        v.settings.closed_parts.push("cpu".into());
        assert!(!v.update_live(cpu(14.2)));
        assert!(v.update_live(cpu(14.9)));
        v.shown = false;
        assert!(!v.update_live(cpu(18.)));
        assert_eq!(v.live.cpu, Some(18.));
        v.shown = true;
        v.mode = Mode::Media;
        v.settings.island_style = "eclipse".into();
        assert!(v.resting_style() == Island::Classic);
        assert!(v.update_live(cpu(20.)));
        v.settings.hide_media_info = true;
        assert!(v.resting_style() == Island::Eclipse);
        assert!(!v.update_live(cpu(30.)));
        v.mode = Mode::Slim;
        assert!(!v.update_live(cpu(40.)));
        v.mode = Mode::Expanded;
        assert!(v.update_live(cpu(40.)));
    }

    #[test]
    fn opening_asks_for_the_open_size() {
        let mut v = View::new(Settings::default());
        v.set_mode(Mode::Expanded);
        assert_eq!(v.shape.h.target, shape::EXPANDED.h * v.sizes.k);
        assert_eq!(v.shape.w.target, shape::EXPANDED.w * v.sizes.k);
    }
}
