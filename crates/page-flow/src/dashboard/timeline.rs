//! Tracked seconds by hour of session end. Older logs can contain sessions
//! that crossed an hour, so do not infer exact start/stop times from totals.
use super::*;

impl Dashboard {
    pub(super) fn draw_day<'a>(
        &mut self,
        ui: &mut Ui,
        th: &Theme,
        r: Rect,
        today: LocalTime,
        log: &'a Log,
    ) -> Option<&'a Item> {
        let at = |x, y, w, h| rect(r.x + x, r.y + y, w, h);
        let index = self.day.unwrap_or(6);
        if button(ui, th, at(0., 0., 59., 26.), "Back", Tone::Plain)
            || ui.take_key(27, false, false)
        {
            self.timeline = false;
            ui.animate();
            return None;
        }
        let labels: Vec<_> = (0..7).map(|i| day_name(today, i)).collect();
        if let Some(i) = pixo_kit::tab_segment(
            ui,
            th,
            id("flow.timeline.day"),
            at(64., 0., r.w - 64., 26.),
            &labels.iter().map(String::as_str).collect::<Vec<_>>(),
            index,
        ) {
            self.day = Some(i);
            self.hour = None;
        }
        let day = &self.week.days[self.day.unwrap_or(6)];
        let ink = visual::accent(th);
        ui.cv.text(
            &duration(day.total),
            at(0., 31., 112., 28.),
            &th.number(20.).middle().trim().color(ink),
        );
        let peak = day.hours.iter().copied().max().unwrap_or(0);
        if peak == 0 {
            ui.cv.text(
                &t("No tracked activity this day"),
                at(0., 75., r.w, 39.),
                &th.text_dim(12.).middle().center(),
            );
            return None;
        }
        let graph = at(0., 62., r.w, 61.);
        let hit = ui.interact(id("flow.timeline.hour"), graph);
        if hit.hovered || hit.held {
            ui.cursor(pixo_ui::Cursor::SizeWE);
        }
        let width = r.w / 24.;
        let pointed = ((ui.mouse().x - graph.x) / width).clamp(0., 23.) as usize;
        if hit.held || hit.clicked {
            self.hour = Some(pointed);
        }
        if hit.right_clicked {
            self.hour = None;
        }
        let best = day.hours.iter().position(|&v| v == peak).unwrap();
        let hour = if hit.hovered || hit.held {
            pointed
        } else {
            self.hour.unwrap_or(best)
        };
        let title = if best == hour {
            t("Busiest")
        } else {
            t("Tracked")
        };
        ui.cv.text(
            &format!("{title}   {hour:02}:00   ·   {}", duration(day.hours[hour])),
            at(112., 31., r.w - 112., 28.),
            &th.text(11.5).middle().right().trim(),
        );
        for (i, &secs) in day.hours.iter().enumerate() {
            let height = (secs as f32 / peak as f32 * 57.).max(2.);
            let x = graph.x + i as f32 * width;
            let c = if i == hour {
                ink
            } else if secs > 0 {
                ink.mix(th.ink, 0.25).a(0.52)
            } else {
                th.ink.a(0.15)
            };
            ui.cv.fill_rrect(
                rect(x + 1.5, graph.bottom() - height, width - 3., height),
                3.,
                c,
            );
            if i % 6 == 0 || i == 23 {
                ui.cv.text(
                    &format!("{i:02}"),
                    rect(
                        (x - 4.).clamp(r.x, r.right() - 21.),
                        graph.bottom() + 1.,
                        21.,
                        15.,
                    ),
                    &th.text_dim(10.).middle().center(),
                );
            }
        }
        let focused = hit.hovered || hit.held || self.hour.is_some();
        let leader = if focused {
            day.leaders[hour]
        } else {
            day.rows.first().copied()
        };
        if let Some((index, secs)) = leader {
            if let Some(item) = log.items.get(index) {
                let area = at(0., 141., r.w, 24.);
                let row = pixo_kit::row_button(ui, th,
                    pixo_ui::mix(id("flow.timeline.open"), id(&item.key)), area);
                ui.tip(&row, area, &item.name);
                if row.clicked { return Some(item); }
                let pct = (secs as f64
                    / (if focused { day.hours[hour] } else { day.total }).max(1) as f64
                    * 100.)
                    .round();
                ui.cv.text(
                    &item.name,
                    at(0., 141., r.w - 123., 24.),
                    &th.text(12.).semibold().middle().trim(),
                );
                ui.cv.text(
                    &format!("{}  ·  {pct}%", duration(secs)),
                    at(r.w - 122., 141., 122., 24.),
                    &th.number(12.).right().middle().color(ink),
                );
            }
        }
        ui.cv.text(
            &format!(
                "{} {}   ·   {}",
                day.rows.len(),
                t("items"),
                t(if focused {
                    "Top item this hour"
                } else {
                    "Grouped by session end time"
                })
            ),
            at(0., 166., r.w, 21.),
            &th.text_dim(10.5).middle().trim(),
        );
        None
    }
}

#[test]
fn day_buckets_reconcile_and_clear_with_the_log() {
    let mut page = FlowPage::sample();
    let mut week = Week::default();
    week.update(&page.log, local_now());
    assert!(week.days[6].total > 0);
    for d in &week.days {
        assert_eq!(d.hours.iter().sum::<u32>(), d.total);
        for (&total, leader) in d.hours.iter().zip(d.leaders) {
            assert_eq!(leader.is_some(), total > 0);
        }
    }
    page.log.recent_from = iso_utc(now_unix() + 5);
    page.log.revision += 1;
    week.update(&page.log, local_now());
    assert_eq!(week.days[6].hours, [0; 24]);
}
