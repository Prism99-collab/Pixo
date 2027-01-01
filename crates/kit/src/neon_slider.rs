use crate::theme::{NEON_CYAN, NEON_RED, NEON_YELLOW};
use pixo_ui::{pt, rect, stop, Color, Paint, Rect, Ui};

/// A clipped-corner shuttle. Its *outer* edges land on the ends of the rail.
/// Only the height responds to interaction so grabbing it never shifts the level.
pub fn neon_fader(ui: &mut Ui, track: Rect, fraction: f32, hot: f32) {
    if track.w <= 0. { return; }
    let width = track.w.min(8.);
    let x = track.x + (track.w - width) * fraction.clamp(0., 1.) + width / 2.;
    let y = track.cy();
    ui.cv.push_scale(width / 8., 1. + 0.22 * hot.clamp(0., 1.), pt(x, y));
    ui.cv.fill_path("M0 3 L3 0 L8 0 L8 9 L5 12 L0 12 Z", pt(x - 4., y - 6.), 1., NEON_YELLOW);
    ui.cv.fill_rect(rect(x - 1., y - 3., 2., 6.), Color::rgba(0.06, 0.06, 0.12, 1.));
    ui.cv.pop();
}

/// The fill uses the same full width as hit testing, independent of the handle.
/// Use an origin of 0.5 for centred controls such as pitch.
pub fn neon_level(ui: &mut Ui, track: Rect, fraction: f32, origin: f32, tint: Color, hot: f32) {
    if track.w <= 0. { return; }
    let start = track.x + track.w * origin.clamp(0., 1.);
    let end = track.x + track.w * fraction.clamp(0., 1.);
    ui.cv.fill_rect(track, NEON_CYAN.a(0.21));
    let width = (end - start).abs();
    if width > 0. {
        let base = if tint == NEON_YELLOW { NEON_RED } else { tint };
        let tip = NEON_CYAN.shade(0.5).a(base.a);
        let direction = if end >= start { 1. } else { 0. };
        let paint = Paint::linear(pt(1. - direction, 0.5), pt(direction, 0.5), &[
            stop(0., base), stop(0.65, base.shade(0.36)), stop(1., tip),
        ]);
        ui.cv.fill_rect(rect(start.min(end), track.y, width, track.h), paint);
    }
    if track.w >= 80. {
        for f in [0.25, 0.5, 0.75] {
            let x = track.x + f * track.w;
            if x < start.min(end) || x > start.max(end) {
                ui.cv.fill_rect(rect(x - 0.5, track.y, 1., track.h), NEON_CYAN.a(0.46));
            }
        }
    }
    neon_fader(ui, track, fraction, hot);
}

#[test]
fn fader_stays_aligned_when_pressed_and_bipolar_fill_changes_direction() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let surface = g.offscreen(120, 24, 1.).unwrap();
    let mut st = pixo_ui::UiState::default();
    let mut input = pixo_ui::Input::default();
    for hot in [0., 1.] {
        for (f, x) in [(0., 10), (0.5, 56), (1., 102)] {
            let mut ui = Ui::begin(surface.begin(&g), &mut input, &mut st, 1.);
            neon_level(&mut ui, rect(10., 10., 100., 4.), f, 0.5, NEON_RED, hot);
            surface.end(&g, ui.end()).unwrap();
            let pixels = surface.pixels(&g).unwrap();
            let pixel = |x: usize| &pixels[(120 * 12 + x) * 4..][..4];
            for edge in [x, x + 7] {
                assert!(pixel(edge)[1] > 200 && pixel(edge)[2] > 230);
            }
            assert_eq!(pixel(35)[3] > 220, f == 0.);
            assert_eq!(pixel(85)[3] > 220, f == 1.);
            assert_eq!((pixel(9)[3], pixel(110)[3]), (0, 0));
        }
    }
}
