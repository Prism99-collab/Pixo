//! A hue / saturation disc: hue goes round, colour deepens from the neutral centre to the rim. The disc is one
//! picture made once for its size; dragging the marker over it costs only moving one small circle.

use pixo_ui::{black, pt, white, Color, Cursor, Ease, Fit, Id, Image, Point, Rect, Stroke, Ui};

const MARKER: f32 = 18.0;
const GLIDE: f64 = 0.26;
/// A scroll is saved once the turning stops (a touchpad sends many small turns).
const COMMIT_AFTER: f64 = 0.6;

/// What the wheel did this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WheelEvent {
    /// Hue or saturation moved (a drag, a click, a scroll).
    pub picked: bool,
    /// The move was a scroll: a nudge, not a pick.
    pub scrolled: bool,
    /// The button was let go, or the scrolling stopped: save now.
    pub committed: bool,
}

#[derive(Default)]
pub struct ColorWheel {
    disc: Option<(u32, Image)>,
    from: Point,
    to: Point,
    glide_from: f64,
    placed: bool,
    scrolled_at: Option<f64>,
}

/// The disc's pixels, premultiplied BGRA, `px` on a side, with a smooth rim.
pub fn disc_pixels(px: u32) -> Vec<u8> {
    let n = px as usize;
    let mut out = vec![0u8; n * n * 4];
    let (c, rad) = ((px as f32 - 1.0) / 2.0, px as f32 / 2.0);
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = (x as f32 - c, y as f32 - c);
            let dist = (dx * dx + dy * dy).sqrt();
            let alpha = (rad - dist).clamp(0.0, 1.0);
            if alpha <= 0.0 {
                continue;
            }
            let (h, s) = pick_at(pt(dx, dy), rad);
            let k = Color::from_hsv(h, s, 1.0);
            let at = (y * n + x) * 4;
            out[at] = (k.b * alpha * 255.0).round() as u8;
            out[at + 1] = (k.g * alpha * 255.0).round() as u8;
            out[at + 2] = (k.r * alpha * 255.0).round() as u8;
            out[at + 3] = (alpha * 255.0) as u8;
        }
    }
    out
}

/// Where a hue and a saturation sit on a disc of this radius, from its centre.
pub fn spot(hue: f32, sat: f32, radius: f32) -> Point {
    let a = hue.to_radians();
    pt(a.cos() * sat * radius, a.sin() * sat * radius)
}

/// The hue (0..360) and saturation (0..1) under a point given from the disc's centre.
pub fn pick_at(d: Point, radius: f32) -> (f32, f32) {
    let hue = d.y.atan2(d.x).to_degrees().rem_euclid(360.0);
    (hue, ((d.x * d.x + d.y * d.y).sqrt() / radius.max(0.5)).min(1.0))
}

impl ColorWheel {
    /// Draws the disc in `r` and its marker at `hue` / `sat`, filled with `fill`.
    /// `glide`: the marker travels to a new place (a new target, a preset) instead of being put there.
    /// `scroll`: the wheel fine-tunes (off for a colour left on Auto: a stray scroll must not fix it).
    pub fn show(&mut self, ui: &mut Ui, id: Id, r: Rect, hue: &mut f32, sat: &mut f32, fill: Color, glide: bool, scroll: bool) -> WheelEvent {
        let event = self.interact(ui, id, r, hue, sat, scroll);
        let color = if event.picked { Color::from_hsv(*hue, *sat, fill.to_hsv().2) } else { fill };
        self.draw(ui, id, r, *hue, *sat, color, glide);
        event
    }

    pub(crate) fn interact(&mut self, ui: &mut Ui, id: Id, r: Rect, hue: &mut f32, sat: &mut f32, scroll: bool) -> WheelEvent {
        let mut out = WheelEvent::default();
        let d = r.w.min(r.h);
        let disc = Rect::centered(r.center(), d, d);
        let radius = d / 2.0;

        let m = ui.mouse();
        let offset = pt(m.x - disc.cx(), m.y - disc.cy());
        let inside = offset.x * offset.x + offset.y * offset.y <= radius * radius;
        let resp = if inside || ui.st.active == id {
            ui.drag_interact(id, disc)
        } else {
            Default::default()
        };
        if resp.hovered || resp.held {
            ui.cursor(Cursor::Hand); // shortcut: the toolkit has no cross cursor yet
        }
        if resp.held || resp.clicked {
            let (h, s) = pick_at(offset, radius);
            if (h - *hue).abs() > 1e-4 || (s - *sat).abs() > 1e-4 || resp.pressed {
                (*hue, *sat) = (h, s);
                out.picked = true;
            }
        }
        if resp.released {
            out.committed = true;
        }
        if scroll && inside {
            let step = ui.wheel_over(disc);
            if step != 0.0 {
                if ui.input.shift {
                    *sat = (*sat + step * 0.04).clamp(0.0, 1.0);
                } else {
                    *hue = (*hue + step * 4.0).rem_euclid(360.0);
                }
                out.picked = true;
                out.scrolled = true;
                self.scrolled_at = Some(ui.st.time);
            }
        }
        if let Some(at) = self.scrolled_at {
            let left = COMMIT_AFTER - (ui.st.time - at);
            if left <= 0.0 {
                self.scrolled_at = None;
                out.committed = true;
            } else {
                ui.wake_in(left);
            }
        }

        out
    }

    pub(crate) fn draw(&mut self, ui: &mut Ui, id: Id, r: Rect, hue: f32, sat: f32, fill: Color, glide: bool) {
        let d = r.w.min(r.h);
        let disc = Rect::centered(r.center(), d, d);
        let radius = d / 2.0;
        let held = ui.st.active == id;
        // Keep the raster independent of the transient opening zoom. The
        // canvas transform and inverse pointer transform already include it.
        let px = (d * ui.cv.scale()).round().max(1.0) as u32;
        if self.disc.as_ref().map(|(p, _)| *p) != Some(px) {
            // a few thousand pixels of plain arithmetic, once per size: cheaper than a thread and its wake
            self.disc = ui.cv.g.image_from_bgra(px, px, &disc_pixels(px)).map(|i| (px, i));
        }
        if let Some((_, img)) = &self.disc {
            ui.cv.image(img, disc, 0.0, 1.0, Fit::Fill);
        }
        // HSV value scales all three channels equally. Keep the texture cached
        // and dim it on the GPU, even during a continuous brightness drag.
        let value = fill.r.max(fill.g).max(fill.b);
        if value < 1.0 {
            ui.cv.fill_oval(disc, black(1.0 - value));
        }
        // a hairline round the disc: a crisp edge on any theme
        ui.cv.stroke_oval(disc, white(0.15), &Stroke::new(1.0));

        // the marker: put where the colour is, or gliding there
        let now = ui.st.time;
        let target = spot(hue, sat, radius);
        if target != self.to || !self.placed {
            let shown = self.marker_at(now);
            self.from = if glide && self.placed && !held && !ui.st.reduce_motion { shown } else { target };
            self.to = target;
            self.glide_from = now;
            self.placed = true;
        }
        let at = self.marker_at(now);
        if at != self.to {
            ui.animate();
        }
        let grow = ui.tween(pixo_ui::mix(id, 1), if held { 1.25 } else { 1.0 }, 0.14, Ease::OutCubic);
        let m = Rect::centered(pt(disc.cx() + at.x, disc.cy() + at.y), MARKER * grow, MARKER * grow);
        ui.cv.glow_rrect(m.offset(0.0, 1.0), m.w / 2.0, black(0.55), 3.0);
        ui.cv.fill_oval(m, fill.a(1.0));
        ui.cv.stroke_oval(m, Color::WHITE, &Stroke::new(2.5));
    }

    fn marker_at(&self, now: f64) -> Point {
        let t = Ease::OutCubic.at(((now - self.glide_from) / GLIDE).clamp(0.0, 1.0) as f32);
        if t >= 1.0 { return self.to; }
        pt(self.from.x + (self.to.x - self.from.x) * t, self.from.y + (self.to.y - self.from.y) * t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_disc_is_round_and_white_at_its_centre() {
        let px = 64u32;
        let p = disc_pixels(px);
        assert_eq!(p.len(), (px * px * 4) as usize);
        assert_eq!(p[3], 0, "the corner is clear");
        let mid = ((px / 2) * px + px / 2) as usize * 4;
        assert_eq!(p[mid + 3], 255);
        assert!(p[mid] > 235 && p[mid + 1] > 235 && p[mid + 2] > 235, "nearly white at the centre");
        // right of centre: hue 0, red
        let right = ((px / 2) * px + px - 3) as usize * 4;
        assert!(p[right + 2] > 250 && p[right] < 30 && p[right + 1] < 30);
    }

    #[test]
    fn sampled_pixels_match_pointer_at_multiple_scales() {
        for px in [152u32, 190, 228, 304] {
            let pixels = disc_pixels(px);
            for (i, bgra) in pixels.chunks_exact(4).enumerate() {
                if bgra[3] != 255 { continue; }
                let dip = |v: u32| (v as f32 + 0.5) * 152. / px as f32 - 76.;
                let offset = pt(dip(i as u32 % px), dip(i as u32 / px));
                let (h, s) = pick_at(offset, 76.);
                let c = Color::from_hsv(h, s, 1.);
                for (byte, channel) in bgra.iter().zip([c.b, c.g, c.r]) {
                    assert!((*byte as f32 - channel * 255.).abs() <= 0.51);
                }
            }
        }
    }

    #[test]
    fn dark_panel_and_near_neutral_colors_round_trip() {
        for hex in ["#610043", "#020003", "#DFDFE0", "#000000", "#FFFFFF"] {
            let (h, s, v) = Color::parse(hex).unwrap().to_hsv();
            let (h, s) = pick_at(spot(h, s, 76.), 76.);
            assert_eq!(Color::from_hsv(h, s, v).to_hex(), hex);
        }
    }

    #[test]
    fn a_spot_picks_back_what_put_it_there() {
        for (h, s) in [(0.0, 1.0), (90.0, 0.5), (200.0, 0.25), (359.0, 0.8)] {
            let (h2, s2) = pick_at(spot(h, s, 76.0), 76.0);
            assert!((h - h2).abs() < 0.01 && (s - s2).abs() < 0.001, "{h} {s} -> {h2} {s2}");
        }
        // past the rim: full colour, never more
        assert_eq!(pick_at(pt(500.0, 0.0), 76.0).1, 1.0);
    }
}
