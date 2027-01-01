//! The nine themes as plain values: colours, materials and shapes the widgets draw with.
//!
//! Pages never pick a theme colour by hand. They take a material (`tile`, `edge`, `sheen`) or pass a
//! system colour through `Theme::c`, which moves it onto the theme's palette (green is emerald in
//! Crystal, matcha in Coffee, teal in Abyss).

use pixo_core::settings::Settings;
use pixo_ui::{argb, rgb, stop, white, Color, Font, Paint, Stop, TextStyle};

/// The system colours pages speak in. `Theme::c` moves them onto the theme's own palette.
pub mod sys {
    use pixo_ui::{rgb, Color};
    pub const GREEN: Color = rgb(0x30D158);
    pub const BLUE: Color = rgb(0x0A84FF);
    pub const CYAN: Color = rgb(0x64D2FF);
    pub const TEAL: Color = rgb(0x30D5C8);
    pub const ORANGE: Color = rgb(0xFF9F0A);
    pub const YELLOW: Color = rgb(0xFFD60A);
    pub const PURPLE: Color = rgb(0xBF5AF2);
    pub const INDIGO: Color = rgb(0x5E5CE6);
    pub const RED: Color = rgb(0xFF453A);
    pub const PINK: Color = rgb(0xFF375F);
}

/// How a theme's controls are built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    /// Original: flat dark tiles, round shapes.
    Plain,
    /// Mono, Minimal, Prism, Crystal, Abyss, Dusk, Coffee: a tile material, a rim catching light, a sheen.
    Glass,
    /// Neon: plates cut at 45°, cyan edges, yellow marks.
    Cut,
}

/// The order themes come in (the theme button moves to the next one).
pub const ORDER: [&str; 9] = ["mono", "original", "minimal", "neon", "liquid", "crystal", "abyss", "g6", "coffee"];

pub fn name_of(key: &str) -> &'static str {
    match key {
        "original" => "Original",
        "minimal" => "Minimal",
        "neon" => "Neon",
        "liquid" => "Prism",
        "crystal" => "Crystal",
        "abyss" => "Abyss",
        "g6" => "Dusk",
        "coffee" => "Coffee",
        _ => "Mono",
    }
}

/// A saved theme name as one of the nine keys (anything unknown is Mono).
pub fn valid_key(key: &str) -> &'static str {
    ORDER.iter().copied().find(|k| *k == key).unwrap_or("mono")
}

pub fn next_key(key: &str) -> &'static str {
    let at = ORDER.iter().position(|k| *k == key).unwrap_or(0);
    ORDER[(at + 1) % ORDER.len()]
}

/// The coffee of the hour: a latte in the morning, a cappuccino at midday, a mocha late afternoon, an espresso at night.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Brew {
    pub key: &'static str,
    pub top: Color,
    pub mid: Color,
    pub bottom: Color,
    pub crema: Color,
    pub foam: Color,
    pub accent: Color,
    pub tint: Color,
}

pub const LATTE: Brew = Brew { key: "latte", top: argb(0xFC160D08), mid: argb(0xFA29190F), bottom: argb(0xF8442A19), crema: rgb(0xE4BC8C), foam: rgb(0xF7E8D2), accent: rgb(0xEABF8E), tint: rgb(0x9C6C44) };
pub const CAPPUCCINO: Brew = Brew { key: "cappuccino", top: argb(0xFC130B07), mid: argb(0xFA23150D), bottom: argb(0xF83A2314), crema: rgb(0xD89E62), foam: rgb(0xF3DFC3), accent: rgb(0xE0A86E), tint: rgb(0x8E5831) };
pub const MOCHA: Brew = Brew { key: "mocha", top: argb(0xFC120906), mid: argb(0xFA21100B), bottom: argb(0xF8361910), crema: rgb(0xC67E4D), foam: rgb(0xEED1B6), accent: rgb(0xDC8E5F), tint: rgb(0x803C24) };
pub const ESPRESSO: Brew = Brew { key: "espresso", top: argb(0xFC0F0805), mid: argb(0xFA1C1009), bottom: argb(0xF82C180D), crema: rgb(0xBC7A42), foam: rgb(0xEAD2B2), accent: rgb(0xD49C64), tint: rgb(0x7A4422) };

pub fn brew_at(hour: u32) -> Brew {
    match hour {
        5..=10 => LATTE,
        11..=15 => CAPPUCCINO,
        16..=19 => MOCHA,
        _ => ESPRESSO,
    }
}

// Neon's palette (Cyber.xaml).
pub const NEON_YELLOW: Color = rgb(0xFEE801);
pub const NEON_CYAN: Color = rgb(0x3CD5FF);
pub const NEON_NIGHT: Color = rgb(0x00060E);
pub const NEON_EDGE: Color = argb(0x703CD5FF);
pub const NEON_PLATE: Color = rgb(0x091721);
pub const NEON_RED: Color = rgb(0xFF2A4F);
pub const NEON_LABEL: Color = argb(0xEB8DE9FF);

#[derive(Clone, Debug)]
pub struct Theme {
    pub key: &'static str,
    pub name: &'static str,
    pub family: Family,
    /// Scoped to one rendered notch page, never the floating menus or preferences.
    pub(crate) circuit: Option<Color>,
    /// Mono and Minimal: no glow, no living background, no bounce.
    pub quiet: bool,

    // ── the notch's body
    /// From the screen's edge down.
    pub body: Paint,
    /// The body's colour where it meets the screen's edge (the ears, the side pills' necks).
    pub top: Color,
    pub rim: Color,
    /// The rim's strength at rest (0..1).
    pub rim_idle: f32,
    /// The glow under the open notch; None follows the app in front or the song.
    pub pills: Option<Color>,
    pub tint: Option<Color>,
    pub tint_always: bool,

    // ── ink
    pub ink: Color,
    /// Second-level text.
    pub dim: Color,
    /// Third-level text and resting icons.
    pub faint: Color,
    pub label: Color,
    pub clock: Color,
    pub fps: Color,
    /// The colour of emphasis: what's selected, what's on, the main button.
    pub accent: Color,
    /// Text on a fill of `accent`.
    pub on_accent: Color,
    /// The theme button's colour.
    pub signature: Color,

    // ── materials
    /// A flat tile (cards, rows at rest).
    pub tile_flat: Color,
    /// The control material (keys, capsules, a row under the pointer).
    pub tile: Paint,
    /// The rim of a control: catches light at the top, fades down.
    pub edge: Paint,
    /// Light on the upper half of a control.
    pub sheen: Paint,
    pub switch_off: Paint,
    pub switch_on: Paint,
    pub knob_on: Color,
    /// A slider's or a meter's empty track.
    pub track: Color,
    /// Floating sheets: menus, hints, pickers.
    pub sheet: Color,
    pub sheet_edge: Color,
    /// A hairline between rows.
    pub line: Color,

    // ── shape and type
    /// Corner radius of compact controls (capsules, keys, rows).
    pub button_radius: f32,
    pub font_body: Font,
    pub font_display: Font,

    map: fn(Color) -> Color,
    /// Coffee: the brew this theme was made for.
    pub brew: Option<Brew>,
}

fn bytes(c: Color) -> (u8, u8, u8, u8) {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    (b(c.a), b(c.r), b(c.g), b(c.b))
}

fn from_bytes(a: u8, r: u8, g: u8, b: u8) -> Color {
    Color::rgba(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, a as f32 / 255.0)
}

fn pick(palette: &[(u32, Color)], r: u8, g: u8, b: u8) -> Option<Color> {
    let key = (r as u32) << 16 | (g as u32) << 8 | b as u32;
    palette.iter().find(|(k, _)| *k == key).map(|(_, c)| *c)
}

/// Is this a neutral grey in the range cards and tiles use? Returns its level.
fn tile_grey(r: u8, g: u8, b: u8, lo: u8, hi: u8) -> Option<u8> {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    (max - min <= 6 && max >= lo && max <= hi).then_some(max)
}

fn map_same(c: Color) -> Color {
    c
}

/// Greys become true neutrals; colours keep two thirds of their saturation, so only warnings stand out.
fn map_mono(c: Color) -> Color {
    let (a, r, g, b) = bytes(c);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let v = ((r as u32 + g as u32 + b as u32) / 3) as u8;
    if max - min <= 12 {
        return from_bytes(a, v, v, v);
    }
    let ease = |ch: u8| (ch as f32 + (v as f32 - ch as f32) * 0.33).round() as u8;
    from_bytes(a, ease(r), ease(g), ease(b))
}

/// Greys become steps of the graphite ramp; colours lose a fifth of their saturation.
fn map_minimal(c: Color) -> Color {
    let (a, r, g, b) = bytes(c);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    if max - min <= 10 {
        let v = ((r as u32 + g as u32 + b as u32) / 3) as u8;
        return from_bytes(a, v, v, v.saturating_sub(1));
    }
    let grey = (r as f32 + g as f32 + b as f32) / 3.0;
    let ease = |ch: u8| (ch as f32 + (grey - ch as f32) * 0.2).round() as u8;
    from_bytes(a, ease(r), ease(g), ease(b))
}

fn map_prism(c: Color) -> Color {
    let (a, r, g, b) = bytes(c);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    if max - min > 6 || !(12..=76).contains(&max) {
        return c;
    }
    if (0xE0..0xFF).contains(&a) {
        return rgb(0x141326); // floating menus
    }
    from_bytes((a as f32 * 0.64) as u8, max + 6, max + 5, max + 26)
}

fn map_abyss(c: Color) -> Color {
    const P: [(u32, Color); 9] = [(0x30D158, rgb(0x2EE6D6)), (0x34C759, rgb(0x2EE6D6)), (0x0A84FF, rgb(0x46A8FF)), (0x64D2FF, rgb(0x7CF5FF)), (0xFF9F0A, rgb(0xFFB86B)), (0xFFD60A, rgb(0xFFD87A)), (0xBF5AF2, rgb(0xB98CFF)), (0x5E5CE6, rgb(0x7A8CFF)), (0xFF453A, rgb(0xFF5A7A))];
    let (a, r, g, b) = bytes(c);
    if let Some(m) = pick(&P, r, g, b) {
        return m.a(c.a);
    }
    match tile_grey(r, g, b, 0x10, 0x44) {
        Some(max) => from_bytes(a, (max as f32 * 0.14) as u8, (max as f32 * 0.46) as u8, (max as f32 * 0.9) as u8),
        None => c,
    }
}

fn map_crystal(c: Color) -> Color {
    const P: [(u32, Color); 11] = [(0x30D158, rgb(0x52D6A4)), (0x34C759, rgb(0x52D6A4)), (0x30D5C8, rgb(0x7FE3F0)), (0x0A84FF, rgb(0x7795FF)), (0x64D2FF, rgb(0x7FE3F0)), (0x5E5CE6, rgb(0x9686FF)), (0xFF9F0A, rgb(0xFFC66E)), (0xFFD60A, rgb(0xF6D97A)), (0xBF5AF2, rgb(0xB98CFF)), (0xFF453A, rgb(0xFF5E8E)), (0xFF375F, rgb(0xFF8FC4))];
    let (a, r, g, b) = bytes(c);
    if let Some(m) = pick(&P, r, g, b) {
        return m.a(c.a);
    }
    match tile_grey(r, g, b, 0x10, 0x44) {
        Some(_) if (0xE0..0xFF).contains(&a) => argb(0xF4160D26),
        Some(max) => from_bytes((a as f32 / 255.0 * (0x14 as f32 + (max - 0x10) as f32 * 0.8)) as u8, 0xE4, 0xD6, 0xFF),
        None => c,
    }
}

fn map_dusk(c: Color) -> Color {
    const P: [(u32, Color); 11] = [(0x0A84FF, rgb(0x2EC8FF)), (0x64D2FF, rgb(0x5EEBF0)), (0x30D158, rgb(0x3DF2B5)), (0x34C759, rgb(0x3DF2B5)), (0xFF9F0A, rgb(0xFF9A3C)), (0xFFD60A, rgb(0xFFC857)), (0xBF5AF2, rgb(0xC26BFF)), (0x5E5CE6, rgb(0x8C6BFF)), (0xFF453A, rgb(0xFF4D6D)), (0xFF375F, rgb(0xFF4F9A)), (0x30D5C8, rgb(0x22E1D1))];
    let (a, r, g, b) = bytes(c);
    if let Some(m) = pick(&P, r, g, b) {
        return m.a(c.a);
    }
    match tile_grey(r, g, b, 0x10, 0x44) {
        Some(_) if (0xE0..0xFF).contains(&a) => argb(0xF61A0B22), // menus and overlays: solid dusk
        Some(max) => from_bytes(a, max, (max as f32 * 0.55) as u8, (max as f32 * 1.35).min(255.0) as u8),
        None => c,
    }
}

fn map_coffee(c: Color) -> Color {
    const P: [(u32, Color); 11] = [(0x30D158, rgb(0xA9C87E)), (0x34C759, rgb(0xA9C87E)), (0x30D5C8, rgb(0x9CCB9A)), (0x0A84FF, rgb(0xDDA56B)), (0x64D2FF, rgb(0xE8CBA6)), (0x5E5CE6, rgb(0xB88A9C)), (0xFF9F0A, rgb(0xEEB84F)), (0xFFD60A, rgb(0xF2C96E)), (0xBF5AF2, rgb(0xC286B0)), (0xFF453A, rgb(0xE26350)), (0xFF375F, rgb(0xD87286))];
    let (a, r, g, b) = bytes(c);
    if let Some(m) = pick(&P, r, g, b) {
        return m.a(c.a);
    }
    match tile_grey(r, g, b, 0x10, 0x44) {
        Some(_) if (0xE0..0xFF).contains(&a) => argb(0xF620140D),
        Some(max) => from_bytes(a, (max as f32 * 1.22).min(255.0) as u8, (max as f32 * 0.86) as u8, (max as f32 * 0.62) as u8),
        None => c,
    }
}

/// Neon: the system colours become signal colours; greys become night-blue plates.
fn map_neon(c: Color) -> Color {
    const P: [(u32, Color); 10] = [(0x30D158, rgb(0x3CFFB0)), (0x34C759, rgb(0x3CFFB0)), (0x0A84FF, NEON_CYAN), (0x64D2FF, NEON_CYAN), (0xFF9F0A, rgb(0xFF9F2E)), (0xFFD60A, NEON_YELLOW), (0xBF5AF2, rgb(0xC86BFF)), (0x5E5CE6, rgb(0x7A8CFF)), (0xFF453A, NEON_RED), (0xFF375F, NEON_RED)];
    let (a, r, g, b) = bytes(c);
    if let Some(m) = pick(&P, r, g, b) {
        return m.a(c.a);
    }
    match tile_grey(r, g, b, 0x10, 0x44) {
        Some(max) => from_bytes(a, (max as f32 * 0.24) as u8, (max as f32 * 0.6) as u8, (max as f32 * 0.86) as u8),
        None => c,
    }
}

fn v(stops: &[Stop]) -> Paint {
    Paint::vertical(stops)
}

fn flat(c: Color) -> Paint {
    Paint::Solid(c)
}

fn luminance(fill: Color) -> f32 {
    let linear = |v: f32| {
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    0.2126 * linear(fill.r) + 0.7152 * linear(fill.g) + 0.0722 * linear(fill.b)
}

// Black and white text have equal contrast when (luminance + 0.05)^2 = 0.0525.
fn accent_ink(fill: Color) -> Color {
    let y = luminance(fill);
    if (y + 0.05).powi(2) > 0.0525 { Color::BLACK } else { Color::WHITE }
}

// The body is always dark. Keep user colours as close as possible to the
// original, accounting for translucent ink blending with the surface.
fn readable_on(ink: Color, surface: Color, ratio: f32) -> Color {
    let minimum = ratio * (luminance(surface) + 0.05) - 0.05;
    let visible = |c: Color| luminance(surface.mix(c, c.a)) >= minimum;
    if visible(ink) { return ink; }
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..6 {
        let mid = (lo + hi) * 0.5;
        if visible(ink.mix(Color::WHITE, mid)) { hi = mid; } else { lo = mid; }
    }
    ink.mix(Color::WHITE, hi)
}

impl Theme {
    /// Supply a Neon page's secondary colour without cloning all the materials.
    /// Siblings in a swipe can have different accents in the same frame.
    pub fn with_circuit(&mut self, color: Option<Color>, draw: impl FnOnce(&Self)) {
        let previous = self.circuit;
        self.circuit = color.filter(|_| self.is_neon());
        draw(self);
        self.circuit = previous;
    }

    /// The theme for a key as it comes, before the user's own colours.
    pub fn for_key(key: &str, hour: u32) -> Theme {
        let key = valid_key(key);
        let base = Theme {
            key,
            name: name_of(key),
            family: Family::Glass,
            circuit: None,
            quiet: false,
            body: v(&[stop(0.0, Color::BLACK), stop(0.55, Color::BLACK), stop(1.0, rgb(0x0B0B0E))]),
            top: Color::BLACK,
            rim: Color::WHITE,
            rim_idle: 0.3,
            pills: None,
            tint: None,
            tint_always: false,
            ink: Color::WHITE,
            dim: argb(0xC4FFFFFF),
            faint: argb(0x8CFFFFFF),
            label: argb(0xD1FFFFFF),
            clock: Color::WHITE,
            fps: argb(0xD9FFFFFF),
            accent: sys::INDIGO,
            on_accent: Color::WHITE,
            signature: Color::WHITE,
            tile_flat: rgb(0x26262A),
            tile: flat(rgb(0x26262A)),
            edge: flat(argb(0x30FFFFFF)),
            sheen: v(&[stop(0.0, argb(0x16FFFFFF)), stop(0.55, argb(0x00FFFFFF))]),
            switch_off: flat(rgb(0x3A3A3E)),
            switch_on: flat(sys::GREEN),
            knob_on: Color::WHITE,
            track: argb(0x38FFFFFF),
            sheet: argb(0xF2232326),
            sheet_edge: argb(0x30FFFFFF),
            line: argb(0x1AFFFFFF),
            button_radius: 13.0,
            font_body: Font::TEXT,
            font_display: Font::DISPLAY,
            map: map_same,
            brew: None,
        };
        match key {
            "original" => Theme {
                family: Family::Plain,
                signature: sys::INDIGO,
                body: v(&[stop(0., Color::BLACK), stop(0.62, rgb(0x080910)), stop(1., rgb(0x111221))]),
                accent: rgb(0xA8ADFF),
                on_accent: rgb(0x11132C),
                knob_on: rgb(0x062A16),
                ..base
            },
            "mono" => {
                let (ink, soft, line, step) = (Color::WHITE, argb(0xC4FFFFFF), argb(0x1CFFFFFF), argb(0x10FFFFFF));
                Theme {
                    quiet: true,
                    body: flat(Color::BLACK),
                    rim_idle: 0.17,
                    accent: rgb(0xF0F0F0),
                    on_accent: Color::BLACK,
                    clock: ink,
                    fps: ink,
                    dim: soft,
                    label: soft,
                    tile_flat: step,
                    tile: v(&[stop(0.0, rgb(0x212121)), stop(1.0, rgb(0x131313))]),
                    edge: flat(argb(0x30FFFFFF)),
                    sheen: flat(Color::TRANSPARENT),
                    switch_off: flat(argb(0x2CFFFFFF)),
                    switch_on: flat(ink),
                    knob_on: Color::BLACK,
                    line,
                    sheet: Color::BLACK,
                    sheet_edge: line,
                    button_radius: 14.0,
                    map: map_mono,
                    ..base
                }
            }
            "minimal" => {
                let (ink, soft, line, step) = (rgb(0xECEBE8), argb(0xCBECEBE8), argb(0x17ECEBE8), argb(0x0FECEBE8));
                Theme {
                    quiet: true,
                    body: v(&[stop(0.0, rgb(0x0C100F)), stop(0.25, rgb(0x101C19)), stop(1.0, rgb(0x162721))]),
                    top: rgb(0x0C100F),
                    rim: rgb(0xBED5BA),
                    rim_idle: 0.13,
                    accent: rgb(0xB2E2BE),
                    on_accent: rgb(0x0E0E0F),
                    signature: rgb(0xB2E2BE),
                    ink,
                    clock: ink,
                    fps: ink,
                    dim: soft,
                    label: soft,
                    faint: argb(0x8CECEBE8),
                    tile_flat: step,
                    tile: flat(rgb(0x2A342E)),
                    edge: flat(argb(0x24B2DCB8)),
                    sheen: flat(Color::TRANSPARENT),
                    switch_off: flat(argb(0x24ECEBE8)),
                    switch_on: flat(ink),
                    knob_on: rgb(0x0E0E0F),
                    line,
                    sheet: argb(0xFC101C18),
                    sheet_edge: line,
                    button_radius: 5.0,
                    map: map_minimal,
                    ..base
                }
            }
            "liquid" => {
                let (iris, ice, rose) = (rgb(0x9B7BFF), rgb(0xADEAFF), rgb(0xFF9BD2));
                Theme {
                    body: v(&[stop(0.0, rgb(0x090913)), stop(0.54, rgb(0x191333)), stop(1.0, rgb(0x101633))]),
                    top: rgb(0x090913),
                    rim: iris,
                    rim_idle: 0.23,
                    accent: ice,
                    on_accent: rgb(0x18142E),
                    tint: Some(rgb(0x6043B7)),
                    tint_always: true,
                    fps: ice,
                    signature: iris,
                    dim: rgb(0xC7C5E0),
                    label: rgb(0xEBE9FF),
                    tile_flat: argb(0x9B2E2C4B),
                    tile: v(&[stop(0.0, argb(0xB03A3760)), stop(1.0, argb(0xB01C1A36))]),
                    edge: Paint::diagonal(&[stop(0.0, rose.a(135.0 / 255.0)), stop(0.25, white(62.0 / 255.0)), stop(0.72, iris.a(43.0 / 255.0)), stop(1.0, ice.a(122.0 / 255.0))]),
                    sheen: v(&[stop(0.0, white(28.0 / 255.0)), stop(0.88, white(0.0))]),
                    switch_off: flat(rgb(0x35324E)),
                    switch_on: Paint::horizontal(&[stop(0.0, rgb(0xF3E9FF)), stop(1.0, rgb(0xCFE8FF))]),
                    knob_on: rgb(0x18142E),
                    sheet: rgb(0x141326),
                    sheet_edge: iris.a(0.35),
                    button_radius: 12.0,
                    map: map_prism,
                    ..base
                }
            }
            "crystal" => Theme {
                body: v(&[stop(0.0, argb(0xFC0A0612)), stop(0.54, argb(0xF81E1133)), stop(1.0, argb(0xF418102E))]),
                top: argb(0xFC0A0612),
                rim: rgb(0xD9C4FF),
                rim_idle: 0.28,
                accent: rgb(0xD2B1FF),
                on_accent: rgb(0x0B0614),
                tint: Some(rgb(0x7A48D8)),
                tint_always: true,
                clock: rgb(0xF1EAFF),
                fps: rgb(0xD9C4FF),
                signature: rgb(0xB98CFF),
                dim: argb(0xDCE6DCFF),
                label: argb(0xEDEEE6FF),
                tile_flat: argb(0x22E4D6FF),
                tile: Paint::diagonal(&[stop(0.0, argb(0x60AB8CFA)), stop(1.0, argb(0xAA190E34))]),
                edge: v(&[stop(0.0, argb(0x9CF1EAFF)), stop(0.55, argb(0x18B98CFF)), stop(1.0, argb(0x60B98CFF))]),
                sheen: v(&[stop(0.0, argb(0x2CF1EAFF)), stop(1.0, argb(0x00F1EAFF))]),
                switch_off: flat(argb(0x30E4D6FF)),
                switch_on: flat(rgb(0xB98CFF)),
                knob_on: rgb(0x190F30),
                sheet: argb(0xF4160D26),
                sheet_edge: argb(0x50B98CFF),
                button_radius: 7.0,
                map: map_crystal,
                ..base
            },
            "abyss" => Theme {
                body: v(&[stop(0.0, rgb(0x010710)), stop(0.32, rgb(0x042534)), stop(1.0, rgb(0x020D22))]),
                top: rgb(0x010710),
                rim: rgb(0x2EE6D6),
                rim_idle: 0.26,
                accent: rgb(0x2EE6D6),
                on_accent: rgb(0x01121C),
                tint: Some(rgb(0x1AA6B8)),
                tint_always: true,
                clock: rgb(0x9CF8FF),
                fps: rgb(0x7CF5FF),
                signature: rgb(0x2EE6D6),
                dim: argb(0xDEBCD8F0),
                label: argb(0xE89CE4F2),
                tile_flat: rgb(0x081E33),
                tile: v(&[stop(0.0, rgb(0x04121F)), stop(1.0, rgb(0x083341))]),
                edge: v(&[stop(0.0, argb(0x707CF5FF)), stop(0.6, argb(0x142EE6D6)), stop(1.0, argb(0x482EE6D6))]),
                sheen: v(&[stop(0.0, argb(0x1C7CF5FF)), stop(1.0, argb(0x007CF5FF))]),
                switch_off: flat(rgb(0x0C2640)),
                switch_on: flat(rgb(0x1FC8BA)),
                knob_on: rgb(0x03222C),
                sheet: argb(0xF6041826),
                sheet_edge: argb(0x402EE6D6),
                button_radius: 14.0,
                map: map_abyss,
                ..base
            },
            "g6" => Theme {
                body: v(&[stop(0.0, argb(0xFC0B0516)), stop(0.54, argb(0xFA25102D)), stop(1.0, argb(0xF8361429))]),
                top: argb(0xFC0B0516),
                rim: rgb(0xFF6B7A),
                rim_idle: 0.3,
                accent: rgb(0xFF4F9A),
                on_accent: rgb(0x180817),
                tint: Some(rgb(0xB82E6A)),
                clock: rgb(0xFFE3CF),
                fps: rgb(0x22E1D1),
                signature: rgb(0xFF4F9A),
                dim: argb(0xE0FFE3EC),
                label: argb(0xE8FFE8EF),
                tile_flat: argb(0xEC2B1738),
                tile: v(&[stop(0.0, rgb(0x51274B)), stop(1.0, rgb(0x281531))]),
                edge: v(&[stop(0.0, argb(0x50FFB0D0)), stop(0.55, argb(0x16FF4F9A)), stop(1.0, argb(0x78FF9A3C))]),
                sheen: v(&[stop(0.0, argb(0x12FFD9C0)), stop(1.0, argb(0x00FFD9C0))]),
                switch_off: flat(rgb(0x3A1F48)),
                switch_on: flat(rgb(0xFF4F9A)),
                knob_on: rgb(0x220D20),
                sheet: argb(0xF61A0B22),
                sheet_edge: argb(0x50FF4F9A),
                button_radius: 13.0,
                map: map_dusk,
                ..base
            },
            "coffee" => {
                let b = brew_at(hour);
                Theme {
                    body: v(&[stop(0.0, b.top), stop(0.54, b.mid), stop(1.0, b.bottom)]),
                    top: b.top,
                    rim: b.crema,
                    rim_idle: 0.3,
                    accent: b.accent,
                    on_accent: rgb(0x20140D),
                    tint: Some(b.tint),
                    tint_always: true,
                    clock: b.foam,
                    fps: b.foam,
                    signature: rgb(0xDDA56B),
                    ink: rgb(0xFFF8EE),
                    dim: b.foam.a(0xD4 as f32 / 255.0),
                    label: b.foam.a(0xEC as f32 / 255.0),
                    faint: b.foam.a(0.55),
                    tile_flat: argb(0xEC332217),
                    tile: v(&[stop(0.0, b.mid.a(1.0).mix(b.crema, 0.24)), stop(1.0, b.mid.a(1.0).mix(b.crema, 0.07))]),
                    edge: v(&[stop(0.0, b.foam.a(0x4C as f32 / 255.0)), stop(0.55, b.crema.a(0x14 as f32 / 255.0)), stop(1.0, b.crema.a(0x6E as f32 / 255.0))]),
                    sheen: v(&[stop(0.0, b.foam.a(0x14 as f32 / 255.0)), stop(1.0, b.foam.a(0.0))]),
                    switch_off: flat(rgb(0x3E2A1D)),
                    switch_on: flat(b.accent),
                    knob_on: rgb(0x29170C),
                    sheet: argb(0xF620140D),
                    sheet_edge: b.crema.a(0.3),
                    button_radius: 11.0,
                    map: map_coffee,
                    brew: Some(b),
                    ..base
                }
            }
            "neon" => Theme {
                family: Family::Cut,
                body: v(&[stop(0.0, NEON_NIGHT), stop(0.48, rgb(0x05091A)), stop(1.0, rgb(0x040E1B))]),
                top: NEON_NIGHT,
                rim: NEON_CYAN,
                rim_idle: 0.45,
                accent: NEON_YELLOW,
                on_accent: NEON_NIGHT,
                tint: Some(NEON_CYAN),
                tint_always: true,
                clock: NEON_YELLOW,
                fps: NEON_YELLOW,
                signature: NEON_YELLOW,
                dim: argb(0xD98DE9FF),
                faint: argb(0x993CD5FF),
                label: NEON_LABEL,
                tile_flat: NEON_PLATE,
                tile: flat(NEON_PLATE),
                edge: flat(NEON_EDGE),
                sheen: flat(Color::TRANSPARENT),
                switch_off: flat(rgb(0x132A35)),
                switch_on: flat(NEON_YELLOW),
                knob_on: NEON_NIGHT,
                track: argb(0x383CD5FF),
                sheet: argb(0xF6030D16),
                sheet_edge: NEON_EDGE,
                line: argb(0x333CD5FF),
                button_radius: 0.0,
                map: map_neon,
                ..base
            },
            _ => base,
        }
    }

    /// The theme with the user's own colours from the Colors page on top.
    pub fn from_settings(s: &Settings, hour: u32) -> Theme {
        let key = if s.neon { "neon" } else { s.theme.as_str() };
        let mut t = Theme::for_key(key, hour);
        let pick = |v: &Option<String>| v.as_deref().and_then(Color::parse);
        t.pills = pick(&s.color_pills);
        if let Some(c) = pick(&s.color_accent) {
            t.accent = c;
            t.on_accent = accent_ink(c);
            if t.family != Family::Cut && !t.quiet {
                t.switch_on = flat(c);
                t.knob_on = t.on_accent;
            }
        }
        if let Some(c) = pick(&s.color_glow).filter(|_| t.key != "mono") {
            t.tint = Some(c);
            t.tint_always = true;
        }
        if let Some(c) = pick(&s.color_edge) {
            t.rim = c;
        }
        if let Some(c) = pick(&s.color_clock) {
            t.clock = readable_on(c, t.top, 4.5);
        }
        // Pull helper text back a little from titles. On brighter custom
        // panels, raise the contrast only for inks that need it.
        t.dim = t.dim.fade(0.93);
        if let Some(c) = pick(&s.color_panel).filter(|_| t.key != "mono") {
            // your colour as the same material: kept dark so text stays readable
            let dark = |k: f32| Color::rgba(c.r * k, c.g * k, c.b * k, 1.0);
            let bottom = dark(0.35);
            t.body = v(&[stop(0.0, t.top), stop(0.5, dark(0.55 * 0.35)), stop(1.0, bottom)]);
            t.dim = readable_on(t.dim, bottom, 4.5);
            t.label = readable_on(t.label, bottom, 4.5);
            t.faint = readable_on(t.faint, bottom, 3.0);
        }
        t
    }

    pub fn is_neon(&self) -> bool {
        self.family == Family::Cut
    }

    /// A system colour (or a tile grey) on this theme's palette.
    pub fn c(&self, color: Color) -> Color {
        (self.map)(color)
    }

    /// Corner radius of a surface of this nominal size (a card asks for 14, a chip for 8).
    pub fn radius(&self, size: f32) -> f32 {
        if self.is_neon() {
            return 0.0;
        }
        match self.key {
            "minimal" => size.min(5.0),
            "crystal" => size.min(7.0),
            "liquid" => size.clamp(6.0, 12.0),
            "abyss" => size + 2.0,
            "original" => (size - 2.0).max(4.0),
            _ => size,
        }
    }

    /// A section's fill inside a page: a breath of the accent on the body. `alpha` 0..1 (0.1 by default).
    pub fn surface(&self, alpha: f32) -> Paint {
        let tint = self.accent.mix(Color::WHITE, 0.34);
        let highlight = tint.mix(self.ink, 0.38).a(alpha);
        let shadow = tint.a(alpha / 2.0);
        match self.key {
            "minimal" => flat(self.ink.a(alpha)),
            "mono" => v(&[stop(0.0, self.ink.a(alpha)), stop(1.0, self.ink.a(alpha * 0.5))]),
            "crystal" | "g6" => Paint::diagonal(&[stop(0.0, highlight), stop(1.0, shadow)]),
            "coffee" => v(&[stop(0.0, tint.a(alpha)), stop(1.0, Color::BLACK.a(0.19))]),
            "abyss" => v(&[stop(0.0, Color::BLACK.a(0.28)), stop(1.0, tint.a(alpha))]),
            "neon" => flat(NEON_PLATE.a((alpha * 6.0).min(1.0))),
            _ => v(&[stop(0.0, highlight), stop(1.0, shadow)]),
        }
    }

    // ── text styles

    /// Body text in the theme's ink.
    pub fn text(&self, size: f32) -> TextStyle {
        TextStyle::new(size, self.ink).font(self.font_body)
    }

    /// Second-level text.
    pub fn text_dim(&self, size: f32) -> TextStyle {
        TextStyle::new(size, self.dim).font(self.font_body)
    }

    /// Third-level text.
    pub fn text_faint(&self, size: f32) -> TextStyle {
        TextStyle::new(size, self.faint).font(self.font_body)
    }

    /// Keep small titles compact. Reserve bold for larger page headings.
    pub fn title(&self, size: f32) -> TextStyle {
        let style = TextStyle::new(size, self.ink).font(self.font_display);
        if size >= 16. { style.bold() } else { style.semibold() }
    }

    /// Numbers that change in place (a clock, a meter): display face, fixed-width digits.
    pub fn number(&self, size: f32) -> TextStyle {
        TextStyle::new(size, self.ink).font(self.font_display).semibold().tabular()
    }

    /// An icon glyph, centred in its box.
    pub fn icon(&self, size: f32) -> TextStyle {
        TextStyle::icon(size, self.ink)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn custom_surfaces_keep_secondary_text_and_clock_legible() {
        let contrast = |ink: Color, panel: Color| {
            (luminance(panel.mix(ink, ink.a)) + 0.05) / (luminance(panel) + 0.05)
        };
        for key in ORDER {
            for panel in ["#FFFFFF", "#DEFF00", "#000018", "#0044AA"] {
                let s = Settings {
                    theme: key.into(), neon: key == "neon",
                    color_panel: Some(panel.into()), color_clock: Some("#060606".into()),
                    ..Default::default()
                };
                let th = Theme::from_settings(&s, 12);
                let bottom = match &th.body {
                    Paint::Solid(color) => *color,
                    Paint::Linear { stops, .. } => stops.last().unwrap().color,
                    _ => unreachable!(),
                };
                assert!(contrast(th.clock, th.top) >= 4.5, "{key} clock");
                assert!(contrast(th.dim, bottom) >= 4.5, "{key} dim on {panel}");
                assert!(contrast(th.label, bottom) >= 4.5, "{key} label on {panel}");
                assert!(contrast(th.faint, bottom) >= 3., "{key} icons on {panel}");
            }
        }
        assert_eq!(readable_on(NEON_YELLOW, NEON_NIGHT, 4.5), NEON_YELLOW);
    }

    #[test]
    fn custom_button_text_uses_the_higher_contrast_color() {
        let mut settings = Settings::default();
        for (hex, ink) in [
            ("#FF0055", Color::BLACK), ("#777777", Color::BLACK),
            ("#757575", Color::WHITE), ("#3322EE", Color::WHITE),
        ] {
            settings.color_accent = Some(hex.into());
            let th = Theme::from_settings(&settings, 12);
            assert_eq!(th.accent, Color::parse(hex).unwrap());
            assert_eq!(th.on_accent, ink, "{hex}");
        }
    }

    #[test]
    fn custom_switches_keep_a_visible_thumb() {
        let mut settings = Settings::default();
        settings.neon = false;
        for key in ["original", "liquid", "crystal", "abyss", "g6", "coffee"] {
            settings.theme = key.into();
            for (hex, ink) in [("#FFFFFF", Color::BLACK), ("#181828", Color::WHITE)] {
                settings.color_accent = Some(hex.into());
                assert_eq!(Theme::from_settings(&settings, 12).knob_on, ink, "{key}");
            }
        }
    }

    #[test]
    fn mono_remains_black_with_saved_panel_and_glow() {
        let mut settings = Settings::default();
        settings.theme = "mono".into();
        settings.neon = false;
        settings.color_panel = Some("#43610C".into());
        settings.color_glow = Some("#CCEB18".into());
        for hour in 0..24 {
            let th = Theme::from_settings(&settings, hour);
            assert!(matches!(th.body, Paint::Solid(Color::BLACK)));
            assert_eq!(th.sheet, Color::BLACK);
            assert!(!th.tint_always);
        }
        settings.theme = "original".into();
        assert!(Theme::from_settings(&settings, 0).tint_always);
    }

    #[test]
    fn every_key_makes_its_theme() {
        for k in ORDER {
            let t = Theme::for_key(k, 9);
            assert_eq!(t.key, k);
            assert!(!t.name.is_empty());
        }
        assert_eq!(Theme::for_key("nonsense", 9).key, "mono");
        assert_eq!(next_key("coffee"), "mono");
        assert_eq!(next_key("mono"), "original");
    }

    #[test]
    fn palettes_move_system_colours() {
        assert_eq!(Theme::for_key("abyss", 0).c(sys::GREEN), rgb(0x2EE6D6));
        assert_eq!(Theme::for_key("crystal", 0).c(sys::RED), rgb(0xFF5E8E));
        assert_eq!(Theme::for_key("original", 0).c(sys::RED), sys::RED);
        // alpha survives the move
        assert_eq!(Theme::for_key("coffee", 0).c(sys::BLUE.a(0.5)), rgb(0xDDA56B).a(0.5));
        // mono: a grey stays a true neutral
        let g = Theme::for_key("mono", 0).c(rgb(0x26262A));
        assert!(g.r == g.g && g.g == g.b);
    }

    #[test]
    fn the_brew_follows_the_hour() {
        assert_eq!(brew_at(7).key, "latte");
        assert_eq!(brew_at(12).key, "cappuccino");
        assert_eq!(brew_at(17).key, "mocha");
        assert_eq!(brew_at(23).key, "espresso");
        assert_eq!(brew_at(3).key, "espresso");
    }
}
