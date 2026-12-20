use super::*;
use pixo_ui::{pt, rgb, Color};

pub(super) const PRIORITIES: [&str; 3] = ["Normal", "Important", "Urgent"];

pub(super) fn color(tag: &str, th: &pixo_kit::Theme) -> Color {
    let key = tag.to_lowercase();
    let hex = match key.as_str() {
        "" => return th.accent,
        "work" => 0x69CFFF,
        "personal" => 0x72DEC1,
        "ideas" => 0xC5A0FF,
        "study" => 0xFBC778,
        _ => {
            let hash = key
                .bytes()
                .fold(0usize, |h, b| h.wrapping_mul(31).wrapping_add(b as usize));
            [0xFE93AF, 0x8DA8FF, 0x6DDBE7, 0xFFA87E, 0xACDF85, 0xDA9FFE][hash % 6]
        }
    };
    if th.ink.luma() < 0.45 {
        rgb(hex).mix(th.ink, 0.5)
    } else {
        rgb(hex)
    }
}
pub(super) fn priority_color(priority: u8, th: &pixo_kit::Theme) -> Color {
    match priority {
        0 => th.dim,
        1 => rgb(0xFFBF67),
        _ => rgb(0xFF717B),
    }
}

fn parse(text: &str) -> Result<Vec<String>, &'static str> {
    let mut tags = Vec::<String>::new();
    for raw in text.split([',', '،', ';']) {
        let tag = raw.trim().trim_start_matches('#').trim();
        if tag.is_empty() || tags.iter().any(|s| s.to_lowercase() == tag.to_lowercase()) {
            continue;
        }
        if tag.chars().count() > 24 || tag.chars().any(char::is_control) {
            return Err("Use up to 24 characters per tag.");
        }
        if tags.len() == 6 {
            return Err("Choose up to six tags.");
        }
        tags.push(tag.to_owned());
    }
    Ok(tags)
}

pub(super) struct Organizer {
    tags: String,
    priority: u8,
    suggestions: Vec<String>,
}

pub(super) enum Outcome {
    Stay,
    Close,
    Saved,
}

impl Organizer {
    pub fn new(note: &Note, store: &Notes, ui: &mut Ui) -> Self {
        let tags = note.tags().collect::<Vec<_>>().join(", ");
        let mut suggestions = Vec::<String>::new();
        for item in &store.snapshot().notes {
            for tag in item.tags() {
                if suggestions.len() < 2
                    && !notes::TAGS.contains(&tag)
                    && !suggestions.iter().any(|s| s.eq_ignore_ascii_case(tag))
                {
                    suggestions.push(tag.into())
                }
            }
            if suggestions.len() >= 2 {
                break;
            }
        }
        for tag in ["work", "personal", "ideas", "study"] {
            if !suggestions.iter().any(|s| s.eq_ignore_ascii_case(tag)) {
                suggestions.push(tag.into());
            }
        }
        suggestions.truncate(4);
        *ui.edit_state(id("note.tags")) = Default::default();
        ui.edit_state(id("note.tags")).to_end(&tags);
        ui.set_focus(id("note.tags"));
        ui.animate();
        Self {
            tags,
            priority: note.priority.min(2),
            suggestions,
        }
    }
    pub fn draw(
        &mut self,
        ui: &mut Ui,
        cx: &mut Cx,
        r: Rect,
        n: &Arc<Notes>,
        note: &mut Note,
    ) -> Outcome {
        let th = cx.th;
        let at = |x, y, w, h| rect(r.x + x, r.y + y, w, h);
        ui.cv.text(
            &notes::title_of(note),
            at(0., 0., 238., 26.),
            &th.title(14.).middle().trim(),
        );
        if capsule(
            ui,
            th,
            id("note.tags.cancel"),
            at(242., 0., 74., 26.),
            &t("Cancel"),
            Tone::Plain,
        )
        .clicked
        {
            return Outcome::Close;
        }
        let save = capsule(
            ui,
            th,
            id("note.tags.save"),
            at(322., 0., 74., 26.),
            &t("Save"),
            Tone::Accent,
        )
        .clicked;
        let (_, submit) = input(
            ui,
            cx,
            "note.tags",
            at(0., 32., 396., 30.),
            &mut self.tags,
            "Tags separated by commas",
        );
        let parsed = parse(&self.tags);
        if let Ok(mut tags) = parsed {
            for (i, tag) in self.suggestions.iter().enumerate() {
                let b = at(i as f32 * 100., 67., 96., 26.);
                let c = color(tag, th);
                let selected = tags
                    .iter()
                    .position(|s| s.to_lowercase() == tag.to_lowercase());
                let hit = row_button(ui, th, id("note.suggest") + i as u64, b);
                if selected.is_some() || hit.hovered {
                    fill_shape(
                        ui,
                        th,
                        b,
                        6.,
                        c.a(if selected.is_some() { 0.17 } else { 0.08 }),
                    );
                }
                ui.cv.fill_circle(pt(b.x + 10., b.cy()), 3., c);
                let name = match tag.as_str() {
                    "work" => t("Work"),
                    "ideas" => t("Ideas"),
                    "personal" => t("Personal"),
                    "study" => t("Study"),
                    _ => tag.clone(),
                };
                ui.cv.text(
                    &name,
                    rect(b.x + 19., b.y, b.w - 23., b.h),
                    &th.text(11.5).middle().trim().color(c),
                );
                ui.tip(&hit, b, tag);
                if hit.clicked {
                    if let Some(j) = selected {
                        tags.remove(j);
                    } else if tags.len() < 6 {
                        tags.push(tag.clone());
                    } else {
                        continue;
                    }
                    self.tags = tags.join(", ");
                    ui.edit_state(id("note.tags")).to_end(&self.tags);
                    ui.set_focus(id("note.tags"));
                    ui.animate();
                }
            }
            if (save || submit) && cx.current {
                if let Some(updated) = n.organize(&note.id, &tags, self.priority) {
                    *note = updated;
                    return Outcome::Saved;
                }
            }
        } else if let Err(message) = parsed {
            ui.cv.text(
                &t(message),
                at(4., 67., 390., 26.),
                &th.text(12.).color(priority_color(2, th)).middle().trim(),
            );
        }
        ui.cv.text(
            &t("Priority"),
            at(2., 99., 104., 23.),
            &th.text(12.).semibold().middle(),
        );
        ui.cv.text(
            &t("Separate tags with commas"),
            at(105., 99., 288., 23.),
            &th.text_dim(11.).right().middle().trim(),
        );
        for (i, title) in PRIORITIES.iter().enumerate() {
            let b = at(i as f32 * 133., 127., 129., 35.);
            let c = if i == 0 {
                th.ink
            } else {
                priority_color(i as u8, th)
            };
            let hit = row_button(ui, th, id("note.priority") + i as u64, b);
            let active = self.priority == i as u8;
            fill_shape(
                ui,
                th,
                b,
                8.,
                c.a(if active {
                    0.17
                } else if hit.hovered {
                    0.09
                } else {
                    0.035
                }),
            );
            if active {
                ui.cv.text(
                    "\u{E73E}",
                    rect(b.x + 5., b.y, 18., b.h),
                    &th.icon(10.).middle().center().color(c),
                );
            }
            ui.cv.text(
                &t(title),
                rect(b.x + 19., b.y, b.w - 30., b.h),
                &th.text(12.).semibold().middle().center().color(c).trim(),
            );
            if hit.clicked {
                self.priority = i as u8;
                ui.animate();
            }
        }
        Outcome::Stay
    }
}
