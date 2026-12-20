//! The page bar's "All pages" sheet: every page as a tile (click one to go there), and the same sheet for
//! choosing which icons the bar shows. The shell draws it over the open panel while it is open.

use pixo_core::loc::{t, t_key};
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

fn label(page: usize) -> String {
    t(if page == pages::HOME { "Home" } else { pages::NAMES[page] })
}

#[derive(Default)]
pub struct PagePicker {
    /// Some(edit): open, choosing the bar's icons or not.
    open: Option<bool>,
    slide: bool,
}

impl PagePicker {
    /// Opens the sheet: all pages, or (`edit`) the bar's icons.
    pub fn show(&mut self, edit: bool) {
        self.slide = self.open.is_none();
        self.open = Some(edit);
    }
    pub fn close(&mut self) {
        self.open = None;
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
        let Some(edit) = self.open else { return };
        let th = cx.th;
        if th.is_neon() {
            // Neon's bar shows every page: nothing to pick
            self.open = None;
            return;
        }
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
        let mut next: Option<Option<bool>> = None;
        let mut x = head.right();
        let command = |ui: &mut Ui, x: &mut f32, name: &str, text: &str| -> bool {
            let text = t(text);
            let st = th.text(11.0).center().middle();
            let w = (ui.cv.measure(&text, &st, f32::INFINITY).w + 12.0).ceil();
            *x -= w + 2.0;
            let r = rect(*x, head.cy() - 12.5, w, 25.0);
            *x -= 2.0;
            let resp = tile(ui, id(name), r, false);
            ui.cv.text(&text, r, &st);
            resp.clicked
        };
        if command(ui, &mut x, "picker.done", if edit { "Done" } else { "Close" }) {
            next = Some(None);
        }
        if !edit && command(ui, &mut x, "picker.customize", "Customize bar") {
            next = Some(Some(true));
        }
        // the full row and back again; a page switched off in Settings stays off in both
        let order = pages::order(&cx.settings.page_order);
        let custom = matches!(&cx.settings.pinned_pages, Some(saved) if order.iter().any(|p| *p != pages::HOME && !page_hidden(cx.settings, *p) && !saved.contains(&(*p as i32))));
        if custom && command(ui, &mut x, "picker.all", if cx.settings.show_all_page_icons { "Restore custom" } else { "Show all icons" }) {
            cx.settings.show_all_page_icons = !cx.settings.show_all_page_icons;
            changed(cx);
            next = Some(edit.then_some(true));
        }
        ui.cv.text(&t(if edit { "Page bar" } else { "All pages" }), rect(head.x, head.y, x - head.x - 8.0, head.h), &th.title(14.0).middle().trim());

        // ── the pages
        let grid = rect(body.x, head.bottom(), body.w, body.h - 36.0);
        let pinned = pins(cx.settings);
        let shown: Vec<usize> = order.iter().copied().filter(|p| !page_hidden(cx.settings, *p)).collect();
        let rows = shown.len().div_ceil(3).max(6);
        for (n, p) in shown.iter().copied().enumerate() {
            let r = grid.col(n % 3, 3, 0.0).row(n / 3, rows, 0.0).inset(2.0);
            let is_pinned = p == pages::HOME || pinned.contains(&p);
            let active = if edit { is_pinned } else { p == current };
            let fixed = edit && p == pages::HOME;
            ui.push_disabled(fixed);
            ui.push_alpha(if fixed { 0.7 } else { 1.0 });
            let resp = tile(ui, mix(id("picker.page"), p as u64), r, active);
            let name = label(p);
            ui.tip(&resp, r, &name);
            ui.cv.text(pages::GLYPHS[p], rect(r.x + 7.0, r.y, 15.0, r.h), &TextStyle::icon(12.0, if active { tint } else { th.ink }));
            let mut text = rect(r.x + 27.0, r.y, r.w - 35.0, r.h);
            if edit {
                let glyph = if p == pages::HOME { "\u{E72E}" } else if is_pinned { "\u{E73E}" } else { "\u{E710}" };
                ui.cv.text(glyph, rect(r.right() - 20.0, r.y, 14.0, r.h), &TextStyle::icon(10.0, if is_pinned { tint } else { th.dim }));
                text.w -= 16.0;
            }
            let short = t_key(&format!("Picker.{}", pages::NAMES[p]), &name);
            let st = th.text(11.5).middle();
            let w = ui.cv.measure(&short, &st, f32::INFINITY).w;
            // a long name shrinks a little to its tile rather than being cut
            ui.cv.text(&short, text, &if w > text.w { st.size((11.5 * text.w / w).max(8.0)).trim() } else { st });
            ui.pop();
            ui.pop();
            if resp.clicked {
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
        if ui.take_key(pixo_ui::vk::ESCAPE, false, false) {
            next = Some(None);
        }
        if let Some(to) = next {
            self.open = to;
            ui.animate();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
