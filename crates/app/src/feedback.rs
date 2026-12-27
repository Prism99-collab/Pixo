//! Apply the user's sound preferences to the shared mixer used by every page.
use pixo_core::settings::Settings;
use pixo_sound::SoundConfig;
pub fn config(s: &Settings) -> SoundConfig {
    let volume = |v: i32| v.clamp(0, 200) as u32;
    SoundConfig {
        ui_sounds: s.ui_sounds,
        face_sounds: s.face_sounds,
        typing_sounds: s.typing_sounds,
        kit: s.sound_kit.clone(),
        face_voice: s.face_voice.clone(),
        ui_volume: volume(s.ui_volume),
        motion_volume: s.motion_volume.clamp(0, 100) as u32,
        face_volume: volume(s.face_volume),
        typing_volume: volume(s.typing_volume),
        sounds_off: s.sounds_off.clone(),
        sound_pitch: s.sound_pitch.clone(),
        alert_sound: s.alert_sound.clone(),
        alert_volume: s.alert_volume.clamp(0, 100) as u32,
        theme: if s.neon {
            "neon".into()
        } else {
            s.theme.clone()
        },
    }
}
pub fn finish(ui: &mut pixo_ui::Ui) -> Option<&'static str> {
    use pixo_sound::{typing, Key};
    if let Some(key) = ui.st.edit_cue {
        typing(match key {
            "space" => Key::Space,
            "back" => Key::Back,
            "enter" => Key::Enter,
            _ => Key::Letter,
        });
    }
    pixo_sound::take_ui_cue().or_else(|| {
        let cue = ui.st.control_cue?;
        pixo_sound::play(cue);
        pixo_sound::take_ui_cue()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn honors_audio_preferences() {
        let mut s = Settings::default();
        s.neon = true;
        s.ui_sounds = false;
        s.face_volume = -10;
        s.alert_volume = 27;
        s.ui_volume = 210;
        s.sounds_off = vec!["Pick".into()];
        let c = config(&s);
        assert!(!c.ui_sounds);
        assert_eq!(c.theme, "neon");
        assert_eq!((c.ui_volume, c.face_volume), (200, 0));
        assert_eq!(c.alert_volume, 27);
        assert_eq!(c.sounds_off, s.sounds_off);
    }
}
