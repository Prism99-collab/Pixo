//! Lightweight accents shared by the Flow rail, activity rows and empty states.
use super::*;
use pixo_ui::{pt, rgb, Color, Paint, Stroke};

pub(super) fn hue(th: &Theme, tab: usize) -> Color {
    if th.key == "mono" {
        return th.ink;
    }
    rgb([0x63E6CE, 0xFF88BD, 0xFFCA73, 0x92BCFF][tab % 4]).mix(th.ink, 0.10)
}

pub(super) fn mark(ui: &mut Ui, r: Rect, g: &str, c: Color, size: f32) {
    ui.cv.fill_oval(r, Paint::glow(c.a(0.185)));
    ui.cv
        .text(g, r, &TextStyle::icon(size, c).center().middle());
}

pub(super) fn illustration(ui: &mut Ui, th: &Theme, r: Rect, glyph: &str, tab: usize) {
    let c = hue(th, tab);
    let alt = hue(th, tab + 1);
    let center = r.center();
    ui.cv.fill_oval(r, Paint::glow(c.a(0.19)));
    for (x, y, sz) in [
        (-33., -7., 2.),
        (35., 8., 3.),
        (-47., 6., 1.),
        (51., -4., 1.6),
    ] {
        let color = if x < 0. { alt } else { c };
        let p = pt(center.x + x, center.y + y);
        ui.cv.line(
            pt(p.x - sz, p.y),
            pt(p.x + sz, p.y),
            color,
            &Stroke::round(1.2),
        );
        ui.cv.line(
            pt(p.x, p.y - sz),
            pt(p.x, p.y + sz),
            color,
            &Stroke::round(1.2),
        );
    }
    ui.cv
        .arc(center, 20., 185., 115., c.a(0.42), &Stroke::round(1.2));
    ui.cv
        .arc(center, 20., 5., 115., alt.a(0.52), &Stroke::round(1.2));
    mark(ui, r, glyph, c, 22.);
}

impl FlowPage {
    pub(super) fn rail_view(&mut self, ui: &mut Ui, cx: &mut Cx, x: f32, y: f32) {
        let th = cx.th;
        let marker = if ui.st.reduce_motion || th.quiet {
            self.tab as f32
        } else {
            ui.spring_with(id("flow.marker"), self.tab as f32, 0.25, 0.94)
        };
        let tint = hue(th, self.tab);
        let base = rect(x - 6., y + marker * 48., 86., 43.);
        ui.cv.fill_rrect(base, 6., tint.a(0.18));
        ui.cv.stroke_rrect(base, 6., tint.a(0.46), 1.);
        ui.cv
            .fill_rrect(rect(x - 6., base.cy() - 8., 2.5, 16.), 1.25, tint);
        ui.cv
            .fill_rrect(rect(x + 81., y + 2., 1., 182.), 0.5, th.ink.a(0.07));
        for (i, (name, glyph)) in [
            ("Now", "\u{E916}"),
            ("Chats", "\u{E8BD}"),
            ("Projects", "\u{E8B7}"),
            ("Inbox", "\u{E715}"),
        ]
        .into_iter()
        .enumerate()
        {
            let rr = rect(x - 6., y + i as f32 * 48., 86., 43.);
            let key = mix_id(i);
            let hit = ui.interact(key, rr);
            let hot = ui.feedback(pixo_ui::mix(key, 2), &hit, 0.78);
            if hit.hovered {
                ui.cursor(pixo_ui::Cursor::Hand);
            }
            if hit.clicked && self.tab != i {
                self.switch(i);
                ui.set_focus(0);
                ui.animate();
                cx.cmds.push(Cmd::WantKeyboard(false));
                cx.cmds.push(Cmd::HoldOpen(false));
            }
            let on = i == self.tab;
            let c = hue(th, i);
            if !on {
                ui.cv.fill_rrect(rr, 6., c.a(0.064 + hot * 0.09));
                ui.cv.stroke_rrect(rr, 6., c.a(0.16 + hot * 0.12), 1.);
            }
            let icon = rect(rr.x + 2., rr.y + 4., 24., 35.);
            let size = 14. + if ui.st.reduce_motion { 0. } else { 1.6 * hot };
            mark(ui, icon, glyph, c, size);
            let text = rect(rr.x + 27., rr.y, rr.w - 29., rr.h);
            let style = if on {
                th.text(11.5).semibold()
            } else {
                th.text(11.).color(th.dim.mix(th.ink, hot))
            };
            ui.cv.text(&t(name), text, &style.middle().trim());
            ui.tip(&hit, rr, &t(name));
            if i == 1 && !on && self.new_chats > 0 {
                let badge = rect(rr.x + 9., rr.y, 22., 15.);
                ui.cv.fill_rrect(badge, 7.5, c);
                ui.cv.text(
                    &self.new_chats.min(99).to_string(),
                    badge,
                    &th.number(10.).center().middle().color(rgb(0x161125)),
                );
            }
        }
    }
}
fn mix_id(i: usize) -> pixo_ui::Id {
    id(["flow.nav0", "flow.nav1", "flow.nav2", "flow.nav3"][i])
}
