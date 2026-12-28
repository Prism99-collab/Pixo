use super::*;
use pixo_ui::mix;
pub(super) struct Choices {
    language: &'static str,
    items: Vec<(String, String)>,
}

impl ConverterPage {
    // Invalidated when the sheet, query, exchange rates or UI language changes.
    // Keep allocation and case folding out of every animation frame.
    fn update_choices(&mut self, sheet: Sheet) {
        let language = pixo_core::loc::language();
        if self.choices.as_ref().is_some_and(|c| c.language == language) { return; }
        let q = self.query.trim().to_lowercase();
        let mut items = self.options(sheet);
        let pair = self.state.pair();
        items.retain(|(k, v)| {
            (sheet != Sheet::Results || (k != pair[0] && k != pair[1]))
                && (q.is_empty() || k.to_lowercase().contains(&q) || v.to_lowercase().contains(&q))
        });
        self.choices = Some(Choices { language, items });
    }

    fn options(&self, sheet: Sheet) -> Vec<(String, String)> {
        if sheet == Sheet::Category {
            return cv::CATEGORIES
                .iter()
                .map(|cat| (cat.key.into(), t(cat.key)))
                .collect();
        }
        if self.state.money() {
            let map = &self.rates.per_eur;
            return state::FIRST
                .iter()
                .copied()
                .filter(|k| map.is_empty() || map.contains_key(*k))
                .chain(
                    map.keys()
                        .map(String::as_str)
                        .filter(|k| !state::FIRST.contains(k)),
                )
                .map(|key| (key.into(), key.into()))
                .collect();
        }
        cv::find(&self.state.cat)
            .unwrap_or(&cv::CATEGORIES[0])
            .units
            .iter()
            .map(|unit| (unit.key.into(), t(unit.name)))
            .collect()
    }
    pub(super) fn draw_sheet(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect, sheet: Sheet) {
        let th = cx.th;
        let back = rect(r.x, r.y, 65., 27.);
        if capsule(ui, th, id("cv.back"), back, &t("Back"), Tone::Plain).clicked {
            self.open(ui, cx, None);
            return;
        }
        let hint = t(match sheet {
            Sheet::Category => "Category",
            Sheet::Side(0) => "From",
            Sheet::Side(_) => "To",
            Sheet::Results => "Other results",
        });
        let input = rect(back.right() + 9., r.y, 211., 27.);
        let edit = pixo_kit::field(ui, th, id("cv.search"), input, &mut self.query, &hint);
        if edit.gained_focus {
            self.keyboard(ui, cx, true);
        }
        if edit.changed {
            self.offset = 0;
            self.choices = None;
        }
        self.update_choices(sheet);
        let Some(choices) = &self.choices else { return };
        let items = &choices.items;
        let pair = self.state.pair();
        let pages = items.len().div_ceil(10).max(1);
        let wheel = pixo_kit::wheel_step(ui, id("cv.sheet.rows"), r);
        if wheel != 0. {
            self.offset = self
                .offset
                .saturating_add_signed(if wheel > 0. { -1 } else { 1 });
        }
        for (i, icon) in ["\u{E76B}", "\u{E76C}"].into_iter().enumerate() {
            let a = rect(r.right() - 104. + i as f32 * 77., r.y, 27., 27.);
            if circle_button(ui, th, mix(id("cv.turn"), i as u64), a, icon, 10.).clicked {
                self.offset = self
                    .offset
                    .saturating_add_signed(if i == 0 { -1 } else { 1 });
            }
        }
        self.offset = self.offset.min(pages - 1);
        ui.cv.text(
            &format!("{} / {}", self.offset + 1, pages),
            rect(r.right() - 78., r.y, 52., 27.),
            &th.text_dim(11.).middle().center(),
        );
        if items.is_empty() {
            ui.cv
                .text(&t("No results"), r, &th.text_dim(12.).middle().center());
        }
        let mut picked = None;
        for (i, (key, label)) in items.iter().skip(self.offset * 10).take(10).enumerate() {
            let a = rect(
                r.x + (i % 2) as f32 * (r.w + 8.) * 0.5,
                r.y + 34. + (i / 2) as f32 * 34.,
                (r.w - 8.) * 0.5,
                30.,
            );
            let on = match sheet {
                Sheet::Category => key == &self.state.cat,
                Sheet::Side(n) => key == pair[n],
                Sheet::Results => key == pair[1],
            };
            let desc = if sheet == Sheet::Results {
                self.amount(key)
            } else if sheet == Sheet::Category || self.state.money() {
                String::new()
            } else {
                self.state.symbol(key)
            };
            let text = if desc.is_empty() {
                label.clone()
            } else {
                format!("{label}  ·  {desc}")
            };
            let resp = capsule(
                ui,
                th,
                mix(id("cv.choice"), id(key)),
                a,
                &text,
                if on { Tone::Selected } else { Tone::Plain },
            );
            ui.tip(&resp, a, &text);
            if resp.clicked || (i == 0 && edit.submitted) {
                picked = Some(key.clone());
            }
        }
        if let Some(key) = picked {
            match sheet {
                Sheet::Category => self.state.cat = key,
                Sheet::Side(i) => self.state.pick(i, &key),
                Sheet::Results => self.state.pick(1, &key),
            }
            self.changed(ui);
            self.open(ui, cx, None);
            pixo_sound::play("Pick");
        }
    }
}
