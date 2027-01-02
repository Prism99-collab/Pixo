use super::*;
use pixo_kit::Theme;
use pixo_search::launcher::Kind;
use pixo_ui::{rgb, Color};
use preview::Format;
use std::path::Path;

type Row = (String, String, Action);

fn extension(action: &Action, launcher: bool) -> String {
    match action {
        Action::Open(e) if e.kind == Kind::File => {
            Path::new(if launcher && e.detail.as_deref() == Some("Recent") {
                &e.name
            } else {
                &e.target
            })
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
        }
        _ => String::new(),
    }
}

pub(super) fn accent(th: &Theme, ext: &str) -> Color {
    let color = match ext {
        "py" | "js" | "ts" | "zip" | "7z" => 0xffd775,
        "pdf" | "pptx" | "rs" => 0xff9381,
        "xlsx" | "csv" | "json" => 0x74dca9,
        _ => match preview::format(ext) {
            Format::Picture => 0xd1a5ff,
            Format::Code => 0x85caff,
            Format::Text => 0x93deda,
            Format::Document => 0x98aaff,
            _ => return th.dim,
        },
    };
    th.c(rgb(color))
}

fn supported(a: &Action) -> bool {
    matches!(a,Action::Open(e) if actions::supported(e))
}
fn previewable(a: &Action) -> bool {
    matches!(
        a,
        Action::Open(_) | Action::Clip(_) | Action::Window(..) | Action::Note(_)
    )
}

impl SearchPage {
    pub(super) fn results(
        &mut self,
        ui: &mut Ui,
        th: &Theme,
        body: Rect,
        rows: &[Row],
        pick: &mut Option<usize>,
        options: &mut Option<usize>,
    ) {
        let split = rows.iter().any(|r| previewable(&r.2));
        let width = if split { body.w - 156. } else { body.w };
        let (footer, content) = if self.launcher {
            (
                rect(body.x, body.bottom() + 10., body.w - 57., 17.),
                rect(body.x, body.y, body.w, body.h - 6.),
            )
        } else {
            (
                rect(body.x, body.bottom() - 17., body.w, 17.),
                rect(body.x, body.y, body.w, body.h - 21.),
            )
        };
        let row = &rows[self.selected];
        if !previewable(&row.2) {
            self.wide_preview = false;
        }
        if self.launcher && self.wide_preview {
            self.preview_card(ui, th, content, row, rows.len(), pick, options);
            keyboard(ui, th, footer, &row.2);
            return;
        }
        let mut y = content.y;
        let heading = content.h >= 145.;
        if heading {
            let label = if self.first == 0 && self.selected == 0 && !self.query.is_empty() {
                t("Top hit")
            } else {
                t("Results")
            };
            ui.cv.text(
                &label,
                rect(body.x + 6., y, width - 77., 15.),
                &if self.launcher {
                    th.text(11.5).semibold().middle().trim()
                } else {
                    th.text_dim(10.).semibold().middle().trim()
                },
            );
            ui.cv.text(
                &format!("{} / {}", self.selected + 1, rows.len()),
                rect(body.x + width - 69., y, 58., 15.),
                &th.text_dim(10.).tabular().middle().right().trim(),
            );
            y += if self.launcher { 19. } else { 16. };
        }
        let stride = ((content.bottom() - y) / 4.).min(36.);
        {
            let row = self.selected.saturating_sub(self.first) as f32;
            let key = if self.launcher {
                "launcher.selection"
            } else {
                "search.selection"
            };
            let high = ui
                .tween(id(key), row, 0.11, pixo_ui::Ease::OutCubic)
                .clamp(0., rows.len().saturating_sub(self.first + 1).min(3) as f32);
            let band = rect(body.x, y + high * stride, width - 4., stride - 1.);
            let tint = shelf::tint(th);
            let paint = pixo_ui::Paint::horizontal(&[
                pixo_ui::stop(0., tint.a(0.22)),
                pixo_ui::stop(1., tint.a(0.09)),
            ]);
            ui.cv
                .fill_rrect(band, if self.launcher { 9. } else { 7. }, paint);
            ui.cv
                .fill_rrect(rect(band.x, band.cy() - 6., 2., 12.), 1., tint);
        }
        for (i, (label, kind, action)) in rows.iter().enumerate().skip(self.first).take(4) {
            let b = rect(body.x, y, width - 4., stride - 1.);
            y += stride;
            let selected = i == self.selected;
            let mut hit = b;
            let mut right = b.right() - 6.;
            if supported(action) {
                hit.w -= 25.;
                let arrow = rect(hit.right(), b.y, 25., b.h);
                let button = row_button(ui, th, id("search.more") + i as u64, arrow);
                let chip = Rect::centered(arrow.center(), 19., 17.);
                let hover = ui.contains_mouse(b);
                if hover || selected {
                    let amount = ui.fade(id("search.more.hover") + i as u64, hover, 0.12);
                    let ink = th.ink.mix(th.accent, amount);
                    pixo_kit::stroke_shape(ui, th, chip, 5., ink.a(0.26), 1.);
                    ui.cv.text(
                        if hover || self.launcher {
                            "\u{E712}"
                        } else {
                            "\u{E751}"
                        },
                        chip,
                        &th.icon(10.).color(ink).middle().center(),
                    );
                }
                ui.tip(&button, arrow, &t("Actions  →"));
                if button.clicked || button.right_clicked {
                    *options = Some(i);
                }
                right = hit.right() - 3.;
            }
            let response = row_button(ui, th, id("search.row") + i as u64, hit);
            if response.clicked {
                *pick = Some(i);
            }
            if response.right_clicked {
                *options = Some(i);
            }
            if let Action::Open(e) = action {
                ui.tip(&response, hit, &e.target);
            }
            let ext = extension(action, self.launcher);
            if !ext.is_empty() {
                let tag = ext.chars().take(6).collect::<String>().to_uppercase();
                let ink = accent(th, &ext);
                let font = th.text(9.).semibold().color(ink).center().middle();
                let w = (ui.cv.measure(&tag, &font, 100.).w.ceil() + 9.).clamp(20., 54.);
                let chip = rect(right - w, b.cy() - 7., w, 14.);
                fill_shape(ui, th, chip, 4., ink.a(0.14));
                ui.cv.text(&tag, chip, &font.trim());
                right = chip.x - 6.;
            } else if !matches!(action,Action::Open(e) if e.kind==Kind::App) {
                let w = if split { 51. } else { 95. };
                ui.cv.text(
                    kind,
                    rect(right - w, b.y, w, b.h),
                    &th.text_dim(9.5).middle().right().trim(),
                );
                right -= w + 5.;
            }
            self.draw_icon(ui, th, action, rect(b.x + 6., b.cy() - 9., 18., 18.));
            let mut title = rect(b.x + 31., b.y, right - b.x - 31., b.h);
            if self.launcher
                || rows
                    .iter()
                    .enumerate()
                    .skip(self.first)
                    .take(4)
                    .any(|(j, (other, _, _))| i != j && label.eq_ignore_ascii_case(other))
            {
                if let Action::Open(e) = action {
                    if matches!(e.kind, Kind::File | Kind::Folder)
                        && Path::new(&e.target).is_absolute()
                    {
                        // Distinguish same-named files without opening the actions menu.
                        let parent = if e.detail.as_deref() == Some("Recent") {
                            t("Recent")
                        } else {
                            actions::compact(&actions::parent(&e.target), (title.w / 5.4) as usize)
                        };
                        ui.cv.text(
                            &parent,
                            rect(title.x, b.cy() + 1., title.w, 12.),
                            &th.text_dim(9.5).middle().trim(),
                        );
                        title.y = b.cy() - 13.;
                        title.h = 14.;
                    }
                }
            }
            let font = th.text(12.).middle().trim();
            ui.cv
                .text(label, title, &if selected { font.semibold() } else { font });
        }
        if rows.len() > 4 {
            let h = content.h * 4. / rows.len() as f32;
            let track = rect(
                content.x + width - 2.,
                content.y + (content.h - h) * self.first as f32 / (rows.len() - 4) as f32,
                1.5,
                h,
            );
            ui.cv.fill_rrect(track, 0.75, th.dim.a(0.55));
        }
        if split {
            let pane = rect(content.right() - 148., content.y, 148., content.h);
            self.preview_card(ui, th, pane, row, rows.len(), pick, options);
        }
        keyboard(ui, th, footer, &row.2);
    }

    fn preview_card(
        &mut self,
        ui: &mut Ui,
        th: &Theme,
        pane: Rect,
        row: &Row,
        total: usize,
        pick: &mut Option<usize>,
        options: &mut Option<usize>,
    ) {
        if self.launcher {
            let k = ui.fade(id("launcher.wide"), self.wide_preview, 0.16);
            let amount = if self.wide_preview { 1. - k } else { k };
            ui.push_zoom(1. - 0.045 * amount, pane.center());
        }
        self.pane(ui, th, pane, row, total);
        if self.launcher {
            ui.pop();
        }
        let hit = row_button(ui, th, id("search.preview"), pane);
        if hit.clicked {
            *pick = Some(self.selected);
        }
        if hit.right_clicked && supported(&row.2) {
            *options = Some(self.selected);
        }
        if let Action::Open(e) = &row.2 {
            ui.tip(&hit, pane, &e.target);
        }
        if self.launcher && previewable(&row.2) {
            let b = rect(pane.right() - 29., pane.y + 3., 26., 26.);
            let (glyph, tip) = if self.wide_preview {
                ("\u{E73F}", "Back to results")
            } else {
                ("\u{E740}", "Expand preview")
            };
            if !self.wide_preview && self.preview.has_content() {
                ui.cv.fill_rrect(b.inset(2.), 7., th.sheet.a(0.94));
            }
            let zoom = pixo_kit::circle_button(ui, th, id("launcher.zoom"), b, glyph, 12.);
            if zoom.hovered {
                ui.tip(&zoom, b, &format!("{}  ·  Ctrl+P", t(tip)));
            }
            if zoom.clicked {
                self.wide_preview = !self.wide_preview;
                ui.set_focus(id("search.query"));
                ui.animate();
            }
        }
    }

    fn pane(&mut self, ui: &mut Ui, th: &Theme, r: Rect, (name, kind, action): &Row, total: usize) {
        let ext = extension(action, self.launcher);
        let tint = accent(th, &ext).mix(shelf::tint(th), 0.28);
        ui.cv.fill_rrect(
            r,
            10.,
            pixo_ui::Paint::vertical(&[
                pixo_ui::stop(0., tint.a(if self.launcher { 0.21 } else { 0.14 })),
                pixo_ui::stop(1., th.ink.a(0.045)),
            ]),
        );
        ui.cv.stroke_rrect(r.inset(0.5), 10., tint.a(0.18), 1.);
        let format = preview::format(&ext);
        let mut label = match format {
            Format::Code => t("Code"),
            Format::Picture => t("Image"),
            Format::Text => t("Text"),
            _ if !ext.is_empty() => format!("{} {}", ext.to_uppercase(), t("file")),
            _ => kind.clone(),
        };
        let mut facts = String::new();
        let mut folder = String::new();
        let mut path = "";
        if let Action::Open(e) = action {
            if e.kind == Kind::File {
                path = &e.target;
            }
            if self.launcher && e.detail.as_deref() == Some("Recent") {
                // A shell link's parent and size describe the link, not the original.
                path = "";
                folder = t("Recent");
            } else {
                if Path::new(&e.target).is_absolute() {
                    folder = actions::compact(&actions::parent(&e.target), 24);
                }
                if let Some(info) = self.facts.get(&e.target) {
                    facts = info.replace('\n', "  ·  ");
                } else if let Some(detail) = &e.detail {
                    facts = detail.clone();
                }
            }
        }
        if self.launcher && !facts.is_empty() && folder.rsplit('\\').next() == Some(facts.as_str())
        {
            folder.clear();
        }
        if label == facts {
            facts.clear();
        }
        let small = r.h < 130.;
        let h = if small { 12. } else { 14. };
        let bottom = if small { 4. } else { 7. };
        let wide = self.launcher && self.wide_preview;
        let card = if wide {
            rect(r.x + 220., r.y, r.w - 232., r.h)
        } else {
            r.inset_xy(8., 0.)
        };
        let mut y = if wide {
            r.cy() + 32.
        } else {
            r.bottom() - bottom
        };
        for line in [&folder, &facts] {
            if !line.is_empty() {
                y -= h;
                ui.cv.text(
                    line,
                    rect(card.x, y, card.w, h),
                    &th.text_dim(if small { 9. } else { 10. }).middle().trim(),
                );
            }
        }
        let title = th
            .text(if wide { 14. } else { 12. })
            .semibold()
            .middle()
            .trim();
        let (title, height) = if wide {
            let wrapped = title.wrap().max_lines(2).line_height(17.);
            (
                wrapped,
                ui.cv
                    .measure(name, &wrapped, card.w)
                    .h
                    .ceil()
                    .clamp(19., 34.),
            )
        } else {
            (title, 17.)
        };
        y -= height;
        ui.cv.text(name, rect(card.x, y, card.w, height), &title);
        y -= h;
        if th.is_neon() {
            label.make_ascii_uppercase();
        }
        ui.cv.text(
            &label,
            rect(card.x, y, card.w, h),
            &th.text(9.5)
                .semibold()
                .middle()
                .color(accent(th, &ext))
                .trim(),
        );
        let media = if wide {
            rect(r.x + 8., r.y + 8., 198., r.h - 16.)
        } else if self.launcher {
            rect(card.x, r.y + 7., card.w, y - r.y - 14.)
        } else {
            rect(card.x, r.y + 6., card.w, y - r.y - 10.)
        };
        self.preview.update(
            ui,
            path,
            if path.is_empty() {
                Format::Other
            } else {
                format
            },
            if self.paused { None } else { self.wake.as_ref() },
        );
        if self.launcher {
            let key = id("launcher.preview.in");
            let item = match action {
                Action::Open(e) => id(&e.target),
                _ => id(name),
            };
            if self.last_preview != Some(item) {
                self.last_preview = Some(item);
                ui.tween_restart(key, 0.);
            }
            let f = ui.tween(key, 1., 0.15, pixo_ui::Ease::OutCubic);
            ui.cv.fill_rect(media, pixo_ui::Paint::glow(tint.a(0.17)));
            if wide {
                ui.cv
                    .fill_rect(rect(card.x - 8., r.y + 12., 1., r.h - 24.), tint.a(0.19));
                ui.cv.text(
                    &format!("{} / {}   ↑ ↓", self.selected + 1, total),
                    rect(card.x, r.y + 6., card.w - 22., 20.),
                    &th.text_dim(10.5).tabular().middle(),
                );
            } else {
                ui.cv
                    .fill_rect(rect(card.x, y - 3., card.w, 1.), tint.a(0.19));
            }
            ui.push_offset(0., (1. - f) * 4.);
        }
        if matches!(action, Action::Clip(_) | Action::Note(_)) {
            preview::snippet(ui, th, media, name);
        } else if !self.preview.draw(ui, th, media) {
            let size = (media.h - 8.).clamp(20., if wide { 71. } else { 52. });
            self.draw_icon(ui, th, action, Rect::centered(media.center(), size, size));
        }
        if self.launcher {
            ui.pop();
        }
    }
}

fn keyboard(ui: &mut Ui, th: &Theme, b: Rect, a: &Action) {
    let mut x = b.x + 2.;
    let can_folder =
        matches!(a,Action::Open(e) if actions::supported(e) && Path::new(&e.target).is_absolute());
    for (key, desc, show) in [
        ("↵", "Open", true),
        ("Ctrl ↵", "Folder", can_folder),
        ("→", "More", supported(a)),
        ("Tab", "Complete", true),
        ("↑ ↓", "Select", !can_folder),
    ] {
        if !show {
            continue;
        }
        let font = th.text(9.5).semibold().middle().center();
        let w = (ui.cv.measure(key, &font, 100.).w.ceil() + 10.).max(18.);
        let chip = rect(x, b.y, w, 16.);
        if x + w > b.right() {
            break;
        }
        fill_shape(ui, th, chip, 4., th.ink.a(0.095));
        ui.cv.text(key, chip, &font);
        let label = t(desc);
        let text = th.text_dim(10.).middle();
        let n = ui
            .cv
            .measure(&label, &text, 100.)
            .w
            .ceil()
            .min(60.)
            .min((b.right() - chip.right() - 6.).max(0.));
        ui.cv.text(
            &label,
            rect(chip.right() + 5., b.y, n + 1., 16.),
            &text.trim(),
        );
        x = chip.right() + n + 18.;
    }
}
