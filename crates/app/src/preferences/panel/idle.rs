use super::*;

impl Form<'_, '_, '_> {
    pub(super) fn adjust_readings(&mut self, s: &mut Settings) {
        if self.action("Fit selected readings", "Set the width and height to show all selected readings.", "Adjust") {
            crate::idle::adjust(s);
            self.changed = true;
        }
    }

    pub(super) fn idle_settings(&mut self, s: &mut Settings) {
        if self.query.is_empty() && self.page != IDLE_PAGE {
            return;
        }
        if self.query.is_empty() {
            self.shape_preview(s, crate::shape::Sizes::from(&*s));
        }
        if s.closed_style == "line" {
            if self.visible(IDLE_PAGE, "Idle information") {
                self.info(
                    "Line mode hides idle information",
                    "Choose Notch or Dynamic Island in Layout to show your selections.",
                );
            }
            return;
        }
        if self.visible(IDLE_PAGE, "Idle information") {
            let mut on = s.idle_info();
            self.toggle(
                "Idle information",
                "Show selected readings when closed. The preview uses sample data.",
                &mut on,
            );
            if on != s.idle_info() {
                s.hide_idle_info = !on;
                if on && !s.idle_info() {
                    s.closed_parts.extend(
                        ["clock", "date", "battery", "weather", "devices"].map(String::from),
                    );
                }
            }
        }
        if self.visible(IDLE_PAGE, "Hide face when collapsed") {
            self.toggle(
                "Hide face when collapsed",
                "Keep the face on open pages and in chat.",
                &mut s.hide_closed_face,
            );
        }

        if self.query.is_empty() && *self.order_open {
            self.order_readings(s);
            return;
        }
        if s.idle_info() && (self.visible(IDLE_PAGE, "Fit selected readings") || self.visible(IDLE_PAGE, "Adjust")) {
            self.adjust_readings(s);
        }
        let cols: usize = if self.area.w < 550. { 2 } else { 4 };
        let width = (self.area.w - 6.) / cols as f32;
        let icons = [
            "\u{E823}", "\u{E787}", "\u{E8BF}", "\u{E706}", "\u{E83F}", "\u{E7F4}", "\u{E767}",
            "\u{E720}", "\u{E950}", "\u{E964}", "\u{E916}", "\u{E708}", "\u{E823}", "\u{E945}",
            "\u{EBAA}", "\u{E702}",
        ];
        let all = self.visible(IDLE_PAGE, "Idle information");
        for (group, title) in [
            "Time & weather",
            "Power & audio",
            "System & focus",
            "Battery & connections",
        ]
        .iter()
        .enumerate()
        {
            self.group(IDLE_PAGE, title);
            let mut n = 0;
            for index in group * 4..group * 4 + 4 {
                let (key, label) = crate::idle::FIELDS[index];
                if !all && !self.visible(IDLE_PAGE, label) {
                    continue;
                }
                let b = rect(
                    self.area.x + (n % cols) as f32 * width,
                    self.y + (n / cols) as f32 * 39.,
                    width - 6.,
                    34.,
                );
                n += 1;
                let selected = s.closed_parts.iter().any(|p| p == key);
                let tone = if selected {
                    Tone::Selected
                } else {
                    Tone::Plain
                };
                let r = pixo_kit::capsule_shell(
                    self.ui,
                    self.th,
                    mix(id("idle.field"), id(key)),
                    b,
                    tone,
                );
                let ink = if selected {
                    self.th.ink
                } else {
                    self.th.ink.fade(0.8)
                };
                self.ui.cv.text(
                    icons[index],
                    rect(b.x + 4., b.y, 24., b.h),
                    &self.th.icon(13.).middle().center().color(ink),
                );
                self.ui.cv.text(
                    &t(label),
                    rect(b.x + 30., b.y, b.w - 51., b.h),
                    &self.th.text(12.).middle().trim().color(ink),
                );
                if selected {
                    self.ui.cv.text(
                        "\u{E73E}",
                        rect(b.right() - 22., b.y, 19., b.h),
                        &self.th.icon(11.).middle().center().color(ink),
                    );
                }
                if r.clicked {
                    s.closed_parts.retain(|p| p != key);
                    s.closed_part_order.retain(|p| p != key);
                    if !selected {
                        s.closed_parts.push(key.into());
                        s.hide_idle_info = false;
                    }
                    self.changed = true;
                }
            }
            self.y += n.div_ceil(cols) as f32 * 39.;
        }
        if all {
            self.info(
                "Battery time estimates time left or time to full when charging.",
                "Missing estimates stay hidden. Extra readings rotate in your chosen order.",
            );
        }
        self.group(IDLE_PAGE, "Size & rotation");
        for (label, value, min, max) in [
            ("Idle icon size (px)", &mut s.idle_icon_size, 14., 22.),
            ("Idle text size (px)", &mut s.idle_text_size, 10., 14.),
            (
                "Rotate every (seconds)",
                &mut s.idle_rotate_seconds,
                3.,
                30.,
            ),
        ] {
            if self.visible(IDLE_PAGE, label) {
                if let Some(v) = self.number(label, *value as f64, min, max, 1.) {
                    *value = v as i32;
                }
            }
        }
        self.group(IDLE_PAGE, "While active");
        for (label, detail, hidden) in [
            (
                "Pin running timer",
                "Keep the countdown visible while other items rotate.",
                &mut s.hide_idle_timer,
            ),
            (
                "Show alongside music",
                "Use the Classic shape during playback to leave room for readings.",
                &mut s.hide_media_info,
            ),
        ] {
            if self.visible(IDLE_PAGE, label) {
                let mut on = !*hidden;
                self.toggle(label, detail, &mut on);
                *hidden = !on;
            }
        }
    }

    fn order_readings(&mut self, s: &mut Settings) {
        self.group(IDLE_PAGE, "Display order");
        let order = super::reorder::selected(s);
        self.info(
            "First to last, from left to right",
            "Use the arrows to move a reading. Unavailable items are skipped.",
        );
        for (i, &(key, label)) in order.iter().enumerate() {
            let b = rect(self.area.x + 6., self.y, self.area.w - 24., 36.);
            self.y += 38.;
            self.ui.cv.text(
                &format!("{:02}", i + 1),
                rect(b.x, b.y, 30., b.h),
                &self
                    .th
                    .number(12.)
                    .middle()
                    .center()
                    .color(self.th.ink.mix(self.th.accent, 0.5)),
            );
            self.ui.cv.text(
                &t(label),
                rect(b.x + 38., b.y, b.w - 124., b.h),
                &self.th.text(13.).middle().trim(),
            );
            for (j, x, glyph, hint) in [
                (i.wrapping_sub(1), 76., "\u{E74A}", "Move up"),
                (i + 1, 36., "\u{E74B}", "Move down"),
            ] {
                if j >= order.len() {
                    continue;
                }
                let btn = rect(b.right() - x, b.y + 2., 32., 32.);
                let r = pixo_kit::circle_button(
                    self.ui,
                    self.th,
                    mix(id(key), id(hint)),
                    btn,
                    glyph,
                    14.,
                );
                self.ui.tip(&r, btn, &t(hint));
                if r.clicked {
                    let mut keys: Vec<_> = order.iter().map(|p| p.0.to_owned()).collect();
                    keys.swap(i, j);
                    s.closed_part_order = keys;
                    self.changed = true;
                }
            }
        }
    }
}
