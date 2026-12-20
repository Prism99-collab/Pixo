//! The album cover as a record on a turntable: the art on a round record that turns while the music plays (one
//! turn every 14 s), a tonearm that swings onto it and lifts off at pause, a glow in the album's own colour that
//! pulses with the music. Neon wears a dashed HUD ring with a yellow tick turning the other way; the other themes
//! a thin ring in the song's colour. Drawn in a 64 × 64 box (as on Home) scaled to fit.

use pixo_kit::theme::{NEON_CYAN, NEON_YELLOW};
use pixo_kit::Theme;
use pixo_ui::{argb, pt, rect, rgb, stop, Canvas, Color, Image, Paint, PathBuilder, Rect, Stroke};

/// Degrees a second at full speed: one turn every 14 s.
pub const FULL_SPEED: f32 = 360.0 / 14.0;

/// What moves on the record, kept between frames.
#[derive(Clone, Copy, Debug)]
pub struct Spin {
    pub angle: f32,
    pub speed: f32,
    pub hud: f32,
}

impl Default for Spin {
    fn default() -> Self {
        Spin { angle: 0.0, speed: 0.0, hud: 205.0 } // (the tick starts away from the tonearm)
    }
}

impl Spin {
    /// Like a turntable: up to speed in a second when the music starts, coasting to a stop in 1.3 s at pause.
    /// Returns true while anything still turns.
    pub fn step(&mut self, dt: f32, playing: bool) -> bool {
        let target = if playing { FULL_SPEED } else { 0.0 };
        let rate = if playing { FULL_SPEED / 1.0 } else { FULL_SPEED / 1.3 };
        if self.speed < target {
            self.speed = (self.speed + rate * dt).min(target);
        } else {
            self.speed = (self.speed - rate * dt).max(target);
        }
        self.angle = (self.angle + self.speed * dt).rem_euclid(360.0);
        if playing {
            self.hud = (self.hud - 12.0 * dt).rem_euclid(360.0); // the other way, one turn in 30 s
        }
        self.speed > 0.0
    }
}

pub struct Look<'a> {
    pub art: Option<&'a Image>,
    /// The song's colour (the ring and the glow).
    pub color: Color,
    pub spin: Spin,
    /// The tonearm: 0 on the record, 1 lifted off.
    pub lifted: f32,
    /// 0..1, the music's pulse.
    pub beat: f32,
    pub playing: bool,
}

pub fn draw(cv: &mut Canvas, th: &Theme, into: Rect, look: &Look) {
    let k = into.w.min(into.h) / 64.0;
    if k <= 0.0 {
        return;
    }
    let neon = th.is_neon();
    cv.push_translate(into.cx() - 32.0 * k, into.cy() - 32.0 * k);
    cv.push_scale(k, k, pt(0.0, 0.0));
    let c = pt(32.0, 32.0);
    let col = look.color;

    // the glow: a ring of light just outside the record, breathing with the sound
    let glow = Paint::radial(&[stop(0.52, col.a(0.0)), stop(0.62, col.a(0.4)), stop(0.78, col.a(0.133)), stop(1.0, col.a(0.0))]);
    let gs = 44.0 * (1.0 + 0.09 * look.beat);
    cv.push_alpha(if look.playing { 0.5 + 0.5 * look.beat } else { 0.7 });
    cv.fill_circle(c, gs, &glow);
    cv.pop();

    // the HUD ring and its tick
    cv.push_rotate(look.spin.hud, c);
    let ring = Stroke::new(1.2);
    if neon {
        cv.stroke_circle(c, 31.4, NEON_CYAN.a(0.55), &ring.dash(&[5.0, 3.0], 0.0));
    } else {
        cv.stroke_circle(c, 31.4, col.a(0.44), &ring);
    }
    cv.stroke_path("M 52.2,7.95 A 31.4,31.4 0 0 1 61.5,21.26", pt(0.0, 0.0), 1.0, if neon { NEON_YELLOW } else { argb(0xD0FFFFFF) }, &Stroke::new(2.2));
    cv.pop();

    // the record
    let disc = rect(5.0, 5.0, 54.0, 54.0);
    cv.push_rotate(look.spin.angle, c);
    match look.art {
        Some(img) => cv.image_oval(img, disc, 1.0),
        None => {
            cv.fill_oval(disc, rgb(0x0A0F14)); // a blank record: just the grooves
            for r in [24.5, 19.5, 14.5, 9.5] {
                cv.stroke_circle(c, r, argb(0x12FFFFFF), &Stroke::new(0.6));
            }
        }
    }
    cv.pop();
    for (r, a) in [(26.5, 0x30), (21.5, 0x22), (16.5, 0x1C)] {
        cv.stroke_circle(c, r, Color::BLACK.a(a as f32 / 255.0), &Stroke::new(1.0));
    }
    // the light stays put while the record turns under it
    cv.fill_oval(disc, Paint::diagonal(&[stop(0.0, argb(0x30FFFFFF)), stop(0.42, argb(0x00FFFFFF)), stop(0.62, argb(0x00FFFFFF)), stop(1.0, argb(0x16FFFFFF))]));
    cv.fill_circle(c, 6.0, rgb(0x05080C));
    cv.stroke_circle(c, 5.4, if neon { NEON_CYAN.a(0.69) } else { argb(0x50FFFFFF) }, &ring);
    cv.fill_circle(c, 1.75, if neon { NEON_YELLOW } else { th.c(rgb(0xE8E8EC)) });

    // the tonearm: from its pivot at the top right, down onto the record
    let (arm, head, pivot, pivot_edge, edge_w) = if neon {
        (NEON_CYAN.a(0.88), NEON_YELLOW, rgb(0x05080C), NEON_CYAN, 1.2)
    } else {
        (th.c(rgb(0xC9CDD6)), th.c(rgb(0xE8E8EC)), th.c(rgb(0x3A3C42)), th.c(rgb(0xC9CDD6)), 1.0)
    };
    cv.push_rotate(-30.0 * look.lifted, pt(58.0, 5.0));
    if let Some(mut b) = PathBuilder::new(cv.g) {
        b.move_to(pt(58.0, 5.0)).line_to(pt(57.0, 20.0)).line_to(pt(47.0, 37.0));
        if let Some(geo) = b.finish() {
            cv.stroke_geom(&geo, arm, &Stroke::round(1.8));
        }
    }
    cv.push_rotate(35.0, pt(46.75, 38.25));
    cv.fill_rrect(rect(44.5, 35.0, 4.5, 6.5), if neon { 0.0 } else { 1.0 }, head);
    cv.pop();
    cv.fill_circle(pt(58.0, 5.0), 3.5, pivot);
    cv.stroke_circle(pt(58.0, 5.0), 3.5 - edge_w / 2.0, pivot_edge, &Stroke::new(edge_w));
    cv.pop();

    cv.pop();
    cv.pop();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_record_spins_up_and_coasts_down() {
        let mut s = Spin::default();
        for _ in 0..60 {
            s.step(1.0 / 60.0, true);
        }
        assert!((s.speed - FULL_SPEED).abs() < 0.01);
        let at = s.angle;
        let mut frames = 0;
        while s.step(1.0 / 60.0, false) {
            frames += 1;
            assert!(frames < 200, "it must stop");
        }
        assert!((70..=85).contains(&frames)); // about 1.3 s
        assert!(s.angle > at && s.angle - at < 20.0);
    }
}
