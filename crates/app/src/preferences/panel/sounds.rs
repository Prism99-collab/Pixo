use super::*;

fn tune(s: &mut Settings, key: &str, delta: i8) {
    let n = s
        .sound_pitch
        .get(key)
        .copied()
        .unwrap_or(0)
        .saturating_add(delta)
        .clamp(-12, 12);
    if n == 0 || delta == 0 {
        s.sound_pitch.remove(key);
    } else {
        s.sound_pitch.insert(key.to_owned(), n);
    }
}

impl Form<'_, '_, '_> {
    // The preferences frame finishes before the notch applies the settings.
    // Apply the new choice now and avoid playing a generic button over it.
    fn audition(&mut self, s: &Settings, key: &str) {
        self.ui.st.control_cue = None;
        pixo_sound::configure(crate::feedback::config(s));
        if key == "Alert" {
            pixo_sound::preview(&format!("alert:{}", s.alert_sound));
        } else {
            pixo_sound::preview(key);
        }
    }

    pub(super) fn sounds(&mut self, s: &mut Settings) {
        if self.page != 4 && self.query.is_empty() {
            return;
        }
        self.group(4, "Interface");
        if self.visible(4, "Interface sounds") {
            self.toggle("Interface sounds", "", &mut s.ui_sounds);
        }
        if self.visible(4, "Sound pack") {
            if self.choice(
                "Sound pack",
                &mut s.sound_kit,
                &["theme", "soft", "warm", "synth"],
            ) {
                self.audition(s, "Pick");
            }
        }
        if self.visible(4, "Interface volume (%)") {
            if let Some(v) = self.number("Interface volume (%)", s.ui_volume as f64, 0., 200., 5.) {
                s.ui_volume = v as i32;
            }
        }
        if self.visible(4, "Typing sounds") {
            self.toggle("Typing sounds", "", &mut s.typing_sounds);
        }
        if self.visible(4, "Typing volume (%)") {
            if let Some(v) = self.number("Typing volume (%)", s.typing_volume as f64, 0., 200., 5.)
            {
                s.typing_volume = v as i32;
            }
        }
        self.group(4, "Face");
        if self.visible(4, "Face sounds") {
            self.toggle("Face sounds", "", &mut s.face_sounds);
        }
        if self.visible(4, "Face voice") {
            if self.choice("Face voice", &mut s.face_voice, &["look", "warm", "robot"]) {
                self.audition(s, "face:hello");
            }
        }
        if self.visible(4, "Face volume (%)") {
            if let Some(v) = self.number("Face volume (%)", s.face_volume as f64, 0., 200., 5.) {
                s.face_volume = v as i32;
            }
        }
        self.group(4, "Notifications");
        if self.visible(4, "Notification sound") {
            if self.choice(
                "Notification sound",
                &mut s.alert_sound,
                &[
                    "soft", "bubble", "glass", "wood", "pluck", "ding", "rise", "none",
                ],
            ) {
                self.audition(s, "Alert");
            }
        }

        if self.visible(4, "Notification volume (%)") || self.visible(4, "Alert volume") {
            let label = "Notification volume (%)";
            let released = self.ui.st.active == id(label) && self.ui.input.released[0];
            if let Some(v) = self.number(label, s.alert_volume.clamp(0, 100) as f64, 0., 100., 1.) {
                s.alert_volume = v as i32;
            }
            if released {
                self.audition(s, "Alert");
            }
        }
        if self.visible(4, "Use one duration") || self.visible(4, "Notification alert duration") {
            self.toggle("Use one duration", "Turn off for automatic timing by alert type.", &mut s.alert_same);
        }
        if self.visible(4, "Notification duration") || self.visible(4, "Alert duration seconds") {
            if let Some(v) = self.number("Notification duration", s.shared_alert_seconds(), 0.1, 5., 0.1) {
                s.alert_seconds = v;
                s.alert_same = true;
            }
        }

        self.group(4, "Tuning · ±12 semitones");
        if self.page == 4 && self.query.is_empty() {
            self.info("Preview a sound", "Use − and + to tune it. Click the number to reset. Play also works for muted cues.");
        }
        self.cue(s, "Alert", "Alert pitch", "Messages and reminders", false);
        self.cue(s, "Typing", "Typing pitch", "Keyboard feedback", false);
        for (title, list) in [
            ("Interface cues", pixo_sound::names()),
            ("Face reactions", pixo_sound::face_names()),
        ] {
            self.group(4, title);
            for sound in list {
                self.cue(s, sound.key, sound.label, sound.desc, true);
            }
        }
    }

    fn cue(&mut self, s: &mut Settings, key: &str, label: &str, desc: &str, mute: bool) {
        if !self.query.is_empty()
            && !self.visible(
                4,
                &format!("{key} {label} {} {desc} pitch preview", t(label)),
            )
        {
            return;
        }
        let b = self.next();
        self.label(b, label, desc, 210.);
        let k = mix(id("cue"), id(key));
        let pitch = s
            .sound_pitch
            .get(key)
            .copied()
            .unwrap_or_default()
            .clamp(-12, 12);
        let mut preview = false;
        for (i, offset, delta, caption) in [(2, 202., -1, "−"), (3, 170., 0, ""), (4, 132., 1, "+")]
        {
            let value = format!("{pitch:+}");
            let text = if delta == 0 {
                if pitch == 0 {
                    "0"
                } else {
                    value.as_str()
                }
            } else {
                caption
            };
            if capsule(
                self.ui,
                self.th,
                mix(k, i),
                rect(
                    b.right() - offset,
                    b.y + 10.,
                    if delta == 0 { 36. } else { 30. },
                    30.,
                ),
                text,
                Tone::Plain,
            )
            .clicked
            {
                tune(s, key, delta);
                preview = true;
                self.changed = true;
            }
        }
        if pixo_kit::circle_button(
            self.ui,
            self.th,
            mix(k, 1),
            rect(b.right() - 92., b.y + 10., 30., 30.),
            "\u{E768}",
            13.,
        )
        .clicked
            || preview
        {
            self.audition(s, key);
        }
        if mute {
            let off = s.sounds_off.iter().any(|v| v == key);
            if switch(
                self.ui,
                self.th,
                k,
                rect(b.right() - 52., b.y + 10., 38., 30.),
                !off,
            ) {
                if off {
                    s.sounds_off.retain(|v| v != key);
                    self.audition(s, key);
                } else {
                    s.sounds_off.push(key.into());
                }
                self.changed = true;
            }
        }
    }
}

#[test]
fn tune_resets_without_affecting_other_cues() {
    let mut s = Settings::default();
    for _ in 0..15 {
        tune(&mut s, "Tap", 1);
    }
    tune(&mut s, "face:love", -1);
    assert_eq!(s.sound_pitch["Tap"], 12);
    tune(&mut s, "Tap", 0);
    assert!(!s.sound_pitch.contains_key("Tap"));
    assert_eq!(crate::feedback::config(&s).sound_pitch["face:love"], -1);
}
