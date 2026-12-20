use super::*;
use pixo_ui::{mix, pt, Cursor};

/// Keep offsets in the original UTF-8 note. DirectWrite's hit rectangles are UTF-16.
pub(super) fn draw(ui: &mut Ui, cx: &mut Cx, area: Rect, store: &Arc<Notes>, note: &mut Note) {
    let th = cx.th;
    let scroll = mix(id("note.reader"), id(&note.id));
    ui.scroll_begin(scroll, area);
    let mut y = area.y;
    let mut toggle = None;
    let mut edit = false;
    let mut start = 0;
    let mut cursor = 0;
    for (index, line) in note.body.split('\n').enumerate() {
        let raw = line.trim_end_matches('\r');
        let key = mix(scroll, index as u64 + 1);
        let (text, done, x) = if let Some((indent, done, words)) = notes::check_line(raw) {
            let left = area.x + (indent.chars().count() as f32 * 5.).min(100.);
            let box_area = rect(left, y, 20., 20.);
            let hit = row_button(ui, th, mix(key, 1), box_area);
            if hit.clicked {
                toggle = Some(index);
            }
            let square = box_area.inset(3.);
            fill_shape(
                ui,
                th,
                square,
                3.,
                if done { th.accent } else { th.ink.a(0.15) },
            );
            if done {
                ui.cv.text(
                    "\u{E73E}",
                    square,
                    &th.icon(10.).color(th.on_accent).middle().center(),
                );
            }
            (words, done, left + 23.)
        } else {
            (raw, false, area.x + 3.)
        };
        let style = th.text(12.).wrap();
        let width = area.right() - x - 7.;
        let Some(layout) = ui.cv.g.layout(text, &style, width, f32::INFINITY) else {
            start += line.len() + 1;
            continue;
        };
        let height = layout.size.h.max(16.) + 5.;
        let origin = pt(x, y + 2.);
        ui.cv
            .draw_layout(&layout, origin, if done { th.dim } else { th.ink });
        let mut on_link = false;
        for link in notes::link_spans(text) {
            let a = text[..link.start].encode_utf16().count();
            let b = text[..link.end].encode_utf16().count();
            for part in layout.range(a, b) {
                let r = part.offset(origin.x, origin.y);
                ui.cv
                    .fill_rect(rect(r.x, r.bottom() - 1., r.w, 1.), th.accent);
                if ui.contains_mouse(r) {
                    on_link = true;
                    let hit = ui.interact(mix(key, link.start as u64 + 10), r);
                    ui.cursor(Cursor::Hand);
                    ui.tip(&hit, r, &link.target);
                    if hit.clicked {
                        crate::search_page::launch(&link.target);
                    }
                }
            }
        }
        if !on_link {
            let region = rect(x, y, width, height);
            let hit = ui.interact(mix(key, 2), region);
            if hit.hovered {
                ui.cursor(Cursor::Text);
            }
            if hit.clicked {
                let pos = layout.hit(pt(ui.mouse().x - origin.x, ui.mouse().y - origin.y));
                let mut units = 0;
                let mut bytes = 0;
                for c in text.chars() {
                    units += c.len_utf16();
                    if units > pos {
                        break;
                    }
                    bytes += c.len_utf8();
                }
                cursor = start + raw.len() - text.len() + bytes;
                edit = true;
            }
        }
        y += height;
        start += line.len() + 1;
    }
    if y < area.bottom()
        && ui
            .interact(mix(scroll, 0), rect(area.x, y, area.w, area.bottom() - y))
            .clicked
    {
        cursor = note.body.len();
        edit = true;
    }
    ui.scroll_end(scroll, area, y - area.y, &Paint::from(th.dim));
    if let Some(line) = toggle {
        if let Some(done) = store.toggle_check(&note.id, line, now_unix()) {
            if let Some(updated) = store.get(&note.id) {
                *note = updated;
            }
            pixo_sound::play(if done { "Done" } else { "Off" });
            ui.animate();
        }
    } else if edit {
        let key = id("note.body");
        let state = ui.edit_state(key);
        state.caret = cursor;
        state.anchor = cursor;
        ui.set_focus(key);
        cx.cmds
            .extend([Cmd::WantKeyboard(true), Cmd::HoldOpen(true)]);
        ui.animate();
    }
}
