use super::*;
use crate::idle::{visible_capacity, slot};
use pixo_ui::Cursor;

pub(super) fn selected(s: &Settings) -> Vec<(&'static str, &'static str)> {
    let mut order = Vec::new();
    for key in s.closed_part_order.iter().chain(&s.closed_parts) {
        if !s.closed_parts.contains(key) {
            continue;
        }
        if let Some(&field) = crate::idle::FIELDS.iter().find(|p| p.0 == key) {
            if !order.contains(&field) {
                order.push(field);
            }
        }
    }
    order
}

#[derive(Default)]
pub(super) struct Preview {
    start: usize,
    next: f64,
    drag: Option<Drag>,
}
struct Drag {
    from: usize,
    press: f32,
    press_y: f32,
    grab: f32,
    edge: i8,
    advance: f64,
    moved: bool,
}

impl Preview {
    pub(super) fn draw(
        &mut self,
        ui: &mut Ui,
        th: &Theme,
        body: Rect,
        s: &mut Settings,
        now: &pixo_core::time::LocalTime,
        live: &crate::view::Live,
        sample: &crate::idle::Data,
        margin: f32,
    ) -> bool {
        let mut order = selected(s);
        let face = s.closed_face();
        let count = visible_capacity(body, face, false).min(order.len());
        if count == 0 || order.len() < 2 {
            *self = Self::default();
            crate::idle::draw(ui, th, body, s, now, live, sample, None, false);
            return false;
        }
        let time = ui.st.time;
        let period = s.idle_rotate_seconds.clamp(3, 30) as f64;
        let mouse = ui.mouse();
        let last = order.len() - count;
        self.start = self.start.min(last);
        let cell = |i| slot(body, face, false, i, count);
        let key = id("idle.preview.move");
        if ui.st.active != key {
            self.drag = None;
        }
        if self.drag.is_some() || ui.contains_mouse(body.inset(-10.)) || self.next == 0. {
            self.next = time + period;
        } else if time >= self.next {
            self.start = if self.start == last {
                0
            } else {
                (self.start + count).min(last)
            };
            self.next = time + period;
        }
        if last > 0 {
            ui.wake_in((self.next - time).max(0.01));
        }
        let over = (0..count).find(|&i| {
            let b = cell(i);
            rect(b.x, b.y, b.w, b.h - margin).contains(mouse)
        });
        let limit = body.inset_xy(-24., -18.);
        // Capture beyond the starting slot so touch cancellation and outside drops
        // can use the toolkit's normal click/release rules.
        let zone = if self.drag.is_some() {
            limit
        } else if let Some(i) = over {
            cell(i)
        } else {
            Rect::default()
        };
        let r = ui.drag_interact(key, zone);
        if r.hovered || r.held {
            ui.cursor(Cursor::Grab);
        }
        if let Some(i) = over {
            if r.pressed {
                self.drag = Some(Drag {
                    from: self.start + i,
                    press: mouse.x,
                    press_y: mouse.y,
                    grab: mouse.x - cell(i).cx(),
                    edge: 0,
                    advance: 0.,
                    moved: false,
                });
            }
            if r.hovered && self.drag.is_none() {
                ui.cv.fill_rrect(cell(i).inset(2.), 6., th.accent.a(0.16));
            }
        }
        let mut positions: Vec<_> = (0..order.len()).collect();
        let mut lifted = None;
        let mut changed = false;
        if let Some(d) = self.drag.as_mut().filter(|d| d.from < order.len()) {
            d.moved |= (mouse.x - d.press).abs().max((mouse.y - d.press_y).abs()) >= 4.;
            if d.moved && limit.contains(mouse) && (r.held || r.clicked) {
                let edge = if mouse.x < body.x + 16. && self.start > 0 {
                    -1
                } else if mouse.x > body.right() - 16. && self.start < last {
                    1
                } else {
                    0
                };
                if edge != d.edge {
                    d.edge = edge;
                    d.advance = time + 0.48;
                }
                if edge != 0 && r.held {
                    if time >= d.advance {
                        self.start = self.start.saturating_add_signed(edge as isize).min(last);
                        d.advance = time + 0.36;
                    }
                    ui.wake_in((d.advance - time).max(0.01));
                }
                let x = mouse.x - d.grab;
                let distance = |i| {
                    let c = cell(i);
                    ((c.cx() - x) / c.w).powi(2) + ((c.cy() - mouse.y) / c.h).powi(2)
                };
                let dest = (0..count).min_by(|&a, &b| distance(a).total_cmp(&distance(b))).unwrap();
                let to = self.start + dest;
                if r.clicked && d.from != to {
                    let item = order.remove(d.from);
                    order.insert(to, item);
                    s.closed_part_order = order.iter().map(|p| p.0.to_owned()).collect();
                    changed = true;
                } else if r.held {
                    positions.remove(d.from);
                    positions.insert(to, d.from);
                    let b = cell(dest);
                    ui.cv.fill_rrect(b.inset(2.), 6., th.accent.a(0.22));
                    lifted = Some((
                        d.from,
                        b.offset(
                            x.clamp(body.x + b.w / 2., body.right() - b.w / 2.) - b.cx(),
                            -3.,
                        ),
                    ));
                }
            }
        }
        if r.released {
            self.drag = None;
            ui.animate();
        }
        let motion = |i: usize| mix(id("idle.preview.spring"), id(order[i].0));
        let mut layout = Vec::with_capacity(count);
        for (i, &index) in positions[self.start..self.start + count].iter().enumerate() {
            if lifted.is_some_and(|(j, _)| j == index) {
                continue;
            }
            let b = cell(i);
            let x = ui.spring_fine(motion(index), b.cx(), 0.19, 0.96);
            let y = ui.spring_fine(mix(motion(index), id("row")), b.cy(), 0.19, 0.96);
            layout.push((index, b.offset(x - b.cx(), y - b.cy())));
        }
        crate::idle::draw_layout(
            ui,
            th,
            body,
            s,
            now,
            live,
            sample,
            None,
            false,
            Some(&layout),
        );
        if let Some((index, b)) = lifted {
            ui.spring_snap(motion(index), b.cx());
            ui.cv.fill_rrect(b.inset(1.), 8., th.top);
            ui.cv.fill_rrect(b.inset(1.), 8., th.accent.a(0.32));
            crate::idle::draw_layout(
                ui,
                th,
                body,
                s,
                now,
                live,
                sample,
                None,
                false,
                Some(&[(index, b)]),
            );
        }
        changed
    }
}
