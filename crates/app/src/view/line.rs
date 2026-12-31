//! The resting line and its exact Preferences preview share a single surface.
use pixo_kit::Theme;
use pixo_ui::{stop, Canvas, Paint, Rect};

pub(crate) fn draw(cv: &mut Canvas, th: &Theme, body: Rect, opacity: f32, progress: Option<f32>) {
    if body.w <= 0. || body.h <= 0. {
        return;
    }
    let radius = body.h.min(body.w) / 2.;
    let accent = th.accent.a(1.);
    let tint = accent.shade((0.38 - accent.luma()).clamp(0., 0.32));
    let base = th.top.a(1.);
    // Long, thick lines need less light than a hairline. No stroke or inset:
    // even at minimum thickness both pixels belong to the visible surface.
    let weight = ((body.h - 2.) / 14.).clamp(0., 1.);
    let color = base.mix(tint, if progress.is_some() { 0.21 } else { 0.82 - 0.28 * weight });
    let center = color.shade(if progress.is_some() { 0.055 } else { 0.13 });
    cv.push_alpha(opacity);
    cv.fill_rrect(
        body,
        radius,
        Paint::horizontal(&[
            stop(0., color.shade(-0.22)),
            stop(0.45, center),
            stop(1., color.mix(th.signature.a(1.), 0.12).shade(-0.12)),
        ]),
    );
    if let Some(fraction) = progress.filter(|f| f.is_finite() && *f > 0.) {
        let width = body.w * fraction.min(1.);
        let fill = body.with_w(width.max(body.h));
        // Reveal the leading cap gradually instead of jumping one whole diameter at play.
        if width < body.h {
            cv.push_clip(body.with_w(width));
        }
        cv.fill_rrect(
            fill,
            radius,
            Paint::horizontal(&[
                stop(0., tint.shade(-0.18)),
                stop(0.85, tint),
                stop(1., tint.shade(0.26)),
            ]),
        );
        if width < body.h {
            cv.pop();
        }
    }
    if body.h >= 4. {
        cv.fill_rrect(
            body,
            radius,
            Paint::vertical(&[
                stop(0., th.ink.a(0.15)),
                stop(0.45, th.ink.a(0.)),
                stop(1., base.a(0.21)),
            ]),
        );
    }
    cv.pop();
}
