//! Per-face controls. The visual profile is independent of the assistant's voice.
use super::*;
use pixo_core::settings::Settings;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Character {
    Calm,
    #[default]
    Companion,
    Playful,
    Cyber,
}

#[derive(Clone, Copy)]
pub(super) struct Profile {
    pub character: Character,
    pub expression: u8,
    pub frequency: u8,
    pub movement: u8,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            character: Character::Companion,
            expression: Settings::FACE_EXPRESSION as u8,
            frequency: Settings::FACE_FREQUENCY as u8,
            movement: Settings::FACE_MOVEMENT as u8,
        }
    }
}

impl Profile {
    pub fn new(settings: &Settings, name: &str) -> Self {
        Self {
            character: match name {
                "calm" => Character::Calm,
                "playful" => Character::Playful,
                "cyber" => Character::Cyber,
                _ => Character::Companion,
            },
            expression: settings.face_expression.clamp(0, 100) as u8,
            frequency: settings.face_frequency.clamp(0, 100) as u8,
            movement: settings.face_movement.clamp(0, 100) as u8,
        }
    }

    pub fn motion(self) -> f32 {
        let gain = match self.character {
            Character::Calm => 0.55,
            Character::Companion => 1.,
            Character::Playful => 1.22,
            Character::Cyber => 0.88,
        };
        (self.movement as f32 * 0.01 * gain).min(1.)
    }

    pub fn strength(self) -> f32 {
        let gain = match self.character {
            Character::Calm => 0.64,
            Character::Playful => 1.16,
            _ => 1.,
        };
        (self.expression as f32 * 0.01 * gain).min(1.)
    }

    pub fn cooldown(self) -> f64 {
        if self.frequency == 0 {
            return f64::INFINITY;
        }
        let slow = 1. - self.frequency as f64 * 0.01;
        let base = 0.14 + 1.7 * slow * slow;
        base * match self.character {
            Character::Calm => 2.2,
            Character::Playful => 0.65,
            _ => 1.,
        }
    }
}

// The Preferences gallery paints the same vector face with a short local
// timeline. No live input, speech, timers or shared springs between cards.
pub(crate) fn preview(
    ui: &mut Ui,
    th: &Theme,
    area: Rect,
    settings: &Settings,
    personality: &str,
    age: Option<f64>,
) {
    let profile = Profile::new(settings, personality);
    let (word, still) = match profile.character {
        Character::Calm => ("satisfied", "smile"),
        Character::Companion => ("wave", "idle"),
        Character::Playful => ("excited", "wink"),
        Character::Cyber => ("scan", "idle"),
    };
    let animate =
        age.is_some() && !ui.st.reduce_motion && profile.motion() > 0. && profile.strength() > 0.;
    let mut face = Reactions {
        profile,
        ..Default::default()
    };
    let (mood, u) = if animate {
        (word, (age.unwrap_or_default() / 1.8).clamp(0., 1.) as f32)
    } else {
        (still, 0.5)
    };
    let now = pixo_core::time::local_now();
    let hat = crate::outfit::current(&settings.face_outfit, now.month, now.day);
    let scale = (area.w / 33.)
        .min(area.h / if hat == "none" { 23. } else { 30. })
        .min(2.2);
    if scale <= 0. {
        return;
    }
    let anchor = pt(
        area.cx(),
        area.cy() + if hat == "none" { 0. } else { 1.8 * scale },
    );
    face.active = Some((mood, ui.st.time - u as f64, 1.));
    ui.push_zoom(scale, anchor);
    render(
        ui,
        th,
        Rect::centered(anchor, 42., 32.),
        false,
        0.,
        hat,
        &face,
        Some(animate),
        None,
    );
    ui.pop();
}
