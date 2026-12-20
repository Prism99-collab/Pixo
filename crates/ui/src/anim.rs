//! Motion: a real damped spring (keeps its velocity when its target changes mid-flight) and the easing
//! curves the notch uses. Values match Pixo 2 so the notch moves the way it always has.

/// The notch's named springs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpringStyle {
    Open,
    Close,
    Pop,
    Peek,
    Press,
    Page,
}

#[derive(Clone, Copy, Debug)]
pub struct Spring {
    stiffness: f32,
    damping: f32,
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
    /// When false the value is driven by someone else (a finger drag) and the spring rests.
    pub active: bool,
}

impl Spring {
    pub fn new(value: f32) -> Spring {
        let mut s = Spring { stiffness: 0.0, damping: 0.0, value, velocity: 0.0, target: value, active: true };
        s.style(SpringStyle::Pop);
        s
    }

    /// `response`: seconds for one undamped oscillation (lower = snappier). `ratio`: 1 = no bounce.
    pub fn configure(&mut self, response: f32, ratio: f32) {
        let w = 2.0 * core::f32::consts::PI / response;
        self.stiffness = w * w;
        self.damping = 2.0 * ratio * w;
    }

    pub fn style(&mut self, s: SpringStyle) {
        match s {
            SpringStyle::Open => self.configure(0.29, 0.86),
            SpringStyle::Close => self.configure(0.23, 1.0),
            SpringStyle::Pop => self.configure(0.32, 0.80),
            SpringStyle::Peek => self.configure(0.22, 0.82),
            SpringStyle::Press => self.configure(0.18, 0.9),
            SpringStyle::Page => self.configure(0.31, 0.92),
        }
    }

    pub fn snap(&mut self, v: f32) {
        self.value = v;
        self.target = v;
        self.velocity = 0.0;
    }

    /// A tenth of a pixel and barely moving is "there": the tail's last frames can't be seen and each costs a redraw.
    pub fn settled(&self) -> bool {
        (self.value - self.target).abs() < 0.1 && self.velocity.abs() < 2.5
    }

    /// Like `settled`, for values in 0..1 (opacity, progress) where a tenth is far too coarse.
    pub fn settled_fine(&self) -> bool {
        (self.value - self.target).abs() < 0.002 && self.velocity.abs() < 0.02
    }

    /// Advances by `dt` seconds; true once settled.
    pub fn step(&mut self, dt: f32) -> bool {
        self.step_with(dt, false)
    }

    pub fn step_fine(&mut self, dt: f32) -> bool {
        self.step_with(dt, true)
    }

    fn step_with(&mut self, dt: f32, fine: bool) -> bool {
        if !self.active {
            return true;
        }
        if if fine { self.settled_fine() } else { self.settled() } {
            self.value = self.target;
            self.velocity = 0.0;
            return true;
        }
        // fixed small sub-steps keep it stable on slow frames
        const H: f32 = 1.0 / 480.0;
        let mut t = 0.0;
        while t < dt {
            let step = H.min(dt - t);
            let force = -self.stiffness * (self.value - self.target) - self.damping * self.velocity;
            self.velocity += force * step;
            self.value += self.velocity * step;
            t += H;
        }
        false
    }
}

pub fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

pub fn ease_out_quart(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u * u
}

pub fn ease_in_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

pub fn ease_in_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * t
}

/// WPF's BackEase (EaseOut): overshoots by `amplitude`, then settles.
pub fn ease_out_back(t: f32, amplitude: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - (u * u * u - u * amplitude * (u * core::f32::consts::PI).sin())
}

/// Pixo's springy easing for fixed-length animations: `damping` below 1 lands with a hint of life.
pub fn spring_ease(t: f32, damping: f32) -> f32 {
    if t >= 1.0 {
        return 1.0;
    }
    if t <= 0.0 {
        return 0.0;
    }
    let z = (0.62 + 0.38 * damping.clamp(0.05, 0.99)).clamp(0.05, 0.99);
    let w0 = 6.9 / z; // the envelope decays to ~0.1 % by t = 1
    let wd = w0 * (1.0 - z * z).sqrt();
    1.0 - (-z * w0 * t).exp() * ((wd * t).cos() + z * w0 / wd * (wd * t).sin())
}

/// A curve for a timed animation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ease {
    Linear,
    OutCubic,
    OutQuart,
    InCubic,
    InOutCubic,
    OutBack(f32),
    Spring(f32),
}

impl Ease {
    pub fn at(self, t: f32) -> f32 {
        match self {
            Ease::Linear => t.clamp(0.0, 1.0),
            Ease::OutCubic => ease_out_cubic(t),
            Ease::OutQuart => ease_out_quart(t),
            Ease::InCubic => ease_in_cubic(t),
            Ease::InOutCubic => ease_in_out_cubic(t),
            Ease::OutBack(a) => ease_out_back(t, a),
            Ease::Spring(d) => spring_ease(t, d),
        }
    }
}

/// A value going from where it is to a target over a fixed time (WPF's DoubleAnimation).
#[derive(Clone, Copy, Debug)]
pub struct Tween {
    pub from: f32,
    pub to: f32,
    pub elapsed: f32,
    pub delay: f32,
    pub duration: f32,
    pub ease: Ease,
}

impl Tween {
    pub fn rest(v: f32) -> Tween {
        Tween { from: v, to: v, elapsed: 0.0, delay: 0.0, duration: 0.0, ease: Ease::Linear }
    }

    pub fn value(&self) -> f32 {
        if self.duration <= 0.0 {
            return self.to;
        }
        let t = ((self.elapsed - self.delay) / self.duration).clamp(0.0, 1.0);
        self.from + (self.to - self.from) * self.ease.at(t)
    }

    pub fn done(&self) -> bool {
        self.duration <= 0.0 || self.elapsed >= self.delay + self.duration
    }

    /// Heads for `to` from the current value; a no-op when already going there.
    pub fn go(&mut self, to: f32, seconds: f32, ease: Ease) {
        if (self.to - to).abs() < f32::EPSILON {
            return;
        }
        self.go_after(to, seconds, 0.0, ease);
    }

    pub fn go_after(&mut self, to: f32, seconds: f32, delay: f32, ease: Ease) {
        self.from = self.value();
        self.to = to;
        self.elapsed = 0.0;
        self.delay = delay;
        self.duration = seconds;
        self.ease = ease;
    }

    /// Advances by `dt`; true once finished.
    pub fn step(&mut self, dt: f32) -> bool {
        if self.done() {
            return true;
        }
        self.elapsed += dt;
        self.done()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_reaches_target_and_settles() {
        let mut s = Spring::new(0.0);
        s.style(SpringStyle::Open);
        s.target = 440.0;
        let mut frames = 0;
        while !s.step(1.0 / 144.0) {
            frames += 1;
            assert!(frames < 2000, "never settled");
        }
        assert_eq!(s.value, 440.0);
        assert!(frames > 20 && frames < 200, "open takes about half a second, took {frames} frames");
    }

    #[test]
    fn spring_keeps_velocity_when_retargeted() {
        let mut s = Spring::new(0.0);
        s.target = 100.0;
        for _ in 0..10 {
            s.step(1.0 / 60.0);
        }
        let v = s.velocity;
        s.target = 0.0;
        assert_eq!(s.velocity, v);
    }

    #[test]
    fn eases_start_at_zero_end_at_one() {
        for e in [Ease::Linear, Ease::OutCubic, Ease::OutQuart, Ease::InCubic, Ease::InOutCubic, Ease::OutBack(0.3), Ease::Spring(0.7)] {
            assert!(e.at(0.0).abs() < 1e-4, "{e:?}");
            assert!((e.at(1.0) - 1.0).abs() < 1e-4, "{e:?}");
        }
    }

    #[test]
    fn tween_runs_after_its_delay() {
        let mut t = Tween::rest(0.0);
        t.go_after(1.0, 0.2, 0.1, Ease::Linear);
        t.step(0.05);
        assert_eq!(t.value(), 0.0);
        t.step(0.15);
        assert!((t.value() - 0.5).abs() < 1e-4);
        assert!(t.step(0.2));
        assert_eq!(t.value(), 1.0);
    }
}
