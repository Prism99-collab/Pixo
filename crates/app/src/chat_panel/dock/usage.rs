//! Chat's usage drawer. Counters use the provider day, prices the local ledger.
use super::*;
use pixo_ai::{
    gemini::{self, TierUsage},
    groq,
    keys::{Connection, Provider},
    ledger, spending, usage,
};
use pixo_ui::Stroke;
use std::sync::mpsc::{self, Receiver};

#[derive(Default)]
pub(super) struct Dashboard {
    snapshot: Option<Snapshot>,
    loading: Option<Receiver<Snapshot>>,
    refresh_at: f64,
    weekly: bool,
    opened: Option<f64>,
}

struct Snapshot {
    tiers: Vec<TierUsage>,
    sent: i32,
    tokens: i64,
    rpm: usize,
    tpm: i64,
    hour: [usize; 60],
    week: [usize; 7],
    totals: spending::Totals,
    day: i32,
    reset: i64,
    groq_status: Connection,
    google_status: Connection,
}

fn week_counts(rows: &[ledger::Entry], day: i32) -> [usize; 7] {
    let mut counts = [0usize; 7];
    for r in rows {
        let age = day.saturating_sub(r.day);
        if (0..7).contains(&age) {
            counts[6 - age as usize] =
                counts[6 - age as usize].saturating_add(r.tokens.max(0) as usize);
        }
    }
    counts
}

impl Snapshot {
    fn load() -> Self {
        let now = pixo_core::time::local_now();
        let day = ledger::day_of_text(&format!("{}-{:02}-{:02}", now.year, now.month, now.day))
            .expect("valid local date");
        let rows = ledger::api_rows();
        let google_status = Provider::Gemini.status();
        let groq_status = Provider::Groq.status();
        let mut tiers = Vec::new();
        if matches!(google_status, Connection::Saved | Connection::Verified) {
            tiers.extend(gemini::usage_cached());
        }
        if matches!(groq_status, Connection::Saved | Connection::Verified) {
            tiers.extend(groq::usage_cached());
        }
        Self {
            tiers,
            sent: usage::sent_today(),
            tokens: usage::tokens_today(),
            rpm: usage::requests_last_minute(),
            tpm: usage::tokens_last_minute(),
            hour: usage::requests_by_minute(),
            week: week_counts(&rows, day),
            totals: spending::calculate(&rows, day),
            day,
            reset: gemini::reset_at(),
            groq_status,
            google_status,
        }
    }
}

fn compact(n: i64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1e6)
    } else if n >= 10_000 {
        format!("{:.1}k", n as f64 / 1e3)
    } else {
        n.to_string()
    }
}

impl Dashboard {
    pub(super) fn reopen(&mut self) {
        self.snapshot = None;
        self.opened = None;
        self.refresh_at = 0.;
        self.loading = None;
    }

    fn update(&mut self, ui: &mut Ui) {
        if let Some(rx) = &self.loading {
            match rx.try_recv() {
                Ok(data) => {
                    self.snapshot = Some(data);
                    self.loading = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => self.loading = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.loading.is_none() && ui.st.time >= self.refresh_at {
            self.refresh_at = ui.st.time + 5.;
            let (tx, rx) = mpsc::channel();
            if std::thread::Builder::new()
                .name("usage snapshot".into())
                .spawn(move || {
                    let _ = tx.send(Snapshot::load());
                })
                .is_ok()
            {
                self.loading = Some(rx);
            }
        }
        ui.wake_in(if self.loading.is_some() {
            0.05
        } else {
            (self.refresh_at - ui.st.time).max(0.05)
        });
    }

    pub(super) fn draw(&mut self, ui: &mut Ui, th: &Theme, b: Rect) -> bool {
        self.update(ui);
        let Some(d) = &self.snapshot else {
            ui.cv.text(
                &t(if self.loading.is_some() {
                    "Reading AI usage…"
                } else {
                    "Couldn't read usage. Retrying…"
                }),
                b,
                &th.text_dim(12.).middle().center(),
            );
            return false;
        };
        let age = ui.st.time - *self.opened.get_or_insert(ui.st.time);
        let reveal = if ui.st.reduce_motion {
            1.
        } else {
            1. - (1. - (age as f32 / 0.32).clamp(0., 1.)).powi(3)
        };
        if age < 0.32 && !ui.st.reduce_motion {
            ui.animate();
        }
        let k = id("chat.usage.scroll");
        ui.scroll_begin(k, b);
        let w = b.w - 9.;
        let mut y = b.y;
        let x = b.x;
        let row = |y, h| rect(x, y, w, h);
        let mut connect = false;
        let limited = || d.tiers.iter().filter(|v| !v.paid && v.limit > 0);
        let cap: i64 = limited().map(|v| v.limit as i64).sum();
        let left: i64 = limited().map(|v| v.left() as i64).sum();
        let estimate = limited().any(|v| !v.exact);
        let center = pt(x + 27., y + 28.);
        let share = if cap > 0 {
            (left as f32 / cap as f32).clamp(0., 1.)
        } else {
            0.
        };
        let tone = if cap > 0 && share < 0.1 {
            rgb(0xFFA75C)
        } else {
            th.accent
        };
        ui.cv
            .stroke_circle(center, 22., th.ink.a(0.12), &Stroke::round(4.));
        if share * reveal > 0. {
            ui.cv.arc(
                center,
                22.,
                -90.,
                359.99 * share * reveal,
                tone,
                &Stroke::round(4.),
            );
        }
        let pct = if cap > 0 {
            format!("{:.0}%", 100. * share)
        } else if d.tiers.iter().any(|v| v.paid) {
            "∞".into()
        } else {
            "—".into()
        };
        ui.cv.text(
            &pct,
            rect(x, y, 54., 56.),
            &th.number(11.).middle().center(),
        );
        let info = |dy, h| rect(x + 61., y + dy, w - 61., h);
        let title = if cap > 0 {
            format!(
                "{}{} requests left",
                if estimate { "≈ " } else { "" },
                compact(left)
            )
        } else if d.tiers.is_empty() {
            "AI usage".into()
        } else {
            "Billed by use".into()
        };
        ui.cv
            .text(&title, info(0., 21.), &th.title(14.).middle().trim());
        ui.cv.text(
            &format!("{} requests  ·  {} tokens today", d.sent, compact(d.tokens)),
            info(21., 17.),
            &th.text(11.).middle().trim(),
        );
        let mins = ((d.reset - pixo_core::time::now_unix()).max(0) + 59) / 60;
        let note = match (
            d.tiers.iter().any(|v| v.tier != "groq"),
            d.tiers.iter().any(|v| v.tier == "groq"),
        ) {
            (false, true) => "Groq refills throughout the day".into(),
            (true, q) => format!(
                "Gemini resets in {}h {}m{}",
                mins / 60,
                mins % 60,
                if q {
                    "  ·  Groq refills gradually"
                } else {
                    ""
                }
            ),
            _ => "No daily quota available".into(),
        };
        ui.cv
            .text(&note, info(38., 16.), &th.text_dim(10.).middle().trim());
        let hit = ui.interact(id("chat.quota.detail"), row(y, 54.));
        ui.tip(&hit,row(y,54.),&format!("Gemini and Groq · Pacific day\n{} requests · {} tokens\n{} of {} limited requests left\n≈ indicates estimated quota",d.sent,d.tokens,left,cap));
        y += 60.;
        chart(ui, th, row(y, 62.), d, &mut self.weekly);
        y += 66.;
        for tier in &d.tiers {
            draw_tier(ui, th, row(y, 34.), tier, reveal);
            y += 36.;
        }
        for (name, status) in [("Gemini", d.google_status), ("Groq", d.groq_status)] {
            let why = match status {
                Connection::Missing => "Connect",
                Connection::Rejected | Connection::WrongType => "Replace rejected key for",
                Connection::Saved | Connection::Verified => continue,
                _ => "Check key for",
            };
            let r = row(y, 26.);
            let hit = row_button(ui, th, id(name), r);
            ui.cv.text(
                &format!("{why} {name}   ›"),
                r.inset(5.),
                &th.text(11.).middle().trim(),
            );
            connect |= hit.clicked;
            y += 29.;
        }
        y += 4.;
        ui.cv.text(
            "API ledger  ·  local time",
            row(y, 20.),
            &th.title(11.).middle(),
        );
        ui.cv.text(
            "Estimated cost",
            row(y, 20.),
            &th.text_dim(10.).right().middle(),
        );
        y += 20.;
        for (label, total) in [("Today", &d.totals.day), ("This month", &d.totals.month)] {
            ui.cv.text(
                &t(label),
                rect(x, y, 90., 20.),
                &th.text_dim(11.).middle().trim(),
            );
            ui.cv.text(
                &format!("{} tokens", total.tokens),
                rect(x + 90., y, w - 180., 20.),
                &th.number(11.).right().middle().trim(),
            );
            ui.cv.text(
                &total.amount(),
                rect(x + w - 89., y, 89., 20.),
                &th.number(11.).right().middle().trim(),
            );
            y += 21.;
        }
        ui.scroll_end(k, b, y - b.y + 5., &th.dim.into());
        connect
    }
}

fn draw_tier(ui: &mut Ui, th: &Theme, r: Rect, tier: &TierUsage, reveal: f32) {
    let groq = tier.tier == "groq";
    let tone = match tier.tier.as_str() {
        "groq" => rgb(0x57D8C7),
        "flash" => rgb(0x91ACFF),
        "gemma" => rgb(0xFFB463),
        _ => th.accent,
    };
    let name = if groq {
        "Groq".into()
    } else {
        format!("Gemini · {}", tier.name)
    };
    let quota = if tier.paid || tier.limit <= 0 {
        format!("{} sent", tier.used)
    } else {
        format!(
            "{}{} / {} left",
            if tier.exact { "" } else { "≈ " },
            compact(tier.left() as i64),
            compact(tier.limit as i64)
        )
    };
    let unit = if groq { "TPM" } else { "RPM" };
    let rate = if tier.minute_limit > 0 {
        format!(
            "{} / {} {unit}",
            compact(tier.minute_used as i64),
            compact(tier.minute_limit as i64)
        )
    } else if groq {
        "TPM unknown".into()
    } else {
        format!("{} RPM", tier.minute_used)
    };
    let third = r.w / 3.;
    for (i, label) in [&name, &quota, &rate].iter().enumerate() {
        let c = rect(r.x + i as f32 * third, r.y, third, 20.);
        let style = match i {
            0 => th.title(11.).color(tone),
            1 => th.number(10.5).center(),
            _ => th.text_dim(10.).right(),
        };
        ui.cv.text(label, c, &style.middle().trim());
    }
    let track = rect(r.x, r.y + 23., r.w, 4.);
    fill_shape(ui, th, track, 2., th.ink.a(0.12));
    if tier.limit > 0 && !tier.paid && tier.left() > 0 {
        let width = r.w * reveal * (tier.left_share() as f32).clamp(0., 1.);
        if width >= 1. {
            fill_shape(ui, th, rect(track.x, track.y, width, 4.), 2., tone);
        }
    }
    let hit = ui.interact(id(&format!("chat.quota.{}", tier.tier)), r);
    ui.tip(
        &hit,
        r,
        &format!(
            "{} · {} models · {} tokens today\n{}\n{}\n{}",
            name,
            tier.versions,
            tier.tokens,
            if tier.paid || tier.limit <= 0 {
                quota
            } else {
                format!("{} of {} requests left", tier.left(), tier.limit)
            },
            if tier.minute_limit > 0 {
                format!("{} / {} {} used", tier.minute_used, tier.minute_limit, unit)
            } else {
                rate
            },
            if tier.paid {
                "Billed by use"
            } else if tier.exact {
                "Provider limits"
            } else {
                "Estimated allowance"
            }
        ),
    );
}

fn chart(ui: &mut Ui, th: &Theme, b: Rect, d: &Snapshot, weekly: &mut bool) {
    fill_shape(ui, th, b, 8., th.ink.a(0.055));
    for (i, label) in ["1h", "7d"].iter().enumerate() {
        let r = rect(b.x + b.w - 67. + i as f32 * 31., b.y + 3., 30., 18.);
        let hit = ui.interact(id(label), r);
        if hit.hovered {
            ui.cursor(Cursor::Hand);
        }
        if hit.clicked {
            *weekly = i == 1;
        }
        let on = *weekly == (i == 1);
        if on || hit.hovered {
            fill_shape(
                ui,
                th,
                r,
                4.,
                if on {
                    th.accent.a(0.23)
                } else {
                    th.ink.a(0.10)
                },
            );
        }
        ui.cv.text(label, r, &th.title(10.).center().middle());
    }
    let data: &[usize] = if *weekly { &d.week } else { &d.hour };
    let mut title = if *weekly {
        format!(
            "{} tokens  ·  7 days",
            compact(data.iter().sum::<usize>() as i64)
        )
    } else {
        format!(
            "{} RPM   ·   {} TPM   ·   Gemini + Groq",
            d.rpm,
            compact(d.tpm)
        )
    };
    let max = data.iter().copied().max().unwrap_or_default().max(1);
    let step = (b.w - 16.) / data.len() as f32;
    for (i, value) in data.iter().enumerate() {
        let r = rect(b.x + 8. + i as f32 * step, b.y + 23., step, 31.);
        let hit = ui.interact(id("chat.usage.bar") + i as u64, r);
        if hit.hovered {
            title = if *weekly {
                format!(
                    "{}   ·   {} tokens",
                    ledger::day_text(d.day - 6 + i as i32),
                    value
                )
            } else {
                format!("{}–{} min ago   ·   {} requests", 59 - i, 60 - i, value)
            };
        }
        let h = if *value == 0 {
            1.
        } else {
            (r.h * (*value as f32 / max as f32)).max(2.)
        };
        let tone = if hit.hovered {
            th.ink
        } else if *value == 0 {
            th.ink.a(0.25)
        } else {
            th.accent.a(0.55 + 0.45 * h / r.h)
        };
        let gap = if *weekly { step * 0.25 } else { 1.5 };
        ui.cv.fill_rect(
            rect(r.x + gap * 0.5, r.y + r.h - h, (r.w - gap).max(1.), h),
            tone,
        );
    }
    ui.cv.text(
        &title,
        rect(b.x + 8., b.y + 3., b.w - 76., 18.),
        &th.title(10.5).middle().trim(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dashboard_week_and_quota_render() {
        let entry = |day, tokens| ledger::Entry {
            day,
            tokens,
            ..Default::default()
        };
        let rows = [
            entry(4, 2),
            entry(3, 9),
            entry(9, 3),
            entry(10, 7),
            entry(10, 4),
            entry(11, 2),
            entry(i32::MIN, 9),
        ];
        let week = week_counts(&rows, 10);
        assert_eq!(week, [2, 0, 0, 0, 0, 3, 11]);
        pixo_ui::win::init_com();
        let gfx = pixo_ui::Gfx::new(true).unwrap();
        for (w, h, key) in [(384, 174, "mono"), (420, 400, "neon"), (512, 410, "g6")] {
            let gfx_surface = gfx.offscreen(w, h, 1.).unwrap();
            let mut input = pixo_ui::Input::default();
            let mut st = pixo_ui::UiState::default();
            let mut ui = Ui::begin(gfx_surface.begin(&gfx), &mut input, &mut st, 1.);
            ui.cv
                .fill_rect(rect(0., 0., w as f32, h as f32), rgb(0x0B0B0D));
            let tiers = [("lite", "Fast"), ("flash", "Smart"), ("groq", "Groq")]
                .iter()
                .map(|(tier, name)| TierUsage {
                    tier: tier.to_string(),
                    name: name.to_string(),
                    limit: 1000,
                    used: 51,
                    minute_limit: 100,
                    minute_used: 7,
                    ..Default::default()
                })
                .collect();
            let data = Snapshot {
                tiers,
                sent: 153,
                tokens: 2456,
                rpm: 6,
                tpm: 145,
                hour: std::array::from_fn(|i| (i * 19) % 23),
                week,
                totals: spending::calculate(&rows, 10),
                day: 10,
                reset: pixo_core::time::now_unix() + 1200,
                groq_status: Connection::Saved,
                google_status: Connection::Saved,
            };
            let mut panel = Dashboard {
                snapshot: Some(data),
                refresh_at: 100.,
                opened: Some(0.),
                weekly: key == "g6",
                loading: None,
            };
            assert!(!panel.draw(
                &mut ui,
                &Theme::for_key(key, 12),
                rect(0., 0., w as f32, h as f32)
            ));
            gfx_surface.end(&gfx, ui.end()).unwrap();
            if let Some(dir) = std::env::var_os("PIXO_TEST_USAGE_DIR") {
                gfx_surface
                    .save_png(
                        &gfx,
                        &std::path::PathBuf::from(dir).join(format!("{key}.png")),
                    )
                    .unwrap();
            }
        }
    }
}
