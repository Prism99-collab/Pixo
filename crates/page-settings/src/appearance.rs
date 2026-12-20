//! The panel and closed notch have independent size settings.
use crate::shape_prefs::*;
use pixo_core::loc::t;
use pixo_kit::{capsule, segment, Cmd, Cx, Tone};
use pixo_ui::{id, rect, Rect, Ui};

pub(crate) fn draw(ui: &mut Ui, cx: &mut Cx, r: Rect) -> bool {
    let th = cx.th;
    let s = &mut *cx.settings;
    let back = capsule(
        ui,
        th,
        id("appearance.back"),
        rect(r.x, r.y + 2., 64., 25.),
        &t("Back"),
        Tone::Plain,
    )
    .clicked;
    ui.cv.text(
        &t("Appearance"),
        rect(r.x + 72., r.y + 2., r.w - 144., 25.),
        &th.title(13.).center().middle().trim(),
    );
    let mut dirty = false;
    let row = |i: usize| rect(r.x, r.y + 35. + i as f32 * 44., r.w, 42.);
    for (i, name) in ["Panel size", "Closed notch", "Style", "Opacity"]
        .into_iter()
        .enumerate()
    {
        let a = row(i);
        ui.cv.text(
            &t(name),
            rect(a.x, a.y, 99., a.h),
            &th.text(11.5).middle().trim(),
        );
    }
    let track = |i| {
        let a = row(i);
        rect(a.x + 102., a.y + 6., a.w - 102., 30.)
    };
    let panel = PANEL_SIZES
        .iter()
        .position(|p| p.0 == s.panel_size)
        .unwrap_or(1);
    let names = PANEL_SIZES.map(|p| t(p.1));
    if let Some(i) = segment(
        ui,
        th,
        id("appearance.panel"),
        track(0),
        &names.each_ref().map(String::as_str),
        panel,
    ) {
        s.panel_size = PANEL_SIZES[i].0.into();
        dirty = true;
    }
    let size = NOTCH_SIZES
        .iter()
        .position(|p| p.0 == s.notch_size)
        .unwrap_or(1);
    let names = NOTCH_SIZES.map(|p| t(p.1));
    if let Some(i) = segment(
        ui,
        th,
        id("appearance.notch"),
        track(1),
        &names.each_ref().map(String::as_str),
        size,
    ) {
        set_notch_size(s, NOTCH_SIZES[i].0);
        dirty = true;
    }
    let styles = ["notch", "capsule", "line"];
    let active = styles
        .iter()
        .position(|k| *k == closed_style(s))
        .unwrap_or(0);
    if let Some(i) = segment(
        ui,
        th,
        id("appearance.style"),
        track(2),
        &[&t("Notch"), &t("Capsule"), &t("Line")],
        active,
    ) {
        set_closed_style(s, styles[i]);
        dirty = true;
    }
    let active = BODY_OPACITIES
        .iter()
        .position(|o| o.0 == s.body_opacity.to_string())
        .unwrap_or(0);
    let names = BODY_OPACITIES.map(|p| t(p.1));
    if let Some(i) = segment(
        ui,
        th,
        id("appearance.opacity"),
        track(3),
        &names.each_ref().map(String::as_str),
        active,
    ) {
        set_body_opacity(s, BODY_OPACITIES[i].0);
        dirty = true;
    }
    if dirty {
        cx.cmds.push(Cmd::SettingsChanged);
        pixo_sound::play("Pick");
    }
    back
}
