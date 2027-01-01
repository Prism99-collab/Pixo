//! The page's own instruments: up to five minutes of history, a thin scale with its limit mark, a big readout with
//! its unit. Drawn the same in every theme, with the theme's ink; Neon gets cut plates and cyan traces.

use pixo_kit::theme::{NEON_CYAN, NEON_YELLOW};
use pixo_kit::{fill_shape, sys, Theme};
use pixo_ui::{pt, rect, stop, Color, Id, Paint, PathBuilder, Point, Rect, Stroke, Ui};

use crate::fmt::Level;

use pixo_hw::monitor::CHART_MS;
use std::collections::VecDeque;

pub(super) mod inspect;
use inspect::Pick;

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

/// Leave the trace some breathing room, especially at 0% and 100%.
pub(super) fn plot_area(r: Rect) -> Rect {
    r.inset_xy(4., if r.h < 32. { 3. } else { 4. })
}

pub fn grid(ui: &mut Ui, th: &Theme, r: Rect, hue: Color) {
    let area = plot_area(r);
    let tint = hue.mix(th.ink, 0.35);
    ui.cv.fill_rrect(r, 6., tint.a(0.044));
    let rows = if r.h < 32. { 2 } else { 4 };
    for i in 1..rows {
        let y = (area.y + area.h * i as f32 / rows as f32).round();
        ui.cv.fill_rect(rect(area.x, y, area.w, 1.), tint.a(if i * 2 == rows { 0.13 } else { 0.07 }));
    }
    if r.w > 140. {
        let cols = if r.w > 300. { 6 } else { 4 };
        for i in 1..cols {
            let x = (area.x + area.w * i as f32 / cols as f32).round();
            ui.cv.fill_rect(rect(x, area.y, 1., area.h), tint.a(0.075));
        }
    }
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

/// Project only the visible interval plus one sample to the left. Collapse flat
/// spans into their two endpoints without rounding or dropping brief spikes.
fn project(t: &Trace, area: Rect, end: Reading, p: &mut [Point; SPAN], cursor: Option<f32>) -> (usize, Option<Pick>) {
    let step = t.data.previous.map_or(0, |prev| end.ms.saturating_sub(prev.ms));
    let slide = t.glide * step as f32;
    let window = t.window_ms.map(|v| v as f32).unwrap_or_else(||
        (end.ms.saturating_sub(t.data.first_ms) as f32 - slide).clamp(60_000., CHART_MS as f32));
    let dx = area.w / window;
    let dy = area.h / t.top.max(0.0001);
    let cursor = cursor.map(|x| x.clamp(area.x, area.right()));
    let mut selected = None;
    let mut closest = f32::INFINITY;
    let mut n = 0;
    for sample in t.data.points() {
        let age = end.ms.saturating_sub(sample.ms) as f32 - slide;
        if age > window { n = 0; }
        // Anchor the newest point to the visible edge and use the same
        // interpolation as the digits. It used to slide outside the clip.
        let v = if age <= 0. { t.data.display(end.value, t.glide) } else { sample.value };
        let next = pt(area.right() - age.max(0.) * dx, area.bottom() - (v * dy).clamp(0., area.h));
        // Select measured points before flat runs are collapsed. Never inspect
        // the off-screen anchor or extrapolate into a new chart's empty past.
        if let Some(x) = cursor {
            let distance = (x - next.x).abs();
            if age <= window && distance <= closest {
                let color = t.thresholds.map_or(t.color, |(warm, hot)| severity(t.color, v, warm, hot));
                selected = Some(Pick { at: next, value: Some(v), age_ms: end.ms.saturating_sub(sample.ms), color });
                closest = distance;
            }
        }
        if n >= 2 && p[n-2].y == next.y && p[n-1].y == next.y { n -= 1; }
        p[n] = next;
        n += 1;
    }
    if let Some(x) = cursor.filter(|x| x + 3. < p[0].x) {
        selected = Some(Pick {
            at: pt(x, area.cy()), value: None,
            age_ms: ((area.right() - x) / dx + slide).round() as u64, color: t.color,
        });
    }
    (n, selected)
}

pub fn marker(ui: &mut Ui, at: Point, ink: Color, radius: f32) {
    ui.cv.fill_circle(at, radius * 1.8, ink.a(0.20));
    ui.cv.fill_circle(at, radius, ink.mix(Color::WHITE, 0.17));
}

/// Fill and stroke the same Direct2D geometry. Put the three closing edges
/// outside the clip so only the reading curve is outlined.
pub fn trace(ui: &mut Ui, r: Rect, t: &Trace) -> Option<Pick> {
    let area = plot_area(r);
    let top = t.top.max(0.0001);
    let y_of = |v: f32| area.bottom() - area.h * (v / top).clamp(0., 1.);
    if let Some(limit) = t.limit.filter(|l| *l <= top) {
        let y = y_of(limit);
        ui.cv.line(pt(area.x, y), pt(area.right(), y), t.color.mix(Color::WHITE, 0.35).a(0.47),
            &Stroke::new(1.).dash(&[2., 3.], 0.));
    }
    let end = t.data.latest?;
    let mut p = [pt(0., 0.); SPAN];
    let cursor = (ui.input.mouse_in && ui.contains_mouse(r)).then(|| ui.mouse().x);
    let (n, selected) = project(t, area, end, &mut p, cursor);
    let last = p[n-1];
    let tint = t.thresholds.map_or(t.color, |(warm, hot)| severity(t.color, t.data.display(end.value, t.glide), warm, hot));
    if n > 1 && last.x > p[0].x {
        let stroke = if t.dashed { Stroke::round(1.35).dash(&[3., 2.], 0.) }
            else { Stroke::round(if r.h >= 40. { 1.75 } else { 1.45 }) };
        let clip = Rect::from_ltrb(area.x.max(p[0].x), r.y, last.x, area.bottom() + 1.);
        ui.push_clip(clip);
        let wash = || Paint::Linear {
            from: pt(0., r.y), to: pt(0., area.bottom()), absolute: true,
            stops: vec![stop(0., t.color.a(0.39)), stop(1., t.color.a(0.025))],
        };
        if n == 2 && p[0].y == last.y {
            if t.fill {
                ui.cv.fill_rect(Rect::from_ltrb(clip.x, last.y, last.x, clip.bottom()), wash());
            }
            ui.cv.line(p[0], last, tint, &stroke);
        } else if let Some(mut b) = PathBuilder::new(ui.cv.g) {
            b.move_to(p[0]);
            for i in 0..n-1 {
                let (p1, p2) = (p[i], p[i+1]);
                if p1.y == p2.y || p2.x - p1.x < 0.7 {
                    b.line_to(p2);
                    continue;
                }
                let (p0, p3) = (p[i.saturating_sub(1)], p[(i+2).min(n-1)]);
                let keep = |y: f32| y.clamp(p1.y.min(p2.y), p1.y.max(p2.y));
                let dx = (p2.x - p1.x) / 3.;
                b.cubic_to(pt(p1.x + dx, keep(p1.y + (p2.y - p0.y) / 6.)), pt(p2.x - dx, keep(p2.y - (p3.y - p1.y) / 6.)), p2);
            }
            if t.fill {
                b.line_to(pt(last.x + 2., last.y)).line_to(pt(last.x + 2., r.bottom()))
                    .line_to(pt(p[0].x - 2., r.bottom())).line_to(pt(p[0].x - 2., p[0].y)).close();
            }
            if let Some(geo) = b.finish() {
                if t.fill { ui.cv.fill_geom(&geo, wash()); }
                let ink = if let Some((warm, hot)) = t.thresholds.filter(|(warm, _)| geo.bounds.y <= y_of(*warm - 6.)) {
                    let amber = pixo_ui::rgb(0xFFBA55);
                    Paint::Linear {
                        from: pt(0., area.bottom()), to: pt(0., area.y), absolute: true,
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
    marker(ui, last, tint, if r.h < 32. || t.dashed { 1.65 } else { 2.2 });
    selected
}

/// A thin scale that fills to `v` (0..1), with a mark at `limit`. `None`: the track alone.
pub fn meter(ui: &mut Ui, th: &Theme, id: Id, r: Rect, v: Option<f32>, color: Color, limit: Option<f32>) {
    let rad = if th.is_neon() { 1. } else { r.h / 2.0 };
    ui.cv.fill_rrect(r, rad, th.track.a(th.track.a * 0.7));
    if let Some(v) = v {
        let v = ui.spring_fine(id, v.clamp(0.0, 1.0), 0.32, 1.0).clamp(0.0, 1.0);
        if v > 0.004 {
            // A 1% reading should not look like a full thumb-width of charge.
            let width = (r.w * v).max(1.);
            let bar = rect(r.x, r.y, width, r.h);
            if r.h >= 4. && width >= 8. {
                ui.cv.fill_rrect(bar, rad, Paint::horizontal(&[
                    stop(0., color.a(0.63)), stop(1., color.mix(th.ink, 0.15)),
                ]));
            } else {
                ui.cv.fill_rrect(bar, rad.min(width * 0.5), color);
            }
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
    fn chart_tip_follows_readout_and_never_leaves_the_plot() {
        let mut s = Series::default();
        s.push_at(0, 0.);
        s.push_at(400, 100.);
        let area = plot_area(rect(0., 0., 100., 42.));
        let mut points = [Point::default(); SPAN];
        for glide in [1., 0.8, 0.5, 0.1, 0.] {
            let t = Trace { data:&s, top:100., color:Color::WHITE, fill:true, limit:None,
                glide, window_ms:None, thresholds:None, dashed:false };
            let (n, _) = project(&t, area, s.latest.unwrap(), &mut points, None);
            let tip = points[n-1];
            assert_eq!(tip.x, area.right());
            assert!((tip.y - (area.bottom() - area.h * s.display(100., glide) / 100.)).abs() < 0.001);
            assert!(tip.y >= area.y && tip.y <= area.bottom());
        }
    }

    #[test]
    fn flat_history_becomes_one_segment_but_keeps_one_sample_spikes() {
        let mut s = Series::default();
        let area = rect(0.,0.,100.,100.);
        let mut points = [Point::default(); SPAN];
        for i in 0..=1200 { s.push_at(i * 250, 5.); }
        for expected in [2, 5] {
            let t = Trace { data:&s, top:100., color:Color::WHITE, fill:true, limit:None,
                glide:0., window_ms:None, thresholds:None, dashed:false };
            let (n, _) = project(&t, area, s.latest.unwrap(), &mut points, None);
            assert_eq!(n, expected);
            assert!(points[0].x <= 0.001);
            assert_eq!(points[n-1], pt(100.,95.));
            if n > 2 { assert_eq!(points[2].y, 0.); }
            s.push_at(300250,100.);
            s.push_at(300500,5.);
            s.push_at(300750,5.);
        }
    }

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

#[cfg(test)]
mod inspection_tests {
    use super::*;

    #[test]
    fn no_reading_is_invented_before_the_first_sample() {
        let mut s = Series::default();
        s.push_at(10_000, 18.);
        s.push_at(10_400, 42.);
        let t = Trace { data: &s, top: 100., color: Color::WHITE, fill: true, limit: None,
            glide: 0.5, window_ms: Some(30_000), thresholds: None, dashed: false };
        let mut p = [Point::default(); SPAN];
        let area = rect(10., 20., 300., 100.);
        let pick = project(&t, area, s.latest.unwrap(), &mut p, Some(area.x)).1.unwrap();
        assert!(pick.value.is_none());
        let pick = project(&t, area, s.latest.unwrap(), &mut p, Some(area.right())).1.unwrap();
        assert_eq!(pick.value, Some(30.));
        assert_eq!(pick.at, pt(area.right(), 90.));
        assert_eq!(pick.age_ms, 0);
    }

    #[test]
    fn inspect_retained_points_across_flat_spans_and_zoomed_spikes() {
        let mut s = Series::default();
        for i in 0..=1200 { s.push_at(i * 250, if i == 1176 { 99. } else { 7. }); }
        let area = rect(0., 0., 300., 100.);
        let mut p = [Point::default(); SPAN];
        for window in [30_000, 60_000, 300_000] {
            let trace = Trace { data: &s, top: 100., color: Color::WHITE, fill: true, limit: None,
                glide: 0., window_ms: Some(window), thresholds: Some((75., 90.)), dashed: false };
            let x = area.right() - 6_000. * area.w / window as f32;
            let (count, pick) = project(&trace, area, s.latest.unwrap(), &mut p, Some(x));
            let pick = pick.unwrap();
            assert!(count < 10);
            assert_eq!(pick.age_ms, 6_000);
            assert_eq!(pick.value, Some(99.));
            assert_eq!(pick.at.y, 1.);
            let mid = project(&trace, area, s.latest.unwrap(), &mut p, Some(area.cx())).1.unwrap();
            assert_eq!(mid.age_ms, window / 2);
            assert_eq!(mid.value, Some(7.));
        }
    }
}
