//! Keep visual progress tied to actual command boundaries. An in-flight step
//! pulses without claiming a percentage or confirming an external handoff.
use super::*;
use pixo_kit::Theme;
use pixo_page_clipboard::icons::Cache;

pub(super) struct Card {
    pub glyph: &'static str,
    pub name: String,
    pub path: Option<String>,
    pub index: usize,
    pub count: usize,
}
impl Card {
    pub fn new(glyph: &'static str, name: &str) -> Self {
        Self {
            glyph,
            name: name.to_owned(),
            path: None,
            index: 0,
            count: 1,
        }
    }
    pub fn message(app: &str, to: &str) -> Self {
        Self::new(
            "\u{E8BD}",
            &format!("{}  ·  {to}", pixo_ai::dialogue::display(app)),
        )
    }
    pub fn draw(
        &self,
        ui: &mut Ui,
        th: &Theme,
        b: Rect,
        icons: &mut Cache,
        wake: Option<&Wake>,
        busy: bool,
    ) {
        let y = b.y + ((b.h - 80.) * 0.5).max(0.);
        let frame = rect(b.x, y, b.w, b.h.min(80.));
        ui.cv.fill_rrect(frame, 12., th.ink.a(0.055));
        icon(ui, th, frame, icons, wake, self.path.as_deref(), self.glyph);
        let label = if busy {
            t("Working…")
        } else {
            t("Requested on this PC")
        };
        let title = if self.count > 1 {
            format!("{label}   ·   {} / {}", self.index + 1, self.count)
        } else {
            label
        };
        ui.cv.text(
            &title,
            rect(b.x + 45., y + 6., b.w - 56., 18.),
            &th.text(11.).semibold().middle().color(th.accent).trim(),
        );
        ui.cv.text(
            &self.name,
            rect(b.x + 45., y + 26., b.w - 56., 23.),
            &th.title(14.).middle().trim(),
        );
        meter(
            ui,
            th,
            rect(b.x + 12., frame.bottom() - 13., b.w - 24., 3.),
            self.index,
            self.count,
            busy,
        );
    }
}
pub(super) fn icon(
    ui: &mut Ui,
    th: &Theme,
    b: Rect,
    icons: &mut Cache,
    wake: Option<&Wake>,
    path: Option<&str>,
    glyph: &str,
) {
    let r = rect(b.x + 10., b.y + 9., 24., 24.);
    if let (Some(path), Some(wake)) = (path, wake) {
        if icons.draw(ui, wake, path, r, 0.) {
            return;
        }
    }
    ui.cv
        .text(glyph, r, &th.icon(18.).middle().center().color(th.accent));
}
pub(super) fn meter(ui: &mut Ui, th: &Theme, b: Rect, index: usize, count: usize, busy: bool) {
    let count = count.max(1);
    let w = (b.w + 4.) / count as f32 - 4.;
    let moving = busy && !ui.st.reduce_motion && !th.quiet;
    let pulse = if moving {
        ui.wake_in(1. / 30.);
        0.74 + 0.23 * ((ui.st.time * 5.) as f32).sin()
    } else {
        1.
    };
    for i in 0..count {
        let tint = if i == index {
            th.accent.a(pulse)
        } else if i < index {
            th.accent.a(0.56)
        } else {
            th.ink.a(0.13)
        };
        ui.cv
            .fill_rrect(rect(b.x + i as f32 * (w + 4.), b.y, w, b.h), b.h / 2., tint);
    }
}
