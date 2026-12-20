use super::*;
use pixo_page_weather::SalatPage;
use pixo_ui::{pt, Cursor};

impl Form<'_, '_, '_> {
    pub(super) fn salat_clocks(&mut self, s: &mut Settings) {
        let clocks = SalatPage::CLOCKS;
        if !self.visible(CLOCKS_PAGE, "Salat clock")
            && !clocks
                .iter()
                .any(|(_, label)| self.visible(CLOCKS_PAGE, label))
        {
            return;
        }
        self.group(CLOCKS_PAGE, "Salat clock");
        let selected = clocks
            .iter()
            .position(|(name, _)| *name == s.salat_clock)
            .unwrap_or(0);
        let now = pixo_core::time::local_now();
        let seconds = (now.hour * 3600 + now.minute * 60 + now.second) as f64
            + if self.ui.st.reduce_motion {
                0.
            } else {
                now.millis as f64 / 1000.
            };
        let width = (self.area.w - 22.) / 2.;
        let height = 180.;
        let scale = ((width - 20.) / 178.).clamp(0.55, 1.24);
        let mut visible = false;
        for (i, (name, title)) in clocks.into_iter().enumerate() {
            let b = rect(
                self.area.x + (i % 2) as f32 * (width + 12.),
                self.y + (i / 2) as f32 * (height + 10.),
                width,
                height,
            );
            if !self.ui.visible(b) {
                continue;
            }
            visible = true;
            let key = mix(id("prefs.salat.clock"), i as u64);
            let resp = self.ui.interact(key, b);
            if resp.hovered {
                self.ui.cursor(Cursor::Hand);
            }
            if resp.clicked && name != s.salat_clock {
                s.salat_clock = name.into();
                self.changed = true;
            }
            let hover = self.ui.fade(mix(key, 1), resp.hovered, 0.15);
            let active = i == selected;
            let center = pt(b.cx(), b.y + 73.);
            let accent = if self.th.label == self.th.ink {
                self.th.accent
            } else {
                self.th.label
            };
            let color = if active { accent } else { self.th.ink };
            self.ui.cv.fill_oval(
                b,
                Paint::glow(color.a(if active { 0.15 } else { 0.03 + 0.05 * hover })),
            );
            self.ui.push_zoom(scale * (1. + 0.035 * hover), center);
            SalatPage::draw_clock(self.ui, center, seconds, self.th.ink, accent, name);
            self.ui.pop();
            self.ui.cv.text(
                &t(title),
                rect(b.x + 24., b.bottom() - 39., b.w - 48., 28.),
                &self.th.text(14.).semibold().center().middle().trim(),
            );
            if active {
                self.ui
                    .cv
                    .fill_rrect(rect(b.cx() - 16., b.bottom() - 8., 32., 2.5), 1.25, accent);
                self.ui.cv.text(
                    "\u{E73E}",
                    rect(b.right() - 26., b.bottom() - 39., 20., 28.),
                    &TextStyle::icon(13., accent).center().middle(),
                );
            }
        }
        self.y += 2. * (height + 10.);
        if visible {
            self.ui.wake_in(if self.ui.st.reduce_motion {
                1.
            } else {
                1. / 60.
            });
        }
    }
}
