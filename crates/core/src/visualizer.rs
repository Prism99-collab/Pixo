/// The visualizer's styles, in the order the chip shows them.
pub const WAVES: [(&str, &str); 11] = [
    ("ribbon", "Ribbon"),
    ("helix", "Helix"),
    ("comet", "Comet"),
    ("halo", "Halo"),
    ("pillars", "Pillars"),
    ("bounce", "Bounce"),
    ("pulse", "Pulse"),
    ("mirror", "Mirror"),
    ("silk", "Silk"),
    ("spikes", "Spikes"),
    ("dots", "Dots"),
];

pub fn wave_key(setting: &str) -> &'static str {
    WAVES
        .iter()
        .find(|w| w.0 == setting)
        .map_or("ribbon", |w| w.0)
}

/// The chip's name: the style, or "Still".
pub fn wave_name(setting: &str, animated: bool) -> &'static str {
    if !animated {
        return "Still";
    }
    WAVES
        .iter()
        .find(|w| w.0 == setting)
        .map_or("Ribbon", |w| w.1)
}

/// Ribbon › Helix › … › Dots › Still › Ribbon: (the style, animated).
pub fn wave_next(setting: &str, animated: bool) -> (&'static str, bool) {
    if !animated {
        return (WAVES[0].0, true);
    }
    let i = WAVES.iter().position(|w| w.0 == setting).unwrap_or(0);
    if i == WAVES.len() - 1 {
        (WAVES[i].0, false)
    } else {
        (WAVES[i + 1].0, true)
    }
}
