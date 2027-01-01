//! The controls every page is built from, drawn in the current theme's family:
//! Plain (Original), Glass (the material themes) or Cut (Neon).

use pixo_ui::{pt, rect, stop, white, Align, Color, Cursor, EditResult, EditStyle, Id, Paint, Point, Rect, Response, TextStyle, Ui};
use pixo_ui::mix;

use crate::theme::{Theme, NEON_CYAN, NEON_YELLOW};

/// A plate cut at 45° on its top-right and bottom-left corners (Neon's shape), as a path.
pub fn cut_path(r: Rect, cut: f32) -> String {
    let c = cut.min(r.w / 2.0).min(r.h / 2.0);
    format!("M{},{} L{},{} L{},{} L{},{} L{},{} L{},{} Z", r.x, r.y, r.right() - c, r.y, r.right(), r.y + c, r.right(), r.bottom(), r.x + c, r.bottom(), r.x, r.bottom() - c)
}

/// Keep shared interactive shapes soft even for themes with angular decoration.
fn soft_radius(th: &Theme, r: Rect, radius: f32) -> f32 {
    if th.is_neon() { radius.max(8.).min(r.w.min(r.h) * 0.5) } else { radius }
}

pub fn fill_shape(ui: &mut Ui, th: &Theme, r: Rect, radius: f32, paint: impl Into<Paint>) {
    ui.cv.fill_rrect(r, soft_radius(th, r, radius), paint);
}

pub fn stroke_shape(ui: &mut Ui, th: &Theme, r: Rect, radius: f32, paint: impl Into<Paint>, width: f32) {
    ui.cv.stroke_rrect(r, soft_radius(th, r, radius), paint, width);
}

/// Let the underlying material show through rather than tracing a second rim.
pub fn card(ui: &mut Ui, th: &Theme, r: Rect, radius: f32) {
    fill_shape(ui, th, r, th.radius(radius).max(8.), th.tile_flat.fade(0.68));
}

pub fn control_radius(_th: &Theme, r: Rect) -> f32 {
    (r.h.min(r.w) * 0.38).clamp(0.0, 14.0)
}

fn secondary(th: &Theme) -> Color {
    th.pills.or(th.circuit).unwrap_or_else(|| if th.is_neon() { NEON_CYAN } else { th.ink.mix(th.accent, 0.32) })
}

/// Two opposing bevels attached to the selected control's edge. Stay out
/// of the centre so a long translated label never fights a decoration.
fn register(ui: &mut Ui, r: Rect, ink: Color, level: f32) {
    if level <= 0.01 || r.w < 20. || r.h < 16. { return; }
    let scale = if r.w < 40. || r.h < 20. { 0.75 } else { 1. };
    let ink = ink.mix(Color::WHITE, 0.1).a(0.88 * level);
    ui.cv.fill_path("M0 5 L5 0 H12 L10 2 H5 L0 7 Z", pt(r.x, r.y), scale, ink);
    ui.cv.fill_path("M12 2 L7 7 H0 L2 5 H7 L12 0 Z", pt(r.right() - 12. * scale, r.bottom() - 7. * scale), scale, ink);
}

/// For custom selection surfaces that don't use a TabStrip.
pub fn signal_marks(ui: &mut Ui, th: &Theme, r: Rect, level: f32) {
    if let Some(ink) = th.circuit { register(ui, r, ink, level); }
}

pub fn plate(ui: &mut Ui, th: &Theme, r: Rect, _radius: f32) {
    faded_surface(ui, r, secondary(th), 0.09, false);
}

/// The scale a pressable thing is drawn at: it gives under the pointer and springs back when let go.
/// Use with `ui.push_zoom(k, r.center())` … `ui.pop()`.
pub fn press_scale(ui: &mut Ui, id: Id, held: bool, pressed: f32) -> f32 {
    if ui.st.reduce_motion {
        ui.spring_snap(mix(id, 0x9e55), 1.);
        return 1.;
    }
    let (response, ratio) = if held { (0.105, 1.0) } else { (0.18, 0.94) };
    ui.spring_fine(mix(id, 0x9e55), if held { pressed } else { 1.0 }, response, ratio)
}

/// A small button holding one icon (media controls, the little actions in a header).
pub fn circle_button(ui: &mut Ui, th: &Theme, id: Id, r: Rect, glyph: &str, size: f32) -> Response {
    circle_button_in(ui, th, id, r, glyph, size, th.ink)
}

// Centre on the shorter axis even when a toolbar gives an icon extra hit
// width. A triangle's visual centre falls just behind its bounding centre.
fn icon_box(r: Rect, glyph: &str, size: f32) -> (Rect, f32) {
    let side = r.w.min(r.h).max(0.);
    let size = size.min((side - 3.).max(side * 0.8));
    let shift = match glyph {
        "\u{E768}" | "\u{E724}" => size * 0.055, // Play, Send
        _ => 0.,
    };
    (r.place(side, side, 0.5, 0.5).offset(shift, 0.), size)
}

pub fn circle_button_in(ui: &mut Ui, th: &Theme, id: Id, r: Rect, glyph: &str, size: f32, color: Color) -> Response {
    let resp = ui.interact(id, r);
    if resp.clicked { ui.st.control_cue = Some("Tap"); }
    if resp.hovered {
        ui.cursor(Cursor::Hand);
    }
    let k = press_scale(ui, id, resp.held || resp.pressed, 0.92);
    let hover = ui.feedback(mix(id, 1), &resp, 0.6);
    ui.push_zoom(k, r.center());
    if hover > 0.01 {
        let side = r.w.min(r.h);
        let tile = r.place(side, side, 0.5, 0.5);
        if let Some(ink) = th.circuit {
            ui.cv.fill_rrect(tile, 6., ink.a(hover * 0.14));
            register(ui, tile, ink, hover);
        } else {
            ui.cv.fill_oval(tile, secondary(th).a(hover * 0.13));
        }
    }
    let (bounds, size) = icon_box(r, glyph, size);
    let amount = if ui.st.reduce_motion { 0. } else { (hover / 0.6).min(1.) };
    let (angle, dx, dy) = crate::motion::glyph_pose(glyph, amount);
    if angle != 0. { ui.cv.push_rotate(angle, bounds.center()); }
    ui.cv.text(glyph, bounds.offset(dx, dy), &TextStyle::icon(size, color));
    if angle != 0. { ui.cv.pop(); }
    ui.pop();
    resp
}

/// A list row that lights up under the pointer. Draw the row's content after it, on top.
pub fn row_button(ui: &mut Ui, th: &Theme, id: Id, r: Rect) -> Response {
    let resp = ui.interact(id, r);
    if resp.clicked { ui.st.control_cue = Some("Tap"); }
    if resp.hovered {
        ui.cursor(Cursor::Hand);
    }
    let hover = ui.feedback(mix(id, 1), &resp, 0.58);
    if hover > 0.01 {
        faded_surface(ui, r, secondary(th), hover * 0.19, false);
        if let Some(ink) = th.circuit {
            register(ui, r.inset(1.), ink, hover);
        }
    }
    resp
}

/// A switch, 36 × 21 (Neon: 36 × 18), centred in `r`. Returns true when clicked: flip your value.
pub fn switch(ui: &mut Ui, th: &Theme, id: Id, r: Rect, on: bool) -> bool {
    let resp = ui.interact(id, r);
    if resp.clicked { ui.st.control_cue = Some(if on { "Off" } else { "On" }); }
    if resp.hovered {
        ui.cursor(Cursor::Hand);
    }
    if th.is_neon() {
        let b = r.place(36.0, 18.0, 0.5, 0.5);
        let t = ui.tween(mix(id, 1), if on { 1.0 } else { 0.0 }, 0.16, pixo_ui::Ease::OutQuart);
        let tint = neon_tint(th);
        let hover = ui.feedback(mix(id, 4), &resp, 0.68);
        let hue = th.ink.mix(tint, t);
        ui.cv.fill_rrect(b, 9., Paint::horizontal(&[
            stop(0., hue.a(0.08 + hover * 0.05)),
            stop(1., hue.a(0.17 + t * 0.28 + hover * 0.08)),
        ]));
        let knob = th.ink.a(0.72).mix(tint.mix(Color::WHITE, 0.34), t);
        let stretch = 2.5 * (4. * t * (1. - t));
        ui.cv.fill_rrect(rect(b.x + 2. + (18. - stretch) * t, b.y + 2., 14. + stretch, 14.), 7., knob);
        return resp.clicked;
    }
    let b = r.place(36.0, 21.0, 0.5, 0.5);
    let x = ui.spring_fine(mix(id, 1), if on { 1.0 } else { 0.0 }, 0.24, 0.84);
    let fill = ui.tween(mix(id, 2), if on { 1.0 } else { 0.0 }, 0.18, pixo_ui::Ease::OutCubic);
    ui.cv.fill_rrect(b, 10.5, &th.switch_off);
    if fill > 0.01 {
        ui.cv.push_alpha(fill);
        ui.cv.fill_rrect(b, 10.5, &th.switch_on);
        ui.cv.pop();
    }
    let hover = ui.feedback(mix(id, 4), &resp, 0.68);
    if hover > 0.01 {
        ui.cv.fill_rrect(b, 10.5, th.ink.a(0.1 * hover));
    }
    let knob = Color::WHITE.mix(th.knob_on, fill);
    // held: the knob widens a touch toward where it will go
    let travel = x.clamp(0., 1.);
    let wide = (ui.fade(mix(id, 3), resp.held, 0.08) * 3.0).max(9. * travel * (1. - travel));
    // Anchor the stretched knob to its moving centre, including a rapid reversal.
    let kx = b.x + 2.0 + (15.0 - wide) * x.clamp(0., 1.);
    ui.cv.fill_rrect(rect(kx, b.y + 2.0, 17.0 + wide, 17.0), 8.5, knob);
    resp.clicked
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    /// The theme's control material.
    Plain,
    /// Filled with the accent: the one main action.
    Accent,
    /// Chosen among its neighbours (a tab, a filter that's on).
    Selected,
    /// A destructive action.
    Danger,
}

/// The width a capsule takes for its label (10 px of padding each side).
pub fn capsule_width(ui: &Ui, th: &Theme, label: &str) -> f32 {
    (ui.cv.measure(label, &th.text(11.5), f32::INFINITY).w + 20.0).ceil()
}

// Custom accent choices range from black to fluorescent pink. Preserve the
// chosen hue while keeping a minimum brightness on the dark control surface.
fn neon_tint(th: &Theme) -> Color {
    th.accent.mix(Color::WHITE, (0.54 - th.accent.luma()).max(0.08))
}

/// Standard foreground for controls drawn with capsule_shell.
pub fn capsule_ink(th: &Theme, tone: Tone) -> Color {
    match tone {
        Tone::Accent => th.on_accent,
        Tone::Danger => th.c(crate::theme::sys::RED),
        _ => th.ink,
    }
}

/// A capsule button with a label (chips, start / reset, small actions). Usually 26 high.
pub fn capsule(ui: &mut Ui, th: &Theme, id: Id, r: Rect, label: &str, tone: Tone) -> Response {
    let (resp, k) = draw_capsule(ui, th, id, r, tone);
    ui.push_zoom(k, r.center());
    let color = capsule_ink(th, tone);
    let st = th.text(11.5).color(color).center().middle().trim();
    let st = match tone {
        Tone::Accent | Tone::Selected => st.semibold(),
        Tone::Danger => st.medium(),
        Tone::Plain => st,
    };
    // Compact timer presets need enough space for two or three digits.
    let padding = ((r.w - 22.) * 0.5).clamp(1., 8.);
    ui.cv.text(label, r.inset_xy(padding, 0.0), &st);
    ui.pop();
    resp
}

/// The capsule's body alone: draw your own content over `r` after it (inside the same press scale if wanted).
pub fn capsule_shell(ui: &mut Ui, th: &Theme, id: Id, r: Rect, tone: Tone) -> Response {
    draw_capsule(ui, th, id, r, tone).0
}

/// Draw the surface once, returning the press scale to apply to custom labels.
pub fn draw_capsule(ui: &mut Ui, th: &Theme, id: Id, r: Rect, tone: Tone) -> (Response, f32) {
    let resp = ui.interact(id, r);
    if resp.clicked { ui.st.control_cue = Some("Press"); }
    if resp.hovered {
        ui.cursor(Cursor::Hand);
    }
    let k = press_scale(ui, id, resp.held || resp.pressed, 0.96);
    let active = ui.feedback(mix(id, 1), &resp, 0.75);
    ui.push_zoom(k, r.center());
    match tone {
        Tone::Accent => {
            // A long label needs the same contrast at both ends as in the middle.
            let radius = if th.is_neon() { control_radius(th, r).min(8.) } else { control_radius(th, r) };
            ui.cv.fill_rrect(r, radius, th.accent.a(1.));
            if th.circuit.is_some() && r.w >= 62. && r.h >= 23. {
                // Two small angled cuts in the padding, tucked below the baseline.
                let corner = pt(r.right() - 16., r.bottom() - 4.);
                ui.cv.fill_path("M0 4 L3 0 H5 L2 4 Z M4 4 L7 0 H9 L6 4 Z",
                    corner, 1., th.on_accent.a(0.34 + 0.33 * active));
            }
            if active > 0.01 || th.accent.luma() < 0.2 {
                let edge = if th.accent.luma() < 0.2 { 0.32 } else { 0. };
                ui.cv.stroke_rrect(r.inset(0.5), (radius - 0.5).max(0.), th.on_accent.a(edge + 0.32 * active), 1.);
            }
        }
        Tone::Selected => {
            // Keep the label on an even surface. A thin tinted edge carries
            // the colour even on wide buttons and over moving backgrounds.
            let tint = selected_tint(th);
            let radius = control_radius(th, r).min(9.);
            ui.cv.fill_rrect(r, radius, tint.a(0.14 + 0.065 * active));
            ui.cv.stroke_rrect(r.inset(0.5), (radius - 0.5).max(0.), tint.a(0.27 + active * 0.24), 1.);
            if let Some(ink) = th.circuit {
                register(ui, r.inset_xy(3., 0.), ink, 0.66 + active * 0.34);
            }
        }
        Tone::Danger => faded_surface(ui, r, th.c(crate::theme::sys::RED), 0.10 + active * 0.12, false),
        Tone::Plain => {
            // Quiet secondary actions at rest. Keep enough tint to identify
            // a button, including when the user picks a near-black material.
            let tint = secondary(th).mix(th.ink, 0.2);
            ui.cv.fill_rrect(r, control_radius(th, r), tint.a(0.055 + active * 0.105));
        }
    }
    ui.pop();
    (resp, k)
}

fn selected_tint(th: &Theme) -> Color {
    let base = th.pills.unwrap_or_else(|| if th.is_neon() { neon_tint(th) } else { th.accent });
    base.mix(th.ink, if base.luma() < 0.28 { 0.38 } else { 0.12 })
}

/// A broad fade with a faint edge for selection.
pub fn faded_surface(ui: &mut Ui, r: Rect, tint: Color, strength: f32, lit: bool) {
    if strength <= 0. || r.w <= 0. || r.h <= 0. { return; }
    let radius = (r.h.min(r.w) * 0.45).min(if lit { 8. } else { 18. });
    let color = tint.a(strength);
    ui.cv.fill_rrect(r, radius, Paint::Radial {
        center: pt(0.5, 0.5),
        radius: pt(0.53, if lit { 0.94 } else { 0.76 }), absolute: false,
        stops: vec![stop(0., color), stop(0.42, color.fade(0.85)), stop(1., color.fade(if lit { 0.4 } else { 0. }))],
    });
    if lit && r.w.min(r.h) > 1. {
        ui.cv.stroke_rrect(r.inset(0.5), (radius - 0.5).max(0.), tint.a((strength * 1.25).min(0.32)), 1.);
    }
}

/// Shared sliding selection for standard and custom tab rows.
pub fn segment_track(ui: &mut Ui, th: &Theme, _r: Rect, lit: Rect) {
    let tint = selected_tint(th);
    let tile = lit.inset_xy(1.75, 1.5);
    if tile.w <= 0. || tile.h <= 0. { return; }
    let surface = th.circuit.map_or(tint, |ink| tint.mix(ink, 0.42));
    tab_surface(ui, tile, surface, 1., 0., th.is_neon());
    signal_marks(ui, th, tile, 1.);
    let w = marker_width(tile);
    tab_marker(ui, tile.cx() - w * 0.5, tile.bottom() - 1., w, tint, th.is_neon());
}

fn marker_width(tile: Rect) -> f32 {
    (tile.w * 0.36).min(30.)
}

// The short cuts are part of the sliding marker. No extra animation clock.
fn tab_marker(ui: &mut Ui, x: f32, y: f32, w: f32, tint: Color, neon: bool) {
    let light = tint.mix(Color::WHITE, 0.32);
    if !neon || w < 22. {
        ui.cv.fill_rrect(rect(x, y, w, 1.5), 0.75, light);
        return;
    }
    ui.cv.fill_rect(rect(x, y, w - 5., 1.5), light);
    ui.cv.fill_rect(rect(x + w - 3., y, 3., 1.5), light);
}

/// Keep a stable accent per slot, including when a translated label changes.
pub fn tab_tint(th: &Theme, index: usize) -> Color {
    let base = selected_tint(th);
    if th.quiet {
        return th.ink;
    }
    let slot = index % 6;
    if th.is_neon() && th.pills.is_none() {
        match slot {
            0 => return base,
            1 => return NEON_CYAN,
            2 => return pixo_ui::rgb(0xff599b),
            _ => {}
        }
    }
    let (h, s, v) = base.to_hsv();
    let offset = [0., -64., 48., -133., 105., 170.][slot];
    Color::from_hsv(h + offset, s.min(0.76), v.max(0.68))
}

/// Keep the labels and hit targets stationary. Crossfade the two surfaces
/// while a single accent travels between them, even across uneven tabs.
pub struct TabStrip {
    neon: bool,
    circuit: Option<Color>,
    key: Id,
    track: Rect,
    selected: usize,
}

impl TabStrip {
    pub fn new(th: &Theme, key: Id, track: Rect, selected: usize) -> Self {
        Self { neon: th.is_neon(), circuit: th.circuit, key, track, selected }
    }

    pub fn draw(&self, ui: &mut Ui, index: usize, cell: Rect, tint: Color, hover: f32) {
        self.paint(ui, index, cell, tint, hover, false);
    }

    /// For tabs whose bottom edge already contains a live meter.
    pub fn draw_above_meter(&self, ui: &mut Ui, index: usize, cell: Rect, tint: Color, hover: f32) {
        self.paint(ui, index, cell, tint, hover, true);
    }

    fn paint(&self, ui: &mut Ui, index: usize, cell: Rect, tint: Color, hover: f32, above: bool) {
        let on = index == self.selected;
        let key = mix(self.key, 0x3800 + index as u64);
        let level = ui.selection(key, if on { 1. } else { 0. }).clamp(0., 1.);
        let tile = cell.inset_xy(1.75, 1.5);
        if tile.w <= 0. || tile.h <= 0. { return; }
        let surface = self.circuit.map_or(tint, |ink| tint.mix(ink, 0.42));
        tab_surface(ui, tile, surface, level, hover, self.neon);
        if let Some(ink) = self.circuit {
            register(ui, tile, ink, level.max(hover * 0.45));
        }
        if on {
            let (x, w) = self.indicator(ui, tile);
            let y = if above { tile.y - 0.5 } else { tile.bottom() - 1. };
            tab_marker(ui, x, y, w, tint, self.neon);
        }
    }

    fn indicator(&self, ui: &mut Ui, tile: Rect) -> (f32, f32) {
        // Local coordinates keep page swipes from dragging the underline.
        // A slightly slower trailing point gives a short, soft stretch.
        let target = tile.cx() - self.track.x;
        let limit = self.track.w.max(0.);
        let lead = segment_position(ui, mix(self.key, 0x3810_0000), 0.19, target, limit);
        let tail = segment_position(ui, mix(self.key, 0x3810_0001), 0.24, target, limit);
        let width = (marker_width(tile) + (lead - tail).abs().min(9.)).min(limit);
        let left = ((lead + tail - width) * 0.5).clamp(0., limit - width);
        (self.track.x + left, width)
    }
}

fn tab_surface(ui: &mut Ui, tile: Rect, tint: Color, level: f32, hover: f32, neon: bool) {
    let hot = hover.clamp(0., 1.);
    let radius = (if neon { 5.5_f32 } else { 7. }).min(tile.h * 0.29);
    // Reserve each tab's hue for interaction. Idle tabs share one neutral surface.
    let color = Color::WHITE.mix(tint, level.max(hot));
    let fill = 0.061 + hot * 0.055;
    ui.cv.fill_rrect(tile, radius, color.a(fill + (0.21 - fill) * level));
    let line = 0.13 * hot + 0.38 * level;
    if line > 0.01 {
        ui.cv.stroke_rrect(tile.inset(0.5), (radius - 0.5).max(0.), tint.mix(Color::WHITE, 0.25).a(line), 1.);
    }
}

#[test]
fn icon_buttons_keep_optical_padding_in_tight_and_wide_rows() {
    for r in [rect(0., 0., 16., 16.), rect(0., 0., 40., 20.)] {
        let (bounds, size) = icon_box(r, "\u{E713}", 17.);
        assert_eq!(bounds.center(), r.center());
        assert!(size <= bounds.w - 3.);
        let (play, _) = icon_box(r, "\u{E768}", size);
        assert!(play.cx() > bounds.cx() && (play.cx() + size * 0.5) <= r.right());
    }
}

#[test]
fn tab_accents_follow_theme_and_keep_mono_neutral() {
    let th = Theme::for_key("g6", 12);
    let mut colors = std::collections::HashSet::new();
    for slot in 0..6 {
        assert!(colors.insert(tab_tint(&th, slot).to_hex()));
    }
    let neon = Theme::for_key("neon", 12);
    colors.clear();
    for slot in 0..6 {
        assert!(colors.insert(tab_tint(&neon, slot).to_hex()));
    }
    let mono = Theme::for_key("mono", 12);
    assert!((0..6).all(|i| tab_tint(&mono, i).to_hsv().1 < 0.01));
}

fn segment_position(ui: &mut Ui, key: Id, response: f32, target: f32, limit: f32) -> f32 {
    // Track a fraction so wider rows settle just as quickly as compact ones.
    if limit <= 0. { return 0.; }
    ui.selection_with(key, target / limit, response).clamp(0., 1.) * limit
}

/// A row of choices in one track; the highlight slides to the chosen one. Returns the newly picked index.
pub fn segment(ui: &mut Ui, th: &Theme, id: Id, r: Rect, labels: &[&str], selected: usize) -> Option<usize> {
    let n = labels.len().max(1);
    let w = r.w / n as f32;
    let selected = selected.min(n - 1);
    let strip = TabStrip::new(th, id, r, selected);
    let mut picked = None;
    for (i, label) in labels.iter().enumerate() {
        let cell = rect(r.x + i as f32 * w, r.y, w, r.h);
        let resp = ui.interact(mix(id, i as u64), cell);
        if resp.hovered {
            ui.cursor(Cursor::Hand);
        }
        let on = i == selected;
        let hover = ui.feedback(mix(id, 0x1000 + i as u64), &resp, if on { 0. } else { 0.68 });
        let tint = tab_tint(th, i);
        strip.draw(ui, i, cell, tint, hover);
        let size = if w < 72.0 || r.h < 24.0 { 10.5 } else { 11.5 };
        let st = th.text(size).center().middle().trim();
        let st = if on {
            st.semibold()
        } else {
            st.color(th.label.mix(th.ink, hover.clamp(0., 1.)))
        };
        ui.cv.text(label, cell.inset_xy(4.0, 0.0).offset(0., -0.5), &st);
        if resp.clicked && !on {
            ui.st.control_cue = Some("Tab");
            picked = Some(i);
            ui.animate();
        }
    }
    picked
}

/// Opt in only for tab bars. Ordinary segmented settings in scroll views
/// must leave the wheel to their parent. Clamp at both ends and still consume
/// the event there, so the next wheel tick cannot move content underneath.
pub fn tab_segment(ui: &mut Ui, th: &Theme, key: Id, r: Rect, labels: &[&str], selected: usize) -> Option<usize> {
    if let Some(index) = segment(ui, th, key, r, labels, selected) {
        *ui.keep(mix(key, 0x2100), 0.) = 0.;
        ui.wheel_over(r);
        return Some(index);
    }
    wheel_selection(ui, key, r, labels.len(), selected)
}

/// One discrete choice per detent. Never advance a whole row, option or
/// seek step for each tiny touchpad packet. Continuous controls use wheel_over.
pub fn wheel_step(ui: &mut Ui, key: Id, r: Rect) -> f32 {
    let wheel = ui.wheel_over(r);
    if wheel == 0. { return 0.; }
    ui.input.wheel_h = 0.;
    accumulate_step(ui, key, wheel)
}

pub fn accumulate_step(ui: &mut Ui, key: Id, wheel: f32) -> f32 {
    if wheel == 0. || ui.st.active != 0 { return 0.; }
    let now = ui.st.time as f32;
    let last = std::mem::replace(ui.keep(mix(key, 0x2101), now), now);
    let ticks = ui.keep(mix(key, 0x2100), 0.);
    if now - last > 0.35 || wheel.signum() != ticks.signum() {
        *ticks = 0.;
    }
    *ticks += (wheel * 120.).round();
    if ticks.abs() < 120. { return 0.; }
    *ticks %= 120.;
    wheel.signum()
}

/// Accumulate partial touchpad steps, without leaking wheel events to a parent.
pub fn wheel_selection(ui: &mut Ui, key: Id, r: Rect, count: usize, selected: usize) -> Option<usize> {
    let wheel = wheel_step(ui, key, r);
    if count == 0 || wheel == 0. {
        return None;
    }
    // Coalesced wheel bursts must not skip over intermediate tabs.
    let next = selected.saturating_add_signed(if wheel < 0. { 1 } else { -1 }).min(count - 1);
    if next == selected {
        return None;
    }
    ui.st.control_cue = Some("Tab");
    ui.animate();
    Some(next)
}

#[test]
fn wheel_switches_tabs_only_inside_the_enabled_track() {
    use pixo_ui::{Gfx, Input, UiState};
    pixo_ui::win::init_com();
    let gfx = Gfx::new(true).unwrap();
    let surface = gfx.offscreen(240, 36, 1.).unwrap();
    let th = Theme::for_key("neon", 12);
    let mut st = UiState::default();
    let mut input = Input::default();
    let r = rect(2., 2., 230., 28.);
    let mut selected = 0;
    for (time, wheel, x, expected) in [
        (0., 1., 8., None),
        (0.05, -1., 8., None),
        (0.1, -0.5, 8., None),
        (0.2, -0.5, 8., Some(1)),
        (0.3, -3., 100., Some(2)),
        (0.4, -1., 202., None),
        (0.5, 1., 236., None),
        (0.6, 0.5, 202., None),
        (1.2, 0.5, 202., None),
        (1.3, 0.5, 202., Some(1)),
        (1.4, -0.5, 202., None),
        (1.5, 0.5, 202., None),
    ] {
        input.mouse_in = true;
        input.mouse = pt(x, 14.);
        input.wheel = wheel;
        input.wheel_h = 0.25;
        let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut st, time);
        ui.push_disabled(time == 0.05);
        let next = tab_segment(&mut ui, &th, 1, r, &["A", "B", "C"], selected);
        ui.pop();
        assert_eq!(next, expected);
        let ignored = time == 0.05 || x > r.right();
        assert_eq!(ui.input.wheel, if ignored { wheel } else { 0. });
        assert_eq!(ui.input.wheel_h, if ignored { 0.25 } else { 0. });
        selected = next.unwrap_or(selected);
        surface.end(&gfx, ui.end()).unwrap();
    }
}

/// A shortcut key drawn as a small keycap, 16 high. Returns its width; draws at `at` (top-left).
pub fn keycap(ui: &mut Ui, th: &Theme, at: Point, text: &str) -> f32 {
    let st = th.text(9.0).color(th.ink.fade(0.7)).center().middle();
    let w = (ui.cv.measure(text, &st, f32::INFINITY).w + 8.0).ceil().max(16.0);
    let r = rect(at.x, at.y, w, 16.0);
    let rad = th.radius(5.0).max(5.0);
    ui.cv.fill_rrect(r, rad, white(0.08));
    ui.cv.text(text, r, &st);
    w
}

/// A hairline between rows.
pub fn divider(ui: &mut Ui, th: &Theme, r: Rect) {
    ui.cv.fill_rect(rect(r.x, r.y, r.w, 1.0), th.line);
}

/// A small tag (a count, a state): text on a soft fill of its colour.
pub fn badge(ui: &mut Ui, th: &Theme, at: Point, text: &str, color: Color) -> f32 {
    let c = th.c(color);
    let st = th.text(10.0).color(c).medium().center().middle();
    let w = (ui.cv.measure(text, &st, f32::INFINITY).w + 12.0).ceil();
    let r = rect(at.x, at.y, w, 17.0);
    fill_shape(ui, th, r, control_radius(th, r), c.a(0.16));
    ui.cv.text(text, r, &st);
    w
}

/// A text box with its chrome. Returns what the edit did; the box takes the keyboard when clicked.
pub fn field(ui: &mut Ui, th: &Theme, id: Id, r: Rect, text: &mut String, placeholder: &str) -> EditResult {
    let focused = ui.has_focus(id);
    let glow = ui.fade(mix(id, 0xf0c), focused, 0.12);
    ui.cv.fill_rrect(r, control_radius(th, r), th.ink.a(0.055));
    if let Some(ink) = th.circuit {
        register(ui, r.inset_xy(8., 0.), ink, 0.4 + glow * 0.6);
    }
    if glow > 0.01 {
        let color = selected_tint(th).a(0.88 * glow);
        ui.cv.fill_rrect(rect(r.x + 7., r.bottom() - 2., r.w - 14., 2.), 1., Paint::horizontal(&[
            stop(0., color.fade(0.)), stop(0.25, color), stop(0.75, color), stop(1., color.fade(0.)),
        ]));
    }
    let mut style = EditStyle::new(th.text(12.5)).placeholder(placeholder);
    style.placeholder_color = th.faint.mix(th.dim, 0.48);
    // A custom nearly black accent should still leave a visible caret.
    let accent = th.accent.mix(th.ink, (0.64 - th.accent.luma()).max(0.18));
    style.selection = accent.a(0.32);
    style.caret = accent;
    ui.edit_in(id, r, r.inset_xy(10.0, 0.0), text, &style)
}

/// A setting's row: its name on the left (and a line under it, if any), the switch on the right.
/// Returns true when the switch was clicked.
pub fn switch_row(ui: &mut Ui, th: &Theme, id: Id, r: Rect, label: &str, note: &str, on: bool) -> bool {
    let sw = rect(r.right() - 36.0, r.y, 36.0, r.h);
    let text = rect(r.x, r.y, r.w - 46.0, r.h);
    if note.is_empty() {
        ui.cv.text(label, text, &th.text(12.0).middle().trim());
    } else {
        ui.cv.text(label, rect(text.x, text.cy() - 15.0, text.w, 16.0), &th.text(12.0).trim());
        ui.cv.text(note, rect(text.x, text.cy() + 1.0, text.w, 14.0), &th.text_dim(10.5).trim());
    }
    switch(ui, th, id, sw, on)
}

/// A section's small heading inside a page.
pub fn heading(ui: &mut Ui, th: &Theme, r: Rect, text: &str) {
    let mut st = th.title(11.0).color(th.label).middle().trim();
    if th.is_neon() {
        st.color = NEON_YELLOW;
        st.align = Align::Left;
    }
    ui.cv.text(text, r, &st);
}

#[test]
fn segment_stays_in_track_and_reduced_motion_stops_it_immediately() {
    pixo_ui::win::init_com();
    let gfx = pixo_ui::Gfx::new(true).unwrap();
    let surface = gfx.offscreen(240, 36, 1.).unwrap();
    let mut input = pixo_ui::Input::default();
    let mut st = pixo_ui::UiState::default();
    let mut last_center = 0.;
    for frame in 0..40 {
        st.reduce_motion = frame == 39;
        let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut st, frame as f64 / 60.);
        let track = rect(12., 0., 216., 24.);
        let selected = match frame { 0 | 3 | 39 => 0, _ => 2 };
        let strip = TabStrip::new(&Theme::for_key("neon", 12), 1, track, selected);
        let tile = rect(track.x + selected as f32 * 72., 0., 72., 24.);
        let (left, w) = strip.indicator(&mut ui, tile);
        assert!(left >= track.x && left + w <= track.right());
        let center = left + w * 0.5;
        match frame {
            0 | 38 | 39 => {
                assert!((center - tile.cx()).abs() < 0.01);
                assert!(!ui.st.animating);
            }
            1 => assert!(center > 48. && center < tile.cx() && w > 72. * 0.36),
            3 => assert!(center < last_center, "marker must reverse immediately"),
            _ => {}
        }
        last_center = center;
        surface.end(&gfx, ui.end()).unwrap();
    }
}

#[test]
fn neon_controls_preserve_ink_when_using_custom_accents() {
    use pixo_ui::{id, rgb, Gfx, Input, UiState};
    pixo_ui::win::init_com();
    let gfx = Gfx::new(true).unwrap();
    let surface = gfx.offscreen(400, 186, 1.).unwrap();
    for color in [NEON_YELLOW, Color::BLACK, rgb(0xff00ff)] {
        let settings = pixo_core::settings::Settings {
            neon: true, theme: "neon".into(), color_accent: Some(color.to_hex()), ..Default::default()
        };
        let th = Theme::from_settings(&settings, 12);
        assert_eq!(capsule_ink(&th, Tone::Selected), th.ink);
        assert_eq!(capsule_ink(&th, Tone::Accent), if color == Color::BLACK { Color::WHITE } else { Color::BLACK });
        let mut input = Input::default();
        let mut state = UiState::default();
        let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, 1.);
        ui.cv.fill_rect(rect(0., 0., 400., 186.), &th.body);
        segment(&mut ui, &th, id("usage"), rect(14., 12., 372., 28.), &["Limits", "Pace", "Cost"], 1);
        segment(&mut ui, &th, id("search"), rect(14., 49., 372., 28.), &["Search", "Ask AI", "Notes"], 0);
        segment(&mut ui, &th, id("shelf"), rect(14., 86., 148., 24.), &["Shelf", "Recent"], 0);
        segment(&mut ui, &th, id("music"), rect(170., 86., 216., 24.), &["Lyrics", "Stage", "Cover", "Disc"], 2);
        capsule(&mut ui, &th, id("send"), rect(14., 120., 119., 28.), "Send files", Tone::Accent);
        capsule(&mut ui, &th, id("copy"), rect(141., 120., 119., 28.), "Clipboard", Tone::Plain);
        capsule(&mut ui, &th, id("stop"), rect(268., 120., 118., 28.), "Stop", Tone::Plain);
        switch(&mut ui, &th, id("enabled"), rect(14., 156., 36., 18.), true);
        switch(&mut ui, &th, id("disabled"), rect(60., 156., 36., 18.), false);
        surface.end(&gfx, ui.end()).unwrap();
        if color == rgb(0xff00ff) {
            if let Some(out) = std::env::var_os("PIXO_CONTROL_PREVIEW") {
                surface.save_png(&gfx, std::path::Path::new(&out)).unwrap();
            }
        }
    }
}
