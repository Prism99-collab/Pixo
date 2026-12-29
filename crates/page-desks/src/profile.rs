use crate::state::DesksPage;
use pixo_core::loc::tr;
use pixo_kit::{capsule, field, row_button, Cmd, Cx, Tone};
use pixo_ui::{id, mix, rect, Rect, Ui};
impl DesksPage {
    pub(super) fn profile_editor(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let at = |x, y, w, h| rect(r.x + x, r.y + y, w, h);
        ui.cv.text(
            tr("Workspace profile"),
            at(32., 0., 240., 30.),
            &th.title(15.).middle(),
        );
        let mut done = capsule(
            ui,
            th,
            id("desk.style.done"),
            at(r.w - 72., 1., 72., 29.),
            tr("Done"),
            Tone::Selected,
        )
        .clicked;
        ui.cv.text(
            tr("Card background"),
            at(0., 44., 172., 26.),
            &th.text(12.).medium().middle(),
        );
        let color = field(
            ui,
            th,
            id("desk.rgb"),
            at(r.w - 120., 42., 120., 28.),
            &mut self.color,
            tr("Auto"),
        );
        if color.gained_focus {
            cx.cmds.push(Cmd::WantKeyboard(true));
            cx.cmds.push(Cmd::HoldOpen(true));
        }
        done |= color.submitted;
        for (i, c) in [
            0x3871F0, 0xA74CD6, 0xD24A78, 0xFA8235, 0x169A80, 0x0EA5D8, 0x65708B,
        ]
        .into_iter()
        .enumerate()
        {
            let b = at(i as f32 * 45., 81., 39., 26.);
            let hit = row_button(ui, th, mix(id("desk.tint"), i as u64), b);
            ui.cv.fill_rrect(b, 7., pixo_ui::rgb(c));
            if hit.clicked {
                self.color = format!("#{c:06X}");
                ui.set_focus(0);
            }
            if self.color.eq_ignore_ascii_case(&format!("#{c:06X}")) || hit.hovered {
                ui.cv.stroke_rrect(b.inset(1.), 6., th.ink, 1.5);
            }
        }
        if capsule(
            ui,
            th,
            id("desk.auto"),
            at(r.w - 72., 81., 72., 26.),
            tr("Auto"),
            Tone::Plain,
        )
        .clicked
        {
            self.color.clear();
            ui.set_focus(0);
        }
        let hex = self.color.trim().trim_start_matches('#');
        let valid = self.color.trim().is_empty()
            || hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit());
        if valid {
            self.profile.background = u32::from_str_radix(hex, 16).ok();
        }
        let toggle = capsule(
            ui,
            th,
            id("desk.live"),
            at(0., 121., r.w, 30.),
            tr(if self.profile.live {
                "Live thumbnails on"
            } else {
                "Live thumbnails off"
            }),
            if self.profile.live {
                Tone::Selected
            } else {
                Tone::Plain
            },
        );
        if toggle.clicked {
            self.profile.live = !self.profile.live;
        }
        if self.book[self.selected].is_some()
            && self.book.iter().any(Option::is_none)
            && capsule(
                ui,
                th,
                id("desk.copy.profile"),
                at(0., 166., 120., 30.),
                tr("Make a copy"),
                Tone::Plain,
            )
            .clicked
            && valid
        {
            self.selected = self.book.iter().position(Option::is_none).unwrap();
            self.name = format!("{} copy", self.name.chars().take(27).collect::<String>());
            done = true;
        }
        ui.cv.text(
            tr(if valid {
                "Save to apply. Previews stay in memory."
            } else {
                "Enter a color like #209BCE."
            }),
            at(126., 161., r.w - 126., 45.),
            &th.text_dim(11.).middle().wrap(),
        );
        if done && valid {
            self.style = false;
            ui.set_focus(0);
            cx.cmds.push(Cmd::HoldOpen(false));
            ui.animate();
        }
    }
}
