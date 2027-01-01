//! In-place chart inspection. These readouts do not own a hit target, so
//! clicking a graph still opens its detail page and the wheel still scrolls.
use super::*;
use pixo_core::loc::t;

#[derive(Clone, Copy)]
pub(crate) struct Pick {
    pub at: Point,
    pub value: Option<f32>,
    pub age_ms: u64,
    pub color: Color,
}

fn age(ms: u64) -> String {
    match ms {
        0 => t("Now"),
        1..=999 => format!("−{:.1}s", ms as f32 / 1000.),
        _ => {
            let s = ms.saturating_add(500) / 1000;
            if s < 60 { format!("−{s}s") } else { format!("−{}:{:02}", s / 60, s % 60) }
        }
    }
}

impl Pick {
    fn mark(self, ui: &mut Ui, th: &Theme, r: Rect, guide: bool) {
        if guide {
            ui.cv.fill_rect(rect(self.at.x - 0.5, r.y + 2., 1., r.h - 4.), th.ink.a(0.42));
        }
        if self.value.is_some() {
            ui.cv.fill_circle(self.at, 3.3, th.sheet);
            super::marker(ui, self.at, self.color, 2.2);
        }
    }

    fn row(self, ui: &mut Ui, th: &Theme, r: Rect, value: &str) {
        let size = if r.w < 105. { 10. } else { 11. };
        let style = th.text(size).middle().trim().tabular();
        let stamp = age(self.age_ms);
        let w = (r.w * 0.36).min(42.);
        ui.cv.text(&stamp, rect(r.x, r.y, w, r.h), &style.color(th.dim));
        ui.cv.text(value, rect(r.x + w, r.y, r.w - w, r.h),
            &style.semibold().right().color(self.color.mix(th.ink, 0.25)));
    }

    pub fn footer(self, ui: &mut Ui, th: &Theme, plot: Rect, row: Rect, value: &str) {
        self.mark(ui, th, plot, true);
        self.row(ui, th, row, value);
    }

    pub fn bubble(self, ui: &mut Ui, th: &Theme, plot: Rect, value: &str) {
        self.mark(ui, th, plot, true);
        let r = badge(plot, self.at, 102., 20.);
        plate(ui, th, r);
        self.row(ui, th, r.inset_xy(6., 0.), value);
    }
}

// Follow the sample until the edge. On short plots move the label away
// vertically when there's no space on either side of the marker.
fn badge(plot: Rect, anchor: Point, width: f32, height: f32) -> Rect {
    let w = width.min((plot.w - 4.).max(0.));
    let h = if plot.w < 2. * (w + 10.) {
        height.min(plot.h * 0.5 - 6.)
    } else {
        height.min(plot.h - 4.)
    }.max(0.);
    let x = if anchor.x < plot.cx() { anchor.x + 8. } else { anchor.x - 8. - w };
    let left = plot.x + 2.;
    let x = x.clamp(left, (plot.right() - w - 2.).max(left));
    // Keep a steady baseline over noisy traces unless the box would cover the point.
    let overlaps = anchor.x + 4. > x && anchor.x - 4. < x + w;
    let y = if overlaps && anchor.y <= plot.cy() { plot.bottom() - h - 2. } else { plot.y + 2. };
    rect(x, y, w, h)
}

fn plate(ui: &mut Ui, th: &Theme, r: Rect) {
    let radius = th.radius(5.);
    ui.cv.fill_rrect(r, radius, th.sheet.a(0.97));
    ui.cv.stroke_rrect(r.inset(0.5), radius, th.ink.a(0.16), 1.);
}

/// The history preserves independent peaks in each direction. Their times
/// can differ, so each rate gets its own timestamp and point on the curve.
pub fn network(ui: &mut Ui, th: &Theme, plot: Rect, picks: [Option<Pick>; 2], compact: Option<[Rect; 2]>) -> bool {
    let Some(first) = picks[0].or(picks[1]) else { return false };
    // Upload and download peaks can sit on opposite sides of the cursor.
    // Draw both points underneath the label so neither masks the other rate.
    for (i, pick) in picks.into_iter().enumerate() {
        if let Some(pick) = pick { pick.mark(ui, th, plot, i == 0 || picks[0].is_none()); }
    }
    let rows = compact.unwrap_or_else(|| {
        let r = badge(plot, first.at, 136., 40.);
        plate(ui, th, r);
        let row = rect(r.x + 7., r.y + 2., r.w - 14., 18.);
        [row, row.offset(0., 18.)]
    });
    for (i, pick) in picks.into_iter().enumerate() {
        let Some(pick) = pick else { continue };
        let arrow = if i == 0 { "↓" } else { "↑" };
        let rate = pick.value.map_or_else(|| crate::fmt::DASH.to_string(), |v| crate::fmt::speed_text(v as f64));
        pick.row(ui, th, rows[i], &format!("{arrow} {rate}"));
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badges_fit_at_every_edge_and_move_off_the_marker() {
        for (w,h,bw,bh) in [(112.,44.,102.,20.),(222.,62.,102.,20.),(332.,38.,102.,20.),(332.,78.,136.,40.)] {
            let r = rect(21., 45., w, h);
            for x in [r.x, r.cx(), r.right()] {
                for y in [r.y, r.cy(), r.bottom()] {
                    let p = pt(x,y);
                    let b = badge(r,p,bw,bh);
                    assert!(b.x >= r.x && b.right() <= r.right() && b.y >= r.y && b.bottom() <= r.bottom());
                    assert!(!b.contains(p));
                }
            }
        }
    }
}
