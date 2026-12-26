//! The page's own instruments: up to five minutes of history, a thin scale with its limit mark, a big readout with
//! its unit. Drawn the same in every theme, with the theme's ink; Neon gets cut plates and cyan traces.

use pixo_kit::theme::{NEON_CYAN, NEON_YELLOW};
use pixo_kit::{fill_shape, sys, Theme};
use pixo_ui::{pt, rect, stop, Color, Id, Paint, PathBuilder, Point, Rect, Stroke, Ui};

use crate::fmt::Level;

use pixo_hw::monitor::CHART_MS;
use std::collections::VecDeque;

/// Two extrema per 2.5 s bucket keep short spikes visible without building
/// thousands of Béziers on every frame. Keep the two live samples untouched.
const BUCKET_MS: u64 = 2500;
const BUCKETS: usize = (CHART_MS / BUCKET_MS) as usize + 3;
const SPAN: usize = BUCKETS * 2 + 2;
pub const GAP_MS: u64 = 15_000;

#[derive(Clone, Copy, Debug)]
struct Reading {
    ms: u64,
    value: f32,
}

#[derive(Clone, Debug)]
struct Bucket {
    lo: Reading,
    hi: Reading,
}

impl Bucket {
    fn points(&self) -> impl Iterator<Item = Reading> {
        let (a, b) = if self.lo.ms <= self.hi.ms { (self.lo, self.hi) } else { (self.hi, self.lo) };
        std::iter::once(a).chain((a.ms != b.ms).then_some(b))
    }
}

#[derive(Clone, Debug, Default)]
pub struct Series {
    past: VecDeque<Bucket>,
    previous: Option<Reading>,
    latest: Option<Reading>,
    first_ms: u64,
    top: f32,
}

impl Series {
    pub fn push_at(&mut self, ms: u64, x: f32) {
        if self.latest.is_some_and(|t| ms.saturating_sub(t.ms) > GAP_MS) {
            self.clear();
        }
        if self.latest.is_none() {
            self.first_ms = ms;
        }
        if let Some(old) = self.previous {
            match self.past.back_mut() {
                Some(b) if b.lo.ms / BUCKET_MS == old.ms / BUCKET_MS => {
                    if old.value < b.lo.value { b.lo = old; }
                    if old.value >= b.hi.value { b.hi = old; }
                }
                _ => self.past.push_back(Bucket { lo: old, hi: old }),
            }
        }
        // Keep the bucket just outside the viewport for the left-edge segment.
        while self.past.len() > BUCKETS
            || self.past.get(1).is_some_and(|b| ms.saturating_sub(b.hi.ms.max(b.lo.ms)) > CHART_MS)
        {
            self.past.pop_front();
        }
        self.previous = self.latest.replace(Reading { ms, value: x.max(0.) });
        let want = self.peak() * 1.15;
        self.top = if self.top <= 0.0 { want } else { self.top + (want - self.top) * if want > self.top { 0.6 } else { 0.2 } };
    }

    pub fn clear(&mut self) {
        self.past.clear();
        self.previous = None;
        self.latest = None;
        self.top = 0.0;
    }

    fn points(&self) -> impl Iterator<Item = Reading> + '_ {
        self.past.iter().flat_map(Bucket::points).chain(self.previous).chain(self.latest)
    }

    pub fn is_empty(&self) -> bool {
        self.latest.is_none()
    }

    /// Interpolate only the display. Warnings and thresholds always use raw data.
    pub fn display(&self, value: f32, glide: f32) -> f32 {
        let Some(prev) = self.previous else { return value };
        value + (prev.value - value) * glide * glide * (3. - 2. * glide)
    }

    pub fn peak_in(&self, window_ms: u64) -> f32 {
        let Some(last) = self.latest else { return 0. };
        self.points().filter(|s| last.ms.saturating_sub(s.ms) <= window_ms)
            .map(|s| s.value).fold(0., f32::max)
    }

    fn peak(&self) -> f32 {
        let recent = self.latest.into_iter().chain(self.previous).map(|r| r.value).fold(0., f32::max);
        self.past.iter().map(|b| b.hi.value).fold(recent, f32::max)
    }

    pub fn top(&self, floor: f32) -> f32 {
        self.top.max(floor)
    }

    pub fn still(&self) -> bool {
        let Some(a) = self.latest else { return true };
        self.points().all(|b| (a.value - b.value).abs() < 0.05)
    }
}

pub fn severity(base: Color, value: f32, warm: f32, hot: f32) -> Color {
    if value >= hot { pixo_ui::rgb(0xFF5464) }
    else if value >= warm { pixo_ui::rgb(0xFFBA55) }
    else { base }
}

/// The page's inks on a theme.
pub struct Pal {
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
        dim: th.dim,
        trace: if neon { NEON_CYAN } else { th.accent },
        readout: if neon { NEON_YELLOW } else { th.ink },
        warm: pixo_ui::rgb(0xFFBA55),
        hot: pixo_ui::rgb(0xFF5464),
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
    pub window_ms: Option<u64>,
    pub thresholds: Option<(f32, f32)>,
    pub dashed: bool,
}

/// A smooth line through the readings, the newest at the right edge.
pub fn trace(ui: &mut Ui, r: Rect, t: &Trace) {
    let top = t.top.max(0.0001);
    let y_of = |v: f32| r.bottom() - 1.5 - (r.h - 4.0) * (v / top).clamp(0.0, 1.0);
    if let Some(limit) = t.limit.filter(|l| *l <= top) {
        let y = y_of(limit).round() + 0.5;
        ui.cv.line(pt(r.x + 4.0, y), pt(r.right() - 4.0, y), t.color.mix(Color::WHITE, 0.3).a(0.45), &Stroke::new(1.0).dash(&[2.0, 3.0], 0.0));
    }
    let Some(end) = t.data.latest else { return };
    let step = t.data.previous.map_or(0, |prev| end.ms.saturating_sub(prev.ms));
    let slide = t.glide * step as f32;
    // Give a cold start a full minute of width, then grow continuously to five.
    let window = t.window_ms.map(|v| v as f32).unwrap_or_else(||
        (end.ms.saturating_sub(t.data.first_ms) as f32 - slide).clamp(60_000., CHART_MS as f32));
    let mut p = [pt(0., 0.); SPAN];
    let mut n = 0;
    for sample in t.data.points() {
        let age = end.ms.saturating_sub(sample.ms) as f32 - slide;
        // Keep one point before the left edge to draw the incoming segment.
        if age > window && n > 0 { n = 0; }
        p[n] = pt(r.right() - age * r.w / window, y_of(sample.value));
        n += 1;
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
            let stroke = if t.dashed { Stroke::round(1.5).dash(&[3., 2.], 0.) }
                else { Stroke::round(if r.h >= 40. { 1.8 } else { 1.5 }) };
            let ink = if let Some((warm, hot)) = t.thresholds {
                // Color each recorded peak, not the entire history after a spike.
                let amber = pixo_ui::rgb(0xFFBA55);
                Paint::Linear {
                    from: pt(0., y_of(0.)), to: pt(0., y_of(top)), absolute: true,
                    stops: vec![stop(0., t.color), stop((warm - 6.) / top, t.color),
                        stop(warm / top, amber), stop((hot - 3.) / top, amber),
                        stop(hot / top, pixo_ui::rgb(0xFF5464))],
                }
            } else { Paint::from(t.color) };
            ui.cv.stroke_geom(&geo, ink, &stroke);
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
    fn selected_range_excludes_older_spikes() {
        let mut s = Series::default();
        for i in 0..61 { s.push_at(i * 1000, if i == 5 { 500. } else { 2. }); }
        assert_eq!(s.peak_in(30_000), 2.);
        assert_eq!(s.peak_in(60_000), 500.);
    }

    #[test]
    fn peak_and_dip_survive_five_minutes_at_the_fastest_cadence() {
        let mut s = Series::default();
        assert!(s.still() && s.is_empty() && s.top(1.) == 1.);
        for i in 0..=1600 {
            let value = match i { 602 => 99., 603 => -1., _ => 5. };
            s.push_at(i * 250, value);
        }
        let points: Vec<_> = s.points().collect();
        assert!(points.len() <= SPAN);
        assert!(points[0].ms <= 100_000 && points[0].ms >= 95_000);
        assert!(points.windows(2).all(|pair| pair[0].ms < pair[1].ms));
        assert!(points.iter().any(|p| p.ms == 602 * 250 && p.value == 99.));
        assert!(points.iter().any(|p| p.ms == 603 * 250 && p.value == 0.));
        assert_eq!(s.peak(), 99.);
        assert!(!s.still());
        s.clear();
        assert!(s.is_empty());
    }

    #[test]
    fn history_survives_idle_then_live_sampling_but_not_sleep() {
        let mut s = Series::default();
        for i in 0..=121 { s.push_at(i * 2500, 20.); }
        s.push_at(310_500, 20.);
        for i in 1..=800 {
            let now = 310_500 + i * 400;
            s.push_at(now, 80.);
            assert!(s.points().next().unwrap().ms <= now - CHART_MS);
            if i == 1 {
                assert_eq!(s.display(80., 0.5), 50.);
                assert_eq!(s.display(80., 0.), 80.);
            }
        }
        s.push_at(660_000, 40.);
        assert_eq!(s.points().count(), 1);
        assert_eq!(s.latest.unwrap().value, 40.);
    }

    #[test]
    fn the_scale_rises_fast_and_falls_slowly() {
        let mut s = Series::default();
        s.push_at(0, 100.);
        let peak = s.top(0.);
        assert!((peak - 115.).abs() < 0.01);
        for i in 1..=122 { s.push_at(i * 2500, 1.); }
        assert!(s.top(0.) < peak && s.top(0.) > 1.15);
        assert_eq!(s.top(500.), 500.);
        assert!(s.still());
    }
}
