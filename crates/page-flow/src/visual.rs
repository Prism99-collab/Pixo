//! One persistent navigation rail and a single emphasis color for Flow.
use super::*;
use pixo_ui::Color;

pub(super) fn accent(th: &Theme) -> Color {
    th.accent.mix(th.ink, 0.28)
}

pub(super) fn mark(ui: &mut Ui, r: Rect, g: &str, c: Color, size: f32) {
    ui.cv
        .text(g, r, &TextStyle::icon(size, c).center().middle());
}

pub(super) const RAIL_WIDTH: f32 = 95.;

/// Keep destructive controls distinct from navigation. The action always has
/// a full-sized hit box even when the glyph itself is small.
pub(super) fn tool(ui: &mut Ui, th: &Theme, r: Rect, key: &str, glyph: &str, title: &str) -> bool {
    let color = if !th.quiet && glyph == "\u{E74D}" {
        pixo_ui::rgb(0xff7989).mix(th.ink, 0.15)
    } else {
        accent(th)
    };
    ui.cv.fill_rrect(r, 8., color.a(0.14));
    let hit = pixo_kit::circle_button_in(ui, th, id(key), r, glyph, 14., color);
    ui.tip(&hit, r, pixo_core::loc::tr(title));
    hit.clicked
}

/// Files dragged into a project carry the generic "file" kind. Prefer a
/// recognized extension there, but don't mistake a web page title for a file.
fn file_label(item: &Item) -> Option<(&'static str, u32)> {
    if matches!(item.kind.as_str(), "tab" | "app") {
        return None;
    }
    let tag = std::path::Path::new(item.path.as_deref().unwrap_or(&item.name))
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let is = |extensions: &[&str]| extensions.iter().any(|s| tag.eq_ignore_ascii_case(s));
    Some(match item.kind.as_str() {
        _ if item.kind == "pdf" || is(&["pdf"]) => ("PDF", 0xff7b7b),
        _ if is(&["txt", "log", "rtf"]) => ("TXT", 0x83dce5),
        _ if is(&["md", "mdx"]) => ("MD", 0x83dce5),
        _ if is(&["csv"]) => ("CSV", 0x65ddb2),
        _ if is(&["xls", "xlsx", "ods"]) => ("XLS", 0x65ddb2),
        _ if is(&["ppt", "pptx", "odp"]) => ("PPT", 0xffac72),
        _ if is(&["doc", "docx", "odt"]) => ("DOC", 0x81afff),
        _ if is(&["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp"]) => ("IMG", 0xd79bff),
        _ if is(&["zip", "rar", "7z", "tar", "gz"]) => ("ZIP", 0xffcd65),
        "sheet" => ("XLS", 0x65ddb2),
        "slides" => ("PPT", 0xffac72),
        "doc" => ("DOC", 0x81afff),
        _ => return None,
    })
}

pub(super) fn file_mark(ui: &mut Ui, th: &Theme, r: Rect, item: &Item, hovered: bool) {
    if let Some((label, color)) = file_label(item) {
        let c = if th.quiet {
            th.ink
        } else {
            pixo_ui::rgb(color).mix(th.ink, 0.12)
        };
        let paper = r.place(22., 24., 0.5, 0.5);
        ui.cv
            .fill_rrect(paper, 4., c.a(if hovered { 0.24 } else { 0.13 }));
        for (y, w) in [(4., 13.), (7., 8.)] {
            ui.cv
                .fill_rrect(rect(paper.x + 4., paper.y + y, w, 1.4), 0.7, c.a(0.68));
        }
        ui.cv.text(
            label,
            rect(r.x, paper.y + 10., r.w, 13.),
            &th.text(8.5).semibold().center().middle().color(c),
        );
    } else {
        let glyph = match item.kind.as_str() {
            "code" => "\u{E943}",
            "tab" => "\u{E774}",
            "file" => "\u{E8A5}",
            _ => "\u{ECAA}",
        };
        let c = if hovered || r.h >= 35. {
            accent(th)
        } else {
            th.dim
        };
        mark(ui, r, glyph, c, 15.);
    }
}

#[test]
fn file_tags_use_dropped_extensions_and_ignore_page_titles() {
    let mut item = Item {
        kind: "file".into(),
        name: "SAMPLE.PDF".into(),
        ..Default::default()
    };
    assert_eq!(file_label(&item).unwrap().0, "PDF");
    item.path = Some("brief.txt".into());
    assert_eq!(file_label(&item).unwrap().0, "TXT");
    item.kind = "tab".into();
    assert_eq!(file_label(&item), None);
}

impl FlowPage {
    pub(super) fn rail_view(&mut self, ui: &mut Ui, cx: &mut Cx, x: f32, y: f32) {
        let th = cx.th;
        let tint = accent(th);
        ui.cv
            .fill_rrect(rect(x + 81., y + 2., 1., 182.), 0.5, th.ink.a(0.07));
        for (i, (name, glyph)) in [
            ("Resume", "\u{E9D2}"),
            ("Chats", "\u{E8BD}"),
            ("Projects", "\u{E8B7}"),
            ("Notifications & alerts", "\u{EA8F}"),
        ]
        .into_iter()
        .enumerate()
        {
            let rr = rect(x - 6., y + i as f32 * 48., 86., 43.);
            let key = mix_id(i);
            let hit = ui.interact(key, rr);
            let hot = ui.feedback(pixo_ui::mix(key, 2), &hit, 0.78);
            if hit.hovered {
                ui.cursor(pixo_ui::Cursor::Hand);
            }
            let nested = self.dashboard.live
                || self.dashboard.options
                || self.dashboard.activity
                || self.dashboard.confirming
                || self.filter != 0
                || !self.query.is_empty()
                || self.project.is_some()
                || self.detail.is_some()
                || self.manage.is_some()
                || self.adding.is_some();
            if hit.clicked && (self.tab != i || nested) {
                self.switch(i);
                ui.set_focus(0);
                ui.animate();
                cx.cmds.push(Cmd::WantKeyboard(false));
                cx.cmds.push(Cmd::HoldOpen(false));
            }
            let on = i == self.tab;
            let c = if on { tint } else { th.dim.mix(th.ink, hot) };
            let emphasis = if th.quiet || ui.st.reduce_motion {
                if on {
                    1.
                } else {
                    0.
                }
            } else {
                ui.fade(pixo_ui::mix(key, 3), on, 0.105)
            };
            if on {
                // Selection stays on its destination, even when skipping several tabs.
                let h = 10. + 8. * emphasis;
                ui.cv
                    .fill_rrect(rect(rr.x, rr.cy() - h * 0.5, 2.5, h), 1.25, tint);
                ui.cv
                    .fill_rrect(rr.inset_xy(2., 3.), 8., tint.a(0.11 + 0.06 * emphasis));
                pixo_kit::signal_marks(ui, th, rr.inset_xy(2., 3.), emphasis);
            } else if hot > 0. {
                ui.cv
                    .fill_rrect(rr.inset_xy(2., 3.), 8., th.ink.a(hot * 0.07));
            }
            let icon = rect(rr.x + 2., rr.y + 4., 24., 35.);
            let size = 14. + if ui.st.reduce_motion { 0. } else { 1.6 * hot };
            let unseen = self.unread_heads.len();
            let badge = i == 1 && unseen > 0;
            // Keep all labels on the same baseline and at full width when
            // localized. The count occupies the icon slot when chats are unread.
            let text = rect(rr.x + 27., rr.y, rr.w - 30., rr.h);
            let style = if on {
                th.text(11.5).semibold()
            } else {
                th.text(11.).color(th.dim.mix(th.ink, 0.22 + hot * 0.78))
            };
            let label = pixo_core::loc::tr(name);
            if i == 3 {
                let top = rect(rr.x + 5., rr.y + 6., rr.w - 10., 15.);
                let bottom = rect(rr.x + 27., rr.y + 20., rr.w - 30., 16.);
                let small = th.text(10.5).color(c);
                ui.cv.text(
                    pixo_core::loc::tr("Notifications"),
                    top,
                    &small.clone().center().trim().middle(),
                );
                mark(ui, rect(rr.x + 8., bottom.y, 18., bottom.h), glyph, c, 11.);
                ui.cv.text(
                    pixo_core::loc::tr("& alerts"),
                    bottom,
                    &small.middle().trim(),
                );
                ui.tip(&hit, rr, label);
                continue;
            }
            ui.cv.text(label, text, &style.middle().trim());
            if badge {
                let count = if unseen > 99 {
                    "99+".to_owned()
                } else {
                    unseen.to_string()
                };
                let width = if unseen < 10 {
                    16.
                } else if unseen < 100 {
                    19.
                } else {
                    22.
                };
                let dot = rect(icon.cx() - width * 0.5, rr.cy() - 8., width, 16.);
                ui.cv.fill_rrect(dot, 7., th.accent);
                ui.cv.text(
                    &count,
                    dot,
                    &th.number(10.).center().middle().color(th.on_accent).trim(),
                );
                if hit.hovered {
                    ui.tip(
                        &hit,
                        rr,
                        &format!("{label} · {unseen} {}", t("unread in Flow")),
                    );
                }
            } else {
                mark(ui, icon, glyph, c, size);
                ui.tip(&hit, rr, label);
            }
        }
    }
}
fn mix_id(i: usize) -> pixo_ui::Id {
    id(["flow.nav0", "flow.nav1", "flow.nav2", "flow.nav3"][i])
}
