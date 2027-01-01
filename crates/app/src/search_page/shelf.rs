//! In-notch search. Alt+Space keeps its own header, scopes and tile layout.
use super::*;
use pixo_core::loc::tr;
use pixo_kit::{wheel_selection, Theme};
use pixo_ui::{mix, stop, Color, Cursor, EditStyle, Paint};

pub(super) const COLUMNS: usize = 2;

pub(super) fn tint(th: &Theme) -> Color {
    th.accent
        .mix(th.ink, (0.69 - th.accent.luma()).clamp(0.18, 0.58))
}

pub(super) fn modes(ui: &mut Ui, th: &Theme, r: Rect, tab: usize) -> Option<usize> {
    let key = id("search.mode");
    let tabs = [
        ("\u{E721}", "Search"),
        ("\u{E945}", "Ask AI"),
        ("\u{E70B}", "Notes"),
    ];
    let w = r.w / tabs.len() as f32;
    let pos = ui.selection_with(key, tab as f32 / 2., 0.18).clamp(0., 1.);
    let lit = rect(r.x + pos * 2. * w, r.y, w, r.h);
    let ink = tint(th);
    ui.cv.fill_rrect(r, 9., th.ink.a(0.045));
    ui.cv.fill_rrect(lit.inset(2.), 7., ink.a(0.16));
    pixo_kit::signal_marks(ui, th, lit.inset(2.), 1.);
    ui.cv
        .fill_rrect(rect(lit.cx() - 14., lit.bottom() - 2., 28., 2.), 1., ink);
    let mut picked = None;
    for (i, (glyph, label)) in tabs.iter().enumerate() {
        let cell = rect(r.x + i as f32 * w, r.y, w, r.h);
        let hit = ui.interact(mix(key, i as u64), cell);
        if hit.hovered {
            ui.cursor(Cursor::Hand);
        }
        let hot = ui.feedback(hit.id, &hit, 0.7);
        if hot > 0.01 {
            ui.cv.fill_rrect(cell.inset(2.), 7., th.ink.a(0.08 * hot));
        }
        let active = tab == i;
        let label = tr(label);
        let font = th.text(11.5).semibold().middle().trim();
        let width = ui.cv.measure(label, &font, w).w.ceil().min(w - 30.);
        let x = (cell.cx() - (width + 20.) / 2.).round();
        let color = if active {
            th.ink
        } else {
            th.dim.mix(th.ink, 0.45 + 0.55 * hot)
        };
        ui.cv.text(
            glyph,
            rect(x, r.y, 14., r.h),
            &th.icon(12.)
                .color(if active { ink } else { color })
                .center()
                .middle(),
        );
        ui.cv.text(
            label,
            rect(x + 20., r.y, width + 2., r.h),
            &font.color(color),
        );
        if hit.clicked && !active {
            ui.st.control_cue = Some("Tab");
            picked = Some(i);
            ui.animate();
        }
    }
    picked.or_else(|| wheel_selection(ui, key, r, tabs.len(), tab))
}

pub(super) fn sections(ui: &mut Ui, th: &Theme, r: Rect, desktop: bool) -> Option<usize> {
    let key = id("desktop.section");
    let mut picked = None;
    for (i, label) in ["Quick access", "Desktop"].iter().enumerate() {
        let b = rect(r.x + i as f32 * 103., r.y, 100., r.h);
        let hit = ui.interact(mix(key, i as u64), b);
        if hit.hovered {
            ui.cursor(Cursor::Hand);
        }
        let hot = ui.feedback(hit.id, &hit, 0.7);
        let on = desktop == (i == 1);
        if on || hot > 0.01 {
            ui.cv.fill_rrect(
                b.inset_xy(0., 2.),
                6.,
                th.ink.a(if on { 0.095 } else { hot * 0.075 }),
            );
        }
        if on {
            ui.cv
                .fill_circle(pixo_ui::pt(b.x + 9., b.cy()), 2., tint(th));
        }
        ui.cv.text(
            tr(label),
            rect(b.x + 14., b.y, b.w - 18., b.h),
            &th.text(10.5)
                .semibold()
                .color(if on { th.ink } else { th.dim.mix(th.ink, hot) })
                .center()
                .middle()
                .trim(),
        );
        if hit.clicked && !on {
            picked = Some(i);
            ui.st.control_cue = Some("Tab");
        }
    }
    picked.or_else(|| wheel_selection(ui, key, r, 2, desktop as usize))
}

pub(super) fn quick_heading(ui: &mut Ui, th: &Theme, body: &mut Rect) {
    ui.cv.text(
        tr("Quick access"),
        rect(body.x + 7., body.y, 205., 20.),
        &th.text_dim(11.).semibold().middle().trim(),
    );
    body.y += 20.;
    body.h -= 20.;
}

fn cell(body: Rect, slot: usize) -> Rect {
    let w = (body.w - 12.) / 2.;
    let h = body.h / 4.;
    rect(
        body.x + (slot % COLUMNS) as f32 * (w + 12.),
        body.y + (slot / COLUMNS) as f32 * h,
        w,
        h,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixo_ui::{pt, Gfx, Input, KeyPress, UiState};

    #[test]
    fn shortcuts_follow_two_columns_and_retain_keyboard_focus_when_cleared() {
        pixo_ui::win::init_com();
        let gfx = Gfx::new(true).unwrap();
        let surface = gfx.offscreen(440, 272, 1.).unwrap();
        let theme = Theme::for_key("neon", 16);
        let mut page = SearchPage::default();
        let mut cx = Cx {
            settings: &mut Default::default(),
            th: &theme,
            menu: &mut Default::default(),
            cmds: &mut vec![],
            current: true,
        };
        let mut state = UiState::default();
        let mut input = Input::default();
        page.shown(&mut cx);
        input.focused = true;
        input.mouse_in = true;
        for frame in 0..10 {
            match frame {
                1..=3 => input.keys.push(KeyPress {
                    vk: [0, 40, 39, 38][frame],
                    ctrl: false,
                    shift: false,
                    alt: false,
                    repeat: false,
                }),
                4 => input.text = "studio".into(),
                5 => input.mouse = pt(331., 56.),
                6 => {
                    input.pressed[0] = true;
                    input.down[0] = true;
                }
                7 => {
                    input.released[0] = true;
                    input.down[0] = false;
                }
                8..=9 => input.keys.push(KeyPress {
                    vk: 68,
                    ctrl: true,
                    shift: false,
                    alt: false,
                    repeat: false,
                }),
                _ => {}
            }
            let mut ui = Ui::begin(
                surface.begin(&gfx),
                &mut input,
                &mut state,
                frame as f64 / 60.,
            );
            page.draw(&mut ui, &mut cx, rect(0., 0., 440., 215.));
            surface.end(&gfx, ui.end()).unwrap();
            assert_eq!(page.selected, [0, 2, 3, 1, 0, 0, 0, 0, 0, 0][frame]);
            assert_eq!(
                page.query,
                if (4..=6).contains(&frame) {
                    "studio"
                } else {
                    ""
                }
            );
            assert_eq!(page.desktop.active, frame == 8);
            if frame >= 7 {
                assert_eq!(state.focus, id("search.query"));
            }
            input.end_frame();
        }
    }
}

impl SearchPage {
    pub(super) fn search_bar(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) -> (bool, bool) {
        let th = cx.th;
        let key = id("search.query");
        let ink = tint(th);
        let focus = ui.fade(mix(key, 1), ui.has_focus(key), 0.12);
        ui.cv.fill_rrect(r, 11., th.ink.a(0.065));
        ui.cv.stroke_rrect(
            r.inset(0.5),
            11.,
            th.ink.a(0.12).mix(ink.a(0.55), focus),
            1.,
        );
        let lens = rect(r.x, r.y, 34., r.h);
        ui.cv
            .text("\u{E721}", lens, &th.icon(14.).color(ink).middle().center());
        let click = ui.interact(id("search.focus"), lens);
        let go = rect(r.right() - 71., r.y + 4., 67., r.h - 8.);
        let open = ui.interact(id("search.submit"), go);
        if open.hovered {
            ui.cursor(Cursor::Hand);
        }
        let heat = ui.feedback(open.id, &open, 0.68);
        ui.cv.fill_rrect(go, 8., th.accent.mix(th.ink, heat * 0.12));
        ui.cv.text(
            tr("Open"),
            rect(go.x + 4., go.y, 40., go.h),
            &th.title(11.5).color(th.on_accent).middle().center().trim(),
        );
        ui.cv.text(
            "\u{E751}",
            rect(go.right() - 23., go.y, 17., go.h),
            &th.icon(11.).color(th.on_accent).middle().center(),
        );
        if open.clicked {
            ui.st.control_cue = Some("Tap");
        }
        let clear = rect(go.x - 31., go.y, 28., go.h);
        let show_clear = !self.query.is_empty();
        let end = if show_clear { clear.x } else { go.x - 6. };
        let edit = rect(lens.right(), r.y, end - lens.right(), r.h);
        let mut style =
            EditStyle::new(th.text(13.)).placeholder(tr("Apps, files, settings, the web"));
        style.placeholder_color = th.dim;
        style.selection = ink.a(0.32);
        style.caret = ink;
        let out = ui.edit(key, edit, &mut self.query, &style);
        let mut cleared = false;
        if show_clear {
            let button =
                pixo_kit::circle_button(ui, th, id("search.clear"), clear, "\u{E711}", 10.);
            ui.tip(&button, clear, tr("Clear"));
            if button.clicked {
                self.query.clear();
                *ui.edit_state(key) = Default::default();
                cleared = true;
                ui.animate();
            }
        }
        if click.clicked || cleared || out.gained_focus {
            ui.set_focus(key);
            cx.cmds.push(Cmd::WantKeyboard(true));
            cx.cmds.push(Cmd::HoldOpen(true));
        }
        (
            out.changed || cleared,
            !cleared && (out.submitted || open.clicked),
        )
    }

    pub(super) fn shortcuts(
        &mut self,
        ui: &mut Ui,
        th: &Theme,
        body: Rect,
        rows: &[(String, String, Action)],
        pick: &mut Option<usize>,
        options: &mut Option<usize>,
        split: bool,
    ) {
        let start = self.selected / 8 * 8;
        let progress = self.desktop.page_progress(ui, start);
        let ink = tint(th);
        let header = rect(
            body.x + 210.,
            body.y - 24.,
            if split { 117. } else { 178. },
            24.,
        );
        if split || rows.len() > 8 {
            let label = if rows.len() > 8 || (split && self.desktop.active) {
                format!(
                    "{}–{} / {}",
                    start + 1,
                    (start + 8).min(rows.len()),
                    rows.len()
                )
            } else {
                "Ctrl+D".into()
            };
            ui.cv.text(
                &label,
                header,
                &th.text_dim(10.5).tabular().right().middle().trim(),
            );
        }
        if rows.len() > start + 1 {
            ui.cv.fill_rect(
                rect(body.cx(), body.y + 4., 1., body.h - 8.),
                th.ink.a(0.095),
            );
        }
        for (i, (name, _, action)) in rows.iter().enumerate().skip(start).take(8) {
            let b = cell(body, i - start);
            let target = match action {
                Action::Open(e) => &e.target,
                _ => name,
            };
            let key = mix(id("search.shortcut"), mix(id(target), i as u64));
            let hit = ui.interact(key, b);
            if hit.hovered {
                ui.cursor(Cursor::Hand);
            }
            if hit.clicked {
                *pick = Some(i);
                ui.st.control_cue = Some("Tap");
            }
            if hit.right_clicked {
                *options = Some(i);
            }
            let hot = ui.feedback(key, &hit, 0.66);
            let selected = i == self.selected;
            // Tie the light to the eight visible slots, not to every search result.
            let intensity = ui.fade(mix(id("search.shelf.selected"), (i - start) as u64), selected, 0.12);
            if intensity > 0.01 {
                ui.cv.fill_rrect(
                    b.inset_xy(0., 1.),
                    7.,
                    Paint::horizontal(&[stop(0., ink.a(0.21 * intensity)), stop(1., ink.a(0.075 * intensity))]),
                );
                let half = 6. * intensity;
                ui.cv.fill_rrect(rect(b.x, b.cy() - half, 2., half * 2.), 1., ink.a(intensity));
            }
            if hot > 0.01 {
                ui.cv
                    .fill_rrect(b.inset_xy(0., 1.), 7., th.ink.a(0.11 * hot));
            }
            let b = b.offset(2. * hot, 2. * (1. - progress));
            self.draw_icon(ui, th, action, rect(b.x + 8., b.cy() - 9., 18., 18.));
            let label = rect(b.x + 34., b.y, b.w - if selected { 60. } else { 40. }, b.h);
            let text = th.text(11.5).middle().trim();
            let text = if selected { text.semibold() } else { text };
            ui.cv.text(name, label, &text);
            if selected {
                ui.cv.text(
                    "\u{E751}",
                    rect(b.right() - 22., b.y, 16., b.h),
                    &th.icon(10.).color(ink).middle().center(),
                );
            }
            if hit.hovered
                && (split && self.desktop.active || ui.cv.measure(name, &text, 2048.).w > label.w)
            {
                ui.tip(
                    &hit,
                    b,
                    if split && self.desktop.active {
                        target
                    } else {
                        name
                    },
                );
            }
        }
    }
}
