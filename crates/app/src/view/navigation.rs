//! Small, read-only previews for the footer. Hovering must never start a
//! service, open another page or reveal a filename or a message.
use super::*;
use std::borrow::Cow;

pub(super) struct Hint<'a> {
    glyph: &'static str,
    detail: Option<Cow<'a, str>>,
    palette: bool,
}

impl View {
    pub(super) fn navigation_hint(&self, key: pixo_ui::Id, body: Rect) -> Option<Hint<'_>> {
        if self.mode != Mode::Expanded || body.w < 230. || body.h < 86. {
            return None;
        }
        if key == id("bar.all") {
            return Some(Hint {
                glyph: "\u{E712}",
                detail: Some(self.order.len().to_string().into()),
                palette: false,
            });
        }
        let page = *self.bar.iter().find(|&&p| mix(id("bar"), p as u64) == key)?;
        let hotkey = self.settings.page_hotkeys.get(&page)
            .filter(|v| !v.is_empty()).map(|v| Cow::Borrowed(v.as_str()));
        let detail = hotkey.or_else(|| match page {
            pages::HOME => self.live.battery.map(|(v, _)| format!("{:.0}%", v.clamp(0., 1.) * 100.).into()),
            pages::HARDWARE => self.live.cpu.filter(|c| c.is_finite())
                .map(|v| format!("CPU {:.0}%", v.clamp(0., 100.)).into()),
            pages::TOOLS => self.pages[page].running_seconds()
                .map(|s| format!("{:02}:{:02}", s / 60, s % 60).into()),
            pages::WEATHER => self.pages[page].outside_temperature()
                .map(|(v, f)| format!("{v}°{}", if f { 'F' } else { 'C' }).into()),
            pages::MUSIC => self.live.song.as_ref()
                .map(|song| pixo_core::loc::tr(if song.playing { "Playing" } else { "Paused" }).into()),
            _ => None,
        });
        Some(Hint { glyph: pages::GLYPHS[page], palette: page == pages::COLORS && detail.is_none(), detail })
    }
}

const ICON: f32 = 21.;
const SWATCHES: f32 = 42.;

impl Hint<'_> {
    pub(super) fn width(&self, ui: &Ui, th: &Theme) -> f32 {
        ICON + if let Some(detail) = &self.detail {
            ui.cv.measure(detail, &th.number(11.), 108.).w.ceil().min(108.) + 21.
        } else if self.palette { SWATCHES } else { 0. }
    }

    pub(super) fn draw(&self, ui: &mut Ui, th: &Theme, r: Rect, extra: f32) -> Rect {
        let inner = r.inset_xy(10., 0.);
        let tint = th.accent.mix(th.ink, 0.44);
        ui.cv.text(self.glyph, rect(inner.x, inner.y, 14., inner.h), &TextStyle::icon(13., tint));
        if let Some(detail) = &self.detail {
            let w = extra - ICON - 9.;
            let chip = rect(inner.right() - w, inner.cy() - 9.5, w, 19.);
            ui.cv.fill_rrect(chip, 4., th.ink.a(0.09));
            ui.cv.text(detail, chip.inset_xy(5., 0.), &th.number(11.).center().middle().trim());
        } else if self.palette {
            for (i, color) in [th.accent, th.rim, th.clock].into_iter().enumerate() {
                ui.cv.fill_circle(pt(inner.right() - 29. + i as f32 * 12., inner.cy()), 4.5, color);
            }
        }
        rect(inner.x + ICON, inner.y, inner.w - extra, inner.h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn footer_hints_show_only_available_readings_and_prefer_the_configured_shortcut() {
        let mut view = View::new(Settings::default());
        view.set_mode(Mode::Expanded);
        view.bar = vec![pages::HOME, pages::HARDWARE, pages::COLORS];
        let body = rect(0., 0., 440., 272.);
        let key = mix(id("bar"), pages::HARDWARE as u64);
        assert!(view.navigation_hint(key, body).unwrap().detail.is_none());
        view.live.cpu = Some(36.7);
        assert_eq!(view.navigation_hint(key, body).unwrap().detail.as_deref(), Some("CPU 37%"));
        view.settings.page_hotkeys.insert(pages::HARDWARE, "Ctrl + Alt + H".into());
        assert_eq!(view.navigation_hint(key, body).unwrap().detail.as_deref(), Some("Ctrl + Alt + H"));
        assert!(view.navigation_hint(mix(id("bar"), pages::COLORS as u64), body).unwrap().palette);
        assert!(view.navigation_hint(id("unrelated"), body).is_none());
        assert!(view.navigation_hint(key, rect(0., 0., 72., 38.)).is_none());
    }
}
