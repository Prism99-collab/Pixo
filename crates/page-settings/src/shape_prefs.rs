//! What the settings window may do to the notch's sizes (Appearance → Closed, Panel size): each one edits the
//! settings; the shell applies them (`Cmd::SettingsChanged`) through its own springs, so the notch glides.

use pixo_core::settings::Settings;

/// The four size steps of the closed notch: key, name, width, height.
pub const NOTCH_SIZES: [(&str, &str, f64, f64); 4] = [("small", "Small", 132.0, 24.0), ("standard", "Standard", 150.0, 26.0), ("large", "Large", 176.0, 30.0), ("xl", "Extra large", 204.0, 32.0)];
pub const BODY_OPACITIES: [(&str, &str); 5] = [("100", "Solid"), ("85", "85 %"), ("70", "70 %"), ("55", "55 %"), ("40", "40 %")];
/// The open panel's sizes: key, name, scale.
pub const PANEL_SIZES: [(&str, &str, f64); 4] = [("compact", "Compact", 0.9), ("standard", "Standard", 1.0), ("large", "Large", 1.1), ("xl", "Extra large", 1.2)];

// The sliders' ranges (min, max).
pub const WIDTH: (f64, f64) = (110.0, 400.0);
pub const HEIGHT: (f64, f64) = (22.0, 44.0);
pub const GAP: (f64, f64) = (0.0, 20.0);
pub const LINE_LENGTH: (f64, f64) = (60.0, 320.0);
pub const LINE_THICKNESS: (f64, f64) = (3.0, 8.0);

/// notch, capsule or line (older settings only knew the floating island on or off).
pub fn closed_style(s: &Settings) -> &'static str {
    match s.closed_style.as_str() {
        "notch" => "notch",
        "capsule" => "capsule",
        "line" => "line",
        _ if s.island_look => "capsule",
        _ => "notch",
    }
}

/// A size step picked: the step's own width and height.
pub fn set_notch_size(s: &mut Settings, key: &str) {
    s.notch_size = key.to_string();
    s.notch_width = 0.0;
    s.notch_height = 0.0;
}

/// A slider moved: "width", "height", "gap", "x", "length" or "thickness".
pub fn set_shape_value(s: &mut Settings, key: &str, v: f64) {
    match key {
        "width" => s.notch_width = v.round(),
        "height" => s.notch_height = v.round(),
        "gap" if closed_style(s) == "line" => s.line_gap = v.round(),
        "gap" => s.edge_gap = v.round(),
        "x" => s.pos_x = (v * 1000.0).round() / 1000.0,
        "length" => s.line_length = v.round(),
        "thickness" => s.line_thickness = (v * 2.0).round() / 2.0,
        _ => {}
    }
}

/// Back to the sizes it came with.
pub fn reset_shape(s: &mut Settings) {
    set_notch_size(s, "standard");
    s.edge_gap = 7.0;
    s.line_length = 118.0;
    s.line_thickness = 6.0;
    s.line_gap = 0.0;
    s.pos_x = 0.0;
}

pub fn set_closed_style(s: &mut Settings, style: &str) {
    s.closed_style = style.to_string();
    s.island_look = style == "capsule";
}

/// How solid the body is: "100" down to "40".
pub fn set_body_opacity(s: &mut Settings, key: &str) {
    s.body_opacity = key.parse::<i32>().map(|v| v.clamp(40, 100)).unwrap_or(100);
}

/// The scale a panel size asks for, capped to what a screen of `screen_w` × `screen_h` (in its own units) has
/// room for: 60 % of its height, its width. `panel`: the open panel as designed (440 × 272).
pub fn panel_scale(key: &str, screen_w: f64, screen_h: f64, panel: (f64, f64)) -> f64 {
    let mut k = PANEL_SIZES.iter().find(|p| p.0 == key).map(|p| p.2).unwrap_or(1.0);
    if screen_w > 0.0 && screen_h > 0.0 && panel.0 > 0.0 && panel.1 > 0.0 {
        let fit = ((screen_h * 0.6 - 28.0) / panel.1).min((screen_w - 120.0) / panel.0);
        k = k.min(fit.max(0.9));
    }
    (k * 1000.0).round() / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gap_belongs_to_the_style_in_use() {
        let mut s = Settings::default();
        set_closed_style(&mut s, "line");
        set_shape_value(&mut s, "gap", 4.4);
        assert_eq!(s.line_gap, 4.0);
        set_closed_style(&mut s, "capsule");
        assert!(s.island_look);
        set_shape_value(&mut s, "gap", 9.6);
        assert_eq!((s.edge_gap, s.line_gap), (10.0, 4.0));
        set_shape_value(&mut s, "thickness", 4.3);
        assert_eq!(s.line_thickness, 4.5);
        set_shape_value(&mut s, "width", 201.4);
        set_notch_size(&mut s, "large");
        assert_eq!(s.notch_width, 0.0, "a step takes its own size");
        reset_shape(&mut s);
        assert_eq!((s.notch_size.as_str(), s.edge_gap, s.line_length), ("standard", 7.0, 118.0));
        s.closed_style = String::new();
        assert_eq!(closed_style(&s), "capsule", "an old settings file: the island switch decides");
    }

    #[test]
    fn opacity_and_panel_size_stay_in_range() {
        let mut s = Settings::default();
        set_body_opacity(&mut s, "10");
        assert_eq!(s.body_opacity, 40);
        set_body_opacity(&mut s, "solid");
        assert_eq!(s.body_opacity, 100);
        assert_eq!(panel_scale("xl", 1920.0, 1080.0, (440.0, 272.0)), 1.2);
        // a small screen: the larger sizes are capped, never under Compact
        assert_eq!(panel_scale("xl", 1280.0, 560.0, (440.0, 272.0)), 1.132);
        assert_eq!(panel_scale("xl", 800.0, 400.0, (440.0, 272.0)), 0.9);
        assert_eq!(panel_scale("nonsense", 0.0, 0.0, (440.0, 272.0)), 1.0);
    }
}
