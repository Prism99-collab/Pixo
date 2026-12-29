//! Positions in the scroll strip are independent of the stable slot IDs used
//! for shortcuts, colours and window detection. A deletion never rebinds a key.
use crate::layout::Book;
use pixo_ui::{id, rect, vk, Rect, Ui};

pub const VISIBLE: usize = 4;

pub fn region(page: Rect) -> Rect {
    rect(page.x + 18., page.y + 34., page.w - 36., 146.)
}

#[derive(Default)]
pub struct Shelf {
    pub start: usize,
    fraction: f32,
    last_step: f64,
    drag_origin: Option<(f32, f32)>,
    thumb_grab: f32,
    pub dragging: bool,
}

impl Shelf {
    pub fn reveal(&mut self, book: &Book, slot: usize) {
        let saved = book.iter().flatten().count();
        if book[slot].is_some() {
            let pos = book[..slot].iter().flatten().count();
            self.start = self.start.clamp((pos + 1).saturating_sub(VISIBLE), pos);
        }
        self.start = self.start.min(saved.saturating_sub(VISIBLE));
        self.fraction = 0.;
    }

    pub fn move_by(&mut self, delta: isize, max: usize) {
        self.start = self.start.saturating_add_signed(delta).min(max);
        self.fraction = 0.;
    }

    // Keep fractional precision-touchpad motion, including changes of direction.
    // Limit coalesced events so a burst does not skip a whole screen.
    fn wheel(&mut self, delta: f32, now: f64, max: usize) {
        if delta == 0. {
            return;
        }
        if now - self.last_step > 0.25 || delta.signum() != self.fraction.signum() {
            self.fraction = 0.;
        }
        self.last_step = now;
        self.fraction += delta.clamp(-3., 3.);
        let steps = (self.fraction.signum() * (self.fraction.abs() + 0.001).floor()) as isize;
        if steps != 0 {
            self.start = self.start.saturating_add_signed(steps).min(max);
            self.fraction -= steps as f32;
        }
    }

    pub fn scroll(&mut self, ui: &mut Ui, area: Rect, max: usize) {
        if ui.contains_mouse(area) {
            let dx = std::mem::take(&mut ui.input.wheel_h);
            let dy = -ui.wheel_over(area);
            let swipe = ui.input.take_swipe();
            if ui.st.active == 0 {
                if swipe != 0 {
                    self.move_by(swipe as isize, max);
                } else {
                    self.wheel(if dx.abs() > dy.abs() { dx } else { dy }, ui.st.time, max);
                }
            }
        }
        if ui.input.focused {
            if ui.take_key(vk::LEFT, false, false) {
                self.move_by(-1, max);
            }
            if ui.take_key(vk::RIGHT, false, false) {
                self.move_by(1, max);
            }
            if ui.take_key(vk::HOME, false, false) {
                self.move_by(-(max as isize), max);
            }
            if ui.take_key(vk::END, false, false) {
                self.move_by(max as isize, max);
            }
        }
    }

    // Track the card that owns the press, even if it leaves the clip. While
    // dragging follow the pointer directly, then ease to the nearest stop.
    pub fn offset(&mut self, ui: &mut Ui, stride: f32, max: usize, enabled: bool) -> f32 {
        let key = id("desks.slide");
        self.start = self.start.min(max);
        let mut value = ui
            .spring_fine(key, self.start as f32, 0.235, 1.)
            .clamp(0., max as f32);
        if !enabled || ui.st.active == 0 || max == 0 {
            self.drag_origin = None;
            self.dragging = false;
        }
        if let Some((origin, initial)) = self.drag_origin {
            let dx = origin - ui.mouse().x;
            if self.dragging || dx.abs() > 7. {
                self.dragging = true;
                value = (initial + dx / stride).clamp(0., max as f32);
                self.start = value.round() as usize;
                self.fraction = 0.;
                ui.spring_snap(key, value);
                ui.animate();
            }
        }
        value
    }

    pub fn begin_drag(&mut self, ui: &Ui, offset: f32) {
        self.drag_origin = Some((ui.mouse().x, offset));
    }

    pub fn scrub(&mut self, ui: &mut Ui, rail: Rect, max: usize, pos: f32) -> Rect {
        let width = rail.w * VISIBLE as f32 / (max + VISIBLE) as f32;
        let step = (rail.w - width) / max as f32;
        let thumb = rect(rail.x + step * pos, rail.cy() - 1.5, width, 3.);
        let track = ui.drag_interact(id("desks.track"), rail);
        if track.hovered {
            ui.cursor(pixo_ui::Cursor::Hand);
        }
        if track.pressed {
            let x = ui.mouse().x - thumb.x;
            self.thumb_grab = if (0.0..=width).contains(&x) {
                x
            } else {
                width * 0.5
            };
        }
        if track.held || track.clicked {
            let x = ui.mouse().x - rail.x - self.thumb_grab;
            let stop = (x / step).round().clamp(0., max as f32) as usize;
            if self.start != stop {
                self.start = stop;
                self.fraction = 0.;
                ui.animate();
            }
        }
        thumb
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{Layout, MAX_DESKS};

    #[test]
    fn sliding_reaches_twenty_and_clamps_after_delete() {
        let mut shelf = Shelf::default();
        let mut book: Book = std::array::from_fn(|i| {
            Some(Layout {
                profile: Default::default(),
                name: i.to_string(),
                slots: vec![],
            })
        });
        shelf.reveal(&book, 19);
        assert_eq!(shelf.start, MAX_DESKS - VISIBLE);
        book[19] = None;
        shelf.reveal(&book, 19);
        assert_eq!(shelf.start, 15);
        book[1] = None;
        shelf.reveal(&book, 2);
        assert_eq!(shelf.start, 1);
        shelf.reveal(&book, 0);
        assert_eq!(shelf.start, 0);
    }

    #[test]
    fn wheel_and_touchpad_feed_one_axis_and_release_the_track() {
        use pixo_ui::{pt, win, Gfx, Input, UiState, LEFT};
        win::init_com();
        let g = Gfx::new(true).unwrap();
        let surface = g.offscreen(440, 216, 1.).unwrap();
        let mut state = UiState::default();
        let mut input = Input::default();
        let mut shelf = Shelf::default();
        input.mouse_in = true;
        let area = region(rect(0., 0., 440., 216.));
        let rail = rect(18., 165., 404., 14.);
        for (i, (x, y, h, v, expected)) in [
            (190., 90., 0., -1., 1),
            (190., 90., 1., -0.4, 2),
            (190., 20., -1., 0., 2),
            (90., 172., 0., 0., 2),
            (90., 172., 0., 0., 2),
            (418., 172., 0., 0., 16),
            (418., 172., 0., 0., 16),
        ]
        .into_iter()
        .enumerate()
        {
            input.mouse = pt(x, y);
            input.wheel_h = h;
            input.wheel = v;
            input.down[LEFT] = (4..=5).contains(&i);
            input.pressed[LEFT] = i == 4;
            input.released[LEFT] = i == 6;
            state.reduce_motion = true;
            let mut ui = Ui::begin(surface.begin(&g), &mut input, &mut state, i as f64 / 60.);
            shelf.scroll(&mut ui, area, 16);
            let offset = shelf.offset(&mut ui, 103., 16, true);
            assert_eq!(offset, shelf.start as f32);
            shelf.scrub(&mut ui, rail, 16, offset);
            assert_eq!(shelf.start, expected);
            surface.end(&g, ui.end()).unwrap();
            assert_eq!(input.wheel_h, if i == 2 { -1. } else { 0. });
            assert_eq!(input.wheel, 0.);
            input.end_frame();
        }
    }

    #[test]
    fn partial_steps_reverse_and_reset_after_rest() {
        let mut shelf = Shelf::default();
        for i in 0..5 {
            shelf.wheel(0.2, i as f64 * 0.01, 16);
        }
        assert_eq!(shelf.start, 1);
        shelf.wheel(0.75, 0.05, 16);
        shelf.wheel(-1., 0.06, 16);
        assert_eq!(shelf.start, 0);
        shelf.wheel(0.5, 0.07, 16);
        shelf.wheel(0.6, 1., 16);
        assert_eq!(shelf.start, 0);
        for _ in 0..25 {
            shelf.wheel(1., 1.1, 16);
        }
        assert_eq!(shelf.start, 16);
        shelf.wheel(-1., 1.2, 16);
        assert_eq!(shelf.start, 15);
    }
}
