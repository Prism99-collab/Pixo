//! The page bar's "All pages" sheet: every page as a tile (click one to go there), and the same sheet for
//! choosing which icons the bar shows. The shell draws it over the open panel while it is open.

use pixo_core::loc::{tr, tr_key};
use pixo_core::settings::Settings;
use pixo_kit::{pages, Cmd, Cx};
use pixo_ui::{id, mix, rect, white, Color, Cursor, Ease, Rect, TextStyle, Ui};

use crate::changed;

/// Switched off in the settings window (Home and Settings can't be).
pub fn page_hidden(s: &Settings, page: usize) -> bool {
    page != pages::HOME && page != pages::SETTINGS && s.hidden_pages.contains(&(page as i32))
}

fn pins(s: &Settings) -> Vec<usize> {
    match &s.pinned_pages {
        Some(p) if !s.show_all_page_icons => p.iter().map(|p| *p as usize).filter(|p| *p > 0 && *p < pages::COUNT).collect(),
        _ => pages::order(&s.page_order),
    }
}

/// The pages whose icons the bar shows, in order (`all`: Neon's bar shows every page).
pub fn bar_pages(s: &Settings, all: bool) -> Vec<usize> {
    let pinned = pins(s);
    pages::order(&s.page_order).into_iter().filter(|p| !page_hidden(s, *p) && (all || *p == pages::HOME || pinned.contains(p))).collect()
}

/// A page's icon put on the bar or taken off it (Home stays).
pub fn change_pin(s: &mut Settings, page: usize) {
    if page == pages::HOME || page_hidden(s, page) {
        return;
    }
    let mut pinned = pins(s);
    match pinned.iter().position(|p| *p == page) {
        Some(at) => {
            pinned.remove(at);
        }
        None => pinned.push(page),
    }
    s.pinned_pages = Some(pages::order(&s.page_order).into_iter().filter(|p| pinned.contains(p)).map(|p| p as i32).collect());
    s.show_all_page_icons = false;
}

fn label(page: usize) -> &'static str {
    tr(if page == pages::HOME { "Home" } else { pages::NAMES[page] })
}

// Reorder only visible slots. Hidden pages keep their positions, and pins
// remain attached to the page IDs rather than the positions they occupied.
fn move_page(s: &mut Settings, from: usize, to: usize) -> bool {
    if from == to || from == pages::HOME || to == pages::HOME {
        return false;
    }
    let mut order = pages::order(&s.page_order);
    let mut shown = bar_pages(s, true);
    let at = |page| shown.iter().position(|&p| p == page);
    let (Some(src), Some(dst)) = (at(from), at(to)) else { return false };
    shown.remove(src);
    shown.insert(dst, from);
    for (slot, page) in order.iter_mut().filter(|p| !page_hidden(s, **p)).zip(shown) {
        *slot = page;
    }
    s.page_order = order.into_iter().map(|p| p as i32).collect();
    true
}

#[derive(Clone, Copy, PartialEq)]
enum Sheet {
    Pages,
    Pins,
    Reorder,
}

#[derive(Default)]
pub struct PagePicker {
    open: Option<Sheet>,
    slide: bool,
    selected: Option<usize>,
    dragging: Option<usize>,
}

impl PagePicker {
    pub fn show(&mut self, edit: bool) {
        self.slide = self.open.is_none();
        self.switch(Some(if edit { Sheet::Pins } else { Sheet::Pages }));
    }

    fn switch(&mut self, sheet: Option<Sheet>) {
        self.open = sheet;
        self.selected = None;
        self.dragging = None;
    }

    pub fn close(&mut self) {
        self.switch(None);
    }
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }
    /// The bar's "more" button: a click opens or closes it.
    pub fn toggle(&mut self) {
        match self.open {
            Some(_) => self.close(),
            None => self.show(false),
        }
    }

    /// Draws the sheet over the open panel (`panel`: 440 × 272). `current`: the page in view.
    /// It pushes `GoPage` when a page is picked, and `SettingsChanged` when the bar's icons change.
    pub fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, panel: Rect, current: usize) {
        let Some(sheet) = self.open else { return };
        let th = cx.th;
        let edit = sheet == Sheet::Pins;
        let reorder = sheet == Sheet::Reorder;
        if std::mem::take(&mut self.slide) {
            ui.tween_restart(id("picker.in"), 7.0);
        }
        let dy = ui.tween(id("picker.in"), 0.0, 0.17, Ease::OutCubic);
        ui.push_clip(panel);
        ui.push_offset(0.0, dy);
        ui.cv.fill_rect(panel, th.sheet.a(1.0));
        ui.solid(id("picker.sheet"), panel);
        let tint = th.accent.mix(Color::WHITE, 0.25);
        let body = panel.margin(22.0, 4.0, 22.0, 4.0);
        let head = rect(body.x, body.y, body.w, 36.0);

        let tile = |ui: &mut Ui, wid, r: Rect, selected: bool| {
            let resp = ui.interact(wid, r);
            if resp.hovered {
                ui.cursor(Cursor::Hand);
            }
            let rad = th.radius(8.0);
            ui.cv.fill_rrect(r, rad, if resp.hovered { tint.a(0.27) } else if selected { tint.a(0.22) } else { white(0.047) });
            if selected {
                ui.cv.stroke_rrect(r, rad, tint.a(0.44), 1.0);
            }
            resp
        };

        // ── the commands, from the right
        let mut next: Option<Option<Sheet>> = None;
        let mut x = head.right();
        let command = |ui: &mut Ui, x: &mut f32, name: &str, text: &str| -> bool {
            let text = tr(text);
            let st = th.text(11.0).center().middle();
            let w = (ui.cv.measure(text, &st, f32::INFINITY).w + 12.0).ceil();
            *x -= w + 2.0;
            let r = rect(*x, head.cy() - 12.5, w, 25.0);
            *x -= 2.0;
            let resp = tile(ui, id(name), r, false);
            ui.cv.text(text, r, &st);
            resp.clicked
        };
        if command(ui, &mut x, "picker.done", if edit || reorder { "Done" } else { "Close" }) {
            next = Some(None);
        }
        if sheet == Sheet::Pages && !th.is_neon() && command(ui, &mut x, "picker.customize", "Customize bar") {
            next = Some(Some(Sheet::Pins));
        }
        if !reorder && command(ui, &mut x, "picker.reorder", "Reorder") {
            next = Some(Some(Sheet::Reorder));
        }
        let order = pages::order(&cx.settings.page_order);
        let custom = matches!(&cx.settings.pinned_pages, Some(saved) if order.iter().any(|p| *p != pages::HOME && !page_hidden(cx.settings, *p) && !saved.contains(&(*p as i32))));
        if edit && custom && command(ui, &mut x, "picker.all", if cx.settings.show_all_page_icons { "Restore custom" } else { "Show all icons" }) {
            cx.settings.show_all_page_icons = !cx.settings.show_all_page_icons;
            changed(cx);
        }
        let title = if reorder {
            if self.selected.is_some() { "Tap a new position" } else { "Drag a page or tap two tiles" }
        } else if edit { "Page bar" } else { "All pages" };
        ui.cv.text(tr(title), rect(head.x, head.y, x - head.x - 6., head.h), &th.title(if reorder { 12. } else { 14. }).middle().trim());

        // ── the pages
        let grid = rect(body.x, head.bottom(), body.w, body.h - 36.0);
        let mut shown = order;
        shown.retain(|p| !page_hidden(cx.settings, *p));
        let rows = shown.len().div_ceil(3).max(6);
        let cell = |n: usize| grid.col(n % 3, 3, 0.).row(n / 3, rows, 0.).inset(2.);
        let target = if reorder && ui.input.mouse_in {
            (1..shown.len()).find(|&n| ui.contains_mouse(cell(n))).map(|n| shown[n])
        } else {
            None
        };
        let mut movement = None;
        for (n, p) in shown.iter().copied().enumerate() {
            let mut r = cell(n);
            if reorder {
                r.x = ui.tween(mix(id("picker.x"), p as u64), r.x - grid.x, 0.14, Ease::OutCubic) + grid.x;
                r.y = ui.tween(mix(id("picker.y"), p as u64), r.y - grid.y, 0.14, Ease::OutCubic) + grid.y;
            }
            let is_pinned = p == pages::HOME || cx.settings.show_all_page_icons
                || cx.settings.pinned_pages.as_ref().is_none_or(|ids| ids.contains(&(p as i32)));
            let active = match sheet {
                Sheet::Pages => p == current,
                Sheet::Pins => is_pinned,
                Sheet::Reorder => self.dragging.or(self.selected) == Some(p),
            };
            let fixed = (edit || reorder) && p == pages::HOME;
            ui.push_disabled(fixed);
            ui.push_alpha(if fixed { 0.7 } else { 1.0 });
            let resp = tile(ui, mix(id("picker.page"), p as u64), r, active);
            if reorder && !fixed {
                ui.claim_drag(&resp);
                if resp.hovered || resp.held {
                    ui.cursor(if resp.held { Cursor::SizeAll } else { Cursor::Grab });
                }
                if resp.held && resp.drag_total.x.hypot(resp.drag_total.y) >= 5. {
                    self.dragging = Some(p);
                    self.selected = None;
                }
                if self.dragging.is_some() && target == Some(p) && self.dragging != Some(p) {
                    ui.cv.fill_rrect(r, th.radius(8.), tint.a(0.18));
                    ui.cv.stroke_rrect(r, th.radius(8.), tint, 1.5);
                }
                // A fast mouse drag can cross a tile between two frames.
                if resp.released && (self.dragging == Some(p)
                    || (!resp.clicked && target.is_some_and(|to| to != p))) {
                    self.selected = None;
                    self.dragging = None;
                    movement = target.map(|to| (p, to));
                    ui.animate();
                } else if resp.clicked {
                    if let Some(from) = self.selected.take() {
                        movement = Some((from, p));
                    } else {
                        self.selected = Some(p);
                    }
                    ui.animate();
                }
            }
            let name = label(p);
            if !reorder { ui.tip(&resp, r, name); }
            ui.cv.text(pages::GLYPHS[p], rect(r.x + 7.0, r.y, 15.0, r.h), &TextStyle::icon(12.0, if active { tint } else { th.ink }));
            let mut text = rect(r.x + 27.0, r.y, r.w - 35.0, r.h);
            if reorder && !fixed {
                let slot = rect(r.right() - 22., r.y, 18., r.h);
                ui.cv.text(&(n + 1).to_string(), slot, &th.number(10.).color(if active { tint } else { th.dim }).middle().center());
                text.w -= 16.;
            } else if edit || fixed {
                let glyph = if p == pages::HOME { "\u{E72E}" } else if is_pinned { "\u{E73E}" } else { "\u{E710}" };
                ui.cv.text(glyph, rect(r.right() - 20.0, r.y, 14.0, r.h), &TextStyle::icon(10.0, if is_pinned { tint } else { th.dim }));
                text.w -= 16.0;
            }
            // Only these two pages have dedicated short translations.
            let short = match p {
                pages::CLIPBOARD => tr_key("Picker.Clipboard & Files", pages::NAMES[p]),
                pages::AI_USAGE => tr_key("Picker.AI usage", pages::NAMES[p]),
                _ => name,
            };
            let st = th.text(11.5).middle();
            let w = ui.cv.measure(short, &st, f32::INFINITY).w;
            // a long name shrinks a little to its tile rather than being cut
            ui.cv.text(short, text, &if w > text.w { st.size((11.5 * text.w / w).max(8.0)).trim() } else { st });
            ui.pop();
            ui.pop();
            if resp.clicked && !reorder {
                if edit {
                    change_pin(cx.settings, p);
                    changed(cx);
                    pixo_sound::play("Pin");
                } else {
                    cx.cmds.push(Cmd::GoPage(p));
                    next = Some(None);
                }
            }
        }
        ui.pop();
        ui.pop();
        if !ui.input.down[pixo_ui::LEFT] {
            self.dragging = None;
        }
        if let Some((from, to)) = movement {
            if move_page(cx.settings, from, to) {
                changed(cx);
                ui.animate();
                pixo_sound::play("Tap");
            }
        }
        if ui.take_key(pixo_ui::vk::ESCAPE, false, false) {
            next = Some(None);
        }
        if let Some(to) = next {
            self.switch(to);
            ui.animate();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_visible_pages_preserves_hidden_slots_and_pin_membership() {
        let mut s = Settings::default();
        s.hidden_pages = vec![pages::FLOW as i32];
        s.pinned_pages = Some(vec![pages::MUSIC as i32, pages::SEARCH as i32]);
        s.show_all_page_icons = false;
        let pins = s.pinned_pages.clone();
        assert!(!move_page(&mut s, pages::HOME, pages::SEARCH));
        assert!(!move_page(&mut s, pages::SEARCH, pages::HOME));
        assert!(!move_page(&mut s, pages::FLOW, pages::MUSIC));
        assert!(!move_page(&mut s, pages::MUSIC, pages::FLOW));
        assert!(!move_page(&mut s, pages::MUSIC, pages::MUSIC));
        assert!(move_page(&mut s, pages::SEARCH, pages::MUSIC));
        let slot = pages::DEFAULT_ORDER.iter().position(|&p| p == pages::FLOW).unwrap();
        assert_eq!(s.page_order[slot], pages::FLOW as i32);
        assert_eq!(bar_pages(&s, false), [pages::HOME, pages::SEARCH, pages::MUSIC]);
        assert_eq!(s.pinned_pages, pins);
        assert!(move_page(&mut s, pages::SEARCH, pages::SETTINGS));
        assert_eq!(bar_pages(&s, true).last(), Some(&pages::SEARCH));
        assert_eq!(bar_pages(&s, false), [pages::HOME, pages::MUSIC, pages::SEARCH]);
        let mut saved = s.page_order.clone();
        saved.sort_unstable();
        assert_eq!(saved, (0..pages::COUNT as i32).collect::<Vec<_>>());
    }

    #[test]
    fn neon_sheet_handles_clicks_drags_and_cancelled_moves() {
        use pixo_ui::{pt, Gfx, Input, UiState, LEFT};
        pixo_ui::win::init_com();
        let gfx = Gfx::new(true).unwrap();
        let surface = gfx.offscreen(440, 272, 1.).unwrap();
        let mut state = UiState::default();
        state.reduce_motion = true;
        let mut input = Input::default();
        input.mouse_in = true;
        let mut sheet = PagePicker::default();
        sheet.show(false);
        let mut settings = Settings::default();
        settings.hidden_pages.clear();
        let mut commands = Vec::new();
        let theme = pixo_kit::Theme::for_key("neon", 14);
        let mut time = 0.;
        let mut frame = |x: f32, y: f32, down: bool| {
            time += 0.025;
            input.mouse = pt(x, y);
            input.pressed[LEFT] = down && !input.down[LEFT];
            input.released[LEFT] = !down && input.down[LEFT];
            input.down[LEFT] = down;
            let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, time);
            let mut cx = Cx {
                th: &theme, settings: &mut settings, cmds: &mut commands,
                menu: &mut Default::default(), current: true,
            };
            sheet.draw(&mut ui, &mut cx, rect(0., 0., 440., 272.), pages::HOME);
            surface.end(&gfx, ui.end()).unwrap();
            input.end_frame();
        };
        // Open Reorder. Tap Music, then Audio. Try to drop Audio onto Home.
        for (x, y) in [(345., 22.), (220., 56.), (350., 56.)] {
            for down in [false, true, false] { frame(x, y, down); }
        }
        for end in [88., -20.] {
            frame(220., 56., false);
            frame(220., 56., true);
            frame(end, 56., true);
            frame(end, 56., false);
        }
        // Drag Music one row down, then leave the sheet.
        frame(350., 56., false);
        frame(350., 56., true);
        frame(88., 90., true);
        frame(88., 90., false);
        for down in [false, true, false] { frame(398., 22., down); }
        assert!(!sheet.is_open());
        assert_eq!(commands, [Cmd::SettingsChanged]);
        assert_eq!(&bar_pages(&settings, true)[..4],
            &[pages::HOME, pages::AUDIO, pages::FLOW, pages::MUSIC]);
    }

    #[test]
    fn the_bar_shows_what_is_pinned_and_not_switched_off() {
        let mut s = Settings::default();
        s.pinned_pages = None;
        s.hidden_pages = vec![pages::WEATHER as i32, pages::SETTINGS as i32];
        let all = bar_pages(&s, false);
        assert_eq!(all.len(), pages::COUNT - 1, "Settings can't be switched off");
        assert!(!all.contains(&pages::WEATHER));

        change_pin(&mut s, pages::MUSIC); // from "everything": Music comes off
        assert!(!bar_pages(&s, false).contains(&pages::MUSIC));
        assert!(bar_pages(&s, true).contains(&pages::MUSIC), "Neon's bar shows every page");
        assert_eq!(bar_pages(&s, false)[0], pages::HOME);
        change_pin(&mut s, pages::MUSIC);
        assert!(bar_pages(&s, false).contains(&pages::MUSIC));

        // the saved choice survives "show all icons"
        s.pinned_pages = Some(vec![pages::TOOLS as i32]);
        assert_eq!(bar_pages(&s, false), vec![pages::HOME, pages::TOOLS]);
        s.show_all_page_icons = true;
        assert_eq!(bar_pages(&s, false).len(), pages::COUNT - 1);
        assert_eq!(s.pinned_pages, Some(vec![pages::TOOLS as i32]));

        // Home stays, a page switched off isn't pinned
        let before = s.clone();
        change_pin(&mut s, pages::HOME);
        change_pin(&mut s, pages::WEATHER);
        assert_eq!(s, before);
    }
}
