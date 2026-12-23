//! Local cost explorer. Use a consistent unit throughout a comparison, even
//! when a provider reports tokens without pricing some of its models.
use super::{compact, empty, provider_color, today, Costs, ModelCost, UsagePage};
use pixo_ai::{
    ledger::{self, Entry, Summary},
    limits::COST_PROVIDERS,
};
use pixo_core::loc::{self, tr};
use pixo_kit::{capsule, circle_button, faded_surface, wheel_selection, Cx, TabStrip, Theme, Tone};
use pixo_ui::{id, mix, pt, rect, stop, Color, Cursor, Paint, Rect, Ui};

impl UsagePage {
    pub(super) fn cost(&mut self, ui: &mut Ui, cx: &Cx, r: Rect) {
        let th = cx.th;
        self.filters(ui, th, rect(r.x, r.y, r.w, 25.));
        let Some(data) = &self.rows else {
            return empty(
                ui,
                cx,
                rect(r.x, r.y + 30., r.w, r.h - 30.),
                if self.rx.is_some() {
                    tr("Reading local usage…")
                } else {
                    tr("Usage unavailable. Refresh to retry.")
                },
            );
        };
        let day = today();
        if self
            .costs
            .as_ref()
            .is_some_and(|c| c.key != (day, self.visible, self.provider))
        {
            self.costs = None;
            self.offset = 0;
        }
        let costs = self
            .costs
            .get_or_insert_with(|| Box::new(Costs::build(data, day, self.visible, self.provider)));
        let tint = self
            .provider
            .map_or_else(|| pixo_kit::tab_tint(th, 0), |i| provider_color(th, i));
        let controls = rect(r.right() - 202., r.y + 34., 202., 30.);
        if let Some(daily) = periods(ui, th, controls, costs, self.daily, tint) {
            self.daily = daily;
            self.chart = false;
            self.offset = 0;
            ui.animate();
            pixo_sound::play("Tap");
        }
        if capsule(
            ui,
            th,
            id("cost-mode"),
            rect(controls.right() - 72., controls.y, 72., controls.h),
            if self.chart {
                tr("Models")
            } else {
                tr("Chart")
            },
            Tone::Plain,
        )
        .clicked
        {
            self.chart = !self.chart;
            self.daily = false;
            self.offset = 0;
            ui.animate();
            pixo_sound::play("Tap");
        }

        let total = if self.daily {
            &costs.days[6]
        } else {
            &costs.week
        };
        let models = &costs.models[self.daily as usize];
        let hero = rect(r.x + 3., r.y + 27., controls.x - r.x - 9., 44.);
        let amount = total.amount();
        let size = if amount.len() > 10 { 17. } else { 22. };
        ui.cv.text(
            &amount,
            rect(hero.x, hero.y, hero.w, 27.),
            &th.number(size).middle().trim(),
        );
        ui.cv.text(
            &loc::fmt("{0} tokens", &[&compact(total.tokens)]),
            rect(hero.x, hero.y + 26., hero.w, 16.),
            &th.text_dim(11.).middle().trim(),
        );
        let resp = ui.interact(id("cost-total"), hero);
        if resp.hovered {
            ui.tip(
                &resp,
                hero,
                &format!("{amount} · {}", loc::fmt("{0} tokens", &[&total.tokens])),
            );
        }
        let body = rect(r.x, r.y + 73., r.w, r.h - 90.);
        if models.is_empty() {
            return empty(
                ui,
                cx,
                body,
                if self.daily {
                    tr("No recorded tokens today. Try 7 days.")
                } else {
                    tr("No local records this week. Web chats don’t report tokens here.")
                },
            );
        }
        // Never compare the known fraction of one model's price with
        // another's full price. The amounts still show the available floors.
        let metric = Metric::for_total(total);
        if self.chart {
            trend(ui, th, body, day, &costs.days, metric, tint);
        } else {
            model_list(ui, th, body, data, models, total, &mut self.offset);
        }
        let note = match (total.missing, self.chart, total.has_price) {
            (true, true, false) => "Prices unavailable · Chart shows tokens per day",
            (true, true, true) => "Some prices unknown · Chart shows tokens per day",
            (true, false, false) => "Prices unavailable · Showing token usage",
            (true, false, true) => "Some prices unknown · Only known costs are included",
            (false, true, _) if metric == Metric::Tokens => "Chart shows tokens per day",
            (false, _, _) => "Local usage · Estimated API cost, excludes subscriptions",
        };
        ui.cv.text(
            tr(note),
            rect(r.x, r.bottom() - 17., r.w, 17.),
            &th.text_dim(10.5).middle().center().trim(),
        );
    }

    fn filters(&mut self, ui: &mut Ui, th: &Theme, r: Rect) {
        let mut keys = [None; COST_PROVIDERS.len() + 1];
        let mut count = 1;
        for (i, showing) in self.visible.iter().enumerate() {
            if *showing {
                keys[count] = Some(i);
                count += 1;
            }
        }
        let keys = &keys[..count];
        let index = keys
            .iter()
            .position(|key| *key == self.provider)
            .unwrap_or(0);
        self.provider = keys[index];
        let mut strip = r;
        if count <= 5 && !self.visible[..2].iter().all(|v| *v) {
            strip.w -= 32.;
            let a = rect(r.right() - 26., r.y, 26., r.h);
            let resp = circle_button(ui, th, id("usage-add"), a, "\u{E710}", 13.);
            ui.tip(
                &resp,
                a,
                tr("Choose providers, including Claude and ChatGPT"),
            );
            if resp.clicked {
                self.choose = true;
                pixo_sound::play("Tap");
                ui.wake_in(0.);
            }
        }
        let w = strip.w / count as f32;
        let key = id("cost-provider");
        let mut pick = wheel_selection(ui, key, strip, count, index);
        let accent = pixo_kit::tab_tint(th, 0).mix(th.ink, 0.25);
        let mut active = accent;
        ui.cv.fill_rect(
            rect(strip.x, strip.bottom() - 1., strip.w, 1.),
            th.ink.a(0.12),
        );
        for (i, &provider) in keys.iter().enumerate() {
            let a = rect(strip.x + i as f32 * w, r.y, w, r.h);
            let resp = ui.interact(mix(key, i as u64), a);
            if resp.hovered {
                ui.cursor(Cursor::Hand);
            }
            if resp.clicked && i != index {
                pick = Some(i);
            }
            let tint = provider.map_or(accent, |n| provider_color(th, n));
            let full = provider.map_or(tr("All"), |n| COST_PROVIDERS[n].1);
            let label = if w < 80. {
                provider.map_or(tr("All"), |n| {
                    ["Claude", "GPT", "Gemini", "Groq", "Router", "Code"][n]
                })
            } else {
                full
            };
            if label != full {
                ui.tip(&resp, a, full);
            }
            let hover = ui.feedback(mix(key, 0x1000 + i as u64), &resp, 0.7);
            let on = index == i;
            if on {
                active = tint;
            }
            faded_surface(ui, a, tint, if on { 0.15 } else { 0.11 * hover }, false);
            let style = if on {
                th.title(11.5)
            } else {
                th.text_dim(11.).color(th.dim.mix(th.ink, hover))
            };
            let label_box = a.inset_xy(2., 0.);
            let dot = provider.is_some() && w > 62.;
            let dx = if dot { 5. } else { 0. };
            if dot {
                let width = ui.cv.measure(label, &style, 200.).w.min(label_box.w - 10.);
                ui.cv
                    .fill_circle(pt(a.cx() - width * 0.5 - 5., a.cy()), 2.7, tint);
            }
            ui.cv.text(
                label,
                rect(label_box.x + 2. * dx, a.y, label_box.w - 2. * dx, a.h),
                &style.middle().center().trim(),
            );
        }
        let line_key = id("cost-provider-line");
        let target = (index as f32 + 0.5) * w;
        if ui.st.reduce_motion {
            ui.spring_snap(line_key, target);
        }
        let center = ui.spring_with(line_key, target, 0.18, 1.);
        let line_w = (w * 0.58).min(56.);
        ui.cv.fill_rrect(
            rect(
                strip.x + center.clamp(line_w * 0.5, strip.w - line_w * 0.5) - line_w * 0.5,
                strip.bottom() - 2.,
                line_w,
                2.,
            ),
            1.,
            active,
        );
        if let Some(i) = pick {
            self.provider = keys[i];
            self.offset = 0;
            pixo_sound::play("Tap");
            ui.animate();
        }
    }
}

fn periods(
    ui: &mut Ui,
    th: &Theme,
    r: Rect,
    costs: &Costs,
    daily: bool,
    tint: Color,
) -> Option<bool> {
    let key = id("cost.periods");
    let track = rect(r.x, r.y, r.w - 78., r.h);
    let selected = usize::from(!daily);
    let strip = TabStrip::new(th, key, track, selected);
    let mut pick = wheel_selection(ui, key, track, 2, selected);
    for (i, (name, total)) in [(tr("Today"), &costs.days[6]), (tr("7 days"), &costs.week)]
        .into_iter()
        .enumerate()
    {
        let a = rect(
            track.x + i as f32 * track.w * 0.5,
            track.y,
            track.w * 0.5,
            track.h,
        );
        let resp = ui.interact(mix(id("cost-period"), i as u64), a);
        if resp.hovered {
            ui.cursor(Cursor::Hand);
            ui.tip(
                &resp,
                a,
                &format!(
                    "{} · {}",
                    total.amount(),
                    loc::fmt("{0} tokens", &[&total.tokens])
                ),
            );
        }
        let hover = ui.feedback(mix(id("cost-period-hover"), i as u64), &resp, 0.7);
        strip.draw(ui, i, a, tint, hover);
        let style = if selected == i {
            th.title(11.5)
        } else {
            th.text_dim(11.5)
        };
        ui.cv
            .text(name, a.inset_xy(3., 0.), &style.middle().center().trim());
        if resp.clicked {
            pick = Some(i);
        }
    }
    pick.map(|i| i == 0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Metric {
    Cost,
    Tokens,
}
impl Metric {
    fn for_total(total: &Summary) -> Self {
        if total.missing || total.usd <= 0. {
            Self::Tokens
        } else {
            Self::Cost
        }
    }
    fn value(self, s: &Summary) -> f64 {
        match self {
            Self::Cost => s.usd,
            Self::Tokens => s.tokens as f64,
        }
    }
    fn share(self, s: &Summary, total: &Summary) -> f32 {
        let value = self.value(total);
        if value > 0. {
            (self.value(s) / value).clamp(0., 1.) as f32
        } else {
            0.
        }
    }
}

fn model_list(
    ui: &mut Ui,
    th: &Theme,
    r: Rect,
    data: &[Entry],
    models: &[ModelCost],
    total: &Summary,
    offset: &mut usize,
) {
    let metric = Metric::for_total(total);
    let header = rect(r.x, r.y, r.w - 7., 16.);
    let cost_x = header.right() - 81.;
    let share_x = cost_x - (r.w * 0.23).clamp(74., 102.);
    let tokens_x = share_x - 66.;
    let style = th.text_dim(10.5).middle().trim();
    ui.cv.text(
        tr("Model"),
        rect(r.x + 3., r.y, tokens_x - r.x - 3., header.h),
        &style,
    );
    ui.cv.text(
        tr("Tokens"),
        rect(tokens_x, r.y, 54., header.h),
        &style.right(),
    );
    ui.cv.text(
        if metric == Metric::Cost {
            tr("Cost share")
        } else {
            tr("Token share")
        },
        rect(share_x, r.y, cost_x - share_x, header.h),
        &style.center(),
    );
    ui.cv.text(
        tr("Est. cost"),
        rect(cost_x, r.y, 81., header.h),
        &style.right(),
    );
    let list = rect(r.x, header.bottom(), r.w, r.h - header.h);
    let count = ((list.h / 20.).floor().max(1.) as usize).min(models.len());
    let max = models.len() - count;
    *offset = (*offset).min(max);
    if let Some(next) = wheel_selection(ui, id("cost.scroll"), r, max + 1, *offset) {
        *offset = next;
    }
    let h = (list.h / count as f32).min(34.);
    for (i, item) in models.iter().skip(*offset).take(count).enumerate() {
        let b = rect(r.x, list.y + h * i as f32, r.w, h);
        let resp = ui.interact(mix(id("cost-model"), item.index as u64), b);
        let Entry {
            provider, model, ..
        } = &data[item.index];
        let s = &item.summary;
        let amount = s.amount();
        let frac = metric.share(s, total);
        let provider_id = COST_PROVIDERS
            .iter()
            .position(|(key, _)| *key == provider.as_str())
            .unwrap_or(0);
        let tint = provider_color(th, provider_id);
        if resp.hovered {
            faded_surface(ui, b, tint, 0.12, false);
            let [input, output, cached, writes] = item.breakdown;
            let tokens = loc::fmt("{0} tokens", &[&s.tokens]);
            let details = loc::fmt(
                "{0} input · {1} output · {2} cached · {3} writes",
                &[&input, &output, &cached, &writes],
            );
            ui.tip(
                &resp,
                b,
                &format!("{provider} · {model} · {amount} · {tokens}\n{details}"),
            );
        }
        ui.cv.fill_circle(pt(b.x + 6., b.cy()), 3., tint);
        ui.cv.text(
            model,
            rect(b.x + 16., b.y, tokens_x - b.x - 16., h),
            &th.title(11.5).middle().trim(),
        );
        ui.cv.text(
            &compact(s.tokens),
            rect(tokens_x, b.y, 54., h),
            &th.text(11.).middle().right().trim(),
        );
        let bar = rect(share_x, b.cy() - 2., cost_x - share_x - 36., 4.);
        ui.cv.fill_rrect(bar, 2., th.ink.a(0.14));
        if frac > 0. {
            ui.cv.fill_rrect(
                Rect {
                    w: bar.w * frac,
                    ..bar
                },
                2.,
                tint,
            );
        }
        let percent = if frac > 0. && frac < 0.01 {
            "<1%".to_owned()
        } else if frac > 0.99 && frac < 1. {
            ">99%".to_owned()
        } else {
            format!("{:.0}%", frac * 100.)
        };
        ui.cv.text(
            &percent,
            rect(cost_x - 34., b.y, 33., h),
            &th.text_dim(10.5).middle().right().trim(),
        );
        ui.cv.text(
            &amount,
            rect(cost_x, b.y, 81., h),
            &th.number(if amount.len() > 10 { 10.5 } else { 12. })
                .middle()
                .right()
                .trim(),
        );
    }
    if max > 0 {
        let unit = list.h / models.len() as f32;
        ui.cv.fill_rrect(
            rect(
                list.right() - 2.,
                list.y + unit * *offset as f32,
                2.,
                unit * count as f32,
            ),
            1.,
            th.dim,
        );
    }
}

fn weekday(day: i32) -> &'static str {
    ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][day.rem_euclid(7) as usize]
}

fn trend(
    ui: &mut Ui,
    th: &Theme,
    r: Rect,
    day: i32,
    days: &[Summary; 7],
    metric: Metric,
    tint: Color,
) {
    let high = days.iter().map(|d| metric.value(d)).fold(0., f64::max);
    let w = r.w / 7.;
    let base = r.bottom() - 19.;
    let range = (r.h - 36.).max(1.);
    let bar_w = (w * 0.5).min(30.);
    ui.cv.fill_rect(rect(r.x, base, r.w, 1.), th.ink.a(0.16));
    ui.cv
        .fill_rect(rect(r.x, base - range * 0.5, r.w, 1.), th.ink.a(0.07));
    for (i, d) in days.iter().enumerate() {
        let b = rect(r.x + i as f32 * w, r.y, w, r.h);
        let date = day - 6 + i as i32;
        let resp = ui.interact(mix(id("cost-day"), i as u64), b);
        let hot = resp.hovered || i == 6;
        if resp.hovered {
            faded_surface(ui, b, tint, 0.12, false);
            ui.tip(
                &resp,
                b,
                &format!(
                    "{} · {} · {}",
                    ledger::day_text(date),
                    d.amount(),
                    loc::fmt("{0} tokens", &[&d.tokens])
                ),
            );
        }
        let value = metric.value(d);
        let h = if high > 0. && value > 0. {
            (range * (value / high) as f32).max(1.)
        } else {
            0.
        };
        if h > 0. {
            let top = if hot {
                tint.mix(th.ink, 0.25)
            } else {
                tint.mix(th.ink, 0.12).a(0.65)
            };
            ui.cv.fill_rrect(
                rect(b.cx() - bar_w * 0.5, base - h, bar_w, h),
                3.5,
                Paint::vertical(&[stop(0., top), stop(1., top.fade(0.38))]),
            );
        }
        if d.has_price || d.missing {
            let label = match metric {
                Metric::Tokens => compact(d.tokens),
                Metric::Cost => d.amount(),
            };
            ui.cv.text(
                &label,
                rect(b.x, base - h - 16., w, 15.),
                &th.number(if label.len() > 7 { 9.5 } else { 10.5 })
                    .middle()
                    .center()
                    .trim(),
            );
        }
        let style = if hot {
            th.title(11.).color(tint.mix(th.ink, 0.55))
        } else {
            th.text_dim(10.5)
        };
        ui.cv.text(
            if i == 6 {
                tr("Today")
            } else {
                tr(weekday(date))
            },
            rect(b.x, base + 1., w, 18.),
            &style.middle().center().trim(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partial_prices_preserve_the_floor_and_compare_tokens() {
        let rows = [(Some(0.0046), 25), (None, 75)].map(|(usd, tokens)| Entry {
            usd,
            tokens,
            ..Default::default()
        });
        let total = ledger::sum(&rows);
        let known = ledger::sum(&rows[..1]);
        let unknown = ledger::sum(&rows[1..]);
        assert_eq!(total.amount(), "≥$0.004");
        assert_eq!(known.amount(), "<$0.01");
        assert_eq!(unknown.amount(), "—");
        let metric = Metric::for_total(&total);
        assert_eq!(metric, Metric::Tokens);
        assert_eq!(metric.share(&known, &total), 0.25);
        assert_eq!(metric.share(&unknown, &total), 0.75);
        assert_eq!(Metric::for_total(&known), Metric::Cost);
        assert_eq!(Metric::Cost.share(&known, &known), 1.);
        assert_eq!(Metric::Tokens.share(&total, &Summary::default()), 0.);
    }
    #[test]
    fn free_models_keep_a_zero_total_and_compare_tokens() {
        let free = ledger::sum(&[Entry {
            tokens: 78,
            usd: Some(0.),
            ..Default::default()
        }]);
        assert_eq!(free.amount(), "$0.00");
        assert_eq!(Metric::for_total(&free), Metric::Tokens);
    }
    #[test]
    fn trend_uses_local_calendar_days_across_the_year_boundary() {
        assert_eq!(weekday(ledger::day_of_text("2026-12-31").unwrap()), "Thu");
        assert_eq!(weekday(ledger::day_of_text("2027-01-01").unwrap()), "Fri");
    }
}
