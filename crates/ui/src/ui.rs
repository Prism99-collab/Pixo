//! The immediate-mode layer: each frame the app says what's on screen, and this keeps what must outlive
//! a frame (what's hovered, pressed, focused, scrolled, in motion).
//!
//! A frame runs only when asked for: on input, when a service's data changed, or while something moves
//! (`UiState::animating`). When every spring has settled no more frames are requested.

use std::collections::HashMap;

use crate::anim::{Ease, Spring, SpringStyle, Tween};
use crate::cache::Key;
use crate::canvas::Canvas;
use crate::color::Paint;
use crate::geom::{pt, rect, Point, Rect};

pub type Id = u64;

/// A widget's identity from a name.
pub fn id(name: &str) -> Id {
    Key::new().str(name).0
}

/// A child identity: `mix(id("row"), i)`.
pub fn mix(base: Id, n: u64) -> Id {
    Key(base ^ 0x9e3779b97f4a7c15).u64(n).0
}

pub const LEFT: usize = 0;
pub const RIGHT: usize = 1;
pub const MIDDLE: usize = 2;

/// Virtual-key codes the widgets use.
pub mod vk {
    pub const BACK: u16 = 0x08;
    pub const TAB: u16 = 0x09;
    pub const ENTER: u16 = 0x0D;
    pub const ESCAPE: u16 = 0x1B;
    pub const SPACE: u16 = 0x20;
    pub const PAGE_UP: u16 = 0x21;
    pub const PAGE_DOWN: u16 = 0x22;
    pub const END: u16 = 0x23;
    pub const HOME: u16 = 0x24;
    pub const LEFT: u16 = 0x25;
    pub const UP: u16 = 0x26;
    pub const RIGHT: u16 = 0x27;
    pub const DOWN: u16 = 0x28;
    pub const DELETE: u16 = 0x2E;
    pub const A: u16 = 0x41;
    pub const C: u16 = 0x43;
    pub const F: u16 = 0x46;
    pub const K: u16 = 0x4B;
    pub const L: u16 = 0x4C;
    pub const M: u16 = 0x4D;
    pub const N: u16 = 0x4E;
    pub const V: u16 = 0x56;
    pub const X: u16 = 0x58;
    pub const Y: u16 = 0x59;
    pub const Z: u16 = 0x5A;
    pub const F1: u16 = 0x70;
    pub const F2: u16 = 0x71;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyPress {
    pub vk: u16,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub repeat: bool,
}

/// What the user did since the last frame. Positions are in the window's device-independent pixels.
#[derive(Clone, Debug, Default)]
pub struct Input {
    pub mouse: Point,
    /// The pointer is over the window (or a button is held from inside it).
    pub mouse_in: bool,
    pub down: [bool; 3],
    pub pressed: [bool; 3],
    pub released: [bool; 3],
    pub double_click: bool,
    /// Wheel notches this frame: positive scrolls up.
    pub wheel: f32,
    /// Horizontal wheel / touchpad swipe: positive goes right.
    pub wheel_h: f32,
    /// Final uninterrupted run of wheel ticks this frame for page navigation.
    /// Controls that adjust continuous values still receive the net wheel total.
    pub page_wheel: f32,
    pub page_wheel_h: f32,
    /// Characters typed this frame.
    pub text: String,
    pub keys: Vec<KeyPress>,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    /// The pointer is a finger or a pen.
    pub touch: bool,
    pub direct: crate::direct::Direct,
    /// The window has the keyboard.
    pub focused: bool,
}

impl Input {
    pub fn contact_cancelled(&self) -> bool {
        self.direct.cancelled
    }

    pub(crate) fn wheel_tick(&mut self, horizontal: bool, delta: f32) {
        let (total, tail) = if horizontal {
            (&mut self.wheel_h, &mut self.page_wheel_h)
        } else {
            (&mut self.wheel, &mut self.page_wheel)
        };
        *total += delta;
        if *tail * delta < 0. { *tail = 0.; }
        *tail += delta;
    }

    /// Forgets what only lasts one frame (clicks, wheel, typed keys). Held buttons and the position stay.
    pub fn end_frame(&mut self) {
        if self.touch && !self.direct.busy() {
            self.mouse_in = false;
        }
        self.pressed = [false; 3];
        self.released = [false; 3];
        self.double_click = false;
        self.wheel = 0.0;
        self.wheel_h = 0.0;
        self.page_wheel = 0.;
        self.page_wheel_h = 0.;
        self.text.clear();
        self.keys.clear();
    }

    /// Anything a frame must react to?
    pub fn has_events(&self) -> bool {
        self.pressed.iter().any(|x| *x) || self.released.iter().any(|x| *x) || self.wheel != 0.0 || self.wheel_h != 0.0 || !self.text.is_empty() || !self.keys.is_empty()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cursor {
    #[default]
    Arrow,
    Hand,
    Text,
    SizeWE,
    SizeNS,
    SizeAll,
    Grab,
}

/// What a widget learned about the pointer this frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct Response {
    pub id: Id,
    pub hovered: bool,
    /// The left button went down on it this frame.
    pub pressed: bool,
    /// The left button is held, having gone down on it.
    pub held: bool,
    /// Pressed and released on it: a click.
    pub clicked: bool,
    pub right_clicked: bool,
    pub middle_clicked: bool,
    pub double_clicked: bool,
    /// Let go this frame (on it or not) after being held.
    pub released: bool,
    /// Pointer movement since the last frame while held, in the widget's own coordinates.
    pub drag: Point,
    /// Pointer movement since the press.
    pub drag_total: Point,
}

#[derive(Clone, Copy, Debug)]
pub struct Scroll {
    /// Where the content is now (pixels scrolled from the top).
    pub y: f32,
    /// Where it's heading.
    pub target: f32,
    pub content: f32,
    pub viewport: f32,
    spring: Spring,
    grab: f32,
}

impl Default for Scroll {
    fn default() -> Self {
        let mut spring = Spring::new(0.0);
        spring.configure(0.22, 1.0);
        Scroll { y: 0.0, target: 0.0, content: 0.0, viewport: 0.0, spring, grab: 0.0 }
    }
}

impl Scroll {
    // Wheel events add distance, not a fixed number of animation frames. A
    // reversal should begin at the visible position, not the end of the queue.
    pub(crate) fn advance(&mut self, wheel: f32, dt: f32, reduced: bool) -> bool {
        let max = self.max();
        if self.y > max { self.jump(max); }
        let delta = -wheel * 48.;
        if delta != 0. && (delta * (self.target - self.y) < 0. || delta * self.spring.velocity < 0.) {
            self.jump(self.y);
        }
        let dt = interaction_delta(dt, delta != 0. && self.y == self.target);
        self.go(self.target + delta);
        if reduced {
            self.jump(self.target);
            return true;
        }
        if (self.target - self.y) * self.spring.velocity < 0. {
            self.spring.velocity = 0.;
        }
        let before = self.target - self.y;
        self.spring.target = self.target;
        // Precision touchpads send many small deltas. Follow them promptly
        // without lengthening the tail of an ordinary mouse-wheel scroll.
        if delta != 0. {
            // Blend through the one-notch boundary. A touchpad packet can
            // contain almost a full notch, especially on low refresh displays.
            let response = 0.14 + 0.08 * wheel.abs().min(1.);
            self.spring.configure(response, 1.);
        }
        let done = self.spring.step(dt);
        self.y = self.spring.value;
        if done || before * (self.target - self.y) <= 0. || self.y < 0. || self.y > max {
            self.jump(self.target);
            return true;
        }
        false
    }

    pub fn max(&self) -> f32 {
        (self.content - self.viewport).max(0.0)
    }
    pub fn at_bottom(&self) -> bool {
        self.target >= self.max() - 1.0
    }
    pub fn jump(&mut self, y: f32) {
        self.target = y.clamp(0.0, self.max());
        self.y = self.target;
        self.spring.snap(self.target);
    }
    pub fn go(&mut self, y: f32) {
        self.target = y.clamp(0.0, self.max());
    }
}

/// A hint to show near a widget the pointer rests on.
#[derive(Clone, Debug)]
pub struct Tip {
    pub id: Id,
    pub text: String,
    /// The widget's box, in window coordinates.
    pub anchor: Rect,
}

const HINT_DELAY: f64 = 0.55;

// A critically damped response can still overshoot with enough inherited
// momentum. Keep speed towards the new selection, capped below ω * distance.
fn retarget_selection(s: &mut Spring, target: f32, response: f32) {
    let distance = target - s.value;
    let limit = distance * (5.0 / response);
    s.velocity = s.velocity.clamp(limit.min(0.), limit.max(0.));
    s.configure(response, 1.);
}

struct Kept<T> {
    v: T,
    used: u64,
}

/// What lasts between frames, per window.
pub struct UiState {
    /// Semantic feedback for the host to dispatch once after this frame.
    pub control_cue: Option<&'static str>,
    pub edit_cue: Option<&'static str>,
    hot: Id,
    hot_next: Id,
    pub active: Id,
    active_button: usize,
    /// The widget with the keyboard (0: none).
    pub focus: Id,
    /// The focused editor actually drawn this frame. A hidden field cannot hold its host open.
    pub visible_editor: Id,
    /// Set by a real press or typing. Programmatic autofocus alone is not editing.
    pub engaged_editor: Id,
    press_at: Point,
    last_mouse: Point,
    springs: HashMap<Id, Kept<(Spring, bool)>>,
    tweens: HashMap<Id, Kept<Tween>>,
    scrolls: HashMap<Id, Kept<Scroll>>,
    flags: HashMap<Id, Kept<f32>>,
    pub(crate) edits: HashMap<Id, crate::edit::EditState>,
    pub frame: u64,
    /// Seconds since the app started.
    pub time: f64,
    /// Seconds since the previous frame (a sane value on the first frame after a rest).
    pub dt: f32,
    /// Something is still moving: draw another frame right after this one.
    pub animating: bool,
    /// Draw a frame at this time at the latest (a clock's next tick), even if nothing moves.
    pub wake_at: Option<f64>,
    pub cursor: Cursor,
    hover_id: Id,
    hover_since: f64,
    tip_next: Option<Tip>,
    /// The hint to show this frame, if the pointer has rested long enough.
    pub tip: Option<Tip>,
    /// The pointer is over something of the app's (not the clear parts of its window).
    pub over_solid: bool,
    /// Less motion: battery saver, weak graphics, or Windows' "show animations" off.
    pub reduce_motion: bool,
}

impl Default for UiState {
    fn default() -> Self {
        UiState {
            control_cue: None,
            edit_cue: None,
            hot: 0,
            hot_next: 0,
            active: 0,
            active_button: 0,
            focus: 0,
            visible_editor: 0,
            engaged_editor: 0,
            press_at: Point::default(),
            last_mouse: Point::default(),
            springs: HashMap::new(),
            tweens: HashMap::new(),
            scrolls: HashMap::new(),
            flags: HashMap::new(),
            edits: HashMap::new(),
            frame: 0,
            time: 0.0,
            dt: 1.0 / 60.0,
            animating: false,
            wake_at: None,
            cursor: Cursor::Arrow,
            hover_id: 0,
            hover_since: 0.0,
            tip_next: None,
            tip: None,
            over_solid: false,
            reduce_motion: false,
        }
    }
}

impl UiState {
    /// The widget under the pointer (as of the last frame).
    pub fn hot(&self) -> Id {
        self.hot
    }

    /// Use after drawing the controls. Unlike hot(), this includes a press
    /// that arrived before the pointer had a chance to hover for a frame.
    pub fn pointer_claimed(&self) -> bool {
        self.hot_next != 0 || self.active != 0
    }

    /// Nothing is pressed, hovered or focused any more (the window closed or lost the pointer).
    pub fn release_all(&mut self) {
        self.active = 0;
        self.hot = 0;
        self.hot_next = 0;
    }

    pub fn scroll(&mut self, id: Id) -> &mut Scroll {
        let slot = self.scrolls.entry(id).or_insert_with(|| Kept { v: Scroll::default(), used: self.frame });
        slot.used = self.frame;
        &mut slot.v
    }

    /// Drops motion state of widgets that haven't been drawn for a while.
    fn collect(&mut self) {
        let now = self.frame;
        // Give back unusually large buckets after a list/search session.
        // Leave ordinary allocations warm for the next page switch.
        fn prune<T>(map: &mut HashMap<Id, Kept<T>>, now: u64, age: u64) {
            map.retain(|_, k| now - k.used < age);
            if map.capacity() > map.len().max(128) * 3 {
                map.shrink_to(128);
            }
        }
        prune(&mut self.springs, now, 600);
        prune(&mut self.tweens, now, 600);
        prune(&mut self.flags, now, 600);
        // Preserve ordinary page positions. Long sessions can also create
        // one-off scroll areas for individual files, conversations and notes.
        if self.scrolls.len() > 128 {
            prune(&mut self.scrolls, now, 3600);
        }
        // Conversation-specific editors own undo buffers, never the drafts.
        // Drop stale buffers under pressure without disturbing active typing.
        if self.edits.len() > 128 {
            let focus = self.focus;
            self.edits.retain(|id, state| *id == focus || now.saturating_sub(state.last_used) < 3600);
            if self.edits.capacity() > self.edits.len().max(128) * 3 {
                self.edits.shrink_to(128);
            }
        }
    }

    /// Forgets every animation in flight (the window was hidden: nothing should resume mid-way).
    pub fn settle(&mut self) {
        for k in self.springs.values_mut() {
            let t = k.v.0.target;
            k.v.0.snap(t);
        }
        for sc in self.scrolls.values_mut() {
            sc.v.jump(sc.v.target);
        }
        for k in self.tweens.values_mut() {
            k.v.elapsed = k.v.delay + k.v.duration;
        }
    }
}

#[derive(Clone, Copy)]
struct Xf {
    dx: f32,
    dy: f32,
    s: f32,
}

enum Pushed {
    Canvas,
    Xf(Xf),
    Clip(Option<Rect>),
    Disabled(bool),
}

/// One frame of interface.
pub struct Ui<'a, 'g> {
    pub cv: Canvas<'g>,
    pub input: &'a mut Input,
    pub st: &'a mut UiState,
    xf: Xf,
    /// The visible area in window coordinates (None: everything).
    clip: Option<Rect>,
    stack: Vec<Pushed>,
    disabled: bool,
}

// Preserve elapsed time through short frame drops. Bound the catch-up
// after a stall, and never apply time spent idle to a new interaction.
fn frame_delta(animating: bool, elapsed: f32) -> f32 {
    if animating { elapsed.clamp(1. / 400., 1. / 15.) } else { 1. / 120. }
}

/// A delayed repaint predates a newly received input. Don't let it consume
/// most of the first click, slide or scroll. In-flight motion keeps real time.
pub fn interaction_delta(dt: f32, starting: bool) -> f32 {
    if starting { dt.min(1. / 60.) } else { dt }
}

impl<'a, 'g> Ui<'a, 'g> {
    /// Starts a frame. `time` is seconds since the app started.
    pub fn begin(cv: Canvas<'g>, input: &'a mut Input, st: &'a mut UiState, time: f64) -> Ui<'a, 'g> {
        input.direct_frame(st.hot_next, time);
        let since = (time - st.time) as f32;
        // after a rest the gap is long: motion starts from a normal frame, not a jump
        st.dt = frame_delta(st.animating, since);
        st.time = time;
        st.frame += 1;
        st.control_cue = None;
        st.edit_cue = None;
        st.visible_editor = 0;
        if input.pressed.iter().any(|p| *p) { st.engaged_editor = 0; }
        st.animating = input.direct.pending();
        st.wake_at = None;
        st.cursor = Cursor::Arrow;
        st.over_solid = false;
        st.hot = if input.mouse_in || st.active != 0 { st.hot_next } else { 0 };
        st.hot_next = 0;
        if st.frame % 600 == 0 {
            st.collect();
        }
        if input.pressed[LEFT] || input.pressed[RIGHT] || input.pressed[MIDDLE] {
            st.press_at = input.mouse;
        }
        Ui { cv, input, st, xf: Xf { dx: 0.0, dy: 0.0, s: 1.0 }, clip: None, stack: Vec::new(), disabled: false }
    }

    /// Ends the frame and hands the canvas back for presenting.
    pub fn end(mut self) -> Canvas<'g> {
        while !self.stack.is_empty() {
            self.pop();
        }
        let st = &mut *self.st;
        if st.engaged_editor != st.visible_editor || st.focus != st.engaged_editor {
            st.engaged_editor = 0;
        }
        // the widget under the pointer changed: one more frame so it shows its hover
        if st.hot_next != st.hot {
            st.animating = true;
        }
        if st.active != 0 && !self.input.down[st.active_button] {
            st.active = 0;
        }
        // hints: after the pointer has rested on the same widget for a moment
        let hovered = st.tip_next.as_ref().map(|t| t.id).unwrap_or(0);
        if hovered != st.hover_id {
            st.hover_id = hovered;
            st.hover_since = st.time;
        }
        // Hints are read while drawing, before this resolution step. One
        // follow-up frame makes a delayed hint appear even on an idle window.
        let previous_tip = st.tip.take().map(|t| t.id);
        if let Some(t) = st.tip_next.take() {
            let wait = HINT_DELAY - (st.time - st.hover_since);
            if wait <= 0.0 {
                st.tip = Some(t);
            } else {
                let at = st.time + wait;
                st.wake_at = Some(st.wake_at.map_or(at, |w| w.min(at)));
            }
        }
        st.animating |= previous_tip != st.tip.as_ref().map(|t| t.id);
        st.last_mouse = self.input.mouse;
        self.cv
    }

    // ───────────────────────────── coordinates ─────────────────────────────

    /// The pointer in the current local coordinates.
    pub fn mouse(&self) -> Point {
        pt((self.input.mouse.x - self.xf.dx) / self.xf.s, (self.input.mouse.y - self.xf.dy) / self.xf.s)
    }

    /// A local rectangle in window coordinates.
    pub fn to_window(&self, r: Rect) -> Rect {
        rect(r.x * self.xf.s + self.xf.dx, r.y * self.xf.s + self.xf.dy, r.w * self.xf.s, r.h * self.xf.s)
    }

    /// Moves everything that follows (drawing and pointer) until `pop`.
    pub fn push_offset(&mut self, dx: f32, dy: f32) {
        self.cv.push_translate(dx, dy);
        self.stack.push(Pushed::Xf(self.xf));
        self.xf.dx += dx * self.xf.s;
        self.xf.dy += dy * self.xf.s;
    }

    /// Scales everything that follows about a point until `pop`.
    pub fn push_zoom(&mut self, k: f32, center: Point) {
        self.cv.push_scale(k, k, center);
        self.stack.push(Pushed::Xf(self.xf));
        self.xf.dx += center.x * self.xf.s * (1.0 - k);
        self.xf.dy += center.y * self.xf.s * (1.0 - k);
        self.xf.s *= k;
    }

    /// Nothing is drawn or clicked outside this box until `pop`.
    pub fn push_clip(&mut self, r: Rect) {
        self.cv.push_clip(r);
        self.push_hit_clip(r);
    }

    pub fn push_clip_rrect(&mut self, r: Rect, radius: f32) {
        self.cv.push_clip_rrect(r, radius);
        self.push_hit_clip(r);
    }

    /// Keep a docked panel flush at the top while rounding its lower corners.
    pub fn push_clip_rrect4(&mut self, r: Rect, radii: [f32; 4]) {
        if radii.iter().all(|v| *v == radii[0]) {
            return self.push_clip_rrect(r, radii[0]);
        }
        if let Some(mask) = self.cv.g.rrect4(r, radii) {
            self.cv.push_clip_geom(&mask);
            self.push_hit_clip(r);
        } else {
            self.push_clip_rrect(r, radii[2]);
        }
    }

    fn push_hit_clip(&mut self, r: Rect) {
        let w = self.to_window(r);
        self.stack.push(Pushed::Clip(self.clip));
        self.clip = Some(match self.clip {
            Some(c) => c.intersect(&w),
            None => w,
        });
    }

    /// Everything that follows is this much more see-through until `pop`.
    pub fn push_alpha(&mut self, a: f32) {
        self.cv.push_alpha(a);
        self.stack.push(Pushed::Canvas);
    }

    /// A canvas-only push (rotation, a layer) made through `ui.cv`, to be undone by `ui.pop()`.
    pub fn pushed_canvas(&mut self) {
        self.stack.push(Pushed::Canvas);
    }

    /// Widgets that follow are drawn but ignore the pointer until `pop`.
    pub fn push_disabled(&mut self, disabled: bool) {
        self.stack.push(Pushed::Disabled(self.disabled));
        self.disabled |= disabled;
    }

    pub fn pop(&mut self) {
        match self.stack.pop() {
            Some(Pushed::Canvas) => self.cv.pop(),
            Some(Pushed::Xf(x)) => {
                self.cv.pop();
                self.xf = x;
            }
            Some(Pushed::Clip(c)) => {
                self.cv.pop();
                self.clip = c;
            }
            Some(Pushed::Disabled(d)) => self.disabled = d,
            None => {}
        }
    }

    /// Is this local box on screen at all (inside the clip)? Skip drawing rows that aren't.
    pub fn visible(&self, r: Rect) -> bool {
        match self.clip {
            Some(c) => c.intersects(&self.to_window(r)),
            None => true,
        }
    }

    // ───────────────────────────── pointer ─────────────────────────────

    /// Is the pointer inside this local box (and inside the clip)?
    pub fn contains_mouse(&self, r: Rect) -> bool {
        if !self.input.mouse_in && self.st.active == 0 {
            return false;
        }
        if let Some(c) = self.clip {
            if !c.contains(self.input.mouse) {
                return false;
            }
        }
        r.contains(self.mouse())
    }

    /// Marks a box as part of the app (its panel, a card): the pointer over it doesn't fall through to the
    /// window underneath, and widgets under it stop reacting.
    pub fn solid(&mut self, id: Id, r: Rect) {
        if self.contains_mouse(r) {
            self.st.over_solid = true;
            self.st.hot_next = id;
        }
    }

    /// Like `solid`, without stealing the hover (a backdrop behind widgets drawn later).
    pub fn mark_solid(&mut self, r: Rect) {
        if self.contains_mouse(r) {
            self.st.over_solid = true;
        }
    }

    /// Controls that own a continuous drag get first refusal on a direct contact.
    pub fn drag_interact(&mut self, id: Id, r: Rect) -> Response {
        let response = self.interact(id, r);
        self.claim_drag(&response);
        response
    }

    pub fn claim_drag(&mut self, response: &Response) {
        if self.input.touch && self.st.hot_next == response.id && !self.disabled {
            self.input.direct.drag_target = response.id;
        }
    }

    /// The pointer's dealings with a box this frame.
    pub fn interact(&mut self, id: Id, r: Rect) -> Response {
        let mut out = Response { id, ..Default::default() };
        if self.disabled {
            return out;
        }
        let inside = self.contains_mouse(r);
        if inside {
            self.st.hot_next = id;
            self.st.over_solid = true;
        }
        let st = &mut *self.st;
        let hot = st.hot == id && inside;
        out.hovered = hot && (st.active == 0 || st.active == id);
        if hot && st.active == 0 {
            for b in [LEFT, RIGHT, MIDDLE] {
                if self.input.pressed[b] {
                    st.active = id;
                    st.active_button = b;
                    out.pressed = b == LEFT;
                    break;
                }
            }
            out.double_clicked = self.input.double_click && self.input.pressed[LEFT];
        }
        if st.active == id {
            let b = st.active_button;
            out.held = b == LEFT && self.input.down[LEFT];
            if b == LEFT && self.input.down[LEFT] {
                let s = self.xf.s;
                out.drag = pt((self.input.mouse.x - st.last_mouse.x) / s, (self.input.mouse.y - st.last_mouse.y) / s);
                out.drag_total = pt((self.input.mouse.x - st.press_at.x) / s, (self.input.mouse.y - st.press_at.y) / s);
            }
            if self.input.released[b] {
                out.released = b == LEFT;
                if inside && !self.input.direct.cancelled {
                    match b {
                        LEFT => out.clicked = true,
                        RIGHT => out.right_clicked = true,
                        _ => out.middle_clicked = true,
                    }
                }
                st.active = 0;
            }
        }
        out
    }

    /// A box that reacts to the wheel while the pointer is over it. Returns the notches and consumes them.
    pub fn wheel_over(&mut self, r: Rect) -> f32 {
        if self.input.wheel != 0.0 && self.contains_mouse(r) && !self.disabled {
            let w = self.input.wheel;
            self.input.wheel = 0.0;
            return w;
        }
        0.0
    }

    /// Consume the dominant axis once. Returns (page direction, wheel detents).
    pub fn navigation_wheel(&mut self, area: Rect) -> Option<(f32, bool)> {
        if self.disabled || !self.contains_mouse(area) { return None; }
        let input = &mut self.input;
        let vertical = if input.page_wheel != 0. { input.page_wheel } else { input.wheel };
        let horizontal = if input.page_wheel_h != 0. { input.page_wheel_h } else { input.wheel_h };
        let vertical_wins = vertical.abs() >= horizontal.abs();
        let delta = if vertical_wins { -vertical } else { horizontal };
        if delta == 0. { return None; }
        input.page_wheel = 0.;
        input.page_wheel_h = 0.;
        input.wheel = 0.;
        input.wheel_h = 0.;
        Some((delta, vertical_wins || input.shift))
    }

    /// Shows a hint once the pointer has rested on this widget.
    pub fn tip(&mut self, r: &Response, anchor: Rect, text: &str) {
        if r.hovered && !r.held && !text.is_empty() {
            self.st.tip_next = Some(Tip { id: r.id, text: text.to_string(), anchor: self.to_window(anchor) });
        }
    }

    /// Read the current frame's anchor after drawing the controls. A delayed
    /// hint must disappear immediately if its widget moves out of reach.
    pub fn visible_hint(&self) -> Option<(&Tip, f32)> {
        let tip = self.st.tip_next.as_ref()?;
        if self.st.tip.as_ref()?.id != tip.id || self.st.active != 0 || self.input.touch {
            return None;
        }
        let age = self.st.time - self.st.hover_since - HINT_DELAY;
        let level = if self.st.reduce_motion { 1. } else { Ease::OutCubic.at((age / 0.115) as f32) };
        Some((tip, level))
    }

    pub fn cursor(&mut self, c: Cursor) {
        self.st.cursor = c;
    }

    // ───────────────────────────── keyboard ─────────────────────────────

    /// Was this key pressed (with exactly these modifiers)? Takes it, so nothing else reacts to it.
    pub fn take_key(&mut self, vk: u16, ctrl: bool, shift: bool) -> bool {
        if let Some(i) = self.input.keys.iter().position(|k| k.vk == vk && k.ctrl == ctrl && k.shift == shift && !k.alt) {
            self.input.keys.remove(i);
            return true;
        }
        false
    }

    /// Was this key pressed, whatever the modifiers? Takes it.
    pub fn take_key_any(&mut self, vk: u16) -> Option<KeyPress> {
        let i = self.input.keys.iter().position(|k| k.vk == vk)?;
        Some(self.input.keys.remove(i))
    }

    pub fn has_focus(&self, id: Id) -> bool {
        self.st.focus == id && self.input.focused
    }

    pub fn set_focus(&mut self, id: Id) {
        if self.st.focus != id {
            self.st.focus = id;
            self.st.animating = true;
        }
    }

    // ───────────────────────────── motion ─────────────────────────────

    /// Keeps frames coming (something moves on its own: a meter, a spinner).
    pub fn animate(&mut self) {
        self.st.animating = true;
    }

    /// Asks for a frame within `seconds` (a clock's next tick).
    pub fn wake_in(&mut self, seconds: f64) {
        let at = self.st.time + seconds.max(0.0);
        self.st.wake_at = Some(self.st.wake_at.map_or(at, |w| w.min(at)));
    }

    fn spring_raw(&mut self, id: Id, target: f32, fine: bool, from: Option<f32>, configure: impl FnOnce(&mut Spring)) -> f32 {
        let st = &mut *self.st;
        let frame = st.frame;
        let k = st.springs.entry(id).or_insert_with(|| Kept { v: (Spring::new(from.unwrap_or(target)), fine), used: frame });
        k.used = frame;
        let s = &mut k.v.0;
        if st.reduce_motion && fine {
            s.snap(target);
            return target;
        }
        let mut dt = st.dt;
        if s.target != target {
            dt = interaction_delta(dt, s.value == s.target && s.velocity == 0.);
            configure(s);
            s.target = target;
        }
        let settled = if fine { s.step_fine(dt) } else { s.step(dt) };
        if !settled {
            st.animating = true;
        }
        s.value
    }

    /// A value that follows `target` like a spring (sizes and positions, in pixels).
    /// The first time it's asked for, it starts at the target: nothing animates in from zero by accident.
    pub fn spring(&mut self, id: Id, target: f32, style: SpringStyle) -> f32 {
        self.spring_raw(id, target, false, None, |s| s.style(style))
    }

    /// The same, starting from `from` the first time (an entrance).
    pub fn spring_from(&mut self, id: Id, from: f32, target: f32, style: SpringStyle) -> f32 {
        self.spring_raw(id, target, false, Some(from), |s| s.style(style))
    }

    /// A spring with its own timing: `response` seconds, `ratio` 1 = no bounce.
    pub fn spring_with(&mut self, id: Id, target: f32, response: f32, ratio: f32) -> f32 {
        self.spring_raw(id, target, false, None, |s| s.configure(response, ratio))
    }

    /// A spring for small values (0..1: scales, opacities, progress).
    pub fn spring_fine(&mut self, id: Id, target: f32, response: f32, ratio: f32) -> f32 {
        self.spring_raw(id, target, true, None, |s| s.configure(response, ratio))
    }

    pub fn spring_fine_from(&mut self, id: Id, from: f32, target: f32, response: f32, ratio: f32) -> f32 {
        self.spring_raw(id, target, true, Some(from), |s| s.configure(response, ratio))
    }

    /// Follow a selected index, retaining velocity through a run of changes.
    pub fn selection(&mut self, id: Id, target: f32) -> f32 {
        self.selection_with(id, target, 0.145)
    }

    /// Response in seconds, as for spring_fine. Each moving edge has its own id.
    pub fn selection_with(&mut self, id: Id, target: f32, response: f32) -> f32 {
        self.spring_raw(id, target, true, None, |s| retarget_selection(s, target, response.max(0.04)))
    }

    /// Jumps a spring to a value now.
    pub fn spring_snap(&mut self, id: Id, value: f32) {
        if let Some(k) = self.st.springs.get_mut(&id) {
            k.v.0.snap(value);
        }
    }

    /// A value going to `target` over `seconds` along a curve. Starts at the target the first time.
    pub fn tween(&mut self, id: Id, target: f32, seconds: f32, ease: Ease) -> f32 {
        self.tween_raw(id, target, seconds, 0.0, ease, None)
    }

    /// The same, starting from `from` the first time, after `delay` seconds (a staggered entrance).
    pub fn tween_from(&mut self, id: Id, from: f32, target: f32, seconds: f32, delay: f32, ease: Ease) -> f32 {
        self.tween_raw(id, target, seconds, delay, ease, Some(from))
    }

    fn tween_raw(&mut self, id: Id, target: f32, seconds: f32, delay: f32, ease: Ease, from: Option<f32>) -> f32 {
        let st = &mut *self.st;
        let frame = st.frame;
        let fresh = from.is_some() && !st.tweens.contains_key(&id);
        let k = st.tweens.entry(id).or_insert_with(|| Kept { v: Tween::rest(from.unwrap_or(target)), used: frame });
        k.used = frame;
        if st.reduce_motion {
            k.v = Tween::rest(target);
            return target;
        }
        let dt = interaction_delta(st.dt, k.v.to != target && k.v.done());
        if fresh {
            k.v.go_after(target, seconds, delay, ease);
        } else {
            k.v.go(target, seconds, ease);
        }
        if !k.v.step(dt) {
            st.animating = true;
        }
        k.v.value()
    }

    /// A transient highlight with no retained state for untouched controls.
    /// A quick click can contain both edges in one frame.
    pub fn feedback(&mut self, id: Id, r: &Response, hover: f32) -> f32 {
        let (level, response) = if r.held || r.pressed {
            (1., 0.060)
        } else if r.hovered {
            (hover, 0.115)
        } else {
            (0., 0.155)
        };
        let key = mix(id, 0xfeed_bac0);
        if self.st.reduce_motion {
            self.st.springs.remove(&key);
            return level;
        }
        if level == 0. && !self.st.springs.contains_key(&key) {
            return 0.;
        }
        let value = self.spring_raw(key, level, true, Some(0.), |s| retarget_selection(s, level, response));
        if level == 0. && value == 0. {
            self.st.springs.remove(&key);
        }
        value.clamp(0., 1.)
    }

    /// Restarts a tween from `from` (replaying an entrance).
    pub fn tween_restart(&mut self, id: Id, from: f32) {
        self.st.tweens.remove(&id);
        let frame = self.st.frame;
        self.st.tweens.insert(id, Kept { v: Tween::rest(from), used: frame });
    }

    /// 0..1 following a condition: `on` fades in over `seconds`, off fades out a little slower.
    pub fn fade(&mut self, id: Id, on: bool, seconds: f32) -> f32 {
        self.tween(id, if on { 1.0 } else { 0.0 }, if on { seconds } else { seconds * 1.4 }, Ease::OutCubic)
    }

    /// A number kept between frames under an id (a toggle's last state, a counter). Returns the stored value.
    pub fn keep(&mut self, id: Id, default: f32) -> &mut f32 {
        let frame = self.st.frame;
        let k = self.st.flags.entry(id).or_insert(Kept { v: default, used: frame });
        k.used = frame;
        &mut k.v
    }

    // ───────────────────────────── scrolling ─────────────────────────────

    /// Starts a scrolling area: content drawn until `scroll_end` is clipped to `viewport` and moved by the
    /// scroll position. Returns the content's origin (draw rows from there down).
    pub fn scroll_begin(&mut self, id: Id, viewport: Rect) -> Point {
        let wheel = self.wheel_over(viewport);
        let dt = self.st.dt;
        let reduce = self.st.reduce_motion;
        let sc = self.st.scroll(id);
        sc.viewport = viewport.h;
        let settled = sc.advance(wheel, dt, reduce);
        let y = sc.y;
        if !settled {
            self.st.animating = true;
        }
        self.push_clip(viewport);
        self.push_offset(0.0, -y);
        viewport.pos()
    }

    /// Ends the area started by `scroll_begin`; `content_h` is how tall what was drawn is.
    /// Draws a thin thumb at the right edge when there's more than fits.
    pub fn scroll_end(&mut self, id: Id, viewport: Rect, content_h: f32, thumb: &Paint) {
        self.pop();
        self.pop();
        let (max, y, clamped) = {
            let sc = self.st.scroll(id);
            sc.content = content_h;
            // A filter can remove most rows after scroll_begin. Repaint once
            // at the new extent instead of leaving a blank viewport.
            let max = sc.max();
            let clamped = sc.y > max;
            if clamped { sc.jump(max); }
            (max, sc.y, clamped)
        };
        self.st.animating |= clamped;
        if max <= 0.5 || viewport.h < 12. || viewport.w < 8. {
            return;
        }
        let track = rect(viewport.right() - 8.0, viewport.y + 2.0, 8.0, viewport.h - 4.0);
        // A short list still needs room for the grip to travel in both directions.
        let h = (track.h * viewport.h / content_h)
            .clamp(18.0_f32.min(track.h * 0.6), track.h - 1.);
        let travel = track.h - h;
        let top = track.y + travel * (y / max);
        let grip = rect(track.x, top, track.w, h);
        let r = self.drag_interact(mix(id, 0x5c2011), grip);
        if r.pressed {
            let m = self.mouse();
            self.st.scroll(id).grab = m.y - top;
        }
        if (r.held || r.released) && !r.pressed && !self.input.direct.cancelled {
            let m = self.mouse();
            let sc = self.st.scroll(id);
            let t = ((m.y - sc.grab - track.y) / travel).clamp(0.0, 1.0);
            sc.jump(t * max);
            self.st.animating |= sc.y != y;
        } else if r.pressed {
            self.st.scroll(id).jump(y);
        }
        let wide = self.fade(mix(id, 0x5c2012), r.hovered || r.held, 0.12);
        let w = 3.0 + 2.0 * wide;
        self.cv.push_alpha(0.62 + 0.38 * wide);
        self.cv.fill_rrect(rect(track.right() - w - 1.0, top, w, h), w / 2.0, thumb);
        self.cv.pop();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn dropped_frame_keeps_elapsed_time_but_idle_does_not_jump() {
        assert_eq!(super::frame_delta(true, 0.05), 0.05);
        assert_eq!(super::frame_delta(true, 2.), 1. / 15.);
        assert_eq!(super::frame_delta(false, 2.), 1. / 120.);
    }

    use super::*;

    #[test]
    fn ids_are_stable_and_distinct() {
        assert_eq!(id("play"), id("play"));
        assert_ne!(id("play"), id("next"));
        assert_ne!(mix(id("row"), 1), mix(id("row"), 2));
        assert_ne!(mix(id("row"), 1), id("row"));
    }

    #[test]
    fn selection_tracks_interruptions_without_coasting_past_the_target() {
        let mut s = Spring::new(0.);
        for target in [18., 2., 2.1, 6., 0., 9., 1.] {
            let before = s.value;
            retarget_selection(&mut s, target, 0.145);
            s.target = target;
            s.step_fine(0.016);
            assert!((s.value - target).abs() < (before - target).abs());
            assert!((before.min(target)..=before.max(target)).contains(&s.value));
        }
        // At high initial velocity even a tiny remaining distance must settle
        // on the near side of the destination.
        s.velocity = 90.;
        let target = s.value + 0.01;
        retarget_selection(&mut s, target, 0.145);
        s.target = target;
        for _ in 0..20 {
            s.step_fine(0.025);
            assert!(s.value <= target);
        }
        assert_eq!(s.value, target);
    }

    #[test]
    fn feedback_eases_and_releases_idle_controls() {
        crate::win::init_com();
        let gfx = crate::Gfx::new(true).unwrap();
        let surface = gfx.offscreen(24, 24, 1.).unwrap();
        let mut state = UiState::default();
        let mut input = Input::default();
        for frame in 0..20 {
            let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, frame as f64 / 60.);
            let r = Response { hovered: frame == 1, pressed: frame == 2, ..Default::default() };
            let highlight = ui.feedback(1, &r, 0.6);
            if frame == 1 { assert!(highlight > 0. && highlight < 0.6); }
            if frame == 2 { assert!(highlight > 0.6); }
            if frame == 0 || frame == 19 { assert!(ui.st.springs.is_empty()); }
            if frame == 19 { assert!(!ui.st.animating); }
            surface.end(&gfx, ui.end()).unwrap();
        }
    }

    #[test]
    fn settled_hint_requests_one_frame_on_show_and_hide() {
        crate::win::init_com();
        let gfx = crate::Gfx::new(true).unwrap();
        let surface = gfx.offscreen(24, 24, 1.).unwrap();
        let mut state = UiState::default();
        let mut input = Input::default();
        for (time, hovered, visible, repaint) in [
            (0., true, false, false), (0.6, true, true, true),
            (0.7, true, true, false), (0.8, false, false, true),
            (0.9, false, false, false),
        ] {
            let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, time);
            let r = Response { id: 1, hovered, ..Default::default() };
            ui.tip(&r, rect(0., 0., 16., 16.), "Settings");
            assert_eq!(ui.visible_hint().is_some(), time == 0.7);
            surface.end(&gfx, ui.end()).unwrap();
            assert_eq!((state.tip.is_some(), state.animating), (visible, repaint));
        }
    }

    #[test]
    fn delayed_repaint_preserves_first_input_frame_and_running_motion() {
        crate::win::init_com();
        let gfx = crate::Gfx::new(true).unwrap();
        let surface = gfx.offscreen(24, 24, 1.).unwrap();
        let mut state = UiState::default();
        let mut input = Input::default();
        let mut scroll = Scroll { content: 600., viewport: 150., ..Default::default() };
        for frame in 0..3 {
            let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, frame as f64 * 0.06);
            let t = ui.tween(1, if frame == 0 { 0. } else { 1. }, 0.1, Ease::Linear);
            let press = ui.feedback(2, &Response { held: frame > 0, ..Default::default() }, 0.6);
            scroll.advance(if frame == 1 { -1. } else { 0. }, ui.st.dt, false);
            if frame == 1 {
                assert!((t - 1. / 6.).abs() < 0.001);
                assert!(press > 0. && press < 0.7);
                assert!(scroll.y > 0. && scroll.y < 10.);
            } else if frame == 2 {
                assert!((t - (1. / 6. + 0.6)).abs() < 0.001);
                assert!(press > 0.98);
                assert!(scroll.y > 28.);
            }
            ui.animate();
            surface.end(&gfx, ui.end()).unwrap();
        }
    }

    #[test]
    fn motion_storage_shrinks_when_a_large_list_is_gone() {
        let mut st = UiState::default();
        for i in 1..=512 { st.tweens.insert(i, Kept { v: Tween::rest(1.), used: 1 }); }
        let peak = st.tweens.capacity();
        st.tweens.get_mut(&1).unwrap().used = 999;
        st.frame = 1000;
        st.collect();
        assert_eq!(st.tweens.len(), 1);
        assert_eq!(st.tweens[&1].v.value(), 1.);
        assert!(st.tweens.capacity() < peak / 2);
    }

    #[test]
    fn small_scrollbar_follows_release_and_sleeps_when_held_still() {
        crate::win::init_com();
        let gfx = crate::Gfx::new(true).unwrap();
        let surface = gfx.offscreen(80, 24, 1.).unwrap();
        let mut state = UiState::default();
        state.reduce_motion = true;
        let mut input = Input::default();
        input.mouse_in = true;
        let area = rect(0., 0., 80., 18.);
        let thumb = Paint::Solid(crate::color::Color::WHITE);
        for frame in 0..8 {
            input.mouse = pt(76., if frame == 7 { 14. } else if frame >= 3 { 7. } else { 5. });
            input.pressed[LEFT] = frame == 2;
            input.down[LEFT] = (2..7).contains(&frame);
            input.released[LEFT] = frame == 7;
            let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, frame as f64 / 60.);
            ui.scroll_begin(7, area);
            ui.scroll_end(7, area, 180., &thumb);
            surface.end(&gfx, ui.end()).unwrap();
            input.end_frame();
            if frame == 6 {
                assert!(!state.animating);
                assert!((1.0..161.).contains(&state.scroll(7).y));
            }
        }
        assert_eq!(state.scroll(7).y, 162.);
        assert!(state.animating);
    }

    #[test]
    fn page_wheel_preserves_last_direction_inside_one_frame() {
        let mut input = Input::default();
        for tick in [1., 1., -0.25, -0.75] { input.wheel_tick(false, tick); }
        assert_eq!((input.wheel, input.page_wheel), (1., -1.));
        for tick in [-1., 0.5, 0.5] { input.wheel_tick(true, tick); }
        assert_eq!((input.wheel_h, input.page_wheel_h), (0., 1.));
        input.end_frame();
        assert_eq!((input.page_wheel, input.page_wheel_h), (0., 0.));
    }

    #[test]
    fn wheel_response_is_continuous_across_one_notch() {
        let mut a = Scroll { content: 600., viewport: 150., ..Default::default() };
        let mut b = a;
        a.advance(-119. / 120., 1. / 60., false);
        b.advance(-1., 1. / 60., false);
        assert!((a.y - b.y).abs() < 0.1);
    }

    #[test]
    fn wheel_reverses_immediately_and_preserves_fractional_motion() {
        for fps in [30., 60., 144.] {
            let dt = 1. / fps;
            let mut s = Scroll { content: 600., viewport: 150., ..Default::default() };
            s.advance(-2., dt, false);
            let first = s.y;
            assert!(first > 0. && first.fract() != 0.);
            s.advance(0., dt, false);
            assert!(s.y > first && s.y < 96.);
            let previous = s.y;
            s.advance(0.125, dt, false);
            assert!(s.y < previous && s.y >= 0.);
            assert!((0..180).any(|_| s.advance(0., dt, false)));
            assert_eq!(s.y, (previous - 6.).max(0.));
            assert!(s.advance(-1., dt, true));
            assert_eq!(s.y, s.target);
            s.content = 50.;
            assert!(s.advance(0., dt, false));
            assert_eq!(s.y, 0.);
        }
    }

    #[test]
    fn settling_a_page_preserves_its_scroll_destination() {
        let mut state = UiState::default();
        let scroll = state.scroll(10);
        scroll.content = 800.;
        scroll.viewport = 180.;
        scroll.advance(-2., 0.01, false);
        state.settle();
        assert_eq!(state.scroll(10).y, 96.);
        assert_eq!(state.scroll(10).spring.velocity, 0.);
    }

    #[test]
    fn stale_editor_buffers_are_pruned_but_recent_and_focused_survive() {
        let mut state = UiState::default();
        for id in 1..=150 {
            state.edits.entry(id).or_default();
        }
        state.focus = 10;
        state.frame = 5000;
        state.edits.get_mut(&90).unwrap().last_used = 4999;
        state.collect();
        assert_eq!(state.edits.len(), 2);
        assert!(state.edits.contains_key(&10) && state.edits.contains_key(&90));
    }

    #[test]
    fn prune_only_stale_scroll_areas_under_pressure() {
        let mut st = UiState::default();
        st.scroll(1).content = 120.;
        st.frame = 5000;
        st.collect();
        assert_eq!(st.scroll(1).content, 120.);
        for i in 2..=150 { st.scroll(i); }
        st.frame += 4000;
        st.scroll(1);
        st.collect();
        assert_eq!(st.scrolls.len(), 1);
        assert_eq!(st.scroll(1).content, 120.);
    }

    #[test]
    fn scroll_clamps_to_its_content() {
        let mut s = Scroll { content: 300.0, viewport: 100.0, ..Default::default() };
        s.go(1000.0);
        assert_eq!(s.target, 200.0);
        s.go(-5.0);
        assert_eq!(s.target, 0.0);
        assert!(!s.at_bottom());
        s.jump(200.0);
        assert!(s.at_bottom());
    }
}
