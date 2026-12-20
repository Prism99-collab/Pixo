//! What Home says: labels, hints and numbers, worked out from the services' snapshots. Pure, so it's tested.

use pixo_core::loc::t;
use pixo_power::bluetooth::BtSnapshot;
use pixo_power::power::{PowerMode, PowerSnapshot};
use pixo_power::radio::RadioSnapshot;

/// A song's time: `3:07`, or `1:02:45` from an hour up.
pub fn clock(secs: f64) -> String {
    let s = if secs.is_finite() { secs.max(0.0) as u64 } else { 0 };
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// A call's length: `04:12`, or `1:04:12`.
pub fn timer(secs: u64) -> String {
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
    } else {
        format!("{:02}:{:02}", secs / 60, secs % 60)
    }
}

/// The speaker icon for a level (muted counts as 0).
pub fn level_glyph(v: f32) -> &'static str {
    if v <= 0.001 {
        "\u{E74F}"
    } else if v < 0.34 {
        "\u{E993}"
    } else if v < 0.67 {
        "\u{E994}"
    } else {
        "\u{E995}"
    }
}

/// "2 h 5 min", "12 min" (never less than a minute).
pub fn duration(secs: f64) -> String {
    let mins = secs / 60.0;
    if mins >= 60.0 {
        format!("{} h {} min", (mins / 60.0) as u64, (mins as u64) % 60)
    } else {
        format!("{} min", (mins.round() as u64).max(1))
    }
}

/// The battery's hint: its state, how long it has left (or until it's full) and what it draws.
pub fn battery_tip(p: &PowerSnapshot) -> String {
    let mut s = t(p.status);
    if !p.has_battery {
        return s;
    }
    let time = if p.charging { p.time_to_full_secs } else if p.on_battery { p.time_left_secs } else { None };
    if let Some(secs) = time.filter(|x| *x >= 60 && *x < 100 * 3600) {
        s += &format!(" · {} {} {}", t("About"), duration(secs as f64), t(if p.charging { "to full" } else { "left" }));
    }
    if let Some(w) = p.watts.filter(|w| *w > 0.1 && *w < 1000.0) {
        let w = (w * 10.0).round() / 10.0;
        s += &if w.fract() == 0.0 { format!(" · {} W", w as u32) } else { format!(" · {w:.1} W") };
    }
    s
}

/// The Wi-Fi tile's label and hint. The network's name only shows when Preferences allow it.
pub fn wifi(r: &RadioSnapshot, show_name: bool) -> (String, String) {
    let hold = t("Wi-Fi · hold for networks");
    let name = r.network_name.as_deref().filter(|n| show_name && r.wifi_on && !n.is_empty());
    let label = if !r.wifi_on { t("Wi-Fi off") } else { name.map(str::to_string).unwrap_or_else(|| "Wi-Fi".into()) };
    let tip = match name {
        Some(n) => format!("{n} · {hold}"),
        None => hold,
    };
    (label, tip)
}

/// The Bluetooth tile's label and hint: the connected device, battery first so it survives the trimming.
pub fn bluetooth(r: &RadioSnapshot, bt: &BtSnapshot) -> (String, String) {
    let hold = t("Bluetooth · hold for devices");
    let dev = bt.primary.as_ref().filter(|_| r.bluetooth_on);
    let label = match dev {
        _ if !r.bluetooth_on => t("BT off"),
        None => "Bluetooth".into(),
        Some(d) => match d.battery {
            Some(b) => format!("{b}% · {}", d.name),
            None => d.name.clone(),
        },
    };
    let tip = match dev {
        None => hold,
        Some(d) => match d.battery {
            Some(b) => format!("{} · {b}% {} · {hold}", d.name, t("battery")),
            None => format!("{} · {hold}", d.name),
        },
    };
    (label, tip)
}

/// The power tile: its dial's icon and its name.
pub fn power_mode(m: PowerMode) -> (&'static str, &'static str) {
    match m {
        PowerMode::Efficiency => ("\u{EC48}", "Efficiency"),
        PowerMode::Performance => ("\u{EC4A}", "Performance"),
        PowerMode::Balanced => ("\u{EC49}", "Balanced"),
    }
}

/// The now-playing lines. A player without a title still says what it is; an empty artist names the app.
pub fn now_playing(m: &pixo_media::Snapshot) -> (String, String) {
    if !m.has_session() {
        return (t("Nothing playing"), t("Play something in Spotify, YouTube…"));
    }
    let app = m.current_player().map(|p| p.app_name.clone()).unwrap_or_default();
    let title = if !m.title.is_empty() {
        m.title.clone()
    } else if !app.is_empty() {
        app.clone()
    } else {
        t("Playing")
    };
    let artist = if !m.artist.is_empty() {
        m.artist.clone()
    } else if !m.title.is_empty() {
        app
    } else {
        String::new()
    };
    (title, artist)
}

/// A sound device's short name: what's between the brackets of "Speakers (Realtek Audio)", without Windows' noise.
pub fn short_device(name: &str, max: usize) -> String {
    let inner = match (name.find('('), name.rfind(')')) {
        (Some(a), Some(b)) if b > a => &name[a + 1..b],
        _ => name,
    };
    let mut s = inner.replace("Hands-Free", "").replace("Stereo", "").replace("AG Audio", "").trim().to_string();
    // Windows' "3- " in front of a second device of a kind
    let digits = s.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 {
        let rest = s[digits..].trim_start();
        if let Some(r) = rest.strip_prefix('-') {
            s = r.trim_start().to_string();
        }
    }
    if s.is_empty() {
        return name.to_string();
    }
    if s.chars().count() > max {
        let cut: String = s.chars().take(max.saturating_sub(1)).collect();
        return cut + "…";
    }
    s
}

/// An app's name from its exe path, for the mixer, when Windows gave none.
pub fn app_from_path(path: &str) -> String {
    let file = path.rsplit(['\\', '/']).next().unwrap_or(path);
    file.rsplit_once('.').map(|(a, _)| a).unwrap_or(file).to_string()
}

/// Which low-battery step a level is on: 20, 10 or 5 (0: not low).
pub fn low_step(level: u8) -> u8 {
    match level {
        0..=5 => 5,
        6..=10 => 10,
        11..=20 => 20,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixo_power::bluetooth::BtDevice;

    #[test]
    fn times_read_like_a_player() {
        assert_eq!(clock(0.0), "0:00");
        assert_eq!(clock(187.9), "3:07");
        assert_eq!(clock(3765.0), "1:02:45");
        assert_eq!(clock(f64::NAN), "0:00");
        assert_eq!(timer(252), "04:12");
        assert_eq!(timer(3852), "1:04:12");
    }

    #[test]
    fn durations() {
        assert_eq!(duration(20.0), "1 min");
        assert_eq!(duration(12.0 * 60.0), "12 min");
        assert_eq!(duration(2.0 * 3600.0 + 5.0 * 60.0), "2 h 5 min");
    }

    #[test]
    fn speaker_glyph_follows_the_level() {
        assert_eq!(level_glyph(0.0), "\u{E74F}");
        assert_eq!(level_glyph(0.2), "\u{E993}");
        assert_eq!(level_glyph(0.5), "\u{E994}");
        assert_eq!(level_glyph(1.0), "\u{E995}");
    }

    #[test]
    fn battery_hint_says_time_and_watts() {
        let mut p = PowerSnapshot { has_battery: true, status: "On battery", on_battery: true, time_left_secs: Some(2 * 3600 + 300), watts: Some(11.5), ..Default::default() };
        assert_eq!(battery_tip(&p), "On battery · About 2 h 5 min left · 11.5 W");
        p.time_left_secs = Some(20); // too short to mean anything
        p.watts = Some(8.0);
        assert_eq!(battery_tip(&p), "On battery · 8 W");
        let d = PowerSnapshot { status: "No battery", time_left_secs: Some(4000), ..Default::default() };
        assert_eq!(battery_tip(&d), "No battery");
    }

    #[test]
    fn wifi_name_only_when_allowed() {
        let r = RadioSnapshot { wifi_on: true, network_name: Some("Home".into()), ..Default::default() };
        assert_eq!(wifi(&r, false).0, "Wi-Fi");
        assert_eq!(wifi(&r, true).0, "Home");
        assert!(wifi(&r, true).1.starts_with("Home · "));
        let off = RadioSnapshot { wifi_on: false, network_name: Some("Home".into()), ..Default::default() };
        assert_eq!(wifi(&off, true).0, "Wi-Fi off");
    }

    #[test]
    fn bluetooth_puts_the_battery_first() {
        let r = RadioSnapshot { bluetooth_on: true, ..Default::default() };
        let mut bt = BtSnapshot::default();
        assert_eq!(bluetooth(&r, &bt).0, "Bluetooth");
        bt.primary = Some(BtDevice { name: "Pad".into(), battery: Some(50), connected: true, ..Default::default() });
        assert_eq!(bluetooth(&r, &bt).0, "50% · Pad");
        let off = RadioSnapshot::default();
        assert_eq!(bluetooth(&off, &bt).0, "BT off");
    }

    #[test]
    fn device_names_lose_their_noise() {
        assert_eq!(short_device("Speakers (Realtek(R) Audio)", 60), "Realtek(R) Audio");
        assert_eq!(short_device("Headphones (3- WH-1000XM4 Stereo)", 60), "WH-1000XM4");
        assert_eq!(short_device("Line", 60), "Line");
        assert_eq!(short_device("Speakers (A very long device name)", 8), "A very …");
        assert_eq!(short_device("()", 60), "()");
    }

    #[test]
    fn nothing_playing_and_nameless_players() {
        let none = pixo_media::Snapshot::default();
        assert_eq!(now_playing(&none).0, "Nothing playing");
        let mut m = pixo_media::Snapshot { current: Some(1), ..Default::default() };
        m.players.push(pixo_media::Player { id: 1, app_name: "Brave".into(), ..Default::default() });
        assert_eq!(now_playing(&m), ("Brave".to_string(), String::new()));
        m.title = "Song".into();
        assert_eq!(now_playing(&m), ("Song".to_string(), "Brave".to_string()));
    }

    #[test]
    fn low_battery_steps() {
        assert_eq!((low_step(25), low_step(20), low_step(10), low_step(4)), (0, 20, 10, 5));
        assert_eq!(app_from_path(r"C:\Apps\Spotify.exe"), "Spotify");
    }
}
