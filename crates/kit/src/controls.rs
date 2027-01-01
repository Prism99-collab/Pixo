//! Controls with a value or a state of their own: sliders, meters, spinners, menus.

use pixo_ui::{id, mix, pt, rect, stop, Color, Cursor, Ease, Id, Paint, Point, Rect, Stroke, TextStyle, Ui};

use crate::theme::{Family, Theme, NEON_YELLOW};

/// How a slider is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SliderLook {
    /// A slim value rail with a thumb on hover. The hit area stays full size.
    Pill,
    /// A flowing wave up to the value (a song's progress while it plays).
    Wave,
}

/// What a slider did this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Slide {
    /// The value moved (dragging, a click, the wheel).
    pub changed: bool,
    /// The user let go, or turned the wheel: act on the value now.
    pub committed: bool,
    pub dragging: bool,
    pub hovered: bool,
}

/// Read the last pointer position even if a quick click began and ended
/// between frames. A cancelled touch must never commit a media seek.
pub fn slider_input(ui: &mut Ui, resp: &pixo_ui::Response, r: Rect, wheel_area: Rect, value: &mut f32) -> Slide {
    let mut out = Slide { dragging: resp.held, hovered: resp.hovered, ..Slide::default() };
    if resp.hovered || resp.held {
        ui.cursor(Cursor::Hand);
    }
    let before = *value;
    out.committed = resp.released && !ui.input.contact_cancelled();
    if (resp.held || out.committed) && r.w > 0. {
        *value = ((ui.mouse().x - r.x) / r.w).clamp(0., 1.);
    }
    let wheel = ui.wheel_over(wheel_area);
    if wheel != 0. && !resp.held && !resp.released {
        *value = (*value + wheel * 0.04).clamp(0., 1.);
        out.committed = *value != before;
    }
    out.changed = *value != before;
    out
}

/// A slider over 0..1. `r` is the box it may use; the track is centred in it. `live`: the wave flows.
pub fn slider(ui: &mut Ui, th: &Theme, sid: Id, r: Rect, value: &mut f32, fill: &Paint, look: SliderLook, live: bool) -> Slide {
    let resp = ui.drag_interact(sid, r.inset_xy(0.0, -3.0));
    let out = slider_input(ui, &resp, r, r.inset_xy(0., -6.), value);
    let v = value.clamp(0.0, 1.0);
    let grow = ui.tween(mix(sid, 1), if resp.held { 3.0 } else if resp.hovered { 1.5 } else { 0.0 }, 0.22, Ease::OutCubic);
    let neon = th.family == Family::Cut;
    let track_c = if neon { Color::rgba(0.235, 0.835, 1.0, 0.25) } else { th.track };
    match look {
        SliderLook::Wave => {
            let (mid, head_w) = (r.cy(), if resp.hovered || resp.held { 4.5 } else { 3.5 });
            let head_h = ui.spring_with(mix(sid, 2), if resp.held { 15.0 } else if resp.hovered { 14.0 } else { 12.0 }, 0.26, 0.6);
            let hx = (r.x + v * r.w - head_w / 2.0).clamp(r.x, (r.right() - head_w).max(r.x));
            // the rest of the track, after the head
            let rest_x = (hx + head_w + 2.0).min(r.right());
            ui.cv.fill_rrect(rect(rest_x, mid - 1.2, r.right() - rest_x, 2.4), 1.2, track_c);
            // the wave, up to the head
            let end = hx - 2.0;
            // The thumb has to travel before the first wave fits. Keep
            // requesting frames even when there is no stroke to draw yet.
            if live { ui.animate(); }
            if end > r.x + 1.0 {
                let phase = if live { (ui.st.time / 1.4).fract() as f32 } else { 0. };
                let amp = ui.tween(mix(sid, 3), if live { 2.7 } else { 0. }, 0.3, Ease::OutCubic);
                if let Some(mut path) = pixo_ui::PathBuilder::new(ui.cv.g) {
                    let wave = |x| pt(x, mid + amp * (((x - r.x) / 22.0 + phase) * std::f32::consts::TAU).sin());
                    path.move_to(wave(r.x));
                    let mut x = r.x + 2.;
                    while x < end {
                        path.line_to(wave(x));
                        x += 2.;
                    }
                    // The tip follows the subpixel position, not the sampling grid.
                    path.line_to(wave(end));
                    if let Some(geo) = path.finish() {
                        ui.cv.stroke_geom(&geo, fill, &Stroke::round(2.4 + grow * 0.15));
                    }
                }
            }
            ui.cv.fill_rrect(rect(hx, mid - head_h / 2.0, head_w, head_h), head_w / 2.0, if neon { Paint::Solid(NEON_YELLOW) } else { fill.clone() });
        }
        SliderLook::Pill => {
            if neon {
                let tint = if let Paint::Solid(c) = fill { *c } else { th.accent };
                crate::neon_level(ui, rect(r.x, r.cy() - 2., r.w, 4.), v, 0., tint, grow / 3.);
                return out;
            }
            let h = 4.0 + grow * 0.65;
            let t = rect(r.x, r.cy() - h / 2.0, r.w, h);
            let rad = h / 2.0;
            ui.cv.fill_rrect(t, rad, track_c);
            if v > 0.001 {
                let width = v * r.w;
                ui.cv.fill_rrect(rect(t.x, t.y, width, h), rad.min(width / 2.), fill.clone());
            }
            let knob = ui.spring_fine(mix(sid, 2), if resp.held { 1.12 } else if resp.hovered { 1.0 } else { 0.0 }, 0.3, 0.6);
            if knob > 0.02 {
                let k = 14.0 * knob;
                let cx = (r.x + v * r.w).clamp(r.x + 7.0, (r.right() - 7.0).max(r.x + 7.0));
                ui.cv.glow_rrect(rect(cx - k / 2.0, r.cy() - k / 2.0 + 1.0, k, k), k / 2.0, Color::BLACK.a(0.35), 3.0);
                ui.cv.fill_circle(pt(cx, r.cy()), k / 2.0, Color::WHITE);
            }
        }
    }
    out
}

#[test]
fn sliders_handle_quick_clicks_drag_end_and_wheel_limits() {
    use pixo_ui::{Gfx, Input, UiState};
    pixo_ui::win::init_com();
    let gfx = Gfx::new(true).unwrap();
    let surface = gfx.offscreen(140, 40, 1.).unwrap();
    let mut st = UiState::default();
    let mut input = Input::default();
    let r = rect(10., 5., 100., 20.);
    let mut value = 0.;
    for (frame, (x, press, down, release, wheel, expected, commit)) in [
        (85., false, false, false, 0., 0., false),
        (85., true, false, true, 0., 0.75, true),
        (40., true, true, false, 0., 0.30, false),
        (110., false, false, true, 0., 1., true),
        (80., false, false, false, 1., 1., false),
    ].into_iter().enumerate() {
        input.mouse_in = true;
        input.mouse = pt(x, 12.);
        input.pressed[0] = press;
        input.down[0] = down;
        input.released[0] = release;
        input.wheel = wheel;
        let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut st, frame as f64 / 60.);
        let hit = ui.drag_interact(9, r);
        let slide = slider_input(&mut ui, &hit, r, r, &mut value);
        assert_eq!((value, slide.committed), (expected, commit));
        surface.end(&gfx, ui.end()).unwrap();
        input.end_frame();
    }
}

/// A thin bar showing how far something is (a download, a timer). Not interactive.
pub fn progress(ui: &mut Ui, th: &Theme, r: Rect, value: f32, color: Color) {
    let rad = if th.is_neon() { 0.0 } else { r.h / 2.0 };
    ui.cv.fill_rrect(r, rad, th.track);
    let v = value.clamp(0.0, 1.0);
    if v > 0.001 {
        ui.cv.fill_rrect(rect(r.x, r.y, (r.w * v).max(r.h), r.h), rad, th.c(color));
    }
}

/// A ring that fills clockwise from the top (a meter, a timer). `width`: the ring's thickness.
pub fn ring(ui: &mut Ui, th: &Theme, center: Point, radius: f32, width: f32, value: f32, color: impl Into<Paint>) {
    let s = if th.is_neon() { Stroke::new(width) } else { Stroke::round(width) };
    ui.cv.stroke_circle(center, radius, th.track, &Stroke::new(width));
    let v = value.clamp(0.0, 1.0);
    if v > 0.002 {
        ui.cv.arc(center, radius, -90.0, 360.0 * v, color, &s);
    }
}

/// Something is being worked on: an arc turning. Keeps frames coming while drawn.
pub fn spinner(ui: &mut Ui, th: &Theme, center: Point, radius: f32) {
    ui.animate();
    let turn = (ui.st.time * 0.9).fract() as f32 * 360.0;
    ui.cv.arc(center, radius, turn - 90.0, 250.0, Paint::Solid(th.ink.fade(0.8)), &Stroke::round((radius * 0.28).max(1.5)));
}

/// One line of a menu.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MenuItem {
    /// A separate pencil hit target. Selecting it never invokes the row.
    pub edit_pick: Option<usize>,
    pub preview: Option<pixo_ui::Font>,
    pub glyph: String,
    pub text: String,
    pub checked: bool,
    /// Drawn in red (delete, quit).
    pub danger: bool,
    pub disabled: bool,
    /// A line above this item.
    pub divider: bool,
}

impl MenuItem {
    pub fn new(text: &str) -> MenuItem {
        MenuItem { text: text.to_string(), ..MenuItem::default() }
    }
    pub fn glyph(mut self, g: &str) -> MenuItem {
        self.glyph = g.to_string();
        self
    }
    pub fn checked(mut self, on: bool) -> MenuItem {
        self.checked = on;
        self
    }
    pub fn danger(mut self) -> MenuItem {
        self.danger = true;
        self
    }
    pub fn disabled(mut self, off: bool) -> MenuItem {
        self.disabled = off;
        self
    }
    pub fn divider(mut self) -> MenuItem {
        self.divider = true;
        self
    }
}

/// The one menu that can be open. A page opens it with its own id and asks next frame what was picked.
#[derive(Default)]
pub struct Menu {
    owner: Id,
    /// Where it was asked for, in window coordinates.
    anchor: Rect,
    items: Vec<MenuItem>,
    picked: Option<(Id, usize)>,
    opened_at: f64,
    reset_scroll: bool,
    wheel: f32,
}

impl Menu {
    /// Opens the menu under (or above) `anchor`, a box in the caller's coordinates.
    pub fn open(&mut self, ui: &Ui, owner: Id, anchor: Rect, items: Vec<MenuItem>) {
        self.owner = owner;
        self.anchor = ui.to_window(anchor);
        self.items = items;
        self.picked = None;
        self.opened_at = ui.st.time;
        self.reset_scroll = true;
    }

    /// Reserve scrolling for the popup before drawing the page beneath it.
    pub fn capture_wheel(&mut self, ui: &mut Ui) {
        if self.is_open() {
            self.wheel = std::mem::take(&mut ui.input.wheel);
            ui.input.wheel_h = 0.;
        }
    }

    pub fn is_open(&self) -> bool {
        self.owner != 0
    }

    pub fn is_open_for(&self, owner: Id) -> bool {
        self.owner == owner
    }

    pub fn close(&mut self) {
        self.owner = 0;
        self.items.clear();
        self.wheel = 0.;
    }

    /// The item picked from `owner`'s menu, once.
    pub fn picked(&mut self, owner: Id) -> Option<usize> {
        match self.picked {
            Some((o, i)) if o == owner => {
                self.picked = None;
                Some(i)
            }
            _ => None,
        }
    }

    /// Draws the open menu over everything, inside `bounds` (window coordinates). The shell calls this last.
    pub fn draw(&mut self, ui: &mut Ui, th: &Theme, bounds: Rect) {
        if self.owner == 0 {
            return;
        }
        const ROW: f32 = 28.0;
        let st = th.text(12.0).middle().trim();
        let icons = self.items.iter().any(|i| !i.glyph.is_empty() || i.checked);
        let text_w = self.items.iter().map(|i| {
            let text = ui.cv.measure(&i.text, &st.font(i.preview.unwrap_or(st.font)), f32::INFINITY).w;
            text + if i.edit_pick.is_some() { ROW } else { 0. }
        }).fold(0.0, f32::max);
        let preview_margin = if self.items.iter().any(|i| i.preview.is_some()) { 10.0 } else { 0.0 };
        let editable = self.items.iter().any(|i| i.edit_pick.is_some());
        let w = (text_w + preview_margin + if icons { 46.0 } else { 26.0 }).ceil().clamp(120.0, 260.0);
        let dividers = self.items.iter().filter(|i| i.divider).count() as f32;
        let content = self.items.len() as f32 * ROW + dividers * 7.0;
        let h = (content + 8.0).min(bounds.h - 8.0);
        let x = (self.anchor.x).clamp(bounds.x + 4.0, (bounds.right() - w - 4.0).max(bounds.x + 4.0));
        let below = self.anchor.bottom() + 4.0;
        let y = if below + h <= bounds.bottom() - 4.0 { below } else { (self.anchor.y - h - 4.0).max(bounds.y + 4.0) };
        let r = rect(x.round(), y.round(), w, h);
        let age = (ui.st.time - self.opened_at) as f32;
        let t = if ui.st.reduce_motion { 1. } else { Ease::OutCubic.at((age / 0.14).min(1.0)) };
        if t < 1.0 {
            ui.animate();
        }
        let rad = th.radius(12.0).max(10.);
        ui.push_alpha(t);
        if editable {
            ui.push_offset(0., (if y >= below { -5. } else { 5. }) * (1. - t));
        } else {
            ui.push_zoom(0.96 + 0.04 * t, pt(r.x, if y >= below { r.y } else { r.bottom() }));
        }
        ui.cv.glow_rrect(r.offset(0.0, 4.0), rad, Color::BLACK.a(0.5), 9.0);
        ui.cv.fill_rrect(r, rad, th.sheet);
        ui.solid(id("kit.menu"), r);
        let scroll = id("kit.menu.scroll");
        let viewport = r.inset(4.0);
        let overflow = content > viewport.h;
        if overflow {
            if self.reset_scroll {
                ui.st.scroll(scroll).jump(0.0);
                self.reset_scroll = false;
            }
            ui.input.wheel += std::mem::take(&mut self.wheel);
            ui.scroll_begin(scroll, viewport);
        }
        let mut cy = r.y + 4.0;
        let mut pick = None;
        for (i, item) in self.items.iter().enumerate() {
            if item.divider {
                ui.cv.fill_rect(rect(r.x + 10.0, cy + 3.0, r.w - 20.0, 1.0), th.line);
                cy += 7.0;
            }
            let row = rect(viewport.x, cy, viewport.w - if overflow { 8.0 } else { 0.0 }, ROW);
            cy += ROW;
            ui.push_disabled(item.disabled);
            let mut primary = row;
            if let Some(choice) = item.edit_pick {
                primary.w -= ROW;
                let edit = rect(primary.right(), row.y, ROW, ROW);
                let pencil = crate::circle_button_in(ui, th, mix(id("kit.menu.pencil"), i as u64), edit,
                    "\u{E70F}", 12., th.dim.mix(th.ink, 0.42));
                ui.tip(&pencil, edit, pixo_core::loc::tr("Manage profile"));
                if pencil.clicked && !item.disabled { pick = Some(choice); }
                if item.checked {
                    ui.cv.fill_rrect(primary.inset(1.), 6., th.accent.a(0.11));
                }
            }
            let resp = ui.interact(mix(id("kit.menu.row"), i as u64), primary);
            if resp.hovered && !item.disabled {
                ui.cursor(Cursor::Hand);
                crate::faded_surface(ui, primary, th.pills.unwrap_or(th.ink), 0.14, false);
            }
            let color = if item.danger { th.c(crate::theme::sys::RED) } else { th.ink }.fade(if item.disabled { 0.4 } else { 1.0 });
            let mut tx = row.x + 9.0;
            if icons {
                let g = if item.checked { "\u{E73E}" } else { item.glyph.as_str() };
                if !g.is_empty() {
                    ui.cv.text(g, rect(row.x + 5.0, row.y, 20.0, ROW), &TextStyle::icon(12.0, if item.checked { th.accent } else { color.fade(0.8) }));
                }
                tx = row.x + 29.0;
            }
            ui.cv.text(&item.text, rect(tx, row.y, primary.right() - tx - 6.0, ROW), &st.font(item.preview.unwrap_or(st.font)).color(color));
            if resp.clicked && !item.disabled {
                pick = Some(i);
            }
            ui.pop();
        }
        if overflow {
            ui.scroll_end(scroll, viewport, content, &Paint::from(th.dim));
        }
        ui.pop();
        ui.pop();
        let outside = ui.input.pressed.iter().any(|p| *p) && !r.contains(ui.input.mouse) && age > 0.05;
        if let Some(i) = pick {
            self.picked = Some((self.owner, i));
            self.close();
        } else if outside || ui.take_key(pixo_ui::vk::ESCAPE, false, false) {
            self.close();
        }
    }
}

/// The paint a slider or a meter fills with by default: the theme's accent, lighter toward its end.
pub fn accent_fill(th: &Theme) -> Paint {
    if th.quiet || th.is_neon() {
        Paint::Solid(th.accent)
    } else {
        Paint::horizontal(&[stop(0.0, th.accent.shade(0.8)), stop(1.0, th.accent.mix(Color::WHITE, 0.25))])
    }
}

#[test]
fn compact_menus_can_scroll_to_every_model_and_reset_on_reopen() {
    pixo_ui::win::init_com();
    let gfx = pixo_ui::Gfx::new(true).unwrap();
    let surface = gfx.offscreen(440, 268, 1.).unwrap();
    let mut input = pixo_ui::Input::default();
    input.focused = true;
    input.mouse_in = true;
    input.mouse = pt(70., 100.);
    let mut state = pixo_ui::UiState::default();
    state.reduce_motion = true;
    let mut menu = Menu::default();
    let theme = Theme::for_key("mono", 16);
    for frame in 0..3 {
        if frame == 1 { input.wheel = -12.; }
        let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, frame as f64);
        if frame != 1 {
            let items = (0..18).map(|i| MenuItem::new(&format!("Model {i}"))).collect();
            menu.open(&ui, id("models"), rect(4., 235., 95., 28.), items);
        }
        menu.capture_wheel(&mut ui);
        assert_eq!(ui.input.wheel, 0.);
        menu.draw(&mut ui, &theme, rect(0., 0., 440., 268.));
        surface.end(&gfx, ui.end()).unwrap();
        let scroll = state.scroll(id("kit.menu.scroll"));
        assert!(scroll.max() > 0.);
        assert_eq!(scroll.y, if frame == 1 { scroll.max() } else { 0. });
        input.end_frame();
    }
}
