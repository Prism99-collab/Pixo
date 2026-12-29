//! Keep face previews local to Preferences. Only the active sample needs frames.
use super::*;
use pixo_core::loc::tr;
use pixo_ui::{stop, Cursor};

const STYLES: [(&str, &str, &str); 4] = [
    ("calm", "Calm", "Gentle nods"),
    ("companion", "Companion", "Warm greetings"),
    ("playful", "Playful", "Bouncy gestures"),
    ("cyber", "Cyber", "Digital eyes"),
];

#[derive(Default)]
pub(super) struct Demo {
    hovered: Option<usize>,
    playing: Option<(usize, f64)>,
}

impl Demo {
    fn play(&mut self, index: usize, now: f64) {
        // Scrubbing a slider should not keep restarting the first frame.
        if !self
            .playing
            .is_some_and(|(i, start)| i == index && now - start < 1.8)
        {
            self.playing = Some((index, now));
        }
    }

    fn frame(&mut self, index: usize, now: f64, reduced: bool) -> Option<f64> {
        let (active, start) = self.playing?;
        let age = now - start;
        if reduced || !(0.0..1.8).contains(&age) {
            self.playing = None;
            return None;
        }
        (index == active).then_some(age)
    }
}

impl Form<'_, '_, '_> {
    pub(super) fn face_settings(&mut self, s: &mut Settings) {
        if self.page != FACE_PAGE && self.query.is_empty() {
            return;
        }
        if self.visible(FACE_PAGE, "Show Pixo’s face") {
            self.toggle(
                "Show Pixo’s face",
                "You can hide it when collapsed in the Idle tab.",
                &mut s.notch_face,
            );
        }
        let gallery = self.visible(FACE_PAGE, "Face personality")
            || STYLES
                .iter()
                .any(|(_, name, _)| self.visible(FACE_PAGE, name));
        if gallery {
            self.face_gallery(s);
        }
        let mut play = false;
        if self.visible(FACE_PAGE, "Face outfit") {
            play = self.choice(
                "Face outfit",
                &mut s.face_outfit,
                &[
                    "auto", "none", "beanie", "cap", "party", "crown", "santa", "witch",
                ],
            );
            if !gallery && self.area.w >= 400. {
                let b = rect(self.area.right() - 216., self.y - 42., 42., 32.);
                if self.ui.visible(b) {
                    crate::face::preview(self.ui, self.th, b, s, &s.face_personality, None);
                }
            }
        }
        if self.query.is_empty() {
            self.group(FACE_PAGE, "Reactions");
            let b = rect(self.area.right() - 106., self.y - 32., 88., 26.);
            let reset = row_button(self.ui, self.th, id("prefs.face.defaults"), b);
            self.ui.cv.text(
                tr("Reset"),
                b,
                &self.th.text_dim(12.).middle().center().trim(),
            );
            self.ui.tip(&reset, b, tr("Reset the three sliders"));
            if reset.clicked
                && (s.face_expression, s.face_frequency, s.face_movement)
                    != (
                        Settings::FACE_EXPRESSION,
                        Settings::FACE_FREQUENCY,
                        Settings::FACE_MOVEMENT,
                    )
            {
                s.face_expression = Settings::FACE_EXPRESSION;
                s.face_frequency = Settings::FACE_FREQUENCY;
                s.face_movement = Settings::FACE_MOVEMENT;
                self.changed = true;
                play = true;
            }
        }
        for (name, value) in [
            ("Face expression intensity", &mut s.face_expression),
            ("Reaction frequency", &mut s.face_frequency),
            ("Head movement", &mut s.face_movement),
        ] {
            if self.visible(FACE_PAGE, name) {
                if let Some(n) = self.number(name, *value as f64, 0., 100., 1.) {
                    *value = n as i32;
                    play = true;
                }
            }
        }
        if play && gallery {
            let index = STYLES
                .iter()
                .position(|&(key, _, _)| key == s.face_personality)
                .unwrap_or(1);
            self.face_demo.play(index, self.ui.st.time);
        }
    }

    fn face_gallery(&mut self, s: &mut Settings) {
        let th = self.th;
        let cols = if self.area.w < 478. { 2 } else { 4 };
        let gap = 8.;
        let width = (self.area.w - 10. - (cols - 1) as f32 * gap) / cols as f32;
        let height = 114.;
        if self.query.is_empty() {
            self.group(FACE_PAGE, "Personality");
            let hint = rect(self.area.x + 138., self.y - 32., self.area.w - 164., 27.);
            self.ui.cv.text(
                tr("Hover to preview"),
                hint,
                &th.text_dim(11.).middle().right().trim(),
            );
        }
        let mut hovered = None;
        let mut picked = None;
        let now = self.ui.st.time;
        let still = self.ui.st.reduce_motion || s.face_expression == 0 || s.face_movement == 0;
        for (i, (key, name, subtitle)) in STYLES.into_iter().enumerate() {
            let r = rect(
                self.area.x + (i % cols) as f32 * (width + gap),
                self.y + (i / cols) as f32 * (height + gap),
                width,
                height,
            );
            if !self.ui.visible(r) {
                continue;
            }
            let button = mix(id("prefs.face.style"), i as u64);
            let hit = self.ui.interact(button, r);
            if hit.hovered && !self.menu.is_open() {
                self.ui.cursor(Cursor::Hand);
                hovered = Some(i);
                if self.face_demo.hovered != hovered {
                    self.face_demo.play(i, now);
                }
            }
            if hit.clicked && !self.menu.is_open() {
                self.face_demo.play(i, now);
                if key != s.face_personality {
                    picked = Some(key);
                }
            }
            let selected = key == s.face_personality;
            let hot = self.ui.feedback(button, &hit, 0.75);
            let accent = th.accent.mix(th.ink, 0.28);
            let tint = if selected { accent } else { th.ink };
            self.ui.cv.fill_rrect(
                r,
                12.,
                Paint::vertical(&[
                    stop(0., tint.a(if selected { 0.16 } else { 0.04 + hot * 0.06 })),
                    stop(
                        1.,
                        tint.a(if selected { 0.05 } else { 0.012 + hot * 0.035 }),
                    ),
                ]),
            );
            if selected {
                self.ui
                    .cv
                    .stroke_rrect(r.inset(0.5), 12., accent.a(0.45), 1.);
                self.ui.cv.text(
                    "\u{E73E}",
                    rect(r.right() - 25., r.y + 6., 18., 18.),
                    &TextStyle::icon(11., accent),
                );
            }
            let age = self.face_demo.frame(i, now, still);
            let face = rect(r.x + 5., r.y + 5., r.w - 10., 62.);
            crate::face::preview(self.ui, th, face, s, key, age);
            if age.is_some() {
                self.ui.animate();
            }
            self.ui.cv.text(
                tr(name),
                rect(r.x + 5., r.y + 66., r.w - 10., 20.),
                &th.text(13.).semibold().middle().center().trim(),
            );
            self.ui.cv.text(
                tr(subtitle),
                rect(r.x + 5., r.y + 85., r.w - 10., 19.),
                &th.text_dim(11.).middle().center().trim(),
            );
        }
        // Commit after painting so a click to the right never draws two checks.
        if let Some(key) = picked {
            s.face_personality = key.into();
            self.changed = true;
        }
        self.face_demo.hovered = hovered;
        self.y += STYLES.len().div_ceil(cols) as f32 * (height + gap);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_is_bounded_and_respects_motion_preference() {
        let mut demo = Demo::default();
        assert!(demo.frame(1, 0., false).is_none());
        demo.play(1, 0.);
        demo.play(1, 0.5);
        assert_eq!(demo.frame(1, 1., false), Some(1.));
        demo.play(2, 1.);
        assert!(demo.frame(1, 1.5, false).is_none());
        assert_eq!(demo.frame(2, 1.5, false), Some(0.5));
        assert!(demo.frame(2, 3., false).is_none());
        demo.play(0, 4.);
        assert!(demo.frame(0, 4., true).is_none());
        assert!(demo.playing.is_none());
    }

    #[test]
    fn face_panel_previews() {
        pixo_ui::win::init_com();
        let g = pixo_ui::Gfx::new(true).unwrap();
        for (width, height, x, theme, filename) in [
            (906, 710, 469., "g6", "Face.png"),
            (560, 760, 420., "abyss", "Face-compact.png"),
        ] {
            let off = g.offscreen(width, height, 1.).unwrap();
            let mut panel = Panel::default();
            panel.select("Face");
            let mut s = Settings {
                face_outfit: "beanie".into(),
                theme: theme.into(),
                ..Default::default()
            };
            let before = s.clone();
            let mut st = pixo_ui::UiState::default();
            let mut input = pixo_ui::Input::default();
            input.focused = true;
            input.mouse_in = true;
            input.mouse = pixo_ui::pt(x, 276.);
            for (i, time) in [0., 0.06, 0.45, 2., 3., 4., 5., 6.].into_iter().enumerate() {
                let mut ui = Ui::begin(off.begin(&g), &mut input, &mut st, time);
                assert!(!panel.draw(&mut ui, &mut s, width as f32, height as f32, false));
                off.end(&g, ui.end()).unwrap();
                input.end_frame();
                if i == 2 {
                    assert!(panel.face_demo.playing.is_some());
                    if let Some(dir) = std::env::var_os("PIXO_FACE_PREVIEW_DIR") {
                        off.save_png(&g, &std::path::PathBuf::from(dir).join(filename))
                            .unwrap();
                    }
                }
            }
            assert!(panel.face_demo.playing.is_none());
            assert!(
                !st.animating,
                "resting gallery shouldn't request extra frames"
            );
            assert_eq!(before, s);
        }
    }

    #[test]
    fn personality_pick_and_slider_edits_are_undoable() {
        pixo_ui::win::init_com();
        let g = pixo_ui::Gfx::new(true).unwrap();
        let off = g.offscreen(906, 710, 1.).unwrap();
        let mut panel = Panel::default();
        panel.select("Face");
        let mut s = Settings::default();
        let mut st = pixo_ui::UiState::default();
        let mut input = pixo_ui::Input::default();
        input.focused = true;
        input.mouse_in = true;
        for frame in 0..8 {
            input.mouse = if frame < 4 {
                pixo_ui::pt(635., 276.)
            } else {
                pixo_ui::pt(680., 525.)
            };
            input.down[0] = frame == 1;
            input.pressed[0] = frame == 1;
            input.released[0] = frame == 2;
            input.wheel = if frame == 4 { 1. } else { 0. };
            if frame == 5 || frame == 7 {
                input.keys.push(pixo_ui::KeyPress {
                    vk: 90,
                    ctrl: true,
                    shift: false,
                    alt: false,
                    repeat: false,
                });
            }
            let mut ui = Ui::begin(off.begin(&g), &mut input, &mut st, frame as f64 * 0.1);
            panel.draw(&mut ui, &mut s, 906., 710., false);
            off.end(&g, ui.end()).unwrap();
            input.end_frame();
            if frame >= 3 {
                assert_eq!(
                    s.face_personality,
                    if frame == 7 { "companion" } else { "playful" }
                );
                assert_eq!(s.face_frequency, if frame == 4 { 56 } else { 55 });
            }
        }
    }
}
