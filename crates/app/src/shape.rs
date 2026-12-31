//! The notch's shape: one body that springs between sizes as its mode changes.

use pixo_core::settings::Settings;
use pixo_ui::{size, Size, Spring, SpringStyle};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Closed, the usual notch.
    Idle,
    /// Closed, a thin line (over a maximised window, or the "line" style).
    Slim,
    /// Closed, showing the song.
    Media,
    /// Closed, showing a timer, a call, a download, focus.
    Activity,
    /// A short message: volume, brightness, an alert.
    Osd,
    /// Open: the pages.
    Expanded,
    /// A file is being dragged toward it.
    Drop,
    /// In a game: the frame rate alone.
    Game,
}

impl Mode {
    /// A resting mode (the notch returns to one of these when nothing asks for more).
    pub fn is_base(self) -> bool {
        matches!(self, Mode::Idle | Mode::Slim | Mode::Media | Mode::Activity | Mode::Game)
    }
}

pub const EXPANDED: Size = size(440.0, 272.0);
pub const EXPANDED_RADIUS: f32 = 30.0;
pub const DROP: Size = size(440.0, 92.0);
pub const DROP_RADIUS: f32 = 28.0;
pub const GAME: Size = size(54.0, 18.0);
/// A short two-line event. Longer messages expand to fit their measured text.
pub const NOTICE: Size = size(176., 40.);
/// The window the notch lives in (it never moves or resizes while the notch changes shape).
pub const WINDOW: Size = size(560.0, 420.0);

/// How the closed notch is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClosedStyle {
    /// Joined to the screen's edge.
    Notch,
    /// A capsule floating just under the edge.
    Capsule,
    /// A thin line.
    Line,
}

/// The closed sizes, from the user's settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sizes {
    pub style: ClosedStyle,
    pub idle: Size,
    pub slim: Size,
    pub media: Size,
    pub activity: Size,
    /// Distance from the screen's edge (capsule and line only).
    pub gap: f32,
    /// The open panel's scale (the "panel size" setting).
    pub k: f32,
}

pub const MIN_WIDTH: f32 = 24.;
pub const MAX_WIDTH: f32 = 512.;
pub const MIN_HEIGHT: f32 = 22.;
pub const MAX_HEIGHT: f32 = 96.;
pub const MIN_LINE: f32 = 2.;
pub const MAX_LINE: f32 = 16.;

pub fn custom_size(s: &Settings) -> bool {
    s.notch_width > 0. || s.notch_height > 0.
}

// Automatic slimming is for presets. A manual size is an explicit resting shape.
pub fn resting_mode(s: &Settings, over_top: bool) -> Mode {
    if s.closed_style == "line" || (!custom_size(s) && !s.idle_info()
        && ((s.minimal_when_idle && !s.closed_face()) || (over_top && s.slim_over_windows))) {
        Mode::Slim
    } else {
        Mode::Idle
    }
}

impl Sizes {
    pub fn from(s: &Settings) -> Sizes {
        let (pw, ph) = match s.notch_size.as_str() {
            "small" => (132.0, 24.0),
            "large" => (176.0, 30.0),
            "xl" => (204.0, 32.0),
            _ => (150.0, 26.0),
        };
        let line = s.closed_style == "line";
        let min = MIN_WIDTH;
        let w = if s.notch_width > 0.0 { s.notch_width as f32 } else if s.idle_info() {
            let limit = match s.notch_size.as_str() { "small"=>168., "large"=>336., "xl"=>400., _=>280. };
            crate::idle::suggested(s).min(limit).max(pw)
        } else { pw }
            .clamp(min, if line { 260. } else { MAX_WIDTH });
        let h = if s.notch_height > 0.0 { s.notch_height as f32 } else { ph }.clamp(MIN_HEIGHT, if line { 36. } else { MAX_HEIGHT });
        let style = match s.closed_style.as_str() {
            "notch" => ClosedStyle::Notch,
            "capsule" => ClosedStyle::Capsule,
            "line" => ClosedStyle::Line,
            _ if s.island_look => ClosedStyle::Capsule,
            _ => ClosedStyle::Notch,
        };
        let gap = match style {
            ClosedStyle::Notch => 0.0,
            ClosedStyle::Line => s.line_gap as f32,
            ClosedStyle::Capsule => s.edge_gap as f32,
        }
        .clamp(0.0, 20.0);
        let (dw, dh) = (w - 150.0, h - 26.0);
        Sizes {
            style,
            idle: size(w, h),
            slim: size((s.line_length as f32).clamp(MIN_WIDTH, MAX_WIDTH), (s.line_thickness as f32).clamp(MIN_LINE, MAX_LINE)),
            // Only the music layout inherits the resting dimensions.
            media: size((252.0 + dw).clamp(190.0, 330.0).max(w), (30.0 + dh).clamp(26.0, 44.0)),
            activity: NOTICE,
            gap,
            k: match s.panel_size.as_str() {
                "compact" => 0.9,
                "large" => 1.1,
                "xl" => 1.2,
                _ => 1.0,
            },
        }
    }
}

/// What the body is asked to be.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Target {
    pub w: f32,
    pub h: f32,
    pub r: f32,
}

/// What bends the resting shape: the pointer near it, a press, a message under the pointer.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Bend {
    pub peek: bool,
    pub rest: bool,
    pub osd_hover: bool,
    pub pressed: bool,
    pub drop_hot: bool,
    /// The open panel's height when a page wants its own (0: the usual one).
    pub open_h: f32,
    pub osd: Size,
    pub game: Size,
    /// The width the closed notch's parts need (clock, battery…), 0 when it shows none.
    pub parts_w: f32,
    pub drop_w: f32,
}

pub fn target(mode: Mode, z: &Sizes, b: &Bend) -> (Target, Option<SpringStyle>) {
    let idle_r = z.idle.h / 2.0;
    let (mut w, mut h, mut r) = match mode {
        Mode::Expanded => (EXPANDED.w * z.k, if b.open_h > 0.0 { b.open_h } else { EXPANDED.h } * z.k, EXPANDED_RADIUS * z.k),
        Mode::Drop => (if b.drop_w > 0.0 { b.drop_w } else { DROP.w } + if b.drop_hot { 16.0 } else { 0.0 }, DROP.h + if b.drop_hot { 6.0 } else { 0.0 }, DROP_RADIUS),
        Mode::Osd => (b.osd.w, b.osd.h, (b.osd.h / 2.0).min(25.0)),
        Mode::Media if b.rest && b.parts_w == 0. => (z.idle.w.max(z.media.w - 80.0), z.idle.h.max(26.0), z.idle.h.max(26.0) / 2.0),
        Mode::Media => (if b.parts_w > 0. {z.media.w.max(236.)} else {z.media.w}, z.media.h, z.media.h / 2.0),
        Mode::Activity => (z.activity.w, z.activity.h, match z.style {
            ClosedStyle::Notch => 14.,
            ClosedStyle::Line => 16.,
            ClosedStyle::Capsule => z.activity.h / 2.,
        }),
        Mode::Game => {
            let z = if b.game.w > 0. { b.game } else { GAME };
            (z.w, z.h, z.h / 2.)
        }
        Mode::Slim => (z.slim.w, z.slim.h, z.slim.h / 2.0),
        Mode::Idle => (if b.parts_w > 0.0 { z.idle.w.max(b.parts_w) } else if b.rest { z.idle.w - 32.0 } else { z.idle.w }, z.idle.h, idle_r),
    };
    let mut style = None;
    if b.peek && mode == Mode::Slim && z.style == ClosedStyle::Line {
        // A long line shouldn't shrink to an unrelated notch preset on hover.
        w += (w * 0.055).min(10.);
        h += 1.5;
        r = h / 2.;
        style = Some(SpringStyle::Peek);
    } else if b.peek && matches!(mode, Mode::Slim | Mode::Idle) {
        w = z.idle.w.max(b.parts_w) + 16.0;
        h = z.idle.h + 3.0;
        r = h / 2.0;
        style = Some(SpringStyle::Peek);
    } else if b.peek && mode == Mode::Media {
        w += 16.0;
        h += 4.0;
        r += 2.0;
        style = Some(SpringStyle::Peek);
    } else if mode == Mode::Osd && b.pressed {
        w -= 8.0;
        h -= 2.0;
        style = Some(SpringStyle::Press);
    } else if mode == Mode::Osd && b.osd_hover {
        w += 14.0;
        h += 4.0;
        r += 2.0;
        style = Some(SpringStyle::Peek);
    }
    (Target { w, h, r }, style)
}

/// The body's three springs.
pub struct Shape {
    pub w: Spring,
    pub h: Spring,
    pub r: Spring,
}

impl Shape {
    pub fn new(t: Target) -> Shape {
        Shape { w: Spring::new(t.w), h: Spring::new(t.h), r: Spring::new(t.r) }
    }

    /// Sends the body toward `t`. Growing bounces a little, shrinking never does; `quiet` themes never bounce.
    pub fn go(&mut self, mode: Mode, t: Target, forced: Option<SpringStyle>, quiet: bool) {
        let grows = t.w * t.h > self.w.value * self.h.value + 1.0;
        let mut style = forced.unwrap_or(if grows {
            if mode == Mode::Expanded {
                SpringStyle::Open
            } else {
                SpringStyle::Pop
            }
        } else {
            SpringStyle::Close
        });
        // already open and only its height changes: quick and calm
        if mode == Mode::Expanded && self.h.value > 120.0 && (self.w.value - t.w).abs() < 2.0 {
            style = SpringStyle::Page;
        }
        self.w.style(style);
        self.r.style(style);
        self.h.style(style);
        match (style, quiet) {
            // A panel resize should keep the footer inside the moving edge.
            // Match the critically damped page slide, including quiet themes.
            (SpringStyle::Page, _) => self.h.configure(0.25, 1.0),
            (SpringStyle::Open, false) => self.h.configure(0.34, 0.78),
            (SpringStyle::Pop, false) => self.h.configure(0.36, 0.69),
            (SpringStyle::Close, false) => self.h.configure(0.19, 1.0),
            (SpringStyle::Open, true) => {
                self.w.configure(0.27, 1.0);
                self.r.configure(0.27, 1.0);
                self.h.configure(0.27, 1.0);
            }
            (SpringStyle::Pop, true) => {
                self.w.configure(0.25, 1.0);
                self.r.configure(0.25, 1.0);
                self.h.configure(0.25, 1.0);
            }
            (SpringStyle::Close, true) => self.h.configure(0.27, 1.0),
            _ => {}
        }
        self.w.target = t.w;
        self.h.target = t.h;
        self.r.target = t.r;
    }

    pub fn snap(&mut self, t: Target) {
        self.w.snap(t.w);
        self.h.snap(t.h);
        self.r.snap(t.r);
    }

    /// Advances the springs; true while still moving.
    pub fn step(&mut self, dt: f32) -> bool {
        let a = self.w.step(dt);
        let b = self.h.step(dt);
        let c = self.r.step(dt);
        !(a && b && c)
    }

    /// A nudge outward (a message that wants a glance).
    pub fn kick(&mut self) {
        self.w.style(SpringStyle::Pop);
        self.h.style(SpringStyle::Pop);
        self.w.velocity += 340.0;
        self.h.velocity += 90.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_follow_settings() {
        let mut s = Settings::default();
        s.notch_size = "standard".into();
        s.notch_width = 0.0;
        s.notch_height = 0.0;
        s.closed_style = "notch".into();
        let z = Sizes::from(&s);
        assert_eq!((z.idle.w, z.idle.h), (150.0, 26.0));
        assert_eq!((z.media.w, z.media.h), (252.0, 30.0));
        assert_eq!(z.gap, 0.0);
        s.notch_width = 999.0;
        assert_eq!(Sizes::from(&s).idle.w, MAX_WIDTH);
    }

    #[test]
    fn the_body_settles_on_its_target() {
        let z = Sizes::from(&Settings::default());
        let b = Bend::default();
        let (idle, _) = target(Mode::Idle, &z, &b);
        let mut shape = Shape::new(idle);
        let (open, st) = target(Mode::Expanded, &z, &b);
        shape.go(Mode::Expanded, open, st, false);
        let mut frames = 0;
        while shape.step(1.0 / 144.0) {
            frames += 1;
            assert!(frames < 400, "never settles");
        }
        assert_eq!((shape.w.value, shape.h.value), (open.w, open.h));
        // opening takes about a third of a second, not longer
        assert!(frames < 144, "took {frames} frames");
    }

    #[test]
    fn page_resizes_keep_the_edge_aligned_at_all_scales() {
        for panel in ["compact", "standard", "large", "xl"] {
            let mut s = Settings::default();
            s.panel_size = panel.into();
            let z = Sizes::from(&s);
            let (base, _) = target(Mode::Expanded, &z, &Bend::default());
            let (tall, _) = target(Mode::Expanded, &z, &Bend { open_h: EXPANDED.h + 90., ..Bend::default() });
            let mut shape = Shape::new(base);
            for end in [tall, base] {
                shape.go(Mode::Expanded, end, None, false);
                for _ in 0..60 {
                    if !shape.step(1. / 60.) { break; }
                    assert!((base.h..=tall.h).contains(&shape.h.value));
                    assert_eq!((shape.w.value, shape.r.value), (base.w, base.r));
                }
                assert_eq!(shape.h.value, end.h);
            }
        }
    }

    #[test]
    fn peeking_grows_the_closed_notch() {
        let z = Sizes::from(&Settings::default());
        let (t, style) = target(Mode::Idle, &z, &Bend { peek: true, ..Bend::default() });
        assert_eq!((t.w, t.h), (z.idle.w + 16.0, z.idle.h + 3.0));
        assert_eq!(style, Some(SpringStyle::Peek));
    }
}
