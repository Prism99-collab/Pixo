//! The crown travels along a calibrated stroke. No idle cycle or separate clock.
use crate::draw::Pal;
use pixo_kit::Theme;
use pixo_ui::{rect, Color, Rect, Ui};

fn position(r: Rect, fraction: f32, height: f32) -> f32 {
    r.y + (r.h - height) * (1. - fraction.clamp(0., 1.))
}

pub(super) fn draw(ui: &mut Ui, th: &Theme, p: &Pal, r: Rect, k: f32, hover: f32) -> Color {
    // Crossfade as the crown actually approaches a threshold.
    let ink = p
        .trace
        .mix(p.warm, ((k - 0.70) * 20.).clamp(0., 1.))
        .mix(p.hot, ((k - 0.85) * 20.).clamp(0., 1.));
    let metal = th.dim.mix(ink, 0.24 + hover * 0.55);
    let dense = r.w < 9. || r.h < 30.;
    let height = if dense {
        2.
    } else {
        (r.w * 0.56).clamp(6., 10.)
    };
    let y = position(r, k, height);
    let radius = (r.w * 0.20).min(3.);
    ui.cv.fill_rrect(r, radius, th.ink.a(0.052 + hover * 0.062));
    if dense {
        ui.cv
            .fill_rect(rect(r.x, y, r.w, r.bottom() - y), ink.a(0.22));
        ui.cv.fill_rrect(rect(r.x, y, r.w, height), 0.8, ink);
        return ink;
    }
    let center = r.cx();
    let rod = (r.w * 0.27).clamp(2., 5.);
    let bottom = r.bottom();
    let gap = bottom - y - height;
    if gap > 0. {
        ui.cv.fill_rrect(
            rect(r.x, y, r.w, bottom - y),
            radius,
            ink.a(0.075 + k * 0.075),
        );
        ui.cv.fill_rect(
            rect(center - rod * 0.5, y + height, rod, gap),
            metal.a(0.58),
        );
        ui.cv.fill_rect(
            rect(center - rod * 0.5, y + height, 1., gap),
            th.ink.a(0.40),
        );
        let h = gap.min(3.);
        ui.cv.fill_rrect(
            rect(center - rod, bottom - h, rod * 2., h),
            1.,
            metal.a(0.8),
        );
    }
    let head = rect(r.x, y, r.w, height);
    ui.cv.fill_rrect(head, 1.8, metal);
    ui.cv
        .fill_rect(rect(r.x + 1., y + 3., 1.5, height - 4.), th.ink.a(0.28));
    ui.cv.fill_rect(
        rect(r.right() - 3., y + 3., 2., height - 4.),
        th.top.a(0.23),
    );
    ui.cv
        .fill_rrect(rect(r.x, y, r.w, 2.), 1., ink.mix(th.ink, hover * 0.38));
    ui.cv.fill_rect(rect(r.x, y + 2., r.w, 1.), th.top.a(0.76));
    if height >= 7. {
        ui.cv.fill_oval(
            rect(center - 1.45, y + (height + 3.) * 0.5 - 1.45, 2.9, 2.9),
            th.top.a(0.86),
        );
    }
    if hover > 0.01 {
        ui.cv
            .stroke_rrect(r.inset(0.5), radius, ink.a(hover * 0.75), 1.);
    }
    ink
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stroke_retargets_then_sleeps_and_respects_reduced_motion() {
        use crate::{HardwarePage, Sample};
        use pixo_kit::{Cx, Menu};
        use pixo_ui::{Gfx, Input, UiState};
        pixo_ui::win::init_com();
        let timing = std::env::var_os("PIXO_PISTON_TIMING").is_some();
        let gfx = Gfx::new(!timing).unwrap();
        let out = std::env::var_os("PIXO_PISTON_FRAMES").map(std::path::PathBuf::from);
        let surface = gfx.offscreen(704, 432, 2.).unwrap();
        let mut page = HardwarePage::sample(Sample::Threads);
        let th = Theme::for_key("g6", 12);
        let mut settings = Default::default();
        let mut menu = Menu::default();
        let mut input = Input::default();
        let mut state = UiState::default();
        let mut cmds = vec![];
        let mut draw = |page: &mut HardwarePage, frame: u64, reduced: bool| {
            state.reduce_motion = reduced;
            let mut ui = Ui::begin(
                surface.begin(&gfx),
                &mut input,
                &mut state,
                frame as f64 / 60.,
            );
            ui.cv.fill_rect(rect(0., 0., 352., 216.), &th.body);
            let mut cx = Cx {
                th: &th,
                settings: &mut settings,
                cmds: &mut cmds,
                menu: &mut menu,
                current: true,
            };
            page.cpu(&mut ui, &mut cx, rect(10., 6., 332., 204.));
            surface.end(&gfx, ui.end()).unwrap();
            input.end_frame();
            if let Some(dir) = &out {
                surface
                    .save_png(&gfx, &dir.join(format!("cpu-{frame:03}.png")))
                    .unwrap();
            }
            state.animating
        };
        assert!(!draw(&mut page, 0, false));
        if out.is_some() || timing {
            let mut frames = [0u128; 203];
            let initial = page.snap.cores.clone();
            for frame in 1..=203 {
                if frame % 24 == 12 {
                    let step = frame / 24 + 1;
                    for (i, v) in page.snap.cores.iter_mut().enumerate() {
                        *v = initial[(i + (step % 8) * (1 + i % 3)) % initial.len()];
                    }
                    page.snap.cpu =
                        Some(page.snap.cores.iter().sum::<f32>() / initial.len() as f32);
                    page.hist.push(&pixo_hw::monitor::Trend::from_snapshot(
                        &page.snap,
                        60_000 + frame as u64 * 1000 / 60,
                    ));
                }
                let start = std::time::Instant::now();
                draw(&mut page, frame as u64, false);
                frames[frame - 1] = start.elapsed().as_micros();
            }
            if timing && out.is_none() {
                frames.sort_unstable();
                eprintln!(
                    "CPU panel draw and submit, hardware={}, median {} us, p95 {} us",
                    gfx.hardware, frames[101], frames[192]
                );
            }
            return;
        }
        page.snap.cores.fill(100.);
        assert!(draw(&mut page, 1, false));
        page.snap.cores.fill(0.);
        assert!(draw(&mut page, 2, false));
        assert!(!(3..=42).map(|i| draw(&mut page, i, false)).last().unwrap());
        for n in [1, 8, 16, 32, 64, 128, 256] {
            page.snap.cores = vec![90.; n];
            assert!(!draw(&mut page, 43 + n as u64, true));
        }
    }

    #[test]
    fn full_stroke_fits_even_at_zero_and_full_load() {
        let r = rect(42., 126., 15., 65.);
        for h in [2., 6., 10.] {
            assert_eq!(position(r, -0.01, h), r.bottom() - h);
            assert_eq!(position(r, 1.01, h), r.y);
            let mut last = r.bottom();
            for i in 0..=100 {
                let y = position(r, i as f32 / 100., h);
                assert!(y < last && y >= r.y && y + h <= r.bottom());
                last = y;
            }
        }
    }
}
