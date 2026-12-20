//! Keep the list lightweight. Build summaries only on a revision, search or filter
//! change, and retain a bounded body excerpt for the selected note only.
use super::*;
use organize::{color, priority_color, PRIORITIES};
use pixo_kit::MenuItem;
use pixo_ui::Point;

const FILTERS: [&str; 6] = [
    "All",
    "Pinned",
    "Important +",
    "Urgent",
    "Checklists",
    "Untagged",
];
const PITCH: f32 = 43.;

struct Row {
    key: String,
    title: String,
    tags: String,
    first: String,
    date: String,
    updated: i64,
    priority: u8,
    pinned: bool,
    checks: (usize, usize),
}

#[derive(Default)]
pub(super) struct Library {
    revision: Option<u64>,
    query: String,
    category: usize,
    tag: Option<String>,
    menu_tags: Vec<String>,
    rows: Vec<Row>,
    preview: Option<(String, String)>,
    mouse: Option<Point>,
    pub selected: usize,
    pub organize: bool,
}

fn summary(n: &Note) -> Row {
    let dt = pixo_core::time::local_from_unix(n.updated);
    let date = format!("{:02}/{:02}", dt.day, dt.month);
    Row {
        key: n.id.clone(),
        title: notes::title_of(n).chars().take(160).collect(),
        tags: n
            .tags()
            .map(|s| format!("#{s}"))
            .collect::<Vec<_>>()
            .join("  "),
        first: n.tag.clone(),
        date,
        updated: n.updated,
        priority: n.priority.min(2),
        pinned: n.pinned,
        checks: notes::checks(&n.body),
    }
}

impl Library {
    pub fn reveal(&mut self, id: &str, store: &Notes, query: &str, ui: &mut Ui) {
        self.refresh(store, query);
        if let Some(i) = self.rows.iter().position(|r| r.key == id) {
            self.selected = i;
            self.follow(ui);
        }
    }

    fn refresh(&mut self, store: &Notes, query: &str) {
        let rev = store.revision();
        if self.revision == Some(rev) && self.query == query {
            return;
        }
        let folded = query.to_lowercase();
        let words: Vec<_> = folded.split_whitespace().collect();
        self.rows = store.project(|n| {
            if let Some(tag) = &self.tag {
                if !n.tags().any(|s| s.to_lowercase() == *tag) {
                    return None;
                }
            }
            let include = match self.category {
                1 => n.pinned,
                2 => n.priority >= 1,
                3 => n.priority >= 2,
                4 => notes::checks(&n.body).1 > 0,
                5 => n.tags().next().is_none(),
                _ => true,
            };
            (include && n.matches_words(&words)).then(|| summary(n))
        });
        self.rows
            .sort_by_key(|r| std::cmp::Reverse((r.pinned, r.priority, r.updated)));
        self.query = query.into();
        self.revision = Some(rev);
        self.preview = None;
        self.selected = self.selected.min(self.rows.len().saturating_sub(1));
    }

    fn follow(&self, ui: &mut Ui) {
        let sc = ui.st.scroll(id("note.list"));
        sc.content = self.rows.len() as f32 * PITCH;
        sc.viewport = 130.;
        let top = self.selected as f32 * PITCH;
        sc.go(sc.target.min(top).max(top + PITCH - sc.viewport));
    }

    pub fn filter(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect, store: &Notes) -> bool {
        let owner = id("note.filter");
        let label = self
            .tag
            .as_ref()
            .map(|s| format!("#{s}"))
            .unwrap_or_else(|| t(FILTERS[self.category]));
        let caption = if label.chars().count() > 10 {
            format!("{}…", label.chars().take(9).collect::<String>())
        } else {
            label.clone()
        };
        let hit = capsule(
            ui,
            cx.th,
            owner,
            r,
            &format!("{caption}  ▾"),
            if self.category == 0 && self.tag.is_none() {
                Tone::Plain
            } else {
                Tone::Selected
            },
        );
        ui.tip(&hit, r, &label);
        if hit.clicked {
            let mut tags = std::collections::BTreeSet::new();
            store.project::<()>(|n| {
                tags.extend(n.tags().map(str::to_lowercase));
                None
            });
            self.menu_tags = tags.into_iter().collect();
            let mut items: Vec<_> = FILTERS
                .iter()
                .enumerate()
                .map(|(i, s)| {
                    MenuItem::new(&t(s)).checked(i == self.category && self.tag.is_none())
                })
                .collect();
            for (i, tag) in self.menu_tags.iter().enumerate() {
                let item =
                    MenuItem::new(&format!("#{tag}")).checked(self.tag.as_ref() == Some(tag));
                items.push(if i == 0 { item.divider() } else { item });
            }
            cx.menu.open(ui, owner, r, items);
        }
        if let Some(cat) = cx.menu.picked(owner) {
            self.category = if cat < FILTERS.len() { cat } else { 0 };
            self.tag = cat
                .checked_sub(FILTERS.len())
                .and_then(|i| self.menu_tags.get(i))
                .cloned();
            self.revision = None;
            ui.set_focus(id("note.find"));
            return true;
        }
        false
    }

    pub fn draw(
        &mut self,
        ui: &mut Ui,
        cx: &mut Cx,
        r: Rect,
        n: &Arc<Notes>,
        query: &str,
        submit: bool,
    ) -> Option<String> {
        self.refresh(n, query);
        let th = cx.th;
        let list = rect(r.x, r.y, 197., r.h);
        let panel = rect(r.x + 205., r.y, r.w - 205., r.h);
        if self.rows.is_empty() {
            let empty = query.trim().is_empty() && self.category == 0;
            ui.cv.text(
                &t(if empty {
                    "Create your first note"
                } else {
                    "No matching notes"
                }),
                rect(r.x, r.y + 31., r.w, 29.),
                &th.title(14.).center().middle(),
            );
            ui.cv.text(
                &t(if empty {
                    "Use Ctrl+N to start writing"
                } else {
                    "Try another filter or search by #tag"
                }),
                rect(r.x, r.y + 60., r.w, 25.),
                &th.text_dim(12.).middle().center(),
            );
            return None;
        }
        let cursor = ui.input.mouse;
        let moved = self
            .mouse
            .replace(cursor)
            .is_some_and(|p| p.x != cursor.x || p.y != cursor.y);
        if cx.current && ui.has_focus(id("note.find")) {
            let up = ui.take_key(38, false, false);
            let down = ui.take_key(40, false, false);
            if up || down {
                self.selected = self
                    .selected
                    .saturating_add_signed(if up { -1 } else { 1 })
                    .min(self.rows.len() - 1);
                self.follow(ui);
            }
        }
        let mut open = submit;
        let key = id("note.list");
        ui.scroll_begin(key, list);
        let start = (ui.st.scroll(key).y / PITCH).max(0.) as usize;
        for (i, row) in self.rows.iter().enumerate().skip(start).take(5) {
            let b = rect(list.x, list.y + i as f32 * PITCH, list.w - 6., PITCH - 2.);
            let hit = row_button(ui, th, id("note.row") + i as u64, b);
            if hit.clicked || (hit.hovered && moved && cx.current && !cx.menu.is_open()) {
                if self.selected != i {
                    ui.animate();
                }
                self.selected = i;
                open |= hit.clicked;
            }
            let c = color(&row.first, th);
            if i == self.selected {
                fill_shape(ui, th, b, 8., c.a(0.105));
                ui.cv
                    .fill_rrect(rect(b.x + 1., b.y + 8., 2.5, 25.), 1.25, c);
            }
            let glyph = if row.pinned {
                "\u{E718}"
            } else if row.checks.1 > 0 {
                "\u{E73A}"
            } else {
                "\u{E70B}"
            };
            ui.cv.text(
                glyph,
                rect(b.x + 6., b.y + 1., 22., b.h),
                &th.icon(12.5).center().middle().color(c),
            );
            ui.cv.text(
                &row.title,
                rect(b.x + 31., b.y + 1., b.w - 54., 20.),
                &th.text(12.).semibold().middle().trim(),
            );
            if row.priority > 0 {
                ui.cv.text(
                    if row.priority == 2 { "!!" } else { "!" },
                    rect(b.right() - 22., b.y + 1., 20., 20.),
                    &th.title(12.)
                        .center()
                        .middle()
                        .color(priority_color(row.priority, th)),
                );
            }
            let text = if row.tags.is_empty() {
                if row.checks.1 > 0 {
                    format!("{}/{} {}", row.checks.0, row.checks.1, t("done"))
                } else {
                    t("Untagged")
                }
            } else {
                row.tags.clone()
            };
            ui.cv.text(
                &text,
                rect(b.x + 31., b.y + 20., b.w - 78., 17.),
                &th.text(10.5)
                    .color(if row.tags.is_empty() { th.dim } else { c })
                    .middle()
                    .trim(),
            );
            ui.cv.text(
                &row.date,
                rect(b.right() - 43., b.y + 20., 36., 17.),
                &th.text_dim(10.).tabular().right().middle(),
            );
        }
        ui.scroll_end(
            key,
            list,
            self.rows.len() as f32 * PITCH,
            &Paint::from(th.dim),
        );
        let row = &self.rows[self.selected];
        if open {
            return Some(row.key.clone());
        }
        let scroll = id("note.peek");
        if self.preview.as_ref().is_none_or(|(k, _)| k != &row.key) {
            let note = n.get(&row.key)?;
            let mut text = note.body.trim();
            if let Some((first, rest)) = text.split_once('\n') {
                let first = first.trim().strip_prefix("Title: ").unwrap_or(first.trim());
                if first.eq_ignore_ascii_case(&row.title) && !rest.trim().is_empty() {
                    text = rest.trim()
                }
            }
            let mut excerpt: String = text.chars().take(1800).collect();
            if excerpt.len() < text.len() {
                excerpt.push('…')
            }
            if excerpt.is_empty() {
                excerpt = t("Empty note")
            }
            self.preview = Some((row.key.clone(), excerpt));
            ui.st.scroll(scroll).jump(0.);
        }
        let c = color(&row.first, th);
        fill_shape(ui, th, panel, 10., th.ink.a(0.047));
        let pad = panel.inset(10.);
        let pc = priority_color(row.priority, th);
        ui.cv.text(
            &t(PRIORITIES[row.priority as usize]),
            rect(pad.x, pad.y - 5., pad.w - 56., 18.),
            &th.text(10.5).semibold().color(pc).middle().trim(),
        );
        let count = if row.checks.1 > 0 {
            format!("✓ {}/{}", row.checks.0, row.checks.1)
        } else {
            format!("{} / {}", self.selected + 1, self.rows.len())
        };
        ui.cv.text(
            &count,
            rect(pad.right() - 58., pad.y - 5., 58., 18.),
            &th.text_dim(10.5).right().middle().tabular(),
        );
        let view = rect(pad.x, pad.y + 16., pad.w, 70.);
        ui.scroll_begin(scroll, view);
        let title = th.title(13.).wrap();
        let w = view.w - 6.;
        let h = ui.cv.measure(&row.title, &title, w).h;
        ui.cv.text(&row.title, rect(view.x, view.y, w, h), &title);
        let style = th.text(11.5).wrap().color(th.ink.a(0.82));
        let text = &self.preview.as_ref()?.1;
        let height = ui.cv.measure(text, &style, w).h;
        ui.cv
            .text(text, rect(view.x, view.y + h + 4., w, height), &style);
        ui.scroll_end(scroll, view, h + height + 6., &Paint::from(c));
        let bottom = rect(pad.x, panel.bottom() - 30., pad.w, 26.);
        if row.checks.1 > 0 {
            let ratio = row.checks.0 as f32 / row.checks.1 as f32;
            ui.cv
                .fill_rrect(rect(pad.x, bottom.y - 3., pad.w, 2.), 1., th.ink.a(0.12));
            if ratio > 0. {
                ui.cv
                    .fill_rrect(rect(pad.x, bottom.y - 3., pad.w * ratio, 2.), 1., c);
            }
        }
        let pin = rect(bottom.x, bottom.y, 27., 26.);
        let hit = pixo_kit::circle_button(
            ui,
            th,
            id("note.peek.pin"),
            pin,
            if row.pinned { "\u{E77A}" } else { "\u{E718}" },
            12.,
        );
        ui.tip(&hit, pin, &t(if row.pinned { "Unpin" } else { "Pin" }));
        if hit.clicked || (cx.current && ui.take_key(80, true, false)) {
            let key = row.key.clone();
            n.toggle_pin(&key);
            self.reveal(&key, n, query, ui);
            ui.animate();
            return None;
        }
        let edit = rect(bottom.right() - 60., bottom.y, 60., 26.);
        let hit = row_button(ui, th, id("note.peek.edit"), edit);
        ui.cv.text(
            &t("Edit"),
            edit,
            &th.text(12.)
                .semibold()
                .right()
                .middle()
                .color(if hit.hovered { th.ink } else { c }),
        );
        if hit.clicked {
            return Some(row.key.clone());
        }
        let tag = rect(bottom.x + 30., bottom.y, 80., 26.);
        let pick = row_button(ui, th, id("note.peek.tags"), tag);
        ui.cv.text(
            "\u{E8EC}",
            rect(tag.x, tag.y, 18., tag.h),
            &th.icon(12.).middle().center().color(c),
        );
        ui.cv.text(
            &t("Tags"),
            rect(tag.x + 21., tag.y, 57., tag.h),
            &th.text(11.5)
                .middle()
                .trim()
                .color(if pick.hovered { th.ink } else { th.label }),
        );
        ui.tip(&pick, tag, &t("Tags & priority"));
        if pick.clicked {
            self.organize = true;
            return Some(row.key.clone());
        }
        None
    }
}
