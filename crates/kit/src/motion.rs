//! Small, input-driven movements. Draw in local coordinates without moving hit boxes.
use pixo_ui::{pt, rect, Color, Id, Point, Rect, Ui};

/// Dial angles start at twelve o'clock, as they do for Canvas::arc.
pub fn dial_point(center: Point, radius: f32, degrees: f32) -> Point {
    let (x, y) = degrees.to_radians().sin_cos();
    pt(center.x + radius * x, center.y - radius * y)
}

/// The light bead is where the reading ends, with a dark inset for contrast.
pub fn dial_tip(ui: &mut Ui, center: Point, radius: f32, end: f32, tint: Color, bg: Color) {
    let tip = dial_point(center, radius, end);
    ui.cv.fill_circle(tip, 3.6, bg);
    ui.cv.fill_circle(tip, 2.6, tint);
    ui.cv.fill_circle(tip, 1.1, Color::WHITE);
}

/// Display verified bytes only. A reset or retry retracts immediately; a
/// burst advances the front with a short highlight that fades as it catches up.
pub fn transfer(ui: &mut Ui, key: Id, r: Rect, fraction: f32, color: Color) {
    if r.w <= 0. || r.h <= 0. || !fraction.is_finite() {
        return;
    }
    let target = fraction.clamp(0., 1.);
    let shown = ui.spring_fine(key, target, 0.18, 1.);
    if shown > target || (target == 1. && shown < target) {
        ui.spring_snap(key, target);
    }
    let value = if target == 1. {
        1.
    } else {
        shown.clamp(0., target)
    };
    let w = r.w * value;
    if w <= 0. {
        return;
    }
    let bar = rect(r.x, r.y, w, r.h);
    let radius = w.min(r.h) * 0.5;
    ui.cv.fill_rrect(bar, radius, color);
    let lag = (target - value) * r.w;
    if lag > 0.1 && w > 2. {
        let length = (lag * 0.85 + 2.).min(w).min(16.);
        ui.cv.fill_rrect(
            rect(bar.right() - length, r.y, length, r.h),
            radius,
            Color::WHITE.a((lag * 0.06).min(0.50)),
        );
    }
}

/// Rotate around each object's pivot or move along its action axis. The
/// button already owns a hover spring, so this needs no new timer or state.
pub(crate) fn glyph_pose(glyph: &str, amount: f32) -> (f32, f32, f32) {
    let (angle, x, y) = match glyph {
        "\u{E713}" => (24., 0., 0.),                 // gear
        "\u{E72C}" | "\u{E895}" => (32., 0., 0.),    // refresh
        "\u{E718}" | "\u{E77A}" => (-12., 0., -0.7), // pin
        "\u{E721}" => (-9., -0.5, -0.45),            // magnifier
        "\u{E72B}" | "\u{E76B}" | "\u{E892}" => (0., -1.5, 0.),
        "\u{E72A}" | "\u{E76C}" | "\u{E768}" => (0., 1.5, 0.),
        "\u{E724}" | "\u{E8A7}" => (-5., 1.2, -0.8),
        "\u{E896}" | "\u{E70D}" => (0., 0., 1.25),
        "\u{E898}" | "\u{E70E}" => (0., 0., -1.25),
        _ => return (0., 0., 0.),
    };
    (angle * amount, x * amount, y * amount)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn progress_handles_bursts_retries_and_reduced_motion() {
        use pixo_ui::{id, Gfx, Input, UiState};
        pixo_ui::win::init_com();
        let gfx = Gfx::new(true).unwrap();
        let surface = gfx.offscreen(120, 8, 1.).unwrap();
        let mut state = UiState::default();
        let mut input = Input::default();
        let mut frame = 0u32;
        let mut draw = |value, reduced| {
            frame += 1;
            state.reduce_motion = reduced;
            let mut ui = Ui::begin(
                surface.begin(&gfx),
                &mut input,
                &mut state,
                frame as f64 / 60.,
            );
            transfer(
                &mut ui,
                id("test.progress"),
                rect(0., 2., 120., 4.),
                value,
                Color::WHITE,
            );
            surface.end(&gfx, ui.end()).unwrap();
            input.end_frame();
            state.animating
        };
        assert!(!draw(0., false));
        assert!(draw(0.7, false));
        assert!(draw(0.95, false));
        draw(0., false);
        assert!(!draw(0., false));
        assert!(!draw(0.5, true));
        draw(1., false);
        assert!(!draw(1., false));
        assert!(!draw(f32::NAN, false));
    }

    #[test]
    fn pointers_follow_the_canvas_clock() {
        for (angle, x, y) in [
            (0., 0., -1.),
            (90., 1., 0.),
            (180., 0., 1.),
            (270., -1., 0.),
        ] {
            let p = dial_point(pt(0., 0.), 1., angle);
            assert!((p.x - x).abs() < 0.0001 && (p.y - y).abs() < 0.0001);
        }
    }
}
