//! The page's own instruments: a trace of the last minute, a thin scale with its limit mark, a big readout with
//! its unit. Drawn the same in every theme, with the theme's ink; Neon gets cut plates and cyan traces.

use pixo_kit::theme::{NEON_CYAN, NEON_YELLOW};
use pixo_kit::{fill_shape, sys, Theme};
use pixo_ui::{pt, rect, stop, Color, Id, Paint, PathBuilder, Point, Rect, Stroke, Ui};

use crate::fmt::Level;

/// One minute even at the sampler's minimum 250 ms spacing, plus edge points.
pub const SPAN: usize = 256;
/// Allow three background sensor intervals for late or unavailable readings.
pub const GAP_MS: u64 = 15_000;

/// The last readings of one value, oldest first.
#[derive(Clone, Debug, Default)]
pub struct Series {
    v: Vec<f32>,
    ms: Vec<u64>,
    /// The scale's top for values without a natural one (speeds, watts): up fast for a peak, slowly back down.
    top: f32,
}

impl Series {
    #[cfg(test)]
    pub fn push(&mut self, x: f32) {
        self.push_at(self.ms.last().copied().unwrap_or_default() + 200, x);
    }

    pub fn push_at(&mut self, ms: u64, x: f32) {
        if self.ms.last().is_some_and(|t| ms.saturating_sub(*t) > GAP_MS) {
            self.clear();
        }
        while self.v.len() == SPAN || self.ms.get(1).is_some_and(|t| ms.saturating_sub(*t) > 61000) {
            self.v.remove(0);
            self.ms.remove(0);
        }
        self.ms.push(ms);
        self.v.push(x.max(0.0));
        let want = self.peak() * 1.15;
        self.top = if self.top <= 0.0 { want } else { self.top + (want - self.top) * if want > self.top { 0.6 } else { 0.2 } };
    }

    pub fn clear(&mut self) {
        self.ms.clear();
        self.v.clear();
        self.top = 0.0;
    }

    pub fn len(&self) -> usize {
        self.v.len()
    }

    /// Interpolate only the display. Warnings and thresholds always use raw data.
    pub fn display(&self, value: f32, glide: f32) -> f32 {
        if glide <= 0. || self.v.len() < 2 { return value; }
        let prev = self.v[self.v.len() - 2];
        value + (prev - value) * glide * glide * (3. - 2. * glide)
    }

    #[cfg(test)]
    pub fn values(&self) -> &[f32] {
        &self.v
    }

    pub fn peak(&self) -> f32 {
        self.v.iter().copied().fold(0.0, f32::max)
    }

    /// The scale's top, at least `floor` (a trickle stays low instead of filling the chart).
    pub fn top(&self, floor: f32) -> f32 {
        self.top.max(floor)
    }

    /// Nothing moved lately: a new reading needn't glide in.
    pub fn still(&self) -> bool {
        let mut last = self.v.iter().rev();
        let Some(a) = last.next() else { return true };
        last.all(|b| (a - b).abs() < 0.05)
    }
}

/// The page's inks on a theme.
pub struct Pal {
    pub ink: Color,
    pub dim: Color,
    /// A trace, a bar's fill.
    pub trace: Color,
    /// The big numbers.
    pub readout: Color,
    pub warm: Color,
    pub hot: Color,
    pub good: Color,
}

pub fn pal(th: &Theme) -> Pal {
    let neon = th.is_neon();
    Pal {
        ink: th.ink,
        dim: th.dim,
        trace: if neon { NEON_CYAN } else { th.accent },
        readout: if neon { NEON_YELLOW } else { th.ink },
        warm: th.c(sys::ORANGE),
        hot: th.c(sys::RED),
        good: th.c(sys::GREEN),
    }
}

impl Pal {
    /// A big number's colour: the theme's own until the part runs warm.
    pub fn level(&self, l: Level) -> Color {
        match l {
            Level::Calm => self.readout,
            Level::Warm => self.warm,
            Level::Hot => self.hot,
        }
    }

    /// A small reading's colour (a temperature beside a name).
    pub fn level_soft(&self, l: Level) -> Color {
        match l {
            Level::Calm => self.dim,
            Level::Warm => self.warm,
            Level::Hot => self.hot,
        }
    }

    /// A bar's fill.
    pub fn level_fill(&self, l: Level) -> Color {
        match l {
            Level::Calm => self.trace,
            Level::Warm => self.warm,
            Level::Hot => self.hot,
        }
    }
}

/// The quiet plate a chart sits on (cut in Neon).
pub fn well(ui: &mut Ui, th: &Theme, r: Rect) {
    fill_shape(ui, th, r, th.radius(8.0), th.surface(0.07));
}

pub struct Trace<'a> {
    pub data: &'a Series,
    /// The value at the chart's top.
    pub top: f32,
    pub color: Color,
    pub fill: bool,
    /// A dashed line at this value (the warning's line).
    pub limit: Option<f32>,
    /// 1 → 0 as the newest reading slides into place.
    pub glide: f32,
}

/// A smooth line through the readings, the newest at the right edge.
pub fn trace(ui: &mut Ui, r: Rect, t: &Trace) {
    let top = t.top.max(0.0001);
    let y_of = |v: f32| r.bottom() - 1.5 - (r.h - 4.0) * (v / top).clamp(0.0, 1.0);
    if let Some(limit) = t.limit.filter(|l| *l <= top) {
        let y = y_of(limit).round() + 0.5;
        ui.cv.line(pt(r.x + 4.0, y), pt(r.right() - 4.0, y), t.color.mix(Color::WHITE, 0.3).a(0.45), &Stroke::new(1.0).dash(&[2.0, 3.0], 0.0));
    }
    let n = t.data.len();
    if n == 0 {
        return;
    }
    let times = &t.data.ms;
    let end = times[n - 1];
    let step = end.saturating_sub(times[n.saturating_sub(2)]) as f32;
    let slide = t.glide * step;

    let mut p = [pt(0., 0.); SPAN];
    for (i, value) in t.data.v.iter().enumerate() {
        let age = end.saturating_sub(times[i]) as f32 - slide;
        p[i] = pt(r.right() - age * r.w / 60000., y_of(*value));
    }
    if n == 1 {
        ui.cv.fill_circle(pt(r.right() - 2.0, p[0].y), 1.5, t.color);
        return;
    }
    // Catmull-Rom as Béziers: a curve through every reading, kept inside the chart
    let curve = |b: &mut PathBuilder| {
        b.move_to(p[0]);
        for i in 0..n - 1 {
            let (p0, p1, p2, p3) = (p[i.saturating_sub(1)], p[i], p[i + 1], p[(i + 2).min(n - 1)]);
            let keep = |y: f32| y.clamp(p1.y.min(p2.y), p1.y.max(p2.y));
            let dx = (p2.x - p1.x) / 3.;
            b.cubic_to(pt(p1.x + dx, keep(p1.y + (p2.y - p0.y) / 6.0)), pt(p2.x - dx, keep(p2.y - (p3.y - p1.y) / 6.0)), p2);
        }
    };
    ui.push_clip(r);
    if t.fill {
        if let Some(mut b) = PathBuilder::new(ui.cv.g) {
            curve(&mut b);
            b.line_to(pt(p[n - 1].x, r.bottom())).line_to(pt(p[0].x, r.bottom())).close();
            if let Some(geo) = b.finish() {
                let stops = vec![stop(0.0, t.color.a(0.26)), stop(1.0, t.color.a(0.02))];
                ui.cv.fill_geom(&geo, Paint::Linear { from: pt(0.0, r.y), to: pt(0.0, r.bottom()), stops, absolute: true });
            }
        }
    }
    if let Some(mut b) = PathBuilder::new(ui.cv.g) {
        curve(&mut b);
        if let Some(geo) = b.finish() {
            ui.cv.stroke_geom(&geo, t.color, &Stroke::round(1.4));
        }
    }
    ui.pop();
}

/// A thin scale that fills to `v` (0..1), with a mark at `limit`. `None`: the track alone.
pub fn meter(ui: &mut Ui, th: &Theme, id: Id, r: Rect, v: Option<f32>, color: Color, limit: Option<f32>) {
    let rad = if th.is_neon() { 0.0 } else { r.h / 2.0 };
    ui.cv.fill_rrect(r, rad, th.track.a(th.track.a * 0.7));
    if let Some(v) = v {
        let v = ui.spring_fine(id, v.clamp(0.0, 1.0), 0.5, 1.0).clamp(0.0, 1.0);
        if v > 0.004 {
            ui.cv.fill_rrect(rect(r.x, r.y, (r.w * v).max(r.h), r.h), rad, color);
        }
    }
    if let Some(l) = limit {
        let x = (r.x + r.w * l.clamp(0.0, 1.0)).round();
        ui.cv.fill_rect(rect(x - 0.5, r.y - 2.0, 1.0, r.h + 4.0), th.ink.a(0.6));
    }
}

/// A big number with its small unit on the same baseline. Returns the width taken.
pub fn readout(ui: &mut Ui, th: &Theme, at: Point, num: &str, unit: &str, size: f32, color: Color) -> f32 {
    let st = th.number(size).color(color);
    let w = ui.cv.text_at(num, at, &st).w;
    if unit.is_empty() {
        return w;
    }
    let small = (size * 0.4).clamp(10.0, 13.0);
    let us = th.text(small).medium().color(th.dim);
    // (both faces sit on a baseline a little over one em below their box's top)
    let uw = ui.cv.text_at(unit, pt(at.x + w + 2.0, at.y + (size - small) * 1.06), &us).w;
    w + 2.0 + uw
}

/// One fact in a row of three: a quiet label, a value, a line under it.
pub fn fact(ui: &mut Ui, th: &Theme, r: Rect, label: &str, value: &str, unit: &str, detail: &str, color: Color) {
    ui.cv.text(label, rect(r.x, r.y, r.w, 14.0), &th.text_dim(10.5).trim());
    if value.is_empty() {
        ui.cv.text(crate::fmt::DASH, rect(r.x, r.y + 16.0, r.w, 22.0), &th.number(16.0).color(th.faint));
    } else {
        readout(ui, th, pt(r.x, r.y + 16.0), value, unit, 16.0, color);
    }
    ui.cv.text(detail, rect(r.x, r.y + 40.0, r.w, 14.0), &th.text_faint(10.0).trim());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_series_keeps_a_minute() {
        let mut s = Series::default();
        assert!(s.still() && s.len() == 0 && s.top(1.0) == 1.0);
        for i in 0..SPAN + 40 {
            s.push(i as f32);
        }
        assert_eq!(s.len(), SPAN);
        assert_eq!(s.values()[0], 40.0);
        assert_eq!(s.peak(), (SPAN + 39) as f32);
        assert!(!s.still());
        s.push(-3.0); // never below zero
        assert_eq!(s.values()[SPAN - 1], 0.0);
        s.clear();
        assert_eq!(s.len(), 0);
    }

    #[test]
    fn a_minute_survives_idle_then_live_sampling_but_not_sleep() {
        let mut s = Series::default();
        for i in 0..=25 { s.push_at(i * 2500, 20.); }
        s.push_at(70500, 20.); // delayed sensor update, retain previous readings
        assert!(s.ms[0] <= 10_500);
        for i in 1..=160 {
            let now = 70500 + i * 400;
            s.push_at(now, 80.);
            assert!(s.ms[0] <= now - 60_000);
            if i == 1 {
                assert_eq!(s.display(80., 0.5), 50.);
                assert_eq!(s.display(80., 0.), 80.);
            }
        }
        s.push_at(160_000, 40.);
        assert_eq!(s.values(), &[40.]);
    }

    #[test]
    fn the_scale_rises_fast_and_falls_slowly() {
        let mut s = Series::default();
        s.push(100.0);
        let peak = s.top(0.0);
        assert!((peak - 115.0).abs() < 0.01);
        for _ in 0..SPAN {
            s.push(1.0);
        }
        // the peak has left the window: the scale came down, but not in one step
        s.push(1.0);
        assert!(s.top(0.0) < peak && s.top(0.0) >= 1.15);
        assert_eq!(s.top(500.0), 500.0);
        assert!(s.still());
    }
}
