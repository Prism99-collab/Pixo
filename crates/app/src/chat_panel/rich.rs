//! Bounded, cached Markdown layout for finalized assistant replies.
//! Raw source remains untouched for copying, history and export.
use super::*;
use pixo_docs::{MarkdownBlock as Block, MarkdownKind as Kind};
use pixo_kit::{fill_shape, Theme};

/// Use identical metrics for live and saved paragraphs to avoid rewrapping
/// plain answers when a provider finishes streaming.
pub(super) fn body_style(th: &Theme, width: f32) -> pixo_ui::TextStyle {
    if width >= 380. {
        th.text(14.).line_height(21.)
    } else {
        th.text(13.).line_height(19.)
    }.wrap()
}

#[derive(Default)]
pub(super) struct Replies(Vec<Entry>);

#[derive(Default)]
struct Entry {
    source: String,
    heights: std::collections::HashMap<(usize, usize), f32>,
    width: f32,
    blocks: Vec<Block>,
    /// The chart read from each ```chart block (by block index), once.
    charts: Vec<Option<super::chart::Chart>>,
    sort: Option<(usize, usize, bool)>,
}
impl Replies {
    pub(super) fn reset_measurements(&mut self) {
        for reply in &mut self.0 {
            reply.heights.clear();
        }
    }

    pub(super) fn truncate(&mut self, n: usize) {
        self.0.truncate(n);
    }
    pub(super) fn draw(
        &mut self,
        ui: &mut Ui,
        th: &Theme,
        index: usize,
        text: &str,
        r: Rect,
    ) -> Option<f32> {
        if text.len() > 32_768 || text.lines().count() > 400 {
            return None;
        }
        if self.0.len() <= index {
            self.0.resize_with(index + 1, Entry::default);
        }
        let entry = &mut self.0[index];
        if entry.source != text {
            let mut blocks = pixo_docs::parse_markdown(text);
            for b in &mut blocks {
                if b.kind != Kind::Code && b.text.contains(['*', '`', '[', '_']) {
                    b.text = pixo_docs::inline_text(&b.text);
                }
                if b.kind == Kind::Bullet {
                    b.text = format!("•  {}", b.text);
                }
                if b.kind == Kind::Number {
                    b.text = format!("{}.  {}", b.num, b.text);
                }
            }
            let charts = blocks
                .iter()
                .map(|b| (b.kind == Kind::Code && b.lang == "chart").then(|| super::chart::Chart::parse(&b.text)).flatten())
                .collect();
            *entry = Entry {
                source: text.into(),
                heights: Default::default(),
                width: r.w,
                blocks,
                charts,
                sort: None,
            };
        }
        if entry.width != r.w {
            entry.heights.clear();
            entry.width = r.w;
        }
        if entry.blocks.is_empty() {
            return None;
        }
        let mut y = r.y;
        for (i, b) in entry.blocks.iter_mut().enumerate() {
            let key = pixo_ui::mix(id("chat.block") + index as u64, i as u64);
            if let Some(chart) = &entry.charts[i] {
                y += super::chart::draw(ui, th, chart, rect(r.x, y + 2., r.w, 0.)) + 10.;
                continue;
            }
            if matches!(b.kind, Kind::Rule | Kind::PageBreak) {
                ui.cv.fill_rect(rect(r.x, y + 3., r.w, 1.), th.ink.a(0.14));
                y += 12.;
                continue;
            }
            if b.kind == Kind::Table {
                let cols = b.rows.iter().map(Vec::len).max().unwrap_or(0);
                if cols == 0 {
                    continue;
                }
                let wide = cols > 5;
                let width = if wide { r.w } else { r.w / cols as f32 };
                let mut sort = None;
                for (j, row) in b.rows.iter().enumerate() {
                    let font = if j == 0 {
                        th.text(11.5).semibold()
                    } else {
                        th.text(11.5)
                    }
                    .wrap();
                    let h = *entry.heights.entry((i, j)).or_insert_with(|| {
                        row.iter().map(|s| ui.cv.measure(s, &font, width - 14.).h.ceil() + 9.)
                            .fold(24., f32::max)
                    });
                    for (k, cell) in row.iter().enumerate() {
                        let area =
                            rect(r.x + if wide { 0. } else { k as f32 * width }, y, width, h);
                        if ui.visible(area) {
                            ui.cv.fill_rect(
                                area,
                                if j == 0 {
                                    th.accent.a(0.16)
                                } else {
                                    th.ink.a(if j % 2 == 1 { 0.042 } else { 0.08 })
                                },
                            );
                            ui.cv.text(cell, area.inset_xy(6., 4.), &font);
                            if j == 0 && !wide {
                                let hit = row_button(ui, th, pixo_ui::mix(key, k as u64), area);
                                ui.tip(&hit, area, &t("Sort by this column"));
                                if hit.clicked {
                                    sort = Some(k);
                                }
                            }
                        }
                        if wide {
                            y += h;
                        }
                    }
                    if !wide {
                        y += h;
                    }
                }
                if let Some(col) = sort {
                    let desc = entry.sort == Some((i, col, false));
                    entry.sort = Some((i, col, desc));
                    sort_rows(&mut b.rows, col, desc);
                    entry.heights.retain(|&(block, _), _| block != i);
                    ui.animate();
                }
                y += 8.;
                continue;
            }
            let code = b.kind == Kind::Code;
            let quote = b.kind == Kind::Quote;
            // the tool loop's "▸ step" lines: quieter than the answer
            let steps = b.kind == Kind::Paragraph && b.text.starts_with('▸');
            let pad = if code || quote { 10. } else { 0. };
            let mut font = match b.kind {
                Kind::Heading => th.text(if b.level <= 2 { 16. } else { 14. }).semibold().line_height(22.),
                Kind::Code => th.text(11.5),
                Kind::Quote => th.text_dim(12.5),
                _ if steps => th.text_dim(11.).line_height(16.),
                _ => body_style(th, r.w),
            }
            .wrap();
            if code {
                font.font = pixo_ui::Font::MONO;
            }
            let text_h = *entry.heights.entry((i, 0)).or_insert_with(|| ui.cv.measure(&b.text, &font, r.w - 2. * pad).h.ceil() + 2.);
            let header = if code { 27. } else { 0. };
            let area = rect(r.x, y, r.w, text_h + header + pad);
            if ui.visible(area) {
                if code {
                    fill_shape(ui, th, area, 7., th.ink.a(0.07));
                    let button = rect(area.right() - 62., y + 2., 60., 22.);
                    let hit = row_button(ui, th, key, button);
                    ui.cv.text(
                        &t("Code"),
                        rect(r.x + 10., y + 2., 60., 22.),
                        &th.text_dim(10.).middle(),
                    );
                    ui.cv
                        .text(&t("Copy"), button, &th.text(11.).center().middle());
                    if hit.clicked {
                        pixo_sound::play(if pixo_ui::win::set_clipboard_text(&b.text) {
                            "Copy"
                        } else {
                            "Oops"
                        });
                    }
                }
                if quote {
                    ui.cv.fill_rect(rect(r.x, y, 2., text_h), th.accent);
                }
                ui.cv.text(
                    &b.text,
                    rect(r.x + pad, y + header, r.w - 2. * pad, text_h),
                    &font,
                );
            }
            let gap = match b.kind {
                Kind::Bullet | Kind::Number => 2.,
                Kind::Heading => 4.,
                _ => 7.,
            };
            y += area.h + gap;
        }
        Some(y - r.y)
    }
}

fn sort_rows(rows: &mut [Vec<String>], col: usize, desc: bool) {
    if rows.len() < 3 {
        return;
    }
    let number = |s: &str| {
        s.trim()
            .trim_end_matches('%')
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
    };
    let numeric = rows[1..]
        .iter()
        .all(|r| r.get(col).and_then(|v| number(v)).is_some());
    rows[1..].sort_by(|a, b| {
        let (a, b) = (
            a.get(col).map_or("", String::as_str),
            b.get(col).map_or("", String::as_str),
        );
        let order = if numeric {
            number(a)
                .unwrap_or_default()
                .total_cmp(&number(b).unwrap_or_default())
        } else {
            a.cmp(b)
        };
        if desc {
            order.reverse()
        } else {
            order
        }
    });
}

#[test]
fn sort_preserves_table_header_and_values() {
    let mut rows = vec![vec!["Share".into()], vec!["10%".into()], vec!["2%".into()]];
    sort_rows(&mut rows, 0, false);
    assert_eq!(rows[0][0], "Share");
    assert_eq!(rows[1][0], "2%");
    sort_rows(&mut rows, 0, true);
    assert_eq!(rows[1][0], "10%");
}
