//! Windows decides which toasts exist. The notification center decides which are new.
use pixo_core::{settings::Settings, Wake};
use pixo_notify::{
    center::{AppMode, Cause, Front, Kind, PopUp},
    notify::{Notifications, NotifyEvent},
};
use std::collections::VecDeque;

/// Keep the compact card separate from the unabridged history row.
pub(super) fn summary(p: &PopUp) -> (&'static str, String, String) {
    use pixo_core::loc::t;
    use pixo_notify::text::{clean, short};
    let glyph = match p.kind {
        Kind::Call => "\u{E717}",
        Kind::Message if p.conversation.is_some() => "\u{E716}",
        Kind::Message => "\u{E8BD}",
        Kind::Progress => "\u{E896}",
        Kind::Script => match p.tag.as_str() {
            "ok" => "\u{E73E}",
            "fail" | "warn" => "\u{E7BA}",
            _ => "\u{E946}",
        },
        _ if p.code.is_some() => "\u{E72E}",
        _ if p.urgent => "\u{E7BA}",
        _ => "\u{EA8F}",
    };
    let (mut title, body) = match &p.brief {
        Some((title, sub)) => (t(title), sub.as_deref().map(t).unwrap_or_default()),
        None => (clean(&p.title), clean(&p.body)),
    };
    let app = p
        .app
        .split_once(" · Web · ")
        .map_or(p.app.as_str(), |(site, _)| site);
    if title.is_empty() {
        title = app.to_string();
    }
    if p.count > 1 {
        title = format!("{} × {}", short(&title, 22), p.count);
    }
    if p.kind != Kind::Script && !app.is_empty() && !title.eq_ignore_ascii_case(app) {
        title = format!("{} · {}", short(&title, 28), short(app, 16));
    }
    (glyph, title, short(&body, 90))
}

pub struct Alerts {
    pub(crate) service: std::sync::Arc<Notifications>,
    waiting: VecDeque<(std::time::Instant, PopUp)>,
    active: Option<PopUp>,
    last_sound: Option<std::time::Instant>,
    front: u32,
    quiet: Vec<String>,
    wake: Wake,
    scripts: Option<(
        pixo_notify::script_notices::Listener,
        std::sync::mpsc::Receiver<pixo_notify::center::ScriptNotice>,
    )>,
}
impl Alerts {
    pub fn start(wake: Wake, settings: &Settings) -> Self {
        let mut a = Self {
            service: std::sync::Arc::new(Notifications::start_with_retention(
                wake.clone(),
                settings.notif_keep_days.clamp(1, 365) as u32,
            )),
            waiting: VecDeque::new(),
            active: None,
            last_sound: None,
            front: 0,
            quiet: vec![],
            wake,
            scripts: None,
        };
        a.configure_scripts(settings);
        a
    }
    pub fn configure(&mut self, s: &Settings) {
        self.service
            .history()
            .set_keep_days(s.notif_keep_days.clamp(1, 365) as u32);
        self.configure_scripts(s);
    }
    fn configure_scripts(&mut self, s: &Settings) {
        if s.script_notices && self.scripts.is_none() {
            let (tx, rx) = std::sync::mpsc::sync_channel(8);
            let wake = self.wake.clone();
            let listener = pixo_notify::script_notices::listen(move |n| {
                if tx.try_send(n).is_ok() {
                    wake();
                }
            });
            self.scripts = Some((listener, rx));
        } else if !s.script_notices {
            self.scripts = None;
        }
        self.service.center(|c| {
            let mut rules = c.rules().clone();
            rules.alerts = s.notification_alerts;
            rules.calm = s.calm_alerts;
            c.set_rules(rules);
            for app in &self.quiet {
                if c.app_mode(app) == AppMode::Quiet {
                    c.set_app_mode(app, AppMode::Show);
                }
            }
            for app in &s.quiet_apps {
                if c.app_mode(app) != AppMode::Off {
                    c.set_app_mode(app, AppMode::Quiet);
                }
            }
        });
        self.quiet.clone_from(&s.quiet_apps);
        if !s.notification_alerts {
            self.waiting.clear();
        }
    }
    pub fn foreground(&mut self, pid: u32) -> bool {
        if self.front == pid {
            return false;
        }
        self.front = pid;
        let front = pixo_hw::process_path(pid).map(|exe| {
            let name = std::path::Path::new(&exe)
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            Front { exe, name }
        });
        self.service.center(|c| c.set_front(front));
        true
    }
    pub fn resume(&mut self) {
        self.waiting.clear();
        self.active = None;
        self.service.take_events();
        self.service.look_now(Cause::Resume);
    }
    /// Group waiting messages only within one conversation. History keeps
    /// every entry and the newest notification keeps its exact reply target.
    fn enqueue(&mut self, mut p: PopUp, mut first: bool) {
        let now = std::time::Instant::now();
        let priority =
            |p: &PopUp| p.kind == Kind::Call || p.urgent || p.mention || p.code.is_some();
        p.count = 1;
        self.waiting.retain(|(at, old)| {
            let same = p.toast_id.is_some() && old.toast_id == p.toast_id;
            let thread = p.kind == Kind::Message
                && old.kind == Kind::Message
                && !priority(&p)
                && !priority(old)
                && !p.sender.is_empty()
                && p.app == old.app
                && p.app_id == old.app_id
                && p.sender == old.sender
                && p.conversation == old.conversation
                && p.title == old.title
                && p.toast_id.is_some()
                && old.toast_id.is_some()
                && at.elapsed().as_secs() < 5;
            if same || thread {
                p.sound |= old.sound;
                p.count = old.count.saturating_add(u32::from(!same));
                return false;
            }
            at.elapsed().as_secs() < 8
        });
        first |= priority(&p);
        if self.waiting.len() >= 8 {
            if let Some(index) = self.waiting.iter().position(|(_, card)| !priority(card)) {
                self.waiting.remove(index);
            } else if p.kind == Kind::Call {
                self.waiting.pop_back();
            } else {
                return;
            }
        }
        if first {
            self.waiting.push_front((now, p))
        } else {
            self.waiting.push_back((now, p))
        }
    }

    pub fn drain(
        &mut self,
        focus: bool,
        fullscreen: bool,
        panel_open: bool,
        enabled: bool,
        visible: Option<u32>,
        discord: Option<&str>,
    ) -> bool {
        if visible.is_none() {
            self.active = None;
        }
        let stale = self.service.center(|c| {
            let mut gate = c.gate().clone();
            gate.focus = focus;
            gate.fullscreen = fullscreen;
            gate.panel_open = panel_open;
            c.set_gate(gate);
            self.active.as_ref().is_some_and(|p| {
                p.toast_id != visible || !c.still_current(p, pixo_core::time::tick_ms())
            })
        });
        let stale = stale
            || (self.active.as_ref().is_some_and(|p| p.kind == Kind::Call)
                && !self.service.calls(|c, _| c.ringing()));
        let blocked = focus || fullscreen || panel_open || !enabled;
        if let Some((_, rx)) = &self.scripts {
            for notice in rx.try_iter().take(8) {
                if !blocked && self.waiting.len() < 8 {
                    if let pixo_notify::center::Decision::Pop(p) = self.service.script(notice) {
                        self.waiting.push_back((std::time::Instant::now(), *p));
                    }
                }
            }
        }
        if blocked {
            self.waiting.clear();
        }
        let expired_dm = discord.is_some_and(|id| {
            blocked
                || !self
                    .service
                    .center(|c| c.may_show_unread(pixo_core::time::tick_ms()))
                || !self.service.unread_dms().1.iter().any(|e| e.id == id)
        });
        let mut clear = stale || expired_dm || (blocked && visible.is_some());
        for event in self.service.take_events() {
            match event {
                NotifyEvent::Call(_) => {
                    if let Some(p) = self.service.take_ring_card().filter(|_| !blocked) {
                        clear |= visible.is_some() || discord.is_some();
                        self.enqueue(p, true);
                    }
                }
                NotifyEvent::Pop(p)
                    if !blocked
                        && p.reply_id
                            .as_deref()
                            .is_some_and(pixo_notify::discord::is_row) =>
                {
                    clear |= discord.is_some() && discord == p.reply_id.as_deref();
                    self.waiting.retain(|(_, old)| old.reply_id != p.reply_id);
                    self.enqueue(p, false);
                }
                NotifyEvent::Pop(p) if !blocked && p.toast_id.is_some() => {
                    // Window flashes are attention hints, not proof of a Windows notification.
                    let replacing = visible == p.toast_id;
                    clear |= replacing;
                    self.enqueue(p, replacing);
                }
                NotifyEvent::Gone(id) => {
                    self.waiting.retain(|(_, p)| p.toast_id != Some(id));
                    clear |= visible == Some(id);
                }
                _ => {}
            }
        }
        if clear {
            self.active = None;
        }
        clear
    }
    pub fn next(&mut self) -> Option<PopUp> {
        let mut card = self.next_current()?;
        if card.sound && !card.update {
            if self.last_sound.is_some_and(|t| t.elapsed().as_secs() < 2) {
                card.sound = false;
            } else {
                self.last_sound = Some(std::time::Instant::now());
            }
        }
        Some(card)
    }
    fn next_current(&mut self) -> Option<PopUp> {
        while let Some((at, p)) = self.waiting.pop_front() {
            if p.kind == Kind::Call && !self.service.calls(|c, _| c.ringing()) {
                continue;
            }
            if at.elapsed().as_secs() < 8
                && p.reply_id
                    .as_deref()
                    .is_some_and(pixo_notify::discord::is_row)
            {
                let current = self
                    .service
                    .unread_dms()
                    .1
                    .into_iter()
                    .any(|e| Some(e.id) == p.reply_id && e.at_ms == p.time_ms);
                if current
                    && self
                        .service
                        .center(|c| c.may_show_unread(pixo_core::time::tick_ms()))
                {
                    return Some(p);
                }
                continue;
            }
            if at.elapsed().as_secs() < 8 && p.kind == pixo_notify::center::Kind::Script {
                return Some(p);
            }
            if at.elapsed().as_secs() < 8
                && self
                    .service
                    .center(|c| c.still_showable(&p, pixo_core::time::tick_ms()))
            {
                // Keep only what the center needs to verify the visible toast.
                // Message text, sign-in codes and links stay out of this record.
                self.active = Some(PopUp {
                    app: p.app.clone(),
                    app_id: p.app_id.clone(),
                    kind: p.kind,
                    time_ms: p.time_ms,
                    toast_id: p.toast_id,
                    toast_version: p.toast_version,
                    ..Default::default()
                });
                return Some(p);
            }
        }
        None
    }
}
