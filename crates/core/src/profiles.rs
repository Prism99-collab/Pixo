//! User-named preferences. Only explicitly listed fields travel with a profile.
//! Credentials, privacy choices, data retention and pairing never switch with the look.
use crate::settings::{Particles, Settings};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    sync::{Arc, LazyLock},
};

pub const MAX_PROFILES: usize = 16;
pub const MAX_NAME: usize = 32;
type Change = Result<(), &'static str>;

// One list drives capture, comparison, serialization and restore. In particular,
// resetting a slider to its default must replace a non-default value on restore.
macro_rules! profile_fields {
    ($($key:ident: $ty:ty,)*) => {
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(default)]
        struct Snapshot { $($key: $ty,)* }
        impl Default for Snapshot {
            fn default() -> Self { Self::capture(&Settings::default()) }
        }
        impl Snapshot {
            fn capture(s: &Settings) -> Self { Self { $($key: s.$key.clone(),)* } }
            fn restore(&self, s: &mut Settings) { $(s.$key.clone_from(&self.$key);)* }
            fn matches(&self, s: &Settings) -> bool { true $(&& self.$key == s.$key)* }
        }
    }
}

profile_fields! {
    notch_open_seconds: f64,
    notch_close_seconds: f64,
    minimal_when_idle: bool,
    eco_on_battery: bool,
    page_order: Vec<i32>,
    pinned_pages: Option<Vec<i32>>,
    show_all_page_icons: bool,
    page_slide: bool,
    notch_size: String,
    body_opacity: i32,
    closed_style: String,
    notch_width: f64,
    notch_height: f64,
    edge_gap: f64,
    line_length: f64,
    line_thickness: f64,
    display_target: String,
    pos_x: f64,
    line_gap: f64,
    line_progress: bool,
    panel_size: String,
    notch_font: String,
    text_sharpness: String,
    music_view: String,
    music_size: String,
    music_cover_bg: bool,
    music_bg_blur: i32,
    music_bg_clear: i32,
    music_remaining: bool,
    music_seek_step: i32,
    closed_parts: Vec<String>,
    hide_idle_info: bool,
    hide_closed_face: bool,
    idle_icon_size: i32,
    idle_text_size: i32,
    idle_rotate_seconds: i32,
    hide_idle_timer: bool,
    hide_media_info: bool,
    closed_part_order: Vec<String>,
    alert_sound: String,
    alert_volume: i32,
    search_page_ai: bool,
    search_page_notes: bool,
    calm_alerts: bool,
    show_battery_tile: bool,
    show_wifi_name: bool,
    alert_same: bool,
    alert_seconds: f64,
    face_hints: bool,
    show_media_activity: bool,
    animated_visualizer: bool,
    music_wave: String,
    island_style: String,
    hover_to_open: bool,
    hide_in_fullscreen: bool,
    game_stats: bool,
    slim_over_windows: bool,
    neon: bool,
    theme: String,
    particles: Particles,
    mono_particles: Particles,
    neon_particles: Particles,
    salat_clock: String,
    settings_look: String,
    hover_hints: bool,
    timer_focus_min: i32,
    timer_break_min: i32,
    timer_long_break_min: i32,
    timer_rounds: i32,
    timer_auto_next: String,
    temp_unit: String,
    hardware_order: Vec<String>,
    hardware_pins: Vec<String>,
    hardware_apps_top: bool,
    wind_unit: String,
    fps_cpu: bool,
    fps_gpu: bool,
    fps_cpu_temp: bool,
    fps_gpu_temp: bool,
    fps_cpu_color: Option<String>,
    fps_gpu_color: Option<String>,
    fps_ram: bool,
    fps_ping: bool,
    fps_color: Option<String>,
    fps_cpu_temp_color: Option<String>,
    fps_gpu_temp_color: Option<String>,
    fps_ram_color: Option<String>,
    fps_ping_color: Option<String>,
    fps_scale: f64,
    color_accent: Option<String>,
    color_glow: Option<String>,
    color_edge: Option<String>,
    color_clock: Option<String>,
    color_panel: Option<String>,
    color_pills: Option<String>,
    hidden_pages: Vec<i32>,
    companion: bool,
    companion_in_calls: bool,
    notch_face: bool,
    face_companion: bool,
    companion_like: i32,
    face_outfit: String,
    face_personality: String,
    face_expression: i32,
    face_frequency: i32,
    face_movement: i32,
    compact_when_resting: bool,
    island_look: bool,
    typing_sounds: bool,
    tuck_pills: bool,
    face_sounds: bool,
    ui_sounds: bool,
    sound_kit: String,
    face_voice: String,
    ui_volume: i32,
    motion_volume: i32,
    face_volume: i32,
    typing_volume: i32,
    sounds_off: Vec<String>,
    sound_pitch: BTreeMap<String, i8>,
    face_tips: bool,
    companion_size: f64,
    calls_open_on_call: bool,
    call_shortcuts: bool,
    call_buttons: bool,
    search_hotkey: String,
    desks_hotkeys: bool,
    page_hotkeys: BTreeMap<usize, String>,
    search_type_to_open: bool,
    search_button: bool,
    search_try: bool,
    ai_personality: String,
    ai_expression: i32,
    ai_face_sounds: bool,
    ai_chat_extra: f64,
    ai_pop_topmost: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    snapshot: Arc<Snapshot>,
}

impl Profile {
    fn new(s: &Settings, name: &str) -> Self {
        Self {
            name: name.to_owned(),
            snapshot: Arc::new(Snapshot::capture(s)),
        }
    }

    pub fn same_snapshot(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.snapshot, &other.snapshot)
    }

    pub fn matches(&self, s: &Settings) -> bool {
        self.snapshot.matches(s)
    }

    pub fn preview(&self) -> Settings {
        let mut s = Settings::default();
        self.snapshot.restore(&mut s);
        s
    }
}

// The implicit default keeps Settings::default cheap and compatible with older files.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Profiles {
    active: usize,
    items: Vec<Profile>,
}

impl Profiles {
    pub(crate) fn implicit(&self) -> bool {
        self.items.is_empty()
    }

    pub fn items(&self) -> &[Profile] {
        static DEFAULT: LazyLock<[Profile; 1]> =
            LazyLock::new(|| [Profile::new(&Settings::default(), "Default")]);
        if self.implicit() {
            &*DEFAULT
        } else {
            &self.items
        }
    }

    pub fn active(&self) -> usize {
        if self.active < self.items().len() {
            self.active
        } else {
            0
        }
    }

    fn check_name(&self, name: &str, except: Option<usize>) -> Change {
        if name.is_empty() || name.chars().any(char::is_control) {
            return Err("Enter a profile name");
        }
        if name.chars().count() > MAX_NAME {
            return Err("Use up to 32 characters");
        }
        let key = name.to_lowercase();
        if self
            .items()
            .iter()
            .enumerate()
            .any(|(i, p)| Some(i) != except && p.name.to_lowercase() == key)
        {
            return Err("This name is already in use");
        }
        Ok(())
    }
}

/// Capture the user's existing setup before the first edit on upgrade.
pub(crate) fn initialize(s: &mut Settings) {
    if s.profiles.implicit() {
        let default = Profile::new(s, "Default");
        s.profiles.items.push(default);
    }
    s.profiles.items.truncate(MAX_PROFILES);
    s.profiles.active = s.profiles.active();
}

/// An unreadable card should not reset the entire PC's preferences. Decode
/// cards independently and keep the active index aligned with surviving ones.
pub(crate) fn load_gallery(s: &mut Settings, mut data: serde_json::Value) {
    let active = data["active"].as_u64().unwrap_or(0);
    let Some(items) = data.get_mut("items").and_then(|v| v.as_array_mut()) else {
        return;
    };
    for (index, value) in items.drain(..).take(MAX_PROFILES).enumerate() {
        let profile = serde_json::from_value::<Profile>(value);
        if index == 0 {
            match profile {
                Ok(mut first) => {
                    let name = first.name.trim();
                    first.name = if name.is_empty()
                        || name.chars().count() > MAX_NAME
                        || name.chars().any(char::is_control)
                    {
                        "Default".into()
                    } else {
                        name.to_owned()
                    };
                    s.profiles.items.push(first);
                }
                Err(_) => initialize(s),
            }
        } else if let Ok(mut item) = profile {
            item.name = item.name.trim().to_owned();
            if s.profiles.check_name(&item.name, None).is_err() {
                continue;
            }
            if index as u64 == active {
                s.profiles.active = s.profiles.items.len();
            }
            s.profiles.items.push(item);
        }
    }
}

pub fn create(s: &mut Settings, name: &str) -> Change {
    let name = name.trim();
    s.profiles.check_name(name, None)?;
    if s.profiles.items().len() >= MAX_PROFILES {
        return Err("Profile limit reached");
    }
    if s.profiles.implicit() {
        s.profiles.items = s.profiles.items().to_vec();
    }
    let profile = Profile::new(s, name);
    s.profiles.active = s.profiles.items.len();
    s.profiles.items.push(profile);
    Ok(())
}

pub fn rename(s: &mut Settings, index: usize, name: &str) -> Change {
    let name = name.trim();
    s.profiles.check_name(name, Some(index))?;
    if index == 0 && s.profiles.implicit() {
        s.profiles.items = s.profiles.items().to_vec();
    }
    s.profiles
        .items
        .get_mut(index)
        .ok_or("Profile unavailable")?
        .name = name.into();
    Ok(())
}

/// A copy starts with the saved settings, even if another setup is in use.
/// Each card needs its own snapshot identity for quick switching and undo.
pub fn duplicate(s: &mut Settings, index: usize, name: &str) -> Change {
    let name = name.trim();
    s.profiles.check_name(name, None)?;
    if s.profiles.items().len() >= MAX_PROFILES {
        return Err("Profile limit reached");
    }
    let original = s.profiles.items().get(index).ok_or("Profile unavailable")?;
    let snapshot = Arc::new((*original.snapshot).clone());
    if s.profiles.implicit() {
        s.profiles.items = s.profiles.items().to_vec();
    }
    s.profiles.items.push(Profile {
        name: name.into(),
        snapshot,
    });
    Ok(())
}

pub fn overwrite(s: &mut Settings, index: usize) -> Change {
    let name = &s
        .profiles
        .items()
        .get(index)
        .ok_or("Profile unavailable")?
        .name;
    let profile = Profile::new(s, name);
    if s.profiles.implicit() {
        s.profiles.items.push(profile);
    } else {
        s.profiles.items[index] = profile;
    }
    s.profiles.active = index;
    Ok(())
}

pub fn apply(s: &mut Settings, index: usize) -> Change {
    let profile = s.profiles.items().get(index).ok_or("Profile unavailable")?;
    Arc::clone(&profile.snapshot).restore(s);
    s.profiles.active = index;
    Ok(())
}

pub fn delete(s: &mut Settings, index: usize) -> Change {
    if index == 0 {
        return Err("Keep the Default profile");
    }
    if index >= s.profiles.items.len() {
        return Err("Profile unavailable");
    }
    s.profiles.items.remove(index);
    if s.profiles.active == index {
        s.profiles.active = 0;
    } else if s.profiles.active > index {
        s.profiles.active -= 1;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broken_card_does_not_reset_remaining_profiles_or_choose_the_wrong_one() {
        let mut s = Settings::default();
        initialize(&mut s);
        create(&mut s, "Reading").unwrap();
        create(&mut s, "Night").unwrap();
        let mut data = serde_json::to_value(&s.profiles).unwrap();
        data["items"][1]["snapshot"]["theme"] = serde_json::json!(false);
        let mut restored = Settings::default();
        load_gallery(&mut restored, data);
        assert_eq!(restored.profiles.items().len(), 2);
        assert_eq!(restored.profiles.active(), 1);
        assert_eq!(restored.profiles.items()[1].name, "Night");
    }

    #[test]
    fn renamed_first_slot_and_independent_copies_survive_reload() {
        let mut s = Settings::default();
        rename(&mut s, 0, "Daily").unwrap();
        assert!(delete(&mut s, 0).is_err());
        s.theme = "coffee".into();
        create(&mut s, "Work").unwrap();
        s.theme = "neon".into();
        assert!(duplicate(&mut s, 1, "daily").is_err());
        duplicate(&mut s, 1, "Backup").unwrap();
        assert_eq!(s.profiles.active(), 1);
        assert!(!s.profiles.items()[1].same_snapshot(&s.profiles.items()[2]));
        overwrite(&mut s, 1).unwrap();
        let mut restored = Settings::default();
        load_gallery(&mut restored, serde_json::to_value(&s.profiles).unwrap());
        initialize(&mut restored);
        assert_eq!(restored.profiles.items()[0].name, "Daily");
        assert!(delete(&mut restored, 0).is_err());
        assert_eq!(restored.profiles.items()[1].preview().theme, "neon");
        assert_eq!(restored.profiles.items()[2].preview().theme, "coffee");
    }

    #[test]
    fn migration_restores_the_existing_look_without_restoring_private_state() {
        let mut s = Settings {
            theme: "coffee".into(),
            notch_open_seconds: 0.72,
            sound_kit: "glass".into(),
            phone_token: "secret-token".into(),
            ai_instructions: "private prompt".into(),
            ..Default::default()
        };
        initialize(&mut s);
        assert_eq!(s.profiles.items()[0].name, "Default");
        s.theme = "mono".into();
        s.notch_open_seconds = 0.35;
        s.sound_kit = "wood".into();
        s.particles.spin = -30;
        s.ui_volume = 0;
        s.music_wave = "helix".into();
        s.page_order = vec![2, 1];
        s.page_hotkeys.insert(2, "Ctrl+F10".into());
        create(&mut s, "  Quiet  ").unwrap();
        assert_eq!(s.profiles.items()[1].name, "Quiet");
        let json = serde_json::to_string(&s.profiles).unwrap();
        assert!(!json.contains("secret-token") && !json.contains("private prompt"));
        let mut s: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        initialize(&mut s);
        assert_eq!(s.profiles.active(), 1);
        assert!(s.profiles.items()[1].matches(&s));
        s.phone_token = "new-token".into();
        s.ai_confirm = true;
        s.start_with_windows = false;
        s.last_page = 5;
        apply(&mut s, 0).unwrap();
        assert_eq!(
            (&*s.theme, s.notch_open_seconds, &*s.sound_kit),
            ("coffee", 0.72, "glass")
        );
        assert!(s.page_order.is_empty() && s.page_hotkeys.is_empty());
        apply(&mut s, 1).unwrap();
        assert_eq!(
            (&*s.theme, s.notch_open_seconds, &*s.sound_kit),
            ("mono", 0.35, "wood")
        );
        assert_eq!(
            (s.ui_volume, s.particles.spin, &*s.music_wave),
            (0, -30, "helix")
        );
        assert_eq!(s.page_order, [2, 1]);
        assert_eq!(s.page_hotkeys[&2], "Ctrl+F10");
        assert!(s.ai_confirm && !s.start_with_windows);
        assert_eq!((&*s.phone_token, s.last_page), ("new-token", 5));
    }

    #[test]
    fn profile_names_and_deletes_are_checked_and_do_not_reset_live_edits() {
        let mut s = Settings::default();
        assert!(rename(&mut s, 1, "Factory").is_err());
        assert!(delete(&mut s, 0).is_err());
        for bad in ["   ", "deFault", "two\nlines", &"a".repeat(MAX_NAME + 1)] {
            assert!(create(&mut s, bad).is_err());
        }
        create(&mut s, "One").unwrap();
        create(&mut s, "Two").unwrap();
        assert!(rename(&mut s, 2, " ONE ").is_err());
        rename(&mut s, 2, "Desk").unwrap();
        delete(&mut s, 1).unwrap();
        assert_eq!(s.profiles.active(), 1);
        let old = s.profiles.items()[1].clone();
        assert_eq!(old.name, "Desk");
        s.notch_width = 321.;
        assert!(!old.matches(&s));
        overwrite(&mut s, 1).unwrap();
        assert!(!s.profiles.items()[1].same_snapshot(&old));
        assert_eq!(s.profiles.items()[1].preview().notch_width, 321.);
        delete(&mut s, 1).unwrap();
        assert_eq!((s.profiles.active(), s.notch_width), (0, 321.));
        assert!(apply(&mut s, 1).is_err());
        assert!(overwrite(&mut s, 1).is_err());
        for i in 1..MAX_PROFILES {
            create(&mut s, &format!("P{i}")).unwrap();
        }
        assert!(create(&mut s, "Overflow").is_err());
    }
}
