//! One persistent navigation rail and a single emphasis color for Flow.
use super::*;
use pixo_ui::Color;

pub(super) fn accent(th: &Theme) -> Color {
    th.accent.mix(th.ink, 0.28)
}

pub(super) fn mark(ui: &mut Ui, r: Rect, g: &str, c: Color, size: f32) {
    ui.cv
        .text(g, r, &TextStyle::icon(size, c).center().middle());
}

pub(super) const RAIL_WIDTH: f32 = 95.;

impl FlowPage {
    pub(super) fn rail_view(&mut self, ui: &mut Ui, cx: &mut Cx, x: f32, y: f32) {
        let th = cx.th;
        let tint = accent(th);
        ui.cv
            .fill_rrect(rect(x + 81., y + 2., 1., 182.), 0.5, th.ink.a(0.07));
        for (i, (name, glyph)) in [
            ("Resume", "\u{E9D2}"),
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
            let nested = self.dashboard.live
                || self.dashboard.options
                || self.dashboard.activity
                || self.dashboard.confirming
                || self.filter != 0
                || !self.query.is_empty()
                || self.project.is_some()
                || self.detail.is_some()
                || self.manage.is_some()
                || self.adding.is_some();
            if hit.clicked && (self.tab != i || nested) {
                self.switch(i);
                ui.set_focus(0);
                ui.animate();
                cx.cmds.push(Cmd::WantKeyboard(false));
                cx.cmds.push(Cmd::HoldOpen(false));
            }
            let on = i == self.tab;
            let c = if on { tint } else { th.dim.mix(th.ink, hot) };
            let emphasis = if th.quiet || ui.st.reduce_motion {
                if on {
                    1.
                } else {
                    0.
                }
            } else {
                ui.fade(pixo_ui::mix(key, 3), on, 0.105)
            };
            if on {
                // Selection stays on its destination, even when skipping several tabs.
                let h = 10. + 8. * emphasis;
                ui.cv
                    .fill_rrect(rect(rr.x, rr.cy() - h * 0.5, 2.5, h), 1.25, tint);
                ui.cv
                    .fill_rrect(rr.inset_xy(2., 3.), 8., tint.a(0.11 + 0.06 * emphasis));
            } else if hot > 0. {
                ui.cv
                    .fill_rrect(rr.inset_xy(2., 3.), 8., th.ink.a(hot * 0.07));
            }
            let icon = rect(rr.x + 2., rr.y + 4., 24., 35.);
            let size = 14. + if ui.st.reduce_motion { 0. } else { 1.6 * hot };
            mark(ui, icon, glyph, c, size);
            let unseen = self.unread_heads.len();
            let badge = i == 1 && unseen > 0;
            let text = rect(rr.x + 26., rr.y, if badge { 36. } else { rr.w - 28. }, rr.h);
            let style = if on {
                th.text(11.5).semibold()
            } else {
                th.text(11.).color(th.dim.mix(th.ink, 0.22 + hot * 0.78))
            };
            ui.cv.text(&t(name), text, &style.middle().trim());
            if badge {
                let count = if unseen > 99 { "99+".to_owned() } else { unseen.to_string() };
                let dot = rect(rr.right() - 23., rr.cy() - 8., 21., 16.);
                ui.cv.fill_rrect(dot, 7., th.accent);
                ui.cv.text(&count, dot, &th.number(10.).center().middle().color(th.on_accent).trim());
                ui.tip(&hit, rr, &format!("{} · {unseen} {}", t(name), t("unread in Flow")));
            } else {
                ui.tip(&hit, rr, &t(name));
            }
        }
    }
}
fn mix_id(i: usize) -> pixo_ui::Id {
    id(["flow.nav0", "flow.nav1", "flow.nav2", "flow.nav3"][i])
}
