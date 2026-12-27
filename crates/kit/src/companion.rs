//! Small, non-interactive page illustrations. The page owns any adjacent
//! action, so dragging over an illustration still works like blank space.
use crate::Cx;
use pixo_ui::{pt, rect, rgb, stop, Paint, Rect, Stroke, Ui};

// Fixed geometry keeps the path cache bounded. Local coordinates match the
// proportions of the face in the notch header.
const HEAD: &str = "M 0 -7.5 C 6.1 -7.5 9.3 -5.5 9.3 0 C 9.3 5.1 6.6 7.5 0 7.5 C -6.6 7.5 -9.3 5.1 -9.3 0 C -9.3 -5.5 -6.1 -7.5 0 -7.5 Z";

fn blink(time: f64) -> (f32, f64) {
    let phase = time.rem_euclid(5.6);
    if phase < 5.4 {
        (1., 5.4 - phase)
    } else {
        let d = ((phase - 5.49) / if phase < 5.49 { 0.09 } else { 0.11 })
            .abs()
            .min(1.);
        ((0.16 + 0.84 * d * d * (3. - 2. * d)) as f32, 1. / 45.)
    }
}

/// Draw Pixo looking at a small symbol for the current page. With the face
/// disabled, keep the symbol alone. No state allocations or pointer capture.
pub fn illustration(ui: &mut Ui, cx: &Cx, slot: Rect, symbol: &str) {
    if slot.h < 12. || slot.w < 12. {
        return;
    }
    let th = cx.th;
    let accent = th.accent.mix(th.ink, 0.18);
    if !cx.settings.notch_face || slot.w < 44. || slot.h < 22. {
        ui.cv.text(
            symbol,
            slot,
            &th.icon(17_f32.min(slot.h)).center().middle().color(accent),
        );
        return;
    }
    let motion = cx.current && !ui.st.reduce_motion;
    let (open, dx, dy) = if motion {
        let (eyes, wait) = blink(ui.st.time);
        ui.wake_in(wait);
        let mouse = ui.mouse();
        let (dx, dy) = if ui.input.mouse_in {
            (
                ((mouse.x - slot.cx()) / 94.).clamp(-1., 1.),
                ((mouse.y - slot.cy()) / 92.).clamp(-1., 1.),
            )
        } else {
            (0.75, 0.3)
        };
        (eyes, dx, dy)
    } else {
        (1., 0.5, 0.)
    };
    let scale = (slot.h / 19.).min(slot.w / 33.).min(2.);
    let center = pt(slot.cx() - 3. * scale, slot.cy());
    let neon = th.is_neon();
    let (top, bottom, ink) = if neon {
        (rgb(0x141c27), rgb(0x05080c), accent)
    } else {
        (
            rgb(0xf6f6f8).mix(accent, 0.05),
            rgb(0xc2c4cc).mix(accent, 0.12),
            rgb(0x161922),
        )
    };
    let fill = Paint::linear(pt(0.8, 0.), pt(0.2, 1.), &[stop(0., top), stop(1., bottom)]);
    ui.cv.push_scale(scale, scale, center);
    ui.cv.push_rotate(dx * 5., center);
    ui.cv.fill_path(HEAD, center, 1., &fill);
    if neon {
        ui.cv
            .stroke_path(HEAD, center, 1., accent, &Stroke::round(0.9));
    }
    for side in [-1., 1.] {
        let h = 4.7 * open;
        let x = center.x + 3.25 * side + dx * 1.4;
        ui.cv.fill_rrect(
            rect(x - 1.15, center.y + 0.5 + dy - h / 2., 2.3, h),
            h.min(2.3) / 2.,
            ink,
        );
    }
    ui.cv.pop();
    ui.cv.pop();
    let size = 10. * scale;
    let badge = rect(center.x + 6. * scale, center.y - scale, size, size);
    ui.cv.fill_oval(badge, th.accent);
    ui.cv.text(
        symbol,
        badge,
        &th.icon(size * 0.63).middle().center().color(th.on_accent),
    );
}

#[test]
fn blink_sleeps_between_short_movements() {
    assert_eq!(blink(0.), (1., 5.4));
    assert!(blink(5.49).0 < 0.17);
    assert!(blink(5.599).0 > 0.99);
    for i in 0..1120 {
        let (open, wait) = blink(i as f64 / 100.);
        assert!((0.15..=1.).contains(&open) && wait > 0.);
    }
}

#[test]
fn only_visible_active_companions_schedule_blinks() {
    pixo_ui::win::init_com();
    let gfx = pixo_ui::Gfx::new(true).unwrap();
    let surface = gfx.offscreen(62, 34, 1.).unwrap();
    let theme = crate::Theme::for_key("neon", 12);
    for (current, visible, reduced) in [
        (true, true, false),
        (true, false, false),
        (false, true, false),
        (true, true, true),
    ] {
        let mut input = pixo_ui::Input::default();
        let mut state = pixo_ui::UiState::default();
        state.reduce_motion = reduced;
        let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, 1.);
        let mut settings = pixo_core::settings::Settings::default();
        settings.notch_face = visible;
        let cx = Cx {
            th: &theme,
            settings: &mut settings,
            cmds: &mut vec![],
            menu: &mut Default::default(),
            current,
        };
        illustration(&mut ui, &cx, rect(0., 0., 62., 34.), "\u{E710}");
        assert_eq!(ui.st.wake_at.is_some(), current && visible && !reduced);
        assert!(!ui.st.animating);
        surface.end(&gfx, ui.end()).unwrap();
    }
}
