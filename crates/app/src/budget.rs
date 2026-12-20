//! AI usage reminders. Only a fresh local scan can produce a notice.
use pixo_ai::{ledger, limits, spending};
use pixo_core::{loc::t, settings::Settings, time::local_now};
use pixo_kit::Cmd;
use std::sync::mpsc::{self, Receiver, TryRecvError};

#[derive(Default)]
pub struct Budget {
    next: f64,
    running: Option<Receiver<Option<(String, spending::Totals)>>>,
    config: Option<(f64, f64)>,
}

fn date() -> String {
    let n = local_now();
    format!("{:04}-{:02}-{:02}", n.year, n.month, n.day)
}

fn scan() -> Option<(String, spending::Totals)> {
    let stamp = date();
    let today = ledger::day_of_text(&stamp)?;
    if !limits::scan_cost() {
        return None;
    }
    let visible = limits::COST_PROVIDERS.map(|(id, _)| limits::shown(id));
    let mut rows = limits::rows()?;
    rows.retain(|e| {
        limits::COST_PROVIDERS
            .iter()
            .enumerate()
            .any(|(i, (id, _))| visible[i] && e.provider == *id)
    });
    Some((stamp, spending::calculate(&rows, today)))
}

impl Budget {
    pub fn poll(&mut self, s: &mut Settings, now: f64, allowed: bool) -> Option<Cmd> {
        let config = (s.ai_alerts && (s.ai_day_budget > 0. || s.ai_month_budget > 0.))
            .then_some((s.ai_day_budget, s.ai_month_budget));
        if self.config != config {
            self.config = config;
            self.running = None;
            self.next = now + 25.;
        }
        if config.is_none() || !allowed {
            return None;
        }
        if let Some(rx) = &self.running {
            let result = match rx.try_recv() {
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => None,
                Ok(data) => data,
            };
            self.running = None;
            if let Some((day, totals)) = result {
                if day == date() && now < self.next {
                    return notice(s, &day, &totals);
                }
            }
            self.next = now + 25.;
            return None;
        }
        if now < self.next {
            return None;
        }
        self.next = now + 300.;
        let (tx, rx) = mpsc::channel();
        self.running = Some(rx);
        let _ = std::thread::Builder::new()
            .name("ai-spending".into())
            .spawn(move || {
                let _ = tx.send(scan());
            });
        None
    }
}

fn notice(s: &mut Settings, day: &str, totals: &spending::Totals) -> Option<Cmd> {
    let month = day.get(..7)?;
    let mut lines = Vec::new();
    if spending::due(s.ai_day_budget, &totals.day, day, &s.ai_day_alert) {
        lines.push(format!("{} {}", t("Today"), totals.day.amount()));
        s.ai_day_alert = day.into();
    }
    if spending::due(s.ai_month_budget, &totals.month, month, &s.ai_month_alert) {
        lines.push(format!("{} {}", t("Month"), totals.month.amount()));
        s.ai_month_alert = month.into();
    }
    if lines.is_empty() {
        return None;
    }
    Some(Cmd::Notice {
        glyph: "\u{E7F4}".into(),
        title: t("AI usage estimate reached your alert"),
        sub: lines.join(" · "),
    })
}

#[test]
fn priced_budget_alerts_combine_and_deduplicate() {
    let mut s = Settings::default();
    s.ai_day_budget = 1.;
    s.ai_month_budget = 2.;
    let mut totals = spending::Totals::default();
    totals.day.usd = 1.;
    totals.month.usd = 2.;
    assert!(notice(&mut s, "2026-12-20", &totals).is_none());
    totals.day.has_price = true;
    totals.month.has_price = true;
    assert!(
        matches!(notice(&mut s,"2026-12-20",&totals),Some(Cmd::Notice{sub,..}) if sub.contains('·'))
    );
    assert!(notice(&mut s, "2026-12-20", &totals).is_none());
    assert!(
        matches!(notice(&mut s,"2026-12-21",&totals),Some(Cmd::Notice{sub,..}) if !sub.contains('·'))
    );
}
