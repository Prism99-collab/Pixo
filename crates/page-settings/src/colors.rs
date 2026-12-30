//! The Colors page: paint the notch yourself.
//!  • six things to paint: Accent, Glow, Edge, Clock, Panel and Pills;
//!  • a hue / saturation wheel and a brightness mixer for the one picked, shown live while you drag;
//!    "Auto" gives that one back to the notch (the theme's own);
//!  • presets that set them at once, and Shuffle: a random palette built from colour harmony.
//! Nothing runs in the background: the page costs only while you drag.

use pixo_core::loc::{t, t_key};
use pixo_core::settings::Settings;
use pixo_core::Wake;
use pixo_kit::theme::NEON_YELLOW;
use pixo_kit::{capsule_width, Cx, Page, Theme};
use pixo_ui::{id, mix, pt, rect, rgb, stop, white, Color, Cursor, Ease, Paint, Rect, Stroke, TextStyle, Ui};

use crate::changed;
use crate::wheel::ColorWheel;

pub const PAINT_NAMES: [&str; 6] = ["Accent", "Glow", "Edge", "Clock", "Panel", "Pills"];
pub const PAINT_HINTS: [&str; 6] = ["Sliders, page dots, highlights", "The light behind the open panel", "The rim around the notch", "The time in the header", "The notch's own body, kept dark", "Secondary buttons and selected tabs"];
const PANEL: usize = 4;

/// A preset: its name, then accent, glow, edge and clock (None: left to the notch).
pub type Preset = (&'static str, Option<[&'static str; 4]>);
pub const PRESETS: [Preset; 8] = [
    ("Original · the notch decides", None),
    ("Synth", Some(["#FF2E88", "#7B2CFF", "#FF2E88", "#FF8BC4"])),
    ("Neon Night", Some(["#FEE801", "#2FE0C6", "#3CD5FF", "#FEE801"])),
    ("Ocean", Some(["#3FA9F5", "#0B5ED7", "#64D2FF", "#BFE9FF"])),
    ("Sunset", Some(["#FF7A45", "#FF2D55", "#FFB86B", "#FFD6A5"])),
    ("Terminal", Some(["#00FF66", "#00B140", "#00FF66", "#7DFFAE"])),
    ("Sakura", Some(["#FF8FB1", "#C77DFF", "#FFC2D1", "#FFE5EC"])),
    ("Aurora", Some(["#4ADE80", "#22D3EE", "#A78BFA", "#CFFAFE"])),
];

/// While dragging, the rest of the notch is repainted at most this often.
const LIVE_EVERY: f64 = 0.08;

fn slot(s: &mut Settings, p: usize) -> &mut Option<String> {
    match p {
        0 => &mut s.color_accent,
        1 => &mut s.color_glow,
        2 => &mut s.color_edge,
        3 => &mut s.color_clock,
        4 => &mut s.color_panel,
        _ => &mut s.color_pills,
    }
}

fn paints(s: &Settings) -> [Option<String>; 6] {
    [s.color_accent.clone(), s.color_glow.clone(), s.color_edge.clone(), s.color_clock.clone(), s.color_panel.clone(), s.color_pills.clone()]
}

/// The body stays dark whatever is picked: text on it must stay readable.
fn max_value(p: usize) -> f32 {
    if p == PANEL {
        0.38
    } else {
        1.0
    }
}

fn paint_end(p: &Paint) -> Color {
    match p {
        Paint::Solid(c) => *c,
        Paint::Linear { stops, .. } | Paint::Radial { stops, .. } => stops.last().map(|s| s.color).unwrap_or(Color::BLACK),
    }
    .a(1.0)
}

/// What each one looks like when it's left to the notch (`base`: the theme without your colours).
fn default_for(base: &Theme, p: usize) -> Color {
    match p {
        0 => base.accent,
        1 => base.tint.unwrap_or(rgb(0x8E8E93)),
        2 => base.rim,
        3 => base.clock,
        4 => paint_end(&base.body),
        _ if base.is_neon() => NEON_YELLOW,
        _ => base.accent.mix(base.ink, 0.28),
    }
}

fn same(a: &Option<String>, b: Option<&str>) -> bool {
    match (a.as_deref(), b) {
        (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
        (None, None) => true,
        _ => false,
    }
}

/// The preset you're wearing (Original: everything left to the notch).
fn preset_worn(s: &Settings, pr: &Preset) -> bool {
    let c = |i: usize| pr.1.map(|c| c[i]);
    same(&s.color_accent, c(0)) && same(&s.color_glow, c(1)) && same(&s.color_edge, c(2)) && same(&s.color_clock, c(3)) && same(&s.color_pills, c(2)) && (pr.1.is_some() || s.color_panel.is_none())
}

fn apply_colors(s: &mut Settings, c: Option<[String; 4]>) {
    match c {
        Some([a, g, e, k]) => {
            s.color_accent = Some(a);
            s.color_glow = Some(g);
            s.color_pills = Some(e.clone());
            s.color_edge = Some(e);
            s.color_clock = Some(k);
        }
        None => {
            for p in 0..6 {
                *slot(s, p) = None;
            }
        }
    }
}

/// A palette from one hue: the accent, a glow beside it on the wheel, an edge a third of the way round, a clock
/// almost white.
fn shuffle_palette(h: f32) -> [String; 4] {
    [Color::from_hsv(h, 0.78, 1.0).to_hex(), Color::from_hsv(h + 28.0, 0.85, 0.92).to_hex(), Color::from_hsv(h + 120.0, 0.6, 1.0).to_hex(), Color::from_hsv(h, 0.18, 1.0).to_hex()]
}

pub struct ColorsPage {
    _wake: Wake,
    wheel: ColorWheel,
    paint: usize,
    h: f32,
    s: f32,
    v: f32,
    /// The theme without your colours (what "Auto" shows), and what it was made for.
    base: Option<(&'static str, u32, Theme)>,
    /// What the settings held when the mixer was last set from them: a change from outside sets it again.
    seen: Option<(&'static str, [Option<String>; 6])>,
    glide: bool,
    orb: (Color, Color, f64),
    copied_until: f64,
    spun_at: f64,
    live_at: f64,
    live_owed: bool,
    seed: u64,
}

impl ColorsPage {
    pub fn new(wake: Wake) -> ColorsPage {
        ColorsPage {
            _wake: wake,
            wheel: ColorWheel::default(),
            paint: 0,
            h: 0.0,
            s: 0.0,
            v: 1.0,
            base: None,
            seen: None,
            glide: false,
            orb: (Color::WHITE, Color::WHITE, -1.0),
            copied_until: -1.0,
            spun_at: -10.0,
            live_at: -1.0,
            live_owed: false,
            seed: pixo_core::time::tick_ms() | 1,
        }
    }

    /// The page with this one picked (0 accent … 5 pills): for pictures and tests.
    pub fn with_paint(mut self, p: usize) -> ColorsPage {
        self.paint = p.min(5);
        self
    }

    fn base(&mut self, key: &'static str) -> &Theme {
        let hour = pixo_core::time::local_now().hour;
        if !matches!(&self.base, Some((k, h, _)) if *k == key && *h == hour) {
            self.base = Some((key, hour, Theme::for_key(key, hour)));
        }
        &self.base.get_or_insert_with(|| (key, hour, Theme::for_key(key, hour))).2
    }

    fn color_of(&mut self, cx: &Cx, p: usize) -> Color {
        let own = match p {
            0 => &cx.settings.color_accent,
            1 => &cx.settings.color_glow,
            2 => &cx.settings.color_edge,
            3 => &cx.settings.color_clock,
            4 => &cx.settings.color_panel,
            _ => &cx.settings.color_pills,
        };
        match own.as_deref().and_then(Color::parse) {
            Some(c) => c,
            None => default_for(self.base(cx.th.key), p),
        }
    }

    /// The mixer set from the colour being painted (a new target, a preset, a change from outside).
    fn select(&mut self, cx: &Cx, p: usize) {
        self.paint = p;
        let (h, s, v) = self.color_of(cx, p).to_hsv();
        if s > 0.0 {
            self.h = h; // a grey keeps the last hue (its own is meaningless)
        }
        self.s = s;
        self.v = v;
        self.glide = true;
        self.seen = Some((cx.th.key, paints(cx.settings)));
    }

    /// Dragging on the wheel or the mixer: the notch takes the colour as you go.
    fn paint_live(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let code = Color::from_hsv(self.h, self.s, self.v.min(max_value(self.paint))).to_hex();
        let at = slot(cx.settings, self.paint);
        if at.as_deref() == Some(code.as_str()) {
            return;
        }
        *at = Some(code);
        self.seen = Some((cx.th.key, paints(cx.settings)));
        // NEEDS Cmd::SettingsPreview (apply the theme, don't save): until it exists the drag is applied through
        // SettingsChanged, held to a few times a second so the file isn't written every frame.
        if ui.st.time - self.live_at >= LIVE_EVERY {
            self.live_at = ui.st.time;
            self.live_owed = false;
            changed(cx);
        } else {
            self.live_owed = true;
        }
    }

    fn commit(&mut self, cx: &mut Cx) {
        self.live_owed = false;
        self.seen = Some((cx.th.key, paints(cx.settings)));
        changed(cx);
    }

    fn apply_preset(&mut self, cx: &mut Cx, colors: Option<[String; 4]>) {
        let panel = cx.settings.color_panel.take();
        let keep_panel = colors.is_some();
        apply_colors(cx.settings, colors);
        if keep_panel {
            cx.settings.color_panel = panel;
        }
        self.commit(cx);
        self.select(cx, self.paint);
    }

    fn random_hue(&mut self) -> f32 {
        // xorshift: any hue will do, it only has to differ from the last
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed % 36000) as f32 / 100.0
    }
}

/// Keep hit areas generous while the controls blend into the page.
fn action(ui: &mut Ui, key: u64, r: Rect, ink: Color, selected: bool) -> pixo_ui::Response {
    let resp = ui.interact(key, r);
    if resp.hovered { ui.cursor(Cursor::Hand); }
    let hover = ui.feedback(mix(key, 81), &resp, 0.78);
    if selected || hover > 0. {
        ui.cv.fill_oval(r, Paint::glow(ink.a(0.15 * hover + if selected { 0.12 } else { 0. })));
    }
    if selected {
        ui.cv.fill_rrect(rect(r.cx() - 8., r.bottom() - 2., 16., 2.), 1., ink);
    }
    resp
}

/// Text that shrinks a little to its box rather than being cut (a long word in another language).
fn fit_text(ui: &mut Ui, text: &str, r: Rect, st: TextStyle) {
    let w = ui.cv.measure(text, &st, f32::INFINITY).w;
    let st = if w > r.w && w > 0.0 { st.size((st.size * r.w / w).max(7.0)) } else { st };
    ui.cv.text(text, r, &st);
}

impl Page for ColorsPage {
    fn release_graphics(&mut self) {
        self.wheel = Default::default();
    }

    fn shown(&mut self, cx: &mut Cx) {
        self.select(cx, self.paint);
        self.glide = false;
    }

    fn hidden(&mut self) {
        self.copied_until = -1.0;
    }

    fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let neon = th.is_neon();
        let now = ui.st.time;
        // the theme or a colour changed somewhere else (the theme button, the settings window): the mixer follows
        if !matches!(&self.seen, Some((k, p)) if *k == th.key && *p == paints(cx.settings)) {
            let first = self.seen.is_none();
            self.select(cx, self.paint);
            self.glide = !first;
        }
        if self.live_owed && now - self.live_at >= LIVE_EVERY {
            self.live_at = now;
            self.live_owed = false;
            changed(cx);
        } else if self.live_owed {
            ui.wake_in(LIVE_EVERY);
        }
        let glide = std::mem::take(&mut self.glide);
        let body = if neon { r.margin(16.0, 4.0, 14.0, 4.0) } else { r.margin(16.0, 4.0, 16.0, 4.0) };
        let maxv = max_value(self.paint);
        let scroll = slot(cx.settings, self.paint).is_some();
        let mark = if neon { NEON_YELLOW } else { th.ink };

        // ── the mixer: wheel + brightness
        let top = body.y + ((body.h - 188.0) / 2.0).round();
        let wheel_r = rect(body.x, top, 152.0, 152.0);
        let wheel_id = id("colors.wheel");
        let ev = self.wheel.interact(ui, wheel_id, wheel_r, &mut self.h, &mut self.s, scroll);
        if ev.picked {
            // Only pure black has no visible hue. Preserve all other dark shades.
            self.v = if self.v == 0.0 && !ev.scrolled { maxv } else { self.v.min(maxv) };
            self.paint_live(ui, cx);
        }
        if ev.committed {
            self.commit(cx);
        }

        // Use the whole track for the gradient so its colour at the thumb
        // matches the chosen value. A progress fill rescales the gradient.
        let bar = rect(body.x + 4.0, top + 162.0, 144.0, 26.0);
        let sl = ui.drag_interact(id("colors.bright"), bar);
        if sl.hovered || sl.held { ui.cursor(Cursor::Hand); }
        let step = ui.wheel_over(bar);
        if sl.held || sl.clicked || step != 0.0 {
            let level = if sl.held || sl.clicked {
                (ui.mouse().x - bar.x) / bar.w
            } else {
                self.v / maxv + step * 0.04
            };
            self.v = level.clamp(0., 1.) * maxv;
            self.paint_live(ui, cx);
        }
        if sl.released || step != 0.0 {
            self.commit(cx);
        }

        let auto = slot(cx.settings, self.paint).is_none();
        let current = self.color_of(cx, self.paint);
        self.wheel.draw(ui, wheel_id, wheel_r, self.h, self.s, current, glide);
        let full = Color::from_hsv(self.h, self.s, maxv);
        let fill = Paint::horizontal(&[stop(0.0, Color::BLACK), stop(1.0, full)]);
        let track = rect(bar.x, bar.cy() - 3., bar.w, 6.);
        ui.cv.fill_rrect(track, 3., fill);
        ui.cv.stroke_rrect(track, 3., white(0.22), 1.);
        let thumb = pt(bar.x + bar.w * (self.v / maxv).min(1.), bar.cy());
        let size = if sl.held { 7.5 } else { 6. };
        ui.cv.fill_circle(thumb, size, current.a(1.));
        ui.cv.stroke_circle(thumb, size, Color::WHITE, &Stroke::new(1.75));

        let right = rect(body.x + 168.0, body.y + ((body.h - 203.0) / 2.0).round(), body.w - 168.0, 203.0);

        // ── what to paint: six swatches, one ring that slides to the one being painted
        let cw = right.w / 6.0;
        let targets = rect(right.x, right.y, right.w, 49.);
        let scroll_pick = pixo_kit::wheel_selection(ui, id("colors.targets"), targets, PAINT_NAMES.len(), self.paint);
        let mut pick = scroll_pick;
        let card = rect(right.x, right.y + 54., right.w, 52.);
        let head = rect(right.x, card.bottom() + 7., right.w, 23.);
        let grid = rect(right.x - 2., head.bottom() + 5., right.w + 4., 62.);
        let preset_cell = |i: usize| grid.col(i % 4, 4, 0.).row(i / 4, 2, 0.).margin(2., 0., 2., 4.);
        // Show the preset in the six wells before committing it. A custom
        // panel survives a palette change, but Auto restores every color.
        let trial = (ui.st.active == 0 && cx.current)
            .then(|| (0..PRESETS.len()).find(|&i| ui.contains_mouse(preset_cell(i))))
            .flatten();
        for (i, name) in PAINT_NAMES.iter().enumerate() {
            let cell = rect(right.x + cw * i as f32, right.y, cw, 46.0);
            let wid = mix(id("colors.target"), i as u64);
            let resp = ui.interact(wid, cell);
            if resp.hovered {
                ui.cursor(Cursor::Hand);
            }
            ui.tip(&resp, cell, &t(PAINT_HINTS[i]));
            let pop = ui.tween(mix(wid, 1), if resp.hovered { 1.12 } else { 1.0 }, 0.14, Ease::OutCubic);
            let c = pt(cell.cx(), cell.y + 15.0);
            let color = match trial.map(|index| PRESETS[index].1) {
                Some(None) => default_for(self.base(th.key), i),
                Some(Some(colors)) if i != PANEL => Color::parse(colors[if i == 5 { 2 } else { i }]).unwrap_or(th.ink),
                _ => self.color_of(cx, i),
            };
            if self.paint == i || resp.hovered {
                ui.cv.fill_oval(Rect::centered(c, 38., 38.), Paint::glow(color.a(0.30)));
            }
            ui.cv.fill_circle(c, 12.0 * pop, color);
            ui.cv.stroke_circle(c, 12.0 * pop - 0.5, white(0.2), &Stroke::new(1.0));
            let on = i == self.paint;
            let st = if on { th.text(11.0).semibold() } else { th.text_dim(11.0) };
            fit_text(ui, &t_key(&format!("swatch:{name}"), name), rect(cell.x + 2.0, cell.y + 30.0, cell.w - 4.0, 16.0), st.center());
            if resp.clicked && !on {
                pick = Some(i);
            }
        }
        let ring_x = ui.tween(id("colors.ring"), right.x + cw * self.paint as f32 + cw / 2.0, 0.24, Ease::OutCubic);
        ui.cv.stroke_circle(pt(ring_x, right.y + 15.0), 15.25, mark, &Stroke::new(1.5));

        // Active color, copyable code and Auto.
        ui.cv.fill_oval(card, Paint::glow(current.a(0.12)));
        if self.orb.1 != current {
            let shown = self.orb.0.mix(self.orb.1, Ease::OutCubic.at(((now - self.orb.2) / 0.18).clamp(0.0, 1.0) as f32));
            self.orb = (if glide && !ui.st.reduce_motion { shown } else { current }, current, now);
        }
        let k = Ease::OutCubic.at(((now - self.orb.2) / 0.18).clamp(0.0, 1.0) as f32);
        if k < 1.0 && self.orb.0 != self.orb.1 {
            ui.animate();
        }
        let orb = rect(card.x + 4., card.y + 9., 34., 34.);
        ui.cv.fill_circle(orb.center(), 16., self.orb.0.mix(self.orb.1, k).a(1.));
        ui.cv.stroke_circle(orb.center(), 16., white(0.3), &Stroke::new(1.));

        let auto_label = t("Auto");
        let aw = capsule_width(ui, th, &auto_label);
        let chip = rect(card.right() - aw, card.y + 4.0, aw, 23.0);
        let auto_resp = action(ui, id("colors.auto"), chip, mark, auto);
        fit_text(ui, &auto_label, chip, th.text(11.5).center().middle().semibold());
        ui.tip(&auto_resp, chip, &t("Let the notch choose this one (the app's colour, the theme's own)"));

        let code_r = rect(orb.right() + 8.0, card.y + 1.0, chip.x - 4.0 - orb.right() - 8.0, 29.0);
        let hint_r = rect(orb.right() + 8.0, card.y + 30.0, card.right() - 9.0 - orb.right() - 8.0, 18.0);
        let code_resp = ui.interact(id("colors.code"), code_r);
        let hint_resp = ui.interact(id("colors.hint"), hint_r);
        let hint = t(PAINT_HINTS[self.paint]);
        ui.tip(&code_resp, code_r, &t("Click to copy the colour code"));
        ui.tip(&hint_resp, hint_r, &hint);
        let over_code = code_resp.hovered || hint_resp.hovered;
        if over_code {
            ui.cursor(Cursor::Hand);
        }
        let hex = current.to_hex();
        if code_resp.clicked || hint_resp.clicked {
            if pixo_ui::win::set_clipboard_text(&hex) {
                self.copied_until = now + 1.1;
                pixo_sound::play("Copy");
            } else {
                pixo_core::log!("colors: the clipboard is busy");
            }
        }
        let copied = now < self.copied_until;
        if copied {
            ui.wake_in(self.copied_until - now);
        }
        let code = if copied { t("Copied") } else { hex };
        let code_st = th.text(14.0).semibold().tabular().middle().trim();
        let code_w = ui.cv.measure(&code, &code_st, f32::INFINITY).w.min(code_r.w - 17.0);
        ui.cv.text(&code, code_r.with_w(code_r.w - 17.0), &code_st);
        let glyph = ui.fade(id("colors.copy"), over_code || copied, 0.1);
        if glyph > 0.01 {
            ui.cv.push_alpha(glyph);
            ui.cv.text(if copied { "\u{E73E}" } else { "\u{E8C8}" }, rect(code_r.x + code_w + 6.0, code_r.y + 1.0, 11.0, code_r.h), &TextStyle::icon(11.0, th.dim));
            ui.cv.pop();
        }
        ui.cv.text(&hint, hint_r, &th.text_dim(11.0).trim());

        // ── presets, shuffle, reset
        let reset_label = t("Reset");
        let rw = capsule_width(ui, th, &reset_label);
        let reset_r = rect(head.right() - rw, head.y, rw, 23.0);
        let reset = action(ui, id("colors.reset"), reset_r, mark, false);
        fit_text(ui, &reset_label, reset_r, th.text(11.5).center().middle());
        ui.tip(&reset, reset_r, &t("Back to the notch's own colours"));
        let shuffle_label = t("Shuffle");
        let label_st = th.text(11.5).middle();
        let sw = (ui.cv.measure(&shuffle_label, &label_st, f32::INFINITY).w + 34.0).ceil();
        let shuffle_r = rect(reset_r.x - 4.0 - sw, head.y, sw, 23.0);
        let shuffle = action(ui, id("colors.shuffle"), shuffle_r, mark, false);
        fit_text(ui, &t("Presets"), head.with_w((shuffle_r.x - head.x).max(1.)), th.text(12.).semibold().middle());
        ui.tip(&shuffle, shuffle_r, &t("A random palette from colour harmony"));
        // its icon turns once: the dice roll
        let turn = Ease::OutCubic.at(((now - self.spun_at) / 0.48).clamp(0.0, 1.0) as f32);
        if turn < 1.0 && !ui.st.reduce_motion {
            ui.animate();
        }
        let icon = rect(shuffle_r.x + 10.0, shuffle_r.y + 1.0, 10.0, shuffle_r.h);
        ui.cv.push_rotate(if ui.st.reduce_motion { 0. } else { 360. * turn }, icon.center());
        ui.cv.text("\u{E8B1}", icon, &TextStyle::icon(10.0, th.ink));
        ui.cv.pop();
        ui.cv.text(&shuffle_label, rect(icon.right() + 4.0, shuffle_r.y, shuffle_r.w - 24.0, shuffle_r.h), &label_st);

        let mut wear = None;
        for (i, pr) in PRESETS.iter().enumerate() {
            let tile = preset_cell(i);
            let wid = mix(id("colors.preset"), i as u64);
            let resp = ui.interact(wid, tile);
            if resp.hovered {
                ui.cursor(Cursor::Hand);
            }
            ui.tip(&resp, tile, &t(pr.0));
            if resp.clicked {
                ui.tween_restart(mix(wid, 1), 0.94);
                wear = Some(i);
            }
            let k = ui.tween(mix(wid, 1), if resp.hovered { 1.05 } else { 1.0 }, if resp.clicked { 0.22 } else { 0.14 }, Ease::OutCubic);
            ui.push_zoom(k, tile.center());
            if resp.hovered {
                ui.cv.fill_oval(tile, Paint::glow(mark.a(0.15)));
            }
            if preset_worn(cx.settings, pr) {
                ui.cv.fill_rrect(rect(tile.cx() - 8., tile.bottom() - 2., 16., 2.), 1., mark);
            }
            match pr.1 {
                None => {
                    let label = t("Auto");
                    let st = th.text(11.0).middle();
                    let w = ui.cv.measure(&label, &st, f32::INFINITY).w.min(tile.w - 22.0);
                    let x = tile.cx() - (w + 14.0) / 2.0;
                    // "left to the notch": a little spectrum
                    let spectrum = Paint::diagonal(&[stop(0.0, rgb(0xFF5E5E)), stop(0.25, rgb(0xFFD60A)), stop(0.5, rgb(0x30D158)), stop(0.75, rgb(0x0A84FF)), stop(1.0, rgb(0xBF5AF2))]);
                    ui.cv.fill_circle(pt(x + 5.0, tile.cy()), 5.0, spectrum);
                    fit_text(ui, &label, rect(x + 14.0, tile.y - 0.5, w, tile.h), st);
                }
                Some(colors) => {
                    for (j, c) in colors.iter().enumerate() {
                        // Fan out the painted samples without shifting the hit target.
                        let spread = ((k - 1.) * 20.).clamp(0., 1.);
                        let offset = j as f32 - 1.5;
                        let p = pt(tile.cx() + offset * (10. + spread * 2.), tile.cy() - 1. - (2.25 - offset * offset) * spread);
                        ui.cv.fill_circle(p, 6.5, rgb(0x11111a));
                        ui.cv.fill_circle(p, 5.75, Color::parse(c).unwrap_or(Color::WHITE));
                    }
                }
            }
            ui.pop();
        }
        // ── what was clicked, once everything is drawn
        if let Some(p) = pick {
            self.select(cx, p);
            self.copied_until = -1.;
            if scroll_pick.is_none() { pixo_sound::play("Pick"); }
            ui.animate();
        }
        if auto_resp.clicked {
            let fixed = Color::from_hsv(self.h, self.s, self.v.min(maxv)).to_hex();
            let at = slot(cx.settings, self.paint);
            *at = if at.is_none() { Some(fixed) } else { None };
            self.commit(cx);
            self.select(cx, self.paint);
            pixo_sound::play("Tap");
            ui.animate();
        }
        if reset.clicked {
            self.apply_preset(cx, None);
            pixo_sound::play("Tap");
            ui.animate();
        }
        if shuffle.clicked {
            self.spun_at = now;
            let h = self.random_hue();
            self.apply_preset(cx, Some(shuffle_palette(h)));
            pixo_sound::play("Spin");
            ui.animate();
        }
        if let Some(i) = wear {
            self.apply_preset(cx, PRESETS[i].1.map(|c| c.map(str::to_string)));
            pixo_sound::play("Love");
            ui.animate();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_are_real_colours() {
        for (name, colors) in PRESETS {
            assert!(!name.is_empty());
            for c in colors.into_iter().flatten() {
                assert!(Color::parse(c).is_some(), "{c}");
            }
        }
    }

    #[test]
    fn a_preset_is_worn_until_a_colour_moves() {
        let mut s = Settings::default();
        apply_colors(&mut s, None);
        assert!(preset_worn(&s, &PRESETS[0]));
        assert!(!preset_worn(&s, &PRESETS[1]));
        apply_colors(&mut s, PRESETS[3].1.map(|c| c.map(str::to_string)));
        assert!(preset_worn(&s, &PRESETS[3]));
        assert_eq!(s.color_pills, s.color_edge, "the pills wear the edge's colour");
        s.color_accent = Some("#3fa9f5".into());
        assert!(preset_worn(&s, &PRESETS[3]), "the case of a code doesn't matter");
        s.color_clock = Some("#000000".into());
        assert!(!preset_worn(&s, &PRESETS[3]));
        // Original also means the panel is the notch's own
        apply_colors(&mut s, None);
        s.color_panel = Some("#201020".into());
        assert!(!preset_worn(&s, &PRESETS[0]));
    }

    #[test]
    fn shuffle_builds_a_palette_from_one_hue() {
        let p = shuffle_palette(200.0);
        let hue = |c: &String| Color::parse(c).map(|c| c.to_hsv().0).unwrap_or(-1.0);
        assert!((hue(&p[0]) - 200.0).abs() < 1.0);
        assert!((hue(&p[1]) - 228.0).abs() < 1.0);
        assert!((hue(&p[2]) - 320.0).abs() < 1.0);
        // near the end of the wheel the hues wrap round
        assert!((hue(&shuffle_palette(350.0)[2]) - 110.0).abs() < 1.0);
    }

    #[test]
    fn auto_shows_the_themes_own() {
        let base = Theme::for_key("abyss", 9);
        assert_eq!(default_for(&base, 0), base.accent);
        assert_eq!(default_for(&base, 2), base.rim);
        assert_eq!(default_for(&base, 4).a, 1.0);
        assert_eq!(default_for(&Theme::for_key("neon", 9), 5), NEON_YELLOW);
        assert_eq!(default_for(&Theme::for_key("mono", 9), 1), rgb(0x8E8E93), "no glow of its own: a quiet grey");
        assert_eq!(max_value(PANEL), 0.38);
    }
}
