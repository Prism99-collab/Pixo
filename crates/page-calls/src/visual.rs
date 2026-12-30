//! Shared visual language for the Calls dashboard and available meeting actions.
use pixo_core::loc::t;
use pixo_kit::{row_button, Theme};
use pixo_notify::calls::{shortcut, Act};
use pixo_ui::{id, mix, rect, Id, Rect, Response, TextStyle, Ui};

pub(super) fn icon(ui: &mut Ui, th: &Theme, r: Rect, g: &str, size: f32, accent: bool) {
    ui.cv.text(
        g,
        r,
        &TextStyle::icon(size, if accent { th.accent } else { th.dim }),
    );
}
pub(super) fn button(
    ui: &mut Ui,
    th: &Theme,
    key: Id,
    b: Rect,
    g: &str,
    text: &str,
    on: bool,
) -> Response {
    if on {
        pixo_kit::faded_surface(ui, b, th.pills.unwrap_or(th.accent), 0.20, true);
    }
    let res = row_button(ui, th, key, b);
    let style = th.text(11.5).semibold().middle().trim();
    let width = ui.cv.measure(text, &style, f32::INFINITY).w.min(b.w - 31.);
    let left = b.cx() - (width + 20.) / 2.;
    icon(ui, th, rect(left, b.y, 15., b.h), g, 13., on);
    ui.cv
        .text(text, rect(left + 20., b.y, width + 1., b.h), &style);
    ui.tip(&res, b, text);
    res
}

const ACTIONS: [(&str, &str, Option<Act>); 8] = [
    ("Camera", "\u{E714}", Some(Act::Camera)),
    ("Share", "\u{E72D}", Some(Act::Share)),
    ("Hand", "\u{E7C9}", Some(Act::Hand)),
    ("Deafen", "\u{E7F6}", None),
    ("Present", "\u{E7F4}", None),
    ("Quiet", "\u{E74F}", None),
    ("Chat", "\u{E8BD}", Some(Act::Chat)),
    ("Snip", "\u{E924}", None),
];
pub(super) fn controls(app: Option<&str>, enabled: bool) -> Vec<usize> {
    ACTIONS
        .iter()
        .enumerate()
        .filter_map(|(i, (_, _, act))| {
            act.is_none_or(|a| enabled && shortcut(app, a).is_some())
                .then_some(i)
        })
        .collect()
}
pub(super) fn tile(ui: &mut Ui, th: &Theme, b: Rect, index: usize, on: bool) -> Response {
    let (label, g, _) = ACTIONS[index];
    let tint = th.c(pixo_ui::rgb(
        [
            0x69C2FF, 0x7DDCC7, 0xFFCA75, 0xAA9BFF, 0x66C5FE, 0xF3A679, 0x6AD6A3, 0xED96CF,
        ][index],
    ));
    let key = mix(id("calls.live"), index as u64);
    let hit = row_button(ui, th, key, b);
    let on_amount = ui.fade(mix(key, 16), on, 0.12);
    let travel = pixo_kit::press_scale(ui, key, hit.held || hit.pressed, 0.88);
    if on_amount > 0.01 {
        pixo_kit::faded_surface(ui, b, tint, 0.20 * on_amount, true);
    }
    let (glyph, label_rect, style) = if b.h >= 50. {
        let pos = pixo_ui::pt(b.cx(), b.y + 24.);
        ui.cv.fill_oval(b.inset(2.), pixo_ui::Paint::glow(tint.a(0.10)));
        (
            Rect::centered(pos, 30., 30.),
            b.margin(2., 40., 2., 5.),
            th.text(10.5).middle().center(),
        )
    } else {
        (
            b.margin(3., 0., b.w - 23., 0.),
            b.margin(24., 0., 3., 0.),
            th.text(10.5).middle(),
        )
    };
    ui.cv.text(g, glyph.offset(0., 8. * (1. - travel)), &TextStyle::icon(14. * travel, tint));
    ui.cv.text(&t(label), label_rect, &style.semibold().trim());
    if on_amount > 0.01 {
        ui.cv.fill_circle(pixo_ui::pt(b.right() - 6., b.y + 6.), 2. * on_amount, tint);
    }
    if index != 5 { ui.tip(&hit, b, &t(label)); }
    hit
}
pub(super) fn device(
    ui: &mut Ui,
    th: &Theme,
    b: Rect,
    index: u64,
    caption: &str,
    name: &str,
    glyph: &str,
    tint: pixo_ui::Color,
) -> Response {
    pixo_kit::faded_surface(ui, b, tint, 0.09, false);
    let hit = row_button(ui, th, mix(id("calls.live.device"), index), b);
    ui.cv.text(
        glyph,
        b.margin(4., 0., b.w - 24., 0.),
        &TextStyle::icon(13., tint),
    );
    ui.cv.text(
        caption,
        b.margin(29., 3., 14., 20.),
        &th.text(10.).semibold().color(tint).middle().trim(),
    );
    ui.cv.text(
        if name.is_empty() { "—" } else { name },
        b.margin(29., 19., 7., 3.),
        &th.text(11.).middle().trim(),
    );
    ui.cv.text(
        "\u{E70D}",
        rect(b.right() - 17., b.y + 5., 12., 12.),
        &TextStyle::icon(8., th.dim),
    );
    hit
}
#[test]
fn controls_match_real_shortcuts() {
    assert_eq!(controls(None, true), [3, 4, 5, 7]);
    assert_eq!(controls(Some("teams"), false), controls(None, true));
    assert!(controls(Some("teams"), true).contains(&0));
    assert!(!controls(Some("discord"), true).contains(&2));
}
