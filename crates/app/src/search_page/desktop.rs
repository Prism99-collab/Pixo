//! The empty Search screen gains a second section while Explorer hides icons.
use super::*;
use std::sync::mpsc::{self, Receiver, TryRecvError};

type Rows = Arc<Vec<(String, String, Action)>>;
#[derive(Default)]
pub(super) struct Desktop {
    pub active: bool,
    pub rows: Rows,
    pending: Option<Receiver<Option<Rows>>>,
    unavailable: bool,
    last_start: usize,
    carry: f32,
    last_wheel: f64,
}

impl Desktop {
    pub(super) fn page_progress(&mut self, ui: &mut Ui, start: usize) -> f32 {
        let anim = id("desktop.enter");
        if self.last_start != start {
            self.last_start = start;
            ui.tween_restart(anim, 0.);
            ui.animate();
        }
        ui.tween(anim, 1., 0.16, pixo_ui::Ease::OutCubic)
    }

    pub fn page_wheel(&mut self, ui: &mut Ui, delta: f32, selected: usize, max: usize) -> usize {
        ui.input.wheel_h = 0.;
        if ui.st.time - self.last_wheel > 0.32 || delta.signum() != self.carry.signum() {
            self.carry = 0.;
        }
        self.last_wheel = ui.st.time;
        self.carry += (delta * 120.).round();
        if self.carry.abs() < 120. {
            return selected;
        }
        self.carry %= 120.;
        let page = (selected / 8)
            .saturating_add_signed(-delta.signum() as isize)
            .min(max / 8);
        if page == selected / 8 {
            return selected;
        }
        ui.animate();
        page * 8
    }

    pub fn refresh(&mut self, wake: Wake) {
        if self.pending.is_some() {
            return;
        }
        self.unavailable = false;
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        let _ = std::thread::Builder::new()
            .name("desktop-items".into())
            .spawn(move || {
                let rows = pixo_search::engine::desktop_items().map(|items| {
                    Arc::new(
                        items
                            .into_iter()
                            .map(|e| (e.name.clone(), String::new(), Action::Open(e)))
                            .collect(),
                    )
                });
                let _ = tx.send(rows);
                wake();
            });
    }
    fn poll(&mut self) {
        if let Some(rx) = &self.pending {
            let result = match rx.try_recv() {
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => None,
                Ok(result) => result,
            };
            self.unavailable = result.is_none();
            self.rows = result.unwrap_or_default();
            self.pending = None;
        }
    }
    pub fn empty(&self) -> &'static str {
        if self.pending.is_some() {
            "Loading desktop…"
        } else if self.unavailable {
            "Desktop unavailable · F5 to retry"
        } else {
            "No desktop items"
        }
    }
}

impl SearchPage {
    pub(super) fn desktop_strip(&mut self, ui: &mut Ui, cx: &mut Cx, body: &mut Rect) {
        self.desktop.poll();
        let th = cx.th;
        let track = rect(body.x, body.y, 205., 24.);
        let next = if self.launcher {
            let key = id("launcher.desktop");
            let active = self.desktop.active;
            let (title, label, icon) = if active {
                ("Desktop", "Quick access", "\u{E80F}")
            } else {
                ("Quick access", "Desktop", "\u{E7F4}")
            };
            launcher::heading(ui, th, *body, title);
            let link = rect(body.right() - 177., body.y, 107., 24.);
            let hit = row_button(ui, th, key, link);
            let tint = shelf::tint(th);
            let hot = ui.fade(id("launcher.swap"), hit.hovered, 0.13);
            let font = th
                .text(11.)
                .semibold()
                .middle()
                .trim()
                .color(tint.mix(th.ink, 0.18 + hot * 0.45));
            let text = pixo_core::loc::tr(label);
            let w = ui.cv.measure(text, &font, 200.).w.ceil().min(80.);
            let x = link.right() - w - 6.;
            ui.cv.text(
                icon,
                rect(x - 20., link.y, 16., link.h),
                &th.icon(12.).color(tint).center().middle(),
            );
            ui.cv.text(text, rect(x, link.y, w + 1., link.h), &font);
            ui.cv.fill_rect(
                rect(link.right() + 2., link.cy() - 6., 1., 12.),
                th.ink.a(0.14),
            );
            ui.tip(&hit, link, &format!("{}  ·  Ctrl+D", text));
            if hit.clicked {
                Some((!active) as usize)
            } else {
                pixo_kit::wheel_selection(
                    ui,
                    key,
                    rect(body.x, body.y, body.w - 69., 24.),
                    2,
                    active as usize,
                )
            }
        } else {
            shelf::sections(ui, th, track, self.desktop.active)
        };
        let hotkey = cx.current && !cx.menu.is_open() && ui.take_key(68, true, false);
        if hotkey || next.is_some_and(|i| i != self.desktop.active as usize) {
            self.desktop.active = !self.desktop.active;
            self.desktop.carry = 0.;
            self.error = false;
            self.selected = 0;
            self.first = 0;
            self.pending_submit = false;
            ui.tween_restart(id("desktop.enter"), 0.);
            ui.set_focus(id("search.query"));
            ui.animate();
        }
        let folder = rect(body.right() - 62., body.y, 27., 24.);
        let open = pixo_kit::circle_button(ui, th, id("desktop.folder"), folder, "\u{E8B7}", 13.);
        ui.tip(&open, folder, &t("Open Desktop folder"));
        if open.clicked && cx.current {
            if launch("shell:Desktop") {
                cx.cmds.push(Cmd::Close)
            } else {
                self.error = true
            }
        }
        let b = rect(body.right() - 28., body.y, 27., 24.);
        let hit = pixo_kit::circle_button(ui, th, id("desktop.reload"), b, "\u{E72C}", 12.);
        ui.tip(&hit, b, &format!("{}  ·  F5", t("Refresh")));
        if cx.current && !cx.menu.is_open() && (hit.clicked || ui.take_key(116, false, false)) {
            if let Some(w) = self.wake.clone() {
                self.desktop.refresh(w);
            }
            self.error = false;
            ui.set_focus(id("search.query"));
            ui.animate();
        }
        let gap = if self.launcher { 30. } else { 24. };
        body.y += gap;
        body.h -= gap;
    }

    pub(super) fn compact_grid(
        &mut self,
        ui: &mut Ui,
        th: &pixo_kit::Theme,
        body: Rect,
        rows: &[(String, String, Action)],
        pick: &mut Option<usize>,
        options: &mut Option<usize>,
    ) {
        let start = self.selected / 8 * 8;
        let progress = self.desktop.page_progress(ui, start);
        let h = body.h * 0.5;
        let tint = shelf::tint(th);
        let slot = self.selected % 8;
        let col = ui
            .selection(id("launcher.tile.x"), (slot % 4) as f32)
            .clamp(0., 3.);
        let row = ui
            .selection(id("launcher.tile.y"), (slot / 4) as f32)
            .clamp(0., 1.);
        let lit = rect(body.x + 100. * col, body.y + h * row, 96., h - 5.);
        ui.cv.fill_rrect(
            lit,
            12.,
            pixo_ui::Paint::vertical(&[
                pixo_ui::stop(0., tint.a(0.19)),
                pixo_ui::stop(1., tint.a(0.065)),
            ]),
        );
        ui.cv.stroke_rrect(lit.inset(0.5), 12., tint.a(0.26), 1.);
        if rows.len() > 8 {
            let count = format!(
                "{}–{} / {}",
                start + 1,
                (start + 8).min(rows.len()),
                rows.len()
            );
            ui.cv.text(
                &count,
                rect(body.x + 144., body.y - 30., 73., 24.),
                &th.text_dim(10.).tabular().middle().right().trim(),
            );
        }
        for (i, (name, _, action)) in rows.iter().enumerate().skip(start).take(8) {
            let j = i - start;
            let b = rect(
                body.x + 100. * (j % 4) as f32,
                body.y + h * (j / 4) as f32,
                96.,
                h - 5.,
            );
            let tile = pixo_ui::mix(
                id("desktop.tile"),
                match action {
                    Action::Open(e) => id(&e.target),
                    _ => id(name),
                },
            );
            let hit = ui.interact(tile, b);
            if hit.hovered {
                ui.cursor(pixo_ui::Cursor::Hand);
            }
            if hit.clicked {
                ui.st.control_cue = Some("Tap");
                *pick = Some(i)
            }
            if hit.right_clicked {
                *options = Some(i)
            }
            let hot = ui.feedback(tile, &hit, 0.68);
            let selected = i == self.selected;
            if hot > 0.01 {
                ui.cv.fill_rrect(b, 12., th.ink.a(0.105 * hot));
            }
            let lift = hot * 3. - (hot - 0.68).max(0.) * 12.;
            let side = 28. + lift;
            let center = pixo_ui::pt(b.cx(), b.cy() - 9. + (1. - progress) * 5. - lift);
            if selected || hot > 0.01 {
                ui.cv.fill_circle(
                    center,
                    21.,
                    pixo_ui::Paint::glow(tint.a(if selected { 0.21 } else { 0.18 * hot })),
                );
            }
            self.draw_icon(ui, th, action, Rect::centered(center, side, side));
            let font = th.text(11.5).middle().center().trim();
            ui.cv.text(
                name,
                rect(b.x + 3., b.bottom() - 23., 90., 19.),
                &if selected { font.semibold() } else { font },
            );
            ui.tip(
                &hit,
                b,
                match action {
                    Action::Open(e) if self.desktop.active => &e.target,
                    _ => name,
                },
            );
        }
    }
}
