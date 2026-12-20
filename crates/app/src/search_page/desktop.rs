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
        let key = id("desktop.section");
        let next = tab_segment(
            ui,
            th,
            key,
            track,
            &[&t("Quick access"), &t("Desktop")],
            self.desktop.active as usize,
        );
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
        let count = self.desktop.rows.len();
        let label = if self.desktop.active && count > 0 {
            let first = self.selected.min(count - 1) / 8 * 8;
            format!("{}–{} / {}", first + 1, (first + 8).min(count), count)
        } else {
            "Ctrl+D".to_owned()
        };
        ui.cv.text(
            &label,
            rect(body.x + 212., body.y, 115., 24.),
            &th.text_dim(11.).tabular().right().middle().trim(),
        );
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
        body.y += 28.;
        body.h -= 28.;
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
        let anim = id("desktop.enter");
        if self.desktop.last_start != start {
            self.desktop.last_start = start;
            ui.animate();
            ui.tween_restart(anim, 0.);
        }
        let progress = ui.tween(anim, 1., 0.16, pixo_ui::Ease::OutCubic);
        let h = body.h * 0.5;
        for (i, (name, _, action)) in rows.iter().enumerate().skip(start).take(8) {
            let j = i - start;
            let b = rect(
                body.x + 100. * (j % 4) as f32,
                body.y + h * (j / 4) as f32,
                96.,
                h - 2.,
            );
            let tile = pixo_ui::mix(
                id("desktop.tile"),
                match action {
                    Action::Open(e) => id(&e.target),
                    _ => id(name),
                },
            );
            let hit = row_button(ui, th, tile, b);
            if hit.clicked {
                *pick = Some(i)
            }
            if hit.right_clicked {
                *options = Some(i)
            }
            let hot = ui.fade(pixo_ui::mix(tile, 1), hit.hovered, 0.12);
            if i == self.selected || hot > 0.01 {
                let selected = i == self.selected;
                pixo_kit::faded_surface(ui, b, th.pills.unwrap_or(th.accent), if selected { 0.17 + 0.05 * hot } else { 0.08 * hot }, selected);
            }
            ui.push_offset(0., (1. - progress) * 4. - hot * 1.5);
            let side = if h > 60. { 24. } else { 21. };
            let y = b.cy() - (side + 18.) * 0.5;
            self.draw_icon(ui, th, action, rect(b.cx() - side * 0.5, y, side, side));
            ui.cv.text(
                name,
                rect(b.x + 4., y + side + 1., 88., 18.),
                &th.text(11.).middle().center().trim(),
            );
            ui.pop();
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
