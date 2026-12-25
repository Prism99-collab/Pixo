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
        let wheel = self.ui.wheel_over(track);
        if wheel != 0. && !res.held {
            let now = self.ui.st.time as f32;
            let last = std::mem::replace(self.ui.keep(mix(k, 71), now), now);
            let pending = self.ui.keep(mix(k, 72), 0.);
            if now - last > 0.35 || pending.signum() != wheel.signum() {
                *pending = 0.;
            }
            *pending += (wheel * 120.).round();
            next = volume_step(next, limit, (*pending / 120.) as i32);
            *pending %= 120.;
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
        if next != *level && (res.held || res.pressed || res.released || wheel != 0. || focus) {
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
        self.group(4, "Interface");
        if self.visible(4, "Interface sounds") {
            self.toggle(
                "Interface sounds",
                "Buttons, navigation and other actions",
                &mut s.ui_sounds,
            );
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
        if self.visible(4, "Typing sounds") {
            self.toggle("Typing sounds", "", &mut s.typing_sounds);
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
