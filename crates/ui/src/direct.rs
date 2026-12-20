//! Primary touch and pen contacts. Resolve the topmost widget before dispatching
//! a press so a tap needs no preceding mouse move, even on overlapping controls.
use crate::{Id, Input, Point, LEFT, RIGHT};
use std::collections::VecDeque;

#[derive(Clone, Copy, Debug)]
pub(crate) enum Sample {
    Down(Point, bool),
    Move(Point),
    Up(Point),
    Cancel,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Mode {
    #[default]
    Idle,
    Probe,
    Tap,
    Drag,
    Scroll,
    Swipe,
    Turned,
}

#[derive(Default, Clone, Debug)]
pub struct Direct {
    id: Option<u16>,
    queue: VecDeque<Sample>,
    mode: Mode,
    origin: Point,
    previous: Point,
    button: usize,
    started: f64,
    last_tap: Option<(Id, Point, f64)>,
    double_tap: bool,
    pub(crate) drag_target: Id,
    pub(crate) turn: i32,
    pub(crate) cancelled: bool,
}

impl Direct {
    pub fn busy(&self) -> bool {
        self.mode != Mode::Idle || !self.queue.is_empty()
    }
    pub fn pending(&self) -> bool {
        self.mode == Mode::Probe || !self.queue.is_empty()
    }
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn push(&mut self, id: u16, sample: Sample) {
        match sample {
            Sample::Down(..) if self.id.is_none() => self.id = Some(id),
            Sample::Down(..) => return,
            _ if self.id != Some(id) => return,
            Sample::Cancel | Sample::Up(_) => self.id = None,
            _ => {}
        }
        self.queue.push_back(sample);
    }
}

impl Input {
    /// One turn per contact, independent of the touchpad's inertia timer.
    pub fn take_swipe(&mut self) -> i32 {
        std::mem::take(&mut self.direct.turn)
    }

    pub(crate) fn direct_frame(&mut self, hot: Id, time: f64) {
        let d = &mut self.direct;
        d.turn = 0;
        d.cancelled = false;
        if d.mode == Mode::Probe {
            d.double_tap = d.button == LEFT
                && hot != 0
                && d.last_tap.take().is_some_and(|(target, p, t)| {
                    target == hot
                        && time - t < 0.45
                        && (p.x - d.origin.x).hypot(p.y - d.origin.y) < 12.
                });
            if hot != 0 && hot == d.drag_target && d.button == LEFT {
                d.mode = Mode::Drag;
                self.double_click = d.double_tap;
                self.pressed[LEFT] = true;
                self.down[LEFT] = true;
                return;
            }
            d.mode = Mode::Tap;
        }
        while let Some(sample) = d.queue.pop_front() {
            let p = match sample {
                Sample::Down(p, secondary) => {
                    self.touch = true;
                    self.mouse_in = true;
                    self.mouse = p;
                    d.button = if secondary { RIGHT } else { LEFT };
                    d.started = time;
                    d.origin = p;
                    d.previous = p;
                    d.drag_target = 0;
                    d.mode = Mode::Probe;
                    return;
                }
                Sample::Cancel => {
                    d.cancelled = true;
                    self.released[d.button] = self.down[d.button];
                    self.down[d.button] = false;
                    self.mouse_in = false;
                    d.mode = Mode::Idle;
                    return;
                }
                Sample::Move(p) | Sample::Up(p) => p,
            };
            let dx = p.x - d.origin.x;
            let dy = p.y - d.origin.y;
            if d.mode == Mode::Tap && dx.abs().max(dy.abs()) >= 9. {
                d.mode = if dx.abs() > dy.abs() * 1.25 {
                    Mode::Swipe
                } else {
                    Mode::Scroll
                };
            }
            match d.mode {
                Mode::Drag => {
                    // Deliver the final slider position while the control is held.
                    if matches!(sample, Sample::Up(_)) && self.mouse != p {
                        self.mouse = p;
                        d.queue.push_front(sample);
                        return;
                    }
                    self.mouse = p;
                }
                Mode::Swipe if dx.abs() >= 44. => {
                    d.turn = if dx < 0. { 1 } else { -1 };
                    d.mode = Mode::Turned;
                }
                Mode::Scroll => self.wheel += (p.y - d.previous.y) / 42.,
                _ => {}
            }
            if d.mode != Mode::Tap {
                d.previous = p;
            }
            if matches!(sample, Sample::Up(_)) {
                if d.mode == Mode::Tap && time - d.started >= 0.55 {
                    d.button = RIGHT;
                }
                if d.button == LEFT
                    && matches!(d.mode, Mode::Tap | Mode::Drag)
                    && !d.double_tap
                    && time - d.started < 0.45
                    && dx.abs().max(dy.abs()) < 9.
                {
                    d.last_tap = Some((hot, d.origin, time));
                }
                if d.mode == Mode::Tap {
                    self.double_click = d.double_tap && d.button == LEFT;
                    self.pressed[d.button] = true;
                }
                self.released[d.button] = matches!(d.mode, Mode::Drag | Mode::Tap);
                self.down[d.button] = false;
                d.mode = Mode::Idle;
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Sample::*, *};
    use crate::{pt, rect, win, Gfx, Ui, UiState};

    #[test]
    fn windows_pointer_packets_ignore_second_finger_and_cancel_cleanly() {
        use windows::Win32::{
            Foundation::{HWND, LPARAM, WPARAM},
            UI::WindowsAndMessaging::*,
        };
        let mut input = Input::default();
        let primary = WPARAM(((POINTER_MESSAGE_FLAG_PRIMARY as usize) << 16) | 4);
        let xy = LPARAM((75 << 16) | 120);
        let h = HWND::default();
        assert!(win::feed(&mut input, h, WM_POINTERDOWN, primary, xy));
        assert!(!win::feed(&mut input, h, WM_POINTERDOWN, WPARAM(5), xy));
        assert!(win::feed(
            &mut input,
            h,
            WM_POINTERCAPTURECHANGED,
            primary,
            LPARAM(0)
        ));
        input.direct_frame(0, 0.);
        input.direct_frame(1, 0.01);
        assert!(!input.direct.busy());
        assert!(!input.has_events());
        assert!(win::feed(
            &mut input,
            h,
            WM_MOUSEHWHEEL,
            WPARAM(45 << 16),
            xy
        ));
        assert!(input.mouse_in && !input.touch);
        assert_eq!(input.wheel_h, 0.375);
    }

    #[test]
    fn fast_first_tap_hits_only_the_top_control() {
        win::init_com();
        let g = Gfx::new(true).unwrap();
        let off = g.offscreen(180, 80, 1.).unwrap();
        let mut input = Input::default();
        let mut state = UiState::default();
        input.direct.push(1, Down(pt(20., 30.), false));
        input.direct.push(1, Up(pt(23., 30.)));
        for i in 0..3 {
            let mut ui = Ui::begin(off.begin(&g), &mut input, &mut state, i as f64 * 0.016);
            let area = rect(0., 0., 100., 55.);
            assert!(!ui.interact(7, area).clicked);
            assert_eq!(ui.interact(8, area).clicked, i == 1);
            off.end(&g, ui.end()).unwrap();
            if i == 0 {
                assert!(state.animating);
            }
            input.end_frame();
        }
        assert!(!input.direct.busy());
    }

    #[test]
    fn direct_tap_focuses_editor_and_accepts_unicode() {
        use crate::{white, EditStyle, TextStyle};
        win::init_com();
        let g = Gfx::new(true).unwrap();
        let off = g.offscreen(200, 80, 1.).unwrap();
        let mut input = Input::default();
        let mut state = UiState::default();
        let style = EditStyle::new(TextStyle::new(14., white(1.)));
        let mut text = String::new();
        input.direct.push(1, Down(pt(20., 30.), false));
        input.direct.push(1, Up(pt(20., 30.)));
        for i in 0..4 {
            if i == 3 {
                input.focused = true;
                input.text.push_str("Pixo مرحبا 🎧");
            }
            let mut ui = Ui::begin(off.begin(&g), &mut input, &mut state, i as f64 * 0.016);
            ui.edit(12, rect(0., 0., 180., 55.), &mut text, &style);
            off.end(&g, ui.end()).unwrap();
            if i == 1 {
                assert_eq!(state.engaged_editor, 12);
            }
            input.end_frame();
        }
        assert_eq!(state.focus, 12);
        assert_eq!(text, "Pixo مرحبا 🎧");
    }

    #[test]
    fn swipe_once_per_finger_without_click_or_vertical_leak() {
        let mut input = Input::default();
        for (id, sign) in [(1, 1), (2, -1)] {
            input.direct.push(id, Down(pt(140., 60.), false));
            input
                .direct
                .push(id, Move(pt(140. - 55. * sign as f32, 63.)));
            input.direct_frame(0, 0.);
            input.direct_frame(7, 0.);
            assert_eq!(input.take_swipe(), sign);
            input
                .direct
                .push(id, Up(pt(140. - 120. * sign as f32, 80.)));
            input.direct_frame(7, 0.);
            assert_eq!(input.take_swipe(), 0);
            assert!(!input.has_events());
        }
    }

    #[test]
    fn vertical_scroll_stays_local_and_cannot_tap() {
        let mut input = Input::default();
        input.direct.push(5, Down(pt(20., 80.), false));
        input.direct.push(5, Move(pt(21., 38.)));
        input.direct.push(5, Up(pt(80., 17.)));
        input.direct_frame(0, 0.);
        input.direct_frame(8, 0.);
        assert_eq!(input.take_swipe(), 0);
        assert_eq!(input.wheel, -1.5);
        assert!(!input.pressed[LEFT]);
    }

    #[test]
    fn slider_keeps_drag_and_last_position_until_release() {
        let mut input = Input::default();
        input.direct.push(1, Down(pt(10., 12.), false));
        input.direct.push(1, Up(pt(115., 14.)));
        input.direct_frame(0, 0.);
        input.direct.drag_target = 8;
        input.direct_frame(8, 0.);
        assert!(input.down[LEFT] && input.pressed[LEFT]);
        input.end_frame();
        input.direct_frame(8, 0.);
        assert!(input.down[LEFT]);
        assert_eq!(input.mouse.x, 115.);
        assert_eq!(input.take_swipe(), 0);
        input.end_frame();
        input.direct_frame(8, 0.);
        assert!(!input.down[LEFT] && input.released[LEFT]);
    }

    #[test]
    fn long_press_and_double_tap_follow_the_target() {
        let mut input = Input::default();
        let p = pt(18., 42.);
        for (start, end, double, right) in [
            (1., 1.1, false, false),
            (1.2, 1.3, true, false),
            (3., 3.7, false, true),
        ] {
            input.direct.push(1, Down(p, false));
            input.direct_frame(0, start);
            input.direct.push(1, Up(p));
            input.direct_frame(7, end);
            assert_eq!(input.double_click, double);
            assert_eq!(input.released[RIGHT], right);
            assert_eq!(input.released[LEFT], !right);
            input.end_frame();
        }
    }

    #[test]
    fn pen_secondary_click_and_cancelled_contact() {
        let mut input = Input::default();
        let p = pt(10., 15.);
        input.direct.push(1, Down(p, true));
        input.direct.push(1, Up(p));
        input.direct_frame(0, 0.);
        input.direct_frame(3, 0.);
        assert!(input.pressed[RIGHT] && input.released[RIGHT]);
        input.end_frame();
        input.direct.push(2, Down(p, false));
        input.direct.push(2, Cancel);
        input.direct_frame(3, 0.);
        input.direct_frame(3, 0.);
        assert!(!input.has_events() && !input.direct.busy());
    }
}
