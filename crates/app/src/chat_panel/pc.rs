//! Explicit PC questions use existing samples. No additional polling, model or upload.
use super::{ChatPanel, Local, Pending, Reply};
use pixo_core::{time, Wake};
use pixo_hw::{strain::StrainLog, Level, Monitor, Snapshot};
use pixo_kit::{pages, Cmd, Cx};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc, Mutex, Weak,
};

#[derive(Clone)]
pub(crate) struct Diagnostics {
    hw: Weak<Monitor>,
    log: Weak<Mutex<StrainLog>>,
}

pub(super) enum Action {
    Hardware,
    Desk(String),
}
impl Action {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Hardware => "Open Hardware",
            Self::Desk(_) => "Restore desk",
        }
    }
    pub fn command(&self) -> Cmd {
        match self {
            Self::Hardware => Cmd::ShowPixoPage(pages::HARDWARE),
            Self::Desk(name) => Cmd::RestoreDesk(name.clone()),
        }
    }
}

fn request(text: &str) -> Option<Action> {
    let text = text.trim().trim_end_matches(['?', '.', '!']).trim_end();
    let key = text.to_lowercase();
    if matches!(
        key.as_str(),
        "/health"
            | "why is my pc slow"
            | "why is my pc lagging"
            | "why is my laptop slow"
            | "why is my computer slow"
            | "check my pc"
            | "check my pc performance"
            | "how is my pc running"
            | "what is using my cpu"
            | "what's using my cpu"
            | "pourquoi mon pc est lent"
            | "لماذا جهازي بطيء"
    ) {
        return Some(Action::Hardware);
    }
    for prefix in [
        "/desk ",
        "restore desk ",
        "switch to desk ",
        "open desk ",
        "restore my desk ",
    ] {
        if key.starts_with(prefix) {
            let name = text.get(prefix.len()..)?.trim().trim_matches('"').trim();
            if !name.is_empty()
                && name.chars().count() <= 64
                && !name.contains(['\n', '\r', ';'])
                && !key.contains(" and ")
                && !key.contains(" then ")
            {
                return Some(Action::Desk(name.to_owned()));
            }
        }
    }
    None
}

#[derive(Default)]
struct History {
    cpu: u32,
    ram: u32,
    gpu: u32,
    readings: u32,
    earliest: Option<u64>,
}
impl History {
    fn add(&mut self, cpu: Option<f32>, ram: Option<f32>, gpu: Option<f32>, age: u64) {
        if age > 120_000 {
            return;
        }
        self.earliest = Some(age.max(self.earliest.unwrap_or(0)));
        self.readings += 1;
        self.cpu += u32::from(cpu.is_some_and(|v| v >= 90.));
        self.ram += u32::from(ram.is_some_and(|v| v >= 90.));
        self.gpu += u32::from(gpu.is_some_and(|v| v >= 90.));
    }
}

impl Diagnostics {
    pub fn new(hw: &Arc<Monitor>, log: &Arc<Mutex<StrainLog>>) -> Self {
        Self {
            hw: Arc::downgrade(hw),
            log: Arc::downgrade(log),
        }
    }

    fn report(&self) -> Option<String> {
        let hw = self.hw.upgrade()?;
        let snap = hw.snapshot();
        let now = time::now_unix();
        let ms = time::tick_ms();
        let mut history = History::default();
        hw.trends(0, snap.seq, |p| {
            let gpu = p.cards.iter().filter_map(|c| c.1).reduce(f32::max);
            history.add(p.cpu, p.ram, gpu, ms.saturating_sub(p.ms));
        });
        let mut text = explain(&snap, now, &history);
        if let Some(log) = self.log.upgrade() {
            if let Ok(log) = log.try_lock() {
                let mut events: Vec<_> = log
                    .events()
                    .iter()
                    .filter_map(|e| {
                        let age = now.checked_sub(time::parse_iso(&e.at)?)?;
                        (0..=900).contains(&age).then_some((age, e.name.as_str()))
                    })
                    .collect();
                events.sort_by_key(|e| e.0);
                if !events.is_empty() {
                    text.push_str("\n\nRecent Hardware alerts");
                }
                for (age, name) in events.into_iter().take(3) {
                    text.push_str(&format!("\n{name} · {} min ago", age / 60));
                }
            }
        }
        Some(text)
    }
}

fn explain(s: &Snapshot, now: i64, h: &History) -> String {
    if s.level == Level::Off || s.seq == 0 || !(0..=15).contains(&now.saturating_sub(s.sampled_at))
    {
        return "No fresh readings yet. Open Hardware to start sampling, then ask again.".into();
    }
    let percent = |v: Option<f32>| v.map_or_else(|| "—".into(), |x| format!("{x:.0}%"));
    let ram = (s.memory.total > 0).then(|| s.memory.percent());
    let gpu = s.gpu_load();
    let mut text = format!(
        "CPU {}   ·   RAM {}   ·   GPU {}",
        percent(s.cpu),
        percent(ram),
        percent(gpu)
    );
    if h.readings >= 2 {
        text.push_str(&format!(
            "\n\nAt or above 90% over the last {}s\nCPU {} · RAM {} · GPU {} of {} samples",
            h.earliest.unwrap_or_default() / 1000,
            h.cpu,
            h.ram,
            h.gpu,
            h.readings
        ));
    }
    text.push_str("\n\n");
    let sustained = |n: u32| h.readings >= 3 && n >= h.readings.div_ceil(2);
    if ram.is_some_and(|v| v >= 90.) || sustained(h.ram) {
        text.push_str("High memory use can cause pauses. Check Hardware → Apps → RAM before closing unused apps.");
    } else if s.cpu.is_some_and(|v| v >= 90.) || sustained(h.cpu) {
        text.push_str(
            "High CPU load can delay other apps. Check whether a build or export is still running.",
        );
    } else if gpu.is_some_and(|v| v >= 90.) || sustained(h.gpu) {
        text.push_str(
            "The GPU has been busy. Check Hardware → Apps → GPU for competing workloads.",
        );
    } else {
        text.push_str(
            "No clear bottleneck in these readings. Check Hardware → Alerts for earlier spikes.",
        );
    }
    if let Some(app) = s
        .apps
        .iter()
        .filter(|a| a.cpu >= 1.)
        .max_by(|a, b| a.cpu.total_cmp(&b.cpu))
    {
        text.push_str(&format!(
            "\n\nHighest sampled CPU use · {} ({:.1}%)",
            app.name, app.cpu
        ));
    }
    text
}

impl ChatPanel {
    pub(super) fn pc_request(&mut self, cx: &Cx, text: &str, wake: Wake) -> bool {
        let Some(action) = request(text) else {
            return false;
        };
        if !cx.settings.ai_chat || !cx.settings.ai_tools {
            self.error = "Enable AI chat and tools in Preferences.".into();
            return true;
        }
        self.local = None;
        self.error.clear();
        self.partial.clear();
        self.dock.sheet = super::Sheet::None;
        let diag = self.pc.clone();
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.pending = Some(Pending {
            progress: Some(super::cards::Card::new("\u{E9D9}", action.label())),
            ready: None,
            submitted: Some(self.prompt.clone()),
            cancel: cancel.clone(),
            rx,
            pieces: mpsc::channel().1,
        });
        std::thread::spawn(move || {
            let text=match &action {
                Action::Hardware=>diag.and_then(|d|d.report()).unwrap_or_else(||"Open Hardware to check current readings.".into()),
                Action::Desk(name)=>format!("Restore “{name}” in Desks?\n\nPixo will arrange saved windows, may reopen closed apps and minimize other windows. You can undo window placement in Desks."),
            };
            if !cancel.load(Ordering::Acquire) {
                let _ = tx.send(Ok(Reply::Local(Local {
                    text,
                    pc_action: Some(action),
                    ..Default::default()
                })));
                wake();
            }
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn match_explicit_commands_only() {
        assert!(matches!(
            request("Why is my PC slow?"),
            Some(Action::Hardware)
        ));
        assert!(matches!(request("Restore desk Editing"),Some(Action::Desk(s)) if s=="Editing"));
        for q in [
            "tell me about my desk",
            "restore desk 2 and open mail",
            "/desk ",
            "send Pat why is my pc slow",
        ] {
            assert!(request(q).is_none());
        }
    }
    #[test]
    fn distinguish_old_data_and_sustained_cpu() {
        let mut h = History::default();
        h.add(Some(99.), None, None, 120001);
        assert_eq!(h.readings, 0);
        let s = Snapshot {
            seq: 1,
            sampled_at: 100,
            level: Level::Light,
            cpu: Some(20.),
            ..Default::default()
        };
        assert!(explain(&s, 120, &h).contains("No fresh"));
        for age in [15000, 10000, 5000] {
            h.add(Some(96.), None, None, age);
        }
        assert!(explain(&s, 105, &h).contains("High CPU"));
    }
}
