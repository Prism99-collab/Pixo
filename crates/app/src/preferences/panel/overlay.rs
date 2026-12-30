//! Sample values use the real game overlay layout. Incomplete edits stay in
//! Preferences so they never replace the last working color in the settings.
use super::*;
use pixo_ui::{pt, Color, Cursor};

const SWATCHES: [&str; 8] = [
    "#F5F7FF", "#78DEFF", "#839FFF", "#CA91FF", "#FF8DBA", "#FFAA68", "#FFE36B", "#61EBB2",
];

fn parse_edit(text: &str) -> Result<Option<String>, ()> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let digits = text.strip_prefix('#').unwrap_or(text);
    if digits.len() == 6 && digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(Some(format!("#{}", digits.to_ascii_uppercase())))
    } else {
        Err(())
    }
}

impl Form<'_, '_, '_> {
    pub(super) fn game_overlay(&mut self, s: &mut Settings) {
        let master = self.visible(FPS_PAGE, "FPS in games");
        if master {
            static ACCESS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
            let allowed = *ACCESS.get_or_init(pixo_hw::fps::account_can_trace);
            self.toggle(
                "FPS in games",
                if allowed {
                    "Show the frame rate while a game is in front"
                } else {
                    "Requires the FPS helper or Windows Performance Log Users access"
                },
                &mut s.game_stats,
            );
        }

        let scale = self.visible(FPS_PAGE, "FPS overlay scale (%)");
        let labels = ["Frame rate", "CPU usage", "GPU usage", "System temperature", "GPU temperature", "RAM usage", "Internet ping"];
        let colors = labels.map(|label| self.visible(FPS_PAGE, &format!("FPS {label} color (#RRGGBB)")) || self.visible(FPS_PAGE, &t(label)));
        let metrics = [
            ("FPS overlay · CPU usage", "CPU usage", &mut s.fps_cpu),
            ("FPS overlay · GPU usage", "GPU usage", &mut s.fps_gpu),
            (
                "FPS overlay · System temperature",
                "System temperature",
                &mut s.fps_cpu_temp,
            ),
            (
                "FPS overlay · GPU temperature",
                "GPU temperature",
                &mut s.fps_gpu_temp,
            ),
            ("FPS overlay · RAM usage", "RAM usage", &mut s.fps_ram),
            ("FPS overlay · Internet ping", "Internet ping", &mut s.fps_ping),
        ];
        let selected: Vec<_> = metrics
            .into_iter()
            .filter(|(label, short, _)| self.visible(FPS_PAGE, label) || self.visible(FPS_PAGE, short))
            .collect();
        if !(master || scale || colors.contains(&true) || !selected.is_empty()) {
            self.game_tracking(s);
            return;
        }

        // Reserve space above the controls and draw after interaction so a
        // color or scale change is visible on the same frame.
        let preview = rect(self.area.x, self.y + 6., self.area.w - 10., 76.);
        self.y += 90.;
        let cols = if self.area.w >= 476. { 2 } else { 1 };
        let w = (self.area.w - 10.) / cols as f32;
        let count = selected.len();
        for (i, (name, label, value)) in selected.into_iter().enumerate() {
            let b = rect(
                self.area.x + (i % cols) as f32 * w,
                self.y + (i / cols) as f32 * 44.,
                w,
                42.,
            );
            let hit = row_button(
                self.ui,
                self.th,
                mix(id(name), 1),
                rect(b.x, b.y, b.w - 60., 42.),
            );
            self.ui.cv.text(
                &t(label),
                rect(b.x + 16., b.y, w - 80., b.h),
                &self.th.text(13.).middle().trim(),
            );
            if switch(
                self.ui,
                self.th,
                id(name),
                rect(b.right() - 56., b.y + 2., 40., 38.),
                *value,
            ) || hit.clicked
            {
                *value = !*value;
                self.changed = true;
            }
        }
        self.y += count.div_ceil(cols) as f32 * 44.;
        if scale {
            if let Some(v) = self.number("FPS overlay scale (%)", s.fps_scale * 100., 70., 160., 5.)
            {
                s.fps_scale = v / 100.;
            }
        }
        for (i, value) in [
            &mut s.fps_color, &mut s.fps_cpu_color, &mut s.fps_gpu_color,
            &mut s.fps_cpu_temp_color, &mut s.fps_gpu_temp_color,
            &mut s.fps_ram_color, &mut s.fps_ping_color,
        ].into_iter().enumerate() {
            if colors[i] {
                let fallback = if i == 0 { self.th.fps } else { self.th.ink };
                self.overlay_color(i, labels[i], value, fallback);
            }
        }

        let overlay = crate::game::Overlay::sample();
        let size = overlay.target(s, self.th, self.ui.cv.g);
        fill_shape(self.ui, self.th, preview, 12., self.th.ink.a(0.055));
        self.ui.cv.text(
            &t("Preview · Sample values"),
            rect(preview.x + 14., preview.y + 3., preview.w - 28., 23.),
            &self.th.text_dim(11.).middle().center().trim(),
        );
        let center = pt(preview.cx(), preview.y + 47.);
        let body = rect(
            center.x - size.w / 2.,
            center.y - size.h / 2.,
            size.w,
            size.h,
        );
        let fit = ((preview.w - 24.) / size.w).clamp(0.1, 1.);
        self.ui.push_zoom(fit, center);
        fill_shape(self.ui, self.th, body, size.h / 2., &self.th.body);
        overlay.draw(self.ui, body, s, self.th);
        self.ui.pop();
        self.game_tracking(s);
    }

    fn game_tracking(&mut self, s:&mut Settings) {
        if self.visible(FPS_PAGE, "Record play sessions") {
            self.toggle("Record play sessions", "Save game performance history on this PC", &mut s.gaming_history);
        }
        if self.visible(FPS_PAGE, "After-game summary") {
            self.toggle("After-game summary", "Show a short report after you exit a recorded game", &mut s.gaming_reports);
        }
    }

    pub(super) fn theme_colors(&mut self, s: &mut Settings) {
        self.group(3, "Colors");
        let mono = self.th.key == "mono";
        let mut defaults = None;
        for (i, (label, value)) in [
            ("Accent", &mut s.color_accent), ("Glow", &mut s.color_glow),
            ("Edge", &mut s.color_edge), ("Clock", &mut s.color_clock),
            ("Panel", &mut s.color_panel), ("Pills", &mut s.color_pills),
        ].into_iter().enumerate() {
            if mono && matches!(i, 1 | 4) { continue; }
            if self.visible(3, label) || self.visible(3, "Colors") {
                // All six reset previews share one unmodified palette.
                let base = defaults.get_or_insert_with(|| {
                    Theme::for_key(self.th.key, pixo_core::time::local_now().hour)
                });
                let fallback = match i {
                    0 => base.accent,
                    1 => base.tint.unwrap_or(base.top),
                    2 => base.rim,
                    3 => base.clock,
                    4 => base.top,
                    _ => self.th.accent.mix(self.th.ink, 0.28),
                };
                self.overlay_color(i + 7, label, value, fallback);
            }
        }
    }

    fn overlay_color(&mut self, slot: usize, label: &str, value: &mut Option<String>, fallback: Color) {
        let key = mix(id("prefs.fps.color"), slot as u64);
        // Reserve space for the longest temperature labels. Keep the swatches
        // inside the row hover and place its separator below both lines.
        let compact = self.area.w - 10. < 596.;
        let row = self.row(if compact { 82. } else { 50. });
        let b = rect(row.x, row.y, row.w, 50.);
        let colors_y = if compact { row.bottom() - 19. } else { b.cy() };
        let colors_x = if compact { b.x + 22. } else { b.right() - 390. };
        let mut draft = self.overlay_colors[slot]
            .take()
            .unwrap_or_else(|| value.clone().unwrap_or_default());
        let mut pick = None;
        let mut active = value
            .as_deref()
            .and_then(Color::parse)
            .unwrap_or(fallback);
        for (i, &hex) in SWATCHES.iter().enumerate() {
            let x = colors_x + 26. * i as f32;
            let hit = rect(x - 12., colors_y - 13., 24., 26.);
            let response = self.ui.interact(mix(key, i as u64 + 2), hit);
            if response.hovered {
                self.ui.cursor(Cursor::Hand);
                self.ui.tip(&response, hit, hex);
            }
            if response.clicked {
                pick = Some(hex);
            }
            let r = if response.hovered { 9. } else { 7. };
            self.ui
                .cv
                .fill_ellipse(pt(x, colors_y), r, r, Color::parse(hex).unwrap());
            if value
                .as_deref()
                .is_some_and(|v| v.eq_ignore_ascii_case(hex))
            {
                self.ui
                    .cv
                    .fill_ellipse(pt(x, colors_y), 3., 3., rgb(0x111521));
            }
        }
        let reset = rect(b.right() - 44., b.y + 9., 32., 32.);
        let button = pixo_kit::circle_button(self.ui, self.th, mix(key, 1), reset, "\u{E777}", 13.);
        self.ui.tip(&button, reset, &t("Use theme color"));
        if button.clicked {
            pick = Some("");
        }
        if let Some(choice) = pick {
            draft = choice.to_owned();
            *self.ui.edit_state(key) = Default::default();
        }
        let edit = field(
            self.ui,
            self.th,
            key,
            rect(b.right() - 156., b.y + 8., 106., 34.),
            &mut draft,
            "#RRGGBB",
        );
        if edit.changed || pick.is_some() {
            if let Ok(parsed) = parse_edit(&draft) {
                if *value != parsed {
                    *value = parsed;
                    self.changed = true;
                }
                active = value
                    .as_deref()
                    .and_then(Color::parse)
                    .unwrap_or(fallback);
            }
            self.ui.animate();
        }
        let invalid = parse_edit(&draft).is_err();
        if self.ui.has_focus(key) || invalid {
            self.overlay_colors[slot] = Some(draft);
        }
        // Keep black and near-black selections visible against dark panels.
        let sample = pt(b.x + 22., b.cy());
        self.ui.cv.fill_circle(sample, 9., self.th.ink.a(0.30));
        self.ui.cv.fill_circle(sample, 8., active);
        let w = if compact { b.w - 202. } else { b.w - 446. };
        self.ui.cv.text(
            &t(label),
            rect(b.x + 40., b.y, w, b.h),
            &self.th.text(13.).middle().trim(),
        );
        if invalid {
            self.ui.cv.text(
                &t("Use six hex digits, e.g. #78DEFF"),
                rect(b.x + 10., self.y, b.w - 22., 21.),
                &self.th.text(11.).color(rgb(0xFFAE82)).middle().trim(),
            );
            self.y += 23.;
        }
    }
}

#[test]
fn only_complete_rgb_edits_can_replace_a_setting() {
    assert_eq!(parse_edit(" a0c5Ef "), Ok(Some("#A0C5EF".into())));
    assert_eq!(parse_edit(""), Ok(None));
    for bad in ["#abc", "##ffaa00", "#xyzxyz", "00ff00ff", "+00000"] {
        assert!(parse_edit(bad).is_err());
    }
}
