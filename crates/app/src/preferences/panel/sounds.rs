use super::*;
use pixo_ui::{pt, Cursor};

fn volume_step(current: i32, max: i32, steps: i32) -> i32 {
    current.saturating_add(steps).clamp(0, max)
}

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

    // Keep exact one-percent control on small screens too. Stack the label
    // above the track if a 200% range would be squeezed below 200 pixels.
    pub(super) fn volume(
        &mut self,
        name: &str,
        level: &mut i32,
        limit: i32,
        muted: bool,
        preview: bool,
    ) -> bool {
        let b = self.next();
        let k = id(name);
        let narrow = b.w < 520.;
        let left = b.x + if preview { 53. } else { 16. };
        let width = if narrow {
            b.right() - left - 12.
        } else {
            (b.w * 0.36).clamp(215., 250.)
        };
        let track = if narrow {
            rect(left, b.y + 22., width, 26.)
        } else {
            rect(b.right() - width - 76., b.cy() - 13., width, 26.)
        };
        let top = if narrow { b.y + 1. } else { b.cy() - 11. };
        let end = if narrow {
            b.right() - 76.
        } else {
            track.x - 8.
        };
        let label = t(name.trim_end_matches(" (%)"));
        self.ui.cv.text(
            &label,
            rect(left, top, end - left, 22.),
            &self.th.text(13.).middle().trim(),
        );

        let play = if preview {
            let button = rect(b.x + 10., b.y + 9., 32., 32.);
            let response =
                pixo_kit::circle_button(self.ui, self.th, mix(k, 13), button, "\u{E768}", 13.);
            self.ui.tip(&response, button, &t("Preview a sound"));
            response.clicked
        } else {
            false
        };

        self.volume_tracks.push(self.ui.to_window(track));
        let res = self.ui.drag_interact(k, track);
        if res.pressed {
            self.ui.set_focus(k);
        } else if self.ui.has_focus(k) && self.ui.input.pressed[0] {
            self.ui.set_focus(0);
        }
        if res.hovered || res.held {
            self.ui.cursor(Cursor::Hand);
            self.ui.tip(
                &res,
                track,
                &t("Scroll or use the arrow keys to adjust by 1%"),
            );
        }
        let start = track.x + 6.;
        let length = track.w - 12.;
        let mut next = (*level).clamp(0, limit);
        if res.held || res.pressed || res.clicked {
            let pos = ((self.ui.mouse().x - start) / length).clamp(0., 1.);
            next = (pos * limit as f32).round() as i32;
        }
        let steps = self.slider_steps(k, track);
        if steps != 0 && !res.held {
            next = volume_step(next, limit, steps);
        }
        let center = self.ui.to_window(track).cy();
        let focus = self.ui.has_focus(k) && center >= self.area.y && center < self.area.bottom();
        if focus && !self.menu.is_open() && !res.held {
            for (vk, step) in [(37, -1), (38, 1), (39, 1), (40, -1)] {
                while self.ui.take_key(vk, false, false) {
                    next = volume_step(next, limit, step);
                }
            }
        }
        if next != *level && (res.held || res.pressed || res.released || steps != 0 || focus) {
            *level = next;
            self.changed = true;
            self.ui.animate();
        }
        let y = track.cy();
        let filled = length * next as f32 / limit as f32;
        let tint = if muted { self.th.dim } else { self.th.accent };
        self.ui
            .cv
            .fill_rrect(rect(start, y - 2., length, 4.), 2., self.th.ink.a(0.16));
        self.ui
            .cv
            .fill_rrect(rect(start, y - 2., filled, 4.), 2., tint);
        if limit == 200 {
            self.ui.cv.fill_rrect(
                rect(start + length * 0.5 - 1., y - 5., 2., 10.),
                1.,
                self.th.ink.a(0.60),
            );
        }
        let hover = self.ui.feedback(mix(k, 111), &res, 0.78);
        if focus {
            self.ui
                .cv
                .fill_circle(pt(start + filled, y), 10., tint.a(0.24));
        }
        self.ui
            .cv
            .fill_circle(pt(start + filled, y), 6. + hover, tint);
        self.ui.cv.text(
            &format!("{next}%"),
            rect(b.right() - 68., top, 52., 22.),
            &self.th.number(13.).right().middle().color(if muted {
                self.th.dim
            } else {
                self.th.ink
            }),
        );
        play || (res.clicked && !muted)
    }

    pub(super) fn sounds(&mut self, s: &mut Settings) {
        if self.page != 4 && self.query.is_empty() {
            return;
        }
        let searching = !self.query.is_empty();
        let tab = *self.ui.keep(id("prefs.sounds.tab"), 0.) as usize;
        if searching || tab == 0 {
            self.mixer(s);
        }
        if searching || tab == 1 {
            self.action_sounds(s);
        }
        if searching || tab == 2 {
            self.face_sounds(s);
        }
        if searching || tab == 3 {
            self.alert_sounds(s);
        }
    }

    fn mixer(&mut self, s: &mut Settings) {
        self.group(4, "Volume mixer");
        if self.query.is_empty() {
            let narrow = self.area.w < 600.;
            let labels = [
                "Interface, typing and face can reach 200%.",
                "Notifications stop at 100%.",
            ]
            .map(t);
            let line = if narrow {
                labels.join("\n")
            } else {
                labels.join(" ")
            };
            let h = if narrow { 36. } else { 18. };
            self.ui.cv.text(
                &line,
                rect(self.area.x + 16., self.y - 3., self.area.w - 42., h),
                &self.th.text_dim(11.).middle(),
            );
            self.y += h + 4.;
        }
        let silent = s.alert_sound == "none";
        let mut preview = None;
        for (name, level, limit, muted, cue) in [
            (
                "Interface volume (%)",
                &mut s.ui_volume,
                200,
                !s.ui_sounds,
                "Pick",
            ),
            (
                "Typing volume (%)",
                &mut s.typing_volume,
                200,
                !s.typing_sounds,
                "Typing",
            ),
            (
                "Face volume (%)",
                &mut s.face_volume,
                200,
                !s.face_sounds,
                "face:hello",
            ),
            (
                "Notification volume (%)",
                &mut s.alert_volume,
                100,
                silent,
                "Alert",
            ),
        ] {
            if (self.visible(4, name)
                || self.visible(4, name.trim_end_matches(" (%)"))
                || (cue == "Alert" && self.visible(4, "Alert volume")))
                && self.volume(name, level, limit, muted, true)
            {
                preview = Some(cue);
            }
        }
        if let Some(key) = preview {
            self.audition(s, key);
        }
        self.group(4, "Playback");
        if self.visible(4, "Interface sounds") {
            self.toggle(
                "Interface sounds",
                "Buttons, navigation and other actions",
                &mut s.ui_sounds,
            );
        }
        if self.visible(4, "Typing sounds") {
            self.toggle("Typing sounds", "Key clicks in Pixo", &mut s.typing_sounds);
        }
        if self.visible(4, "Face sounds") {
            self.toggle("Face sounds", "Greetings and reactions", &mut s.face_sounds);
        }
        if self.query.is_empty() {
            self.pack(s);
            self.voice(s);
        }
    }

    fn pack(&mut self, s: &mut Settings) {
        if self.choice(
            "Sound pack",
            &mut s.sound_kit,
            &["theme", "soft", "warm", "synth", "ripple"],
        ) {
            self.audition(s, "Tap");
        }
    }

    fn voice(&mut self, s: &mut Settings) {
        if self.choice(
            "Face voice",
            &mut s.face_voice,
            &["look", "warm", "robot", "pip", "velvet"],
        ) {
            self.audition(s, "face:hello");
        }
    }

    fn action_sounds(&mut self, s: &mut Settings) {
        if self.visible(4, "Sound pack") || self.visible(4, "Sound pack Ripple Soft Synth Warm Theme") {
            self.pack(s);
        }
        if self.visible(4, "Motion volume") || self.visible(4, "Scroll volume") {
            if self.volume(
                "Motion volume (%)",
                &mut s.motion_volume,
                100,
                !s.ui_sounds,
                true,
            ) {
                self.audition(s, "Page");
            }
        }
        if self.query.is_empty() {
            self.info(
                "Relative to interface volume",
                "Affects pages, tabs, scrolling and the wheel.",
            );
        }
        self.tuning(s, false);
        self.group(4, "Typing");
        self.cue(s, "Typing", "Typing pitch", "Keyboard feedback", false);
    }

    fn face_sounds(&mut self, s: &mut Settings) {
        if self.visible(4, "Face voice") || self.visible(4, "Face voice Pip Velvet Warm Robot") {
            self.voice(s);
        }
        if self.query.is_empty() {
            self.toggle("Face sounds", "Greetings and reactions", &mut s.face_sounds);
            if self.volume("Face volume (%)", &mut s.face_volume, 200, !s.face_sounds, true) {
                self.audition(s, "face:hello");
            }
            self.toggle(
                "Chat face sounds",
                "Allow reactions in Ask Pixo when face sounds are on.",
                &mut s.ai_face_sounds,
            );
        }
        self.tuning(s, true);
    }

    fn alert_sounds(&mut self, s: &mut Settings) {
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

        if self.query.is_empty()
            && self.volume("Notification volume (%)", &mut s.alert_volume, 100, s.alert_sound == "none", true)
        {
            self.audition(s, "Alert");
        }
        if self.visible(4, "Use one duration") || self.visible(4, "Notification alert duration") {
            self.toggle(
                "Use one duration",
                "Turn off for automatic timing by alert type.",
                &mut s.alert_same,
            );
        }
        if self.visible(4, "Notification duration") || self.visible(4, "Alert duration seconds") {
            if let Some(v) = self.number(
                "Notification duration",
                s.shared_alert_seconds(),
                0.1,
                5.,
                0.1,
            ) {
                s.alert_seconds = v;
                s.alert_same = true;
            }
        }

        self.cue(s, "Alert", "Alert pitch", "Messages and reminders", false);
    }

    fn tuning(&mut self, s: &mut Settings, face: bool) {
        let sounds = if face {
            pixo_sound::face_names()
        } else {
            pixo_sound::names()
        };
        if self.query.is_empty() {
            let group = if face {
                "Face reactions"
            } else {
                "Interface cues"
            };
            self.group(4, group);
            let count = sounds
                .iter()
                .filter(|n| !s.sounds_off.iter().any(|key| key == n.key))
                .count();
            let action = if count == 0 { "Enable all" } else { "Mute all" };
            if self.action(
                &format!("{count} / {} {}", sounds.len(), t("enabled")),
                "Play to preview. Click the pitch to reset it.",
                action,
            ) {
                s.sounds_off
                    .retain(|key| !sounds.iter().any(|n| n.key == key));
                if count > 0 {
                    s.sounds_off.extend(sounds.iter().map(|n| n.key.to_owned()));
                }
                self.changed = true;
                self.ui.st.control_cue = None;
            }
        }
        for sound in sounds {
            self.cue(s, sound.key, sound.label, sound.desc, true);
        }
        if self.query.is_empty()
            && sounds.iter().any(|n| s.sound_pitch.contains_key(n.key))
            && self.action("Reset pitch", "Keep volumes and muted sounds.", "Reset")
        {
            s.sound_pitch
                .retain(|key, _| !sounds.iter().any(|n| n.key == key));
            self.changed = true;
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
        self.label(b, label, desc, if mute { 210. } else { 166. });
        let k = mix(id("cue"), id(key));
        let pitch = s
            .sound_pitch
            .get(key)
            .copied()
            .unwrap_or_default()
            .clamp(-12, 12);
        let b = if mute { b } else { b.offset(44., 0.) };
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
fn sound_sections_preserve_custom_choices() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    for width in [560, 906] {
        let off = g.offscreen(width, 710, 1.).unwrap();
        for tab in 0..4 {
            let mut panel = Panel::default();
            panel.select("Sounds");
            let mut s = Settings {
                sound_kit: "ripple".into(),
                face_voice: "velvet".into(),
                motion_volume: 42,
                sounds_off: vec!["Tab".into(), "face:poke".into()],
                ..Default::default()
            };
            let before = s.clone();
            let mut input = pixo_ui::Input::default();
            let mut state = pixo_ui::UiState::default();
            let mut ui = Ui::begin(off.begin(&g), &mut input, &mut state, 0.);
            *ui.keep(id("prefs.sounds.tab"), 0.) = tab as f32;
            assert!(!panel.draw(&mut ui, &mut s, width as f32, 710., false));
            off.end(&g, ui.end()).unwrap();
            assert_eq!(s, before);
            if let Some(dir) = std::env::var_os("PIXO_SFX_RENDER") {
                off.save_png(&g, &std::path::PathBuf::from(dir).join(format!("sound-{width}-{tab}.png"))).unwrap();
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
