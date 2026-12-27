//! The quick toggles: Wi-Fi, Bluetooth, airplane, Focus, mic, battery, power mode. One row of equal cells; each
//! holds a floating glyph above its caption. The whole cell stays interactive.

use pixo_kit::theme::NEON_LABEL;
use pixo_kit::{press_scale, Theme};
use pixo_ui::{mix, pt, rect, Color, Cursor, Ease, Id, Paint, Rect, Response, Stroke, TextStyle, Ui};

use crate::looks;

pub struct Tile {
    pub id: Id,
    pub glyph: &'static str,
    pub label: String,
    pub on: bool,
    /// The tint while it's on (already on the theme's palette).
    pub color: Color,
    pub tip: String,
    /// The battery tile: (level 0..1, charging, saver). Its drawing replaces the icon.
    pub battery: Option<(f32, bool, bool)>,
    /// The mic tile, live: (glow strength 0..1, a voice is heard).
    pub live: Option<(f32, bool)>,
    /// A sideways shake in progress (a radio that refused): pixels.
    pub shake: f32,
}

/// The key's box inside its cell (what a sheet zooms out of).
pub fn key_rect(th: &Theme, cell: Rect) -> Rect {
    if th.is_neon() {
        rect(cell.cx() - 21.0, cell.y + 5., 42.0, 37.0)
    } else {
        // A compact face inside the unchanged full-height hit region.
        let w = (cell.w - 10.0).clamp(32.0, 54.0);
        rect(cell.cx() - w / 2.0, cell.y + 6.0, w, 33.0)
    }
}

/// One bounded gesture per press. The artwork moves independently of its
/// hit area and caption, and never changes the indicated device state.
fn reaction(ui: &mut Ui, t: &Tile, key: Rect, pressed: bool, color: Color) -> (f32, f32, f32, f32) {
    let rest = (0., 0., 0., 1.);
    if ui.st.reduce_motion { return rest; }
    let id = mix(t.id, 37);
    if pressed { ui.tween_restart(id, 0.); }
    let p = ui.tween(id, 1., 0.54, Ease::Linear);
    if p >= 1. || t.shake != 0. { return rest; }
    let wave = (p * std::f32::consts::PI).sin();
    let swing = wave * (p * std::f32::consts::TAU).sin();
    let c = key.center();
    let ink = color.a(0.86 * wave);
    match t.glyph {
        "\u{E701}" => {
            // An extra signal wave rises from the Wi-Fi mark.
            ui.cv.arc(pt(c.x, c.y + 6.), 13. + 10. * p, 232., 76., ink, &Stroke::round(1.35));
            (0., -wave, 0., 1. + 0.08 * swing)
        }
        "\u{E702}" => {
            for sign in [-1., 1.] {
                let x = c.x + sign * (7. + 9. * p);
                ui.cv.fill_circle(pt(x, c.y), 1.6 * wave, ink);
            }
            (0., 0., 20. * swing, 1. + 0.12 * wave)
        }
        "\u{E709}" => {
            // Take off, bank and glide back into the same slot.
            let lift = wave * wave;
            (7. * swing, -9. * lift, 25. * swing, 1. - 0.19 * lift)
        }
        "\u{E708}" => {
            for (x, y, k) in [(7., -7., 1.), (12., -2., 0.64)] {
                let at = pt(c.x + x, c.y + y - p * 6.);
                let a = 2.7 * wave * k;
                ui.cv.line(pt(at.x-a, at.y), pt(at.x+a, at.y), ink, &Stroke::round(1.));
                ui.cv.line(pt(at.x, at.y-a), pt(at.x, at.y+a), ink, &Stroke::round(1.));
            }
            (0., -2. * wave, -24. * wave, 1.)
        }
        "\u{E720}" | "\u{EC54}" => {
            for j in 0..3 {
                let h = wave * (3. + 2. * (p * 13. - j as f32 * 1.5).sin());
                for sign in [-1., 1.] {
                    let x = c.x + sign * (10. + j as f32 * 3.);
                    ui.cv.line(pt(x, c.y-h), pt(x, c.y+h), ink, &Stroke::round(1.45));
                }
            }
            (0., 0., 0., 1. + 0.10 * swing)
        }
        _ if t.battery.is_some() => {
            let x = c.x - 9. + p * 18.;
            ui.cv.line(pt(x, c.y-4.), pt(x, c.y+4.), ink, &Stroke::round(2.));
            (0., -2. * wave, 0., 1. + 0.15 * wave)
        }
        _ => {
            ui.cv.arc(c, 13., 148., 244. * p, ink, &Stroke::round(1.4));
            (0., 0., -16. * swing, 1. + 0.08 * wave)
        }
    }
}

pub fn tile(ui: &mut Ui, th: &Theme, cell: Rect, t: &Tile) -> Response {
    let resp = ui.interact(t.id, cell);
    if resp.hovered {
        ui.cursor(Cursor::Hand);
    }
    let neon = th.is_neon();
    let hot = resp.hovered || resp.held || ui.has_focus(t.id);
    let on = ui.tween(mix(t.id, 2), if t.on { 1.0 } else { 0.0 }, 0.135, Ease::OutCubic);
    let hover = ui.fade(mix(t.id, 3), hot, 0.1);
    let key = key_rect(th, cell);
    let k = press_scale(ui, t.id, resp.held || resp.pressed, if neon { 0.88 } else { 0.93 });
    // Only the glyph moves. Keep the sheet origin and full hit target fixed.
    let (level, voiced) = t.live.unwrap_or_default();
    let live = level.clamp(0., 1.);
    let active = if t.live.is_some() { 1.0 } else { on };
    let tint = if t.live.is_some() { th.c(pixo_kit::sys::GREEN) } else { t.color };
    // Tile tints were picked as fills. Lift dark ones toward the theme's
    // foreground so disconnected radios remain legible as fine strokes.
    let accent = tint.mix(th.ink, if tint.luma() < 0.46 { 0.38 } else { 0.13 });
    let ink = th.ink.fade(0.88 + 0.12 * hover).mix(accent, active);
    let shine = 0.18 * active + 0.14 * hover + 0.24 * live;
    let (dx, dy, angle, scale) = reaction(ui, t, key, resp.pressed, accent);
    ui.push_offset(t.shake + dx, dy - 1.5 * hover);
    if angle != 0. { ui.cv.push_rotate(angle, key.center()); }
    ui.push_zoom(k * scale * (1.0 + 0.07 * hover), key.center());
    if shine > 0.01 {
        let light = th.accent.mix(tint, active);
        ui.cv.fill_oval(Rect::centered(key.center(), 42., 36.), Paint::glow(light.a(shine)));
    }
    if let Some((level, charging, saver)) = t.battery {
        ui.push_zoom(if neon { 1.0 } else { 0.82 }, key.center());
        looks::battery_icon(ui, th, key.place(25., 12., 0.5, 0.5), level, charging, saver);
        ui.pop();
    } else if neon {
        ui.cv.text(t.glyph, key, &TextStyle::icon(17.0, ink));
    } else {
        let at = pt(key.cx() - 8.8, key.cy() - 8.8);
        let width = 1.52 + 0.14 * active + if voiced { 0.16 } else { 0.0 };
        ui.cv.stroke_path(looks::mark(t.glyph), at, 0.8, ink, &Stroke::round(width));
    }
    ui.pop();
    if angle != 0. { ui.cv.pop(); }
    ui.pop();

    // the caption: shrinks a little before it trims, so seven tiles still read
    let (size, room, top) = if neon { (11.0, 64.0f32.min(cell.w - 2.0), cell.y + 39.0) } else { (11.5, cell.w - 4.0, cell.y + 38.0) };
    let mut st = th.text(size).medium().center().middle().trim();
    let label_ink = if neon { NEON_LABEL } else { th.label };
    st.color = label_ink.mix(th.ink, active.max(hover)).mix(accent, active * 0.42);
    if t.on || t.live.is_some() {
        st = st.semibold();
    }
    let mut label = t.label.as_str();
    let mut measured = ui.cv.measure(label, &st, f32::INFINITY).w;
    if measured > room {
        // Preserve the full name in the tooltip. Avoid an unreadable sliver of a
        // device name and don't truncate the power profile halfway through.
        let compact = match t.glyph {
            "\u{E702}" => label.split_once(" · ").filter(|(pct, _)| pct.ends_with('%')).map(|(pct, _)| pct),
            "\u{EC4A}" if label == "Performance" && measured * 9.5 / size > room => Some("Perf."),
            _ => None,
        };
        if let Some(short) = compact {
            label = short;
            measured = ui.cv.measure(label, &st, f32::INFINITY).w;
        }
    }
    let w = if neon { measured.min(64.) } else { measured.min(room * size / 9.5) };
    if w > room && room > 8.0 {
        st = st.size((size * room / w).max(8.5));
    }
    ui.cv.text(label, rect(cell.cx() - room / 2.0, top, room, 17.0), &st);
    ui.tip(&resp, key, &t.tip);
    resp
}

/// A refused switch shakes its head: the offset `age` seconds after it started (0 when it's over).
pub fn shake_at(age: f32) -> f32 {
    const XS: [f32; 7] = [0.0, -6.0, 5.0, -4.0, 3.0, -1.5, 0.0];
    if !(0.0..0.36).contains(&age) {
        return 0.0;
    }
    let p = age / 0.06;
    let i = p as usize;
    let f = p - i as f32;
    let ease = 0.5 - 0.5 * (f * std::f32::consts::PI).cos();
    XS[i.min(5)] + (XS[(i + 1).min(6)] - XS[i.min(5)]) * ease
}

#[cfg(test)]
mod tests {
    use super::shake_at;

    #[test]
    fn quick_controls_keep_their_hit_regions_and_caption_clearance() {
        use crate::{HomePage, Sample};
        use pixo_kit::Cx;
        use pixo_ui::{id, pt, rect, Input, Ui, UiState};
        pixo_ui::win::init_com();
        let g = pixo_ui::Gfx::new(true).unwrap();
        for theme in ["g6", "mono", "crystal", "neon", "minimal", "liquid", "coffee", "abyss"] {
            let th = pixo_kit::Theme::for_key(theme, 16);
            let mut settings = pixo_core::settings::Settings::default();
            settings.show_battery_tile = true;
            let mut cx = Cx { settings: &mut settings, th: &th, menu: &mut Default::default(),
                cmds: &mut Vec::new(), current: true };
            let mut page = HomePage::sample(Sample::Monitor);
            for width in [344, 396, 440, 496] {
                let surface = g.offscreen(width, 64, 1.).unwrap();
                let row = rect(0., 0., width as f32, 64.);
                let mut state = UiState::default();
                let mut input = Input::default();
                input.mouse = pt(3., 58.);
                input.mouse_in = true;
                let mut initial = Ui::begin(surface.begin(&g), &mut input, &mut state, 0.);
                page.draw_tiles(&mut initial, &mut cx, row);
                surface.end(&g, initial.end()).unwrap();
                let mut cv = surface.begin(&g);
                cv.fill_rect(row, &th.body);
                let mut ui = Ui::begin(cv, &mut input, &mut state, 1.);
                let cell = rect(0., 0., row.w / 7., 64.);
                let key = super::key_rect(&th, cell);
                assert!(key.x > cell.x && key.right() < cell.right() && key.bottom() <= 42.);
                let list = page.tiles(&cx, 1.);
                assert_eq!(list.len(), 7);
                assert_eq!(list[0].1.id, id("home.tile.wifi"));
                for (i, (_, tile)) in list.iter().enumerate() {
                    let response = super::tile(&mut ui, &th, rect(i as f32 * cell.w, 0., cell.w, 64.), tile);
                    assert_eq!(response.hovered, i == 0);
                }
                surface.end(&g, ui.end()).unwrap();
                if let Some(parent) = std::env::var_os("PIXO_HOME_PREVIEW") {
                    surface.save_png(&g, &std::path::PathBuf::from(parent).join(format!("{theme}-{width}.png"))).unwrap();
                }
                cx.cmds.clear();
            }
        }
    }

    #[test]
    fn a_shake_starts_and_ends_still() {
        assert_eq!(shake_at(0.0), 0.0);
        assert_eq!(shake_at(0.5), 0.0);
        assert_eq!(shake_at(-1.0), 0.0);
        assert!((shake_at(0.06) + 6.0).abs() < 0.01);
        assert!((shake_at(0.12) - 5.0).abs() < 0.01);
    }
}
