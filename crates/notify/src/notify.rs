//! The notifications service: one worker thread reads Windows' notification list (when Windows says it changed, and
//! on a slow look as a safety net), hands it to the [`NotificationCenter`], keeps what's worth keeping in the
//! [`History`], and queues what the UI should show. The UI is woken (`wake`) and drains [`Notifications::take_events`].
//!
//! Without access to notifications (never granted, taken away, or Windows without the listener) nothing fails: the
//! service says so in [`Notifications::status`] and asks again every half minute.
//!
//! The log gets one line per decision: the app's name and why, never a notification's words.

use crate::calls::{CallEvent, Calls};
use crate::center::{kept_alert, title_body, Cause, Decision, Event, Flash, Marks, NotificationCenter, OwnAlert, PopUp, Reason, ScriptNotice, Stamp, Toast, What};
use crate::center::AppMode;
use crate::notif_history::{History, PIXO_APP};
use crate::text::fnv64;
use pixo_core::{store, time, Wake};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use windows::ApplicationModel::AppDisplayInfo;
use windows::Foundation::{Size, TypedEventHandler};
use windows::UI::Notifications::Management::{UserNotificationListener, UserNotificationListenerAccessStatus};
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds, UserNotification, UserNotificationChangedEventArgs};

mod attention;

/// Session counters only. No conversation names, paths or content.
pub mod delivery {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    static LAST: AtomicU64 = AtomicU64::new(0);
    static READS: AtomicU64 = AtomicU64::new(0);
    static DISCORD: AtomicU64 = AtomicU64::new(0);
    static SILENT: AtomicU64 = AtomicU64::new(0);
    static DROPPED: AtomicU64 = AtomicU64::new(0);
    static CHECKS: AtomicU64 = AtomicU64::new(0);
    static READABLE: AtomicU64 = AtomicU64::new(0);
    static FRESH: AtomicU64 = AtomicU64::new(0);
    pub(super) fn windows_read() {
        READS.fetch_add(1, Relaxed);
        LAST.store(pixo_core::time::tick_ms(), Relaxed);
    }
    pub(super) fn toast(app: &str, pop: bool, dropped: bool) {
        if !app.to_ascii_lowercase().contains("discord") { return; }
        DISCORD.fetch_add(1, Relaxed);
        if dropped { DROPPED.fetch_add(1, Relaxed); }
        else if !pop { SILENT.fetch_add(1, Relaxed); }
    }
    pub(super) fn scan(readable: bool, fresh: usize) {
        CHECKS.fetch_add(1, Relaxed);
        if readable { READABLE.fetch_add(1, Relaxed); }
        FRESH.fetch_add(fresh as u64, Relaxed);
    }
    pub fn summary() -> [String; 3] {
        let last = LAST.load(Relaxed);
        [
            if last == 0 { "No successful reads yet".into() } else {
                format!("{} reads · last {}s ago", READS.load(Relaxed), pixo_core::time::tick_ms().saturating_sub(last) / 1000)
            },
            format!("{} evaluated · {} silent · {} filtered", DISCORD.load(Relaxed), SILENT.load(Relaxed), DROPPED.load(Relaxed)),
            format!("{} of {} readable · {} new unread signals", READABLE.load(Relaxed), CHECKS.load(Relaxed), FRESH.load(Relaxed)),
        ]
    }
}

const MARKS_FILE: &str = "notifications-marks.json";

/// What the UI drains.
#[derive(Clone, Debug, PartialEq)]
pub enum NotifyEvent {
    /// Show it.
    Pop(PopUp),
    /// Seen and kept in the history, not shown (and why).
    Kept { app: String, app_id: String, time_ms: i64, reason: Reason },
    /// A toast left Windows' list (dismissed there, expired): its card can go.
    Gone(u32),
    /// Ringing, from a notification (the sound side is told through [`Notifications::calls`]).
    Call(CallEvent),
}

enum Msg {
    ReadDms,
    Dms(Option<crate::discord::Scan>),
    Attention,
    Changed,
    Look(Cause),
    Flash(Flash),
    Wake,
    Stop,
}

/// Kept only during this session. Notification text is never a launch target.
#[derive(Clone, Debug, PartialEq)]
pub enum Destination {
    Source(String),
    Download(PathBuf),
    Downloads,
    Battery,
    Hardware,
    Timer,
}

struct State {
    center: NotificationCenter,
    calls: Calls,
    events: Vec<NotifyEvent>,
    status: String,
    available: bool,
    interval_ms: u64,
    ring_card: Option<PopUp>,
    dms: crate::discord::Snapshot,
    discord_toasts: Vec<(String, u64)>,
    destinations: std::collections::VecDeque<(String, i64, Destination)>,
}

impl State {
    fn remember(&mut self, id: String, at_ms: i64, destination: Destination) {
        if self.destinations.len() >= 256 {
            self.destinations.pop_front();
        }
        self.destinations.push_back((id, at_ms, destination));
    }

    // A Windows toast and an accessibility badge can describe the same arrival.
    // Pair them once, even when the browser supplied the original notification.
    // The Windows list itself is not evidence of a *new* DM.
    fn note_discord_toast(&mut self, p: &PopUp) {
        if !p.app.eq_ignore_ascii_case("Discord") || p.conversation.is_some() {
            return;
        }
        self.discord_toasts.retain(|(name, seen)| {
            !name.eq_ignore_ascii_case(&p.sender) && p.observed_ms.saturating_sub(*seen) < 4_000
        });
        if self.discord_toasts.len() >= 32 {
            self.discord_toasts.remove(0);
        }
        self.discord_toasts.push((p.sender.clone(), p.observed_ms));
    }

    fn take_discord_toast(&mut self, name: &str, now: u64) -> bool {
        self.discord_toasts.retain(|(_, seen)| now.saturating_sub(*seen) < 4_000);
        let Some(i) = self.discord_toasts.iter().position(|(sender, _)| sender.eq_ignore_ascii_case(name)) else {
            return false;
        };
        self.discord_toasts.swap_remove(i);
        true
    }

    fn sync_calls(&mut self, mono_ms: u64) {
        // A background Discord capture stream can stay alive for hours.
        // Only a ring or an answered call should silence same-app DMs.
        // Explicit focus, quiet-app and foreground policies still apply.
        let inferred = self.calls.on_call() && !self.calls.ringing() && self.calls.auto_open_start().is_none();
        self.center.set_call_app(if inferred { None } else { self.calls.holding(mono_ms) });
    }
}

struct Shared {
    state: Mutex<State>,
    history: Arc<History>,
    wake: Wake,
    changed: AtomicBool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn stamp() -> Stamp {
    let wall_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    Stamp { mono_ms: time::tick_ms(), wall_ms }
}

impl Shared {
    /// Windows' list as read just now: decided, kept, queued. `true`: something in it was news.
    fn feed(&self, at: Stamp, cause: Cause, toasts: Vec<Toast>) -> bool {
        let mut toasts = toasts;
        for t in &mut toasts {
            if let Some(app) = crate::text::attributed_chat(&t.app, &mut t.texts) {
                t.app = app;
            }
        }
        let mut st = lock(&self.state);
        st.sync_calls(at.mono_ms);
        let looked = st.center.look(at, cause, toasts);
        let (mut news, before) = (false, st.events.len());
        for (toast, decision) in looked.decided {
            let (title, body) = title_body(&toast);
            delivery::toast(&toast.app, decision.is_pop(), matches!(decision, Decision::Drop(_)));
            pixo_core::log!("notification: {} · {}", toast.app, decision.label());
            let mut call = false;
            if decision.fresh() {
                news = true;
                // (only one that may pop up starts a ring; any of them can end one: "Missed call")
                let heard = st.calls.on_toast(at.mono_ms, &toast.app, &title, &body, decision.is_pop());
                call = heard.call;
                if let Some(event) = heard.event {
                    // Only an actual permitted Windows call notice may start a banner.
                    // A taskbar flash or an open microphone alone is not a call.
                    match (&event, &decision) {
                        (CallEvent::RingStarted { who, .. } | CallEvent::RingNamed { who }, Decision::Pop(p)) => {
                            let mut card=(**p).clone();
                            card.kind=crate::center::Kind::Call;
                            card.title=who.clone();
                            card.body=pixo_core::loc::t("Incoming call");
                            card.sound=false; // The calling app is already ringing.
                            card.brief=None;
                            st.ring_card=Some(card);
                        }
                        (CallEvent::RingStopped, _) => st.ring_card=None,
                        _=>{}
                    }
                    st.events.push(NotifyEvent::Call(event));
                    st.sync_calls(at.mono_ms);
                }
            }
            if matches!(decision, Decision::Drop(_)) {
                continue;
            }
            let saved_at = toast.created_ms.min(at.wall_ms);
            let title = if title.trim().is_empty() { toast.app.trim() } else { title.trim() };
            let stored = self.history.add_with_id(saved_at, &toast.app, title, &body);
            if let Some(id) = stored.as_ref().filter(|_| !toast.app_id.is_empty() && toast.app_id.len() <= 256) {
                st.remember(id.clone(), saved_at, Destination::Source(toast.app_id.clone()));
            }
            match decision {
                Decision::Pop(mut p) if !call => {
                    if p.kind == crate::center::Kind::Message && p.code.is_none() && !p.sender.is_empty() {
                        p.reply_id = stored;
                        st.note_discord_toast(&p);
                    }
                    st.events.push(NotifyEvent::Pop(*p));
                }
                Decision::HistoryOnly(reason) => st.events.push(NotifyEvent::Kept { app: toast.app, app_id: toast.app_id, time_ms: toast.created_ms, reason }),
                _ => {} // (a call notice: the ring is its card)
            }
        }
        st.events.extend(looked.gone.into_iter().map(NotifyEvent::Gone));
        let woke = st.events.len() > before;
        drop(st);
        if woke {
            (self.wake)();
        }
        news
    }

    fn flash(&self, at: Stamp, f: Flash) {
        let mut st = lock(&self.state);
        st.sync_calls(at.mono_ms);
        let decision = st.center.decide(&Event { at, what: What::Flash(f.clone()) });
        if !matches!(decision, Decision::Drop(Reason::StillFlashing | Reason::InFront)) {
            pixo_core::log!("attention: {} · {}", f.app, decision.label());
        }
        if let Decision::Pop(p) = decision {
            st.events.push(NotifyEvent::Pop(*p));
            drop(st);
            (self.wake)();
        }
    }
}

/// See the module's description. Every method is instant (safe on the UI thread) unless it says it blocks.
pub struct Notifications {
    shared: Arc<Shared>,
    tx: Sender<Msg>,
    worker: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl Notifications {
    /// Starts listening (on its own thread: asking Windows for access can take seconds). `wake` is called, from that
    /// thread, whenever [`Self::take_events`] has something new.
    pub fn start(wake: Wake) -> Self {
        Self::start_with_retention(wake, 14)
    }

    /// Install retention before the worker's first read, so a longer saved window
    /// cannot be pruned using the default while Windows grants access.
    pub fn start_with_retention(wake: Wake, days: u32) -> Self {
        let history = Arc::new(History::new());
        history.set_keep_days(days);
        let (n, rx) = Self::new(wake, history);
        let (shared, tx) = (n.shared.clone(), n.tx.clone());
        match std::thread::Builder::new().name("Notifications".into()).spawn(move || run(shared, rx, tx)) {
            Ok(handle) => *lock(&n.worker) = Some(handle),
            Err(e) => lock(&n.shared.state).status = format!("unavailable: {e}"),
        }
        n
    }

    fn new(wake: Wake, history: Arc<History>) -> (Self, Receiver<Msg>) {
        let state = State { center: NotificationCenter::default(), calls: Calls::new(time::tick_ms()), events: Vec::new(), status: "starting".into(), available: false, interval_ms: 2000, ring_card:None, dms:Default::default(), discord_toasts:Vec::new(), destinations:Default::default() };
        let (tx, rx) = mpsc::channel();
        (Notifications { shared: Arc::new(Shared { state: Mutex::new(state), history, wake, changed: AtomicBool::new(false) }), tx, worker: Mutex::new(None) }, rx)
    }

    /// "Allowed · live events", "Allowed · polling", "Denied", "no answer from Windows", "unavailable: …".
    pub fn status(&self) -> String {
        lock(&self.shared.state).status.clone()
    }

    /// Windows lets Pixo read notifications.
    pub fn available(&self) -> bool {
        lock(&self.shared.state).available
    }

    pub fn scan_dms(&self) { let _=self.tx.send(Msg::ReadDms); }

    pub fn dm_revision(&self) -> u64 {
        let st=lock(&self.shared.state);
        if st.available && st.center.app_mode("Discord")!=AppMode::Off && !st.center.gate().locked {st.dms.revision} else {0}
    }

    pub fn unread_dms(&self)->(u64,Vec<crate::notif_history::Entry>){
        let st=lock(&self.shared.state);
        if st.available && st.center.app_mode("Discord")!=AppMode::Off && !st.center.gate().locked {(st.dms.revision,st.dms.entries.clone())} else {(0, Vec::new())}
    }

    /// Consume the toast linked to a ring, if that ring is still current.
    pub fn take_ring_card(&self) -> Option<PopUp> {
        let mut st=lock(&self.shared.state);
        let card=st.ring_card.take()?;
        st.calls.ringing().then_some(card)
    }

    /// What happened since the last call, in order.
    pub fn take_events(&self) -> Vec<NotifyEvent> {
        std::mem::take(&mut lock(&self.shared.state).events)
    }

    /// How often to look when Windows' "changed" event doesn't work here (with it, the look is only a safety net,
    /// three times slower). 2 s unless told; slower on battery or when nobody can see the notch.
    pub fn set_interval(&self, ms: u64) {
        lock(&self.shared.state).interval_ms = ms.clamp(500, 600_000);
        let _ = self.tx.send(Msg::Wake);
    }

    /// Look at Windows' list now: [`Cause::Resume`] when the PC wakes or is unlocked (what came meanwhile is kept,
    /// not announced).
    pub fn look_now(&self, cause: Cause) {
        let _ = self.tx.send(Msg::Look(cause));
    }

    /// Keep the unlock time on the same clocks as Windows notification scans.
    pub fn session_locked(&self, locked: bool) {
        let at = stamp();
        self.center(|c| c.session_locked(locked, at));
        if !locked {
            self.look_now(Cause::Resume);
        }
    }

    /// Explorer may signal a message before the Windows toast is visible.
    pub fn taskbar_attention(&self) {
        let _ = self.tx.send(Msg::Attention);
    }

    /// A window flashed its taskbar button (check [`Calls::flash_may_ring`] first: a calling app may be ringing).
    /// Decided after a look at the notifications, so a flash and its notification are one news; a pop-up comes
    /// through [`Self::take_events`].
    pub fn flash(&self, f: Flash) {
        let _ = self.tx.send(Msg::Flash(f));
    }

    /// A notice from a script (`Pixo.exe --notify`): show it?
    pub fn script(&self, n: ScriptNotice) -> Decision {
        let at = stamp();
        let decision = lock(&self.shared.state).center.decide(&Event { at, what: What::Script(n) });
        pixo_core::log!("script notice · {}", decision.label());
        decision
    }

    /// One of Pixo's own alerts: show it? The kinds worth looking back on are kept in the history, shown or not.
    pub fn alert(&self, a: OwnAlert) -> Decision {
        self.alert_with_file(a, None)
    }

    pub fn destination(&self, entry: &crate::notif_history::Entry) -> Option<Destination> {
        let state = lock(&self.shared.state);
        if state.center.gate().locked { return None; }
        state.destinations.iter().rev().find(|(id, at, _)| id == &entry.id && *at == entry.at_ms)
            .map(|(_, _, target)| target.clone())
    }

    pub fn alert_with_file(&self, a: OwnAlert, file: Option<&std::path::Path>) -> Decision {
        let at = stamp();
        let decision = lock(&self.shared.state).center.decide(&Event { at, what: What::Alert(a.clone()) });
        pixo_core::log!("alert: {} · {}", a.kind, decision.label());
        if kept_alert(&a.kind) && !matches!(decision, Decision::Drop(_)) {
            if let Some(id) = self.history().add_with_id(at.wall_ms, PIXO_APP, &a.title, &a.body) {
                let destination = match a.kind.as_str() {
                    "download" => file.filter(|p| p.is_absolute()).map(|p| Destination::Download(p.into())).unwrap_or(Destination::Downloads),
                    "download-failed" => Destination::Downloads,
                    "battery" | "full-charge" | "smart-drain" | "smart-charge" => Destination::Battery,
                    "strain" => Destination::Hardware,
                    "timer" => Destination::Timer,
                    _ => return decision,
                };
                lock(&self.shared.state).remember(id, at.wall_ms, destination);
            }
        }
        decision
    }

    /// The rules and what's going on around the notch: `n.center(|c| c.set_gate(gate))`, `set_front`, `set_rules`,
    /// `mute_until`, `set_my_name`, `take_held`. (An app's Show / Quiet / Off: [`Self::set_app_mode`].)
    pub fn center<R>(&self, f: impl FnOnce(&mut NotificationCenter) -> R) -> R {
        f(&mut lock(&self.shared.state).center)
    }

    /// Show, Quiet (kept, never shown) or Off (neither kept nor shown) for an app, by its name. Off is remembered
    /// with the history's marks; Quiet is the caller's to save.
    pub fn set_app_mode(&self, app: &str, mode: AppMode) {
        self.history().mute(app, mode == AppMode::Off);
        self.center(|c| c.set_app_mode(app, mode));
    }

    /// The memory of what rings and which call is on, with the time to hand its methods:
    /// `n.calls(|c, now| c.on_capture(now, &apps, &plays))`.
    pub fn calls<R>(&self, f: impl FnOnce(&mut Calls, u64) -> R) -> R {
        let mut st = lock(&self.shared.state);
        let now = time::tick_ms();
        let out = f(&mut st.calls, now);
        st.sync_calls(now);
        out
    }

    pub fn history(&self) -> &Arc<History> {
        &self.shared.history
    }

    /// Stops listening and saves what's left to save. **Blocks** (usually a few milliseconds, a few seconds at
    /// worst): call it as Pixo closes. Dropping the service does the same.
    pub fn stop(&self) {
        let _ = self.tx.send(Msg::Stop);
        if let Some(worker) = lock(&self.worker).take() {
            let _ = worker.join();
        }
        self.shared.history.flush(3000);
    }
}

impl Drop for Notifications {
    fn drop(&mut self) {
        self.stop();
    }
}

// ───────────────────────────── the worker ─────────────────────────────

/// Waits for a Windows operation, `$ms` at most (some never answer an app that isn't packaged).
macro_rules! wait {
    ($op:expr, $ms:expr) => {{
        match $op {
            Err(e) => Err(e.message()),
            Ok(op) => {
                let (start, mut nap) = (std::time::Instant::now(), 1);
                loop {
                    match op.Status().map(|s| s.0) {
                        Err(e) => break Err(e.message()),
                        Ok(0) if start.elapsed().as_millis() > $ms => {
                            let _ = op.Cancel();
                            break Err("no answer from Windows".to_string());
                        }
                        Ok(0) => {
                            std::thread::sleep(Duration::from_millis(nap));
                            nap = (nap * 2).min(20);
                        }
                        Ok(_) => break op.GetResults().map_err(|e| e.message()),
                    }
                }
            }
        }
    }};
}

// Unpackaged desktop apps sometimes supply only their Windows AppUserModelID.
// Match established identities exactly. A website containing "discord" cannot
// redirect a reply to an installed desktop app.
fn display_for(app: Option<String>, id: &str) -> String {
    let name = app.unwrap_or_default();
    if !name.trim().is_empty() && !name.eq_ignore_ascii_case("notification") {
        return name;
    }
    match id.to_ascii_lowercase().as_str() {
        "com.squirrel.discord.discord" => "Discord",
        "com.squirrel.discordcanary.discordcanary" => "Discord Canary",
        "com.squirrel.discordptb.discordptb" => "Discord PTB",
        "com.squirrel.teams.teams" | "msteams_8wekyb3d8bbwe!msteams" => "Microsoft Teams",
        "com.squirrel.slack.slack" => "Slack",
        "5319275a.whatsappdesktop_cv1g1gvanyjgm!app" => "WhatsApp",
        "chrome" => "Google Chrome",
        "msedge" => "Microsoft Edge",
        "brave" | "bravesoftware.brave-browser" => "Brave",
        "firefox" | "mozilla.firefox" => "Firefox",
        _ => "Notification",
    }.into()
}

struct Worker {
    shared: Arc<Shared>,
    listener: Option<UserNotificationListener>,
    token: Option<i64>,
    asked: bool,
    allowed: bool,
    looked: bool,
    event_mode: bool,
    last_event: u64,
    last_sweep: u64,
    last_chats: u64,
    marks_saved: u64,
    warned: bool,
    cache: HashMap<u32, Toast>,
    icons: HashMap<String, Option<PathBuf>>,
    logo_jobs: Option<mpsc::SyncSender<(AppDisplayInfo,String)>>,
}

/// Explorer can signal several registry changes per toast. Read immediately
/// on the first wake, then at most once per 350 ms during a burst. Always
/// leave a final check after the last signal for delayed publication.
#[derive(Default)]
struct AttentionChecks {
    early: Option<u64>,
    late: Option<u64>,
}

impl AttentionChecks {
    fn signal(&mut self, now: u64) -> bool {
        let first = self.late.is_none();
        self.early.get_or_insert(now + 350);
        self.late = Some(now + 1100);
        first
    }

    fn next(&self, deadline: u64) -> u64 {
        deadline.min(self.early.or(self.late).unwrap_or(u64::MAX))
    }

    // A concurrent explicit read also satisfies any due check.
    fn due(&mut self, now: u64) -> bool {
        let early = self.early.is_some_and(|at| at <= now);
        let late = self.late.is_some_and(|at| at <= now);
        if early { self.early = None; }
        if late { self.late = None; }
        early || late
    }
}

#[test]
fn attention_bursts_keep_a_trailing_check_and_bound_reads() {
    let mut checks = AttentionChecks::default();
    let mut reads = Vec::new();
    for now in 0..=2200 {
        let signal = now <= 1000 && now % 10 == 0;
        let first = signal && checks.signal(now);
        if checks.due(now) || first { reads.push(now); }
    }
    assert_eq!(reads, [0, 350, 710, 1070, 2100]);
    assert_eq!(checks.next(4000), 4000);
    assert!(checks.signal(3000));
    assert_eq!(checks.next(3250), 3250);
    assert!(checks.due(4200));
    assert!(!checks.due(4200));
}

fn run(shared: Arc<Shared>, rx: Receiver<Msg>, tx: Sender<Msg>) {
    use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
    let ro = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok();
    shared.history.preload();
    {
        let mut st = lock(&shared.state);
        if let Some(marks) = store::load::<Marks>(MARKS_FILE) {
            st.center.restore(marks, stamp().wall_ms);
        }
        for app in shared.history.muted() {
            st.center.set_app_mode(&app, AppMode::Off);
        }
    }
    let mut w = Worker {
        shared,
        listener: None,
        token: None,
        asked: false,
        allowed: false,
        looked: false,
        event_mode: false,
        last_event: 0,
        last_sweep: 0,
        last_chats: 0,
        marks_saved: time::tick_ms(),
        warned: false,
        cache: HashMap::new(),
        icons: HashMap::new(),
        logo_jobs: None,
    };
    w.connect(&tx);
    // Windows frequently refuses NotificationChanged for an unpackaged app.
    // Wake the existing listener promptly on a notification-setting timestamp
    // change, without treating the timestamp itself as evidence of a message.
    let mut retry_events = time::tick_ms().saturating_add(60_000);
    let mut retry_delay = 60_000u64;
    let mut attention = None;
    let mut scanning=false;
    let mut last_scan=None::<u64>;
    let mut rescan_at=None::<u64>;
    let mut polled=time::tick_ms();
    let mut checks = AttentionChecks::default();
    loop {
        if w.allowed && !w.event_mode && attention.is_none() {
            attention = Some(attention::watch(tx.clone()));
        } else if !w.allowed || w.event_mode {
            attention = None;
            checks = AttentionChecks::default();
        }
        // Attention, Discord scans and other messages must not keep pushing
        // the safety-net poll into the future.
        let deadline = checks.next(polled.saturating_add(w.pace()));
        let wait = Duration::from_millis(deadline.saturating_sub(time::tick_ms()));
        let wait=rescan_at.map_or(wait,|at|wait.min(Duration::from_millis(at.saturating_sub(time::tick_ms()))));
        let msg=rx.recv_timeout(wait);
        let fast=matches!(msg, Ok(Msg::Attention | Msg::Changed | Msg::ReadDms | Msg::Flash(_)));
        let now=time::tick_ms();
        // Discord can flash before its accessible navigation updates.
        if fast && rescan_at.is_none() {rescan_at=Some(now+1400);}
        let due=rescan_at.is_some_and(|at|at<=now);
        if due {rescan_at=if scanning {Some(now+500)} else {None};}
        let interval=if fast || due {900} else if idle_ms()>60_000 {45_000} else {12_000};
        if w.allowed && !scanning && last_scan.is_none_or(|last|now.saturating_sub(last)>=interval) {
            let st=lock(&w.shared.state);
            if !st.center.gate().locked && st.center.app_mode("Discord")!=AppMode::Off {
                let send=tx.clone();
                scanning=std::thread::Builder::new().name("discord-unread".into()).spawn(move||{
                    let _=send.send(Msg::Dms(crate::discord::scan()));
                }).is_ok();
                last_scan=Some(now);
            }
        }
        let mut read = matches!(msg, Ok(Msg::Changed | Msg::Look(_) | Msg::Flash(_)));
        match msg {
            Ok(Msg::ReadDms)=>{},
            Ok(Msg::Dms(links))=>{
                scanning=false;
                let mut st=lock(&w.shared.state);
                let at=stamp();
                let before=st.dms.revision;
                let rows=if w.allowed && !st.center.gate().locked && st.center.app_mode("Discord")!=AppMode::Off {
                    links
                } else {None};
                let readable = rows.as_ref().is_some_and(|s| s.readable());
                let fresh=st.dms.ingest(at.mono_ms,at.wall_ms,rows);
                delivery::scan(readable, fresh.len());
                // A DM badge can precede the Windows event. Look for the real
                // card before emitting a fallback, without holding the UI lock.
                if !fresh.is_empty() && w.allowed {
                    drop(st);
                    read = true;
                    w.look(Cause::Changed, true);
                    st = lock(&w.shared.state);
                }
                let checked = time::tick_ms();
                for e in fresh {
                    if !w.allowed || st.take_discord_toast(&e.title, checked) { continue; }
                    if st.center.may_show_unread(checked) {
                        let p=PopUp{ app:e.app, title:e.title.clone(), sender:e.title, body:e.body, reply_id:Some(e.id), observed_ms:at.mono_ms, time_ms:at.wall_ms,kind:crate::center::Kind::Message, sound:true, count:1, ..Default::default() };
                        st.events.push(NotifyEvent::Pop(p));
                    }
                }
                let changed=st.dms.revision!=before;
                drop(st);
                if changed {(w.shared.wake)();}
            }
            Ok(Msg::Attention) => {
                if w.allowed && !w.event_mode && checks.signal(now) {
                    read = true;
                    w.look(Cause::Changed, false);
                }
            }
            Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Ok(Msg::Wake) => {}
            Ok(Msg::Changed) => {
                w.shared.changed.store(false, Ordering::Release);
                w.last_event = time::tick_ms();
                w.look(Cause::Changed, true);
            }
            Ok(Msg::Look(cause)) => w.look(cause, true),
            Ok(Msg::Flash(f)) => {
                w.look(Cause::Changed, true); // (its notification may be there already: then they are one news)
                w.shared.flash(stamp(), f);
            }
            Err(RecvTimeoutError::Timeout) => {},
        }
        if checks.due(now) && !read && w.allowed && !w.event_mode {
            w.look(Cause::Changed, false);
            read = true;
        }
        if read { polled = time::tick_ms(); }
        if time::tick_ms().saturating_sub(polled)>=w.pace() {
            if w.allowed { w.look(Cause::Poll, false); } else { w.connect(&tx); }
            polled=time::tick_ms();
        }
        // Re-register without taking another baseline or discarding pending DMs.
        let now = time::tick_ms();
        if w.allowed && w.token.is_none() && now >= retry_events {
            if let Some(l) = w.listener.clone() { w.subscribe(&l, &tx); }
            retry_delay = (retry_delay * 2).min(900_000);
            retry_events = now.saturating_add(retry_delay);
        }
        w.save_marks(false);
    }
    w.save_marks(true);
    if let (Some(l), Some(token)) = (&w.listener, w.token) {
        let _ = l.RemoveNotificationChanged(token);
    }
    drop(w);
    if ro {
        unsafe { RoUninitialize() };
    }
}

fn idle_ms() -> u64 {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut info = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    if unsafe { GetLastInputInfo(&mut info) }.as_bool() {
        (time::tick_ms() as u32).wrapping_sub(info.dwTime) as u64
    } else {
        0
    }
}

fn access_name(a: UserNotificationListenerAccessStatus) -> &'static str {
    match a {
        UserNotificationListenerAccessStatus::Allowed => "Allowed",
        UserNotificationListenerAccessStatus::Denied => "Denied",
        _ => "Unspecified",
    }
}

fn unix_ms(t: windows::Foundation::DateTime) -> i64 {
    (t.UniversalTime - 116_444_736_000_000_000) / 10_000
}

impl Worker {
    fn status(&self, status: String, available: bool) {
        let mut st = lock(&self.shared.state);
        if st.status != status {
            pixo_core::log!("notifications: {status}");
        }
        (st.status, st.available) = (status, available);
    }

    /// How long until the next look.
    fn pace(&self) -> u64 {
        if !self.allowed {
            return 30_000; // (is access there now?)
        }
        let base = lock(&self.shared.state).interval_ms;
        if self.event_mode {
            (base * 3).max(10_000) // with live events the look is only a safety net
        } else if idle_ms() > 60_000 {
            base.max(8000) // nobody is reading: a slower look is enough
        } else {
            base
        }
    }

    /// Asks Windows for the listener and for access; once allowed, takes the baseline and asks to be told of changes.
    fn subscribe(&mut self, l: &UserNotificationListener, tx: &Sender<Msg>) {
        if !self.allowed || self.token.is_some() { return; }
        let (shared, tx) = (self.shared.clone(), tx.clone());
        let handler = TypedEventHandler::<UserNotificationListener, UserNotificationChangedEventArgs>::new(move |_, _| {
            if !shared.changed.swap(true, Ordering::AcqRel) { let _ = tx.send(Msg::Changed); }
            Ok(())
        });
        match l.NotificationChanged(&handler) {
            Ok(token) => {
                self.token = Some(token);
                self.event_mode = true;
                self.status("Allowed · live events".into(), true);
            }
            Err(e) if !lock(&self.shared.state).available =>
                pixo_core::log!("notifications: no live events here ({:#010x}), looking every few seconds", e.code().0),
            Err(_) => {}
        }
    }

    fn connect(&mut self, tx: &Sender<Msg>) {
        if self.listener.is_none() {
            match UserNotificationListener::Current() {
                Ok(l) => self.listener = Some(l),
                Err(e) => return self.status(format!("unavailable: {}", e.message()), false),
            }
        }
        let Some(l) = self.listener.clone() else { return };
        // (asked once: an app that isn't packaged can wait forever for the consent; after that, only read)
        let access = if std::mem::replace(&mut self.asked, true) { l.GetAccessStatus().map_err(|e| e.message()) } else { wait!(l.RequestAccessAsync(), 4000) };
        match access {
            Err(e) => self.status(e, false),
            Ok(a) if a != UserNotificationListenerAccessStatus::Allowed => self.status(access_name(a).into(), false),
            Ok(_) => {
                self.allowed = true;
                // everything listed now was already there: the first look of a run, and one after access came back
                self.look(if self.looked { Cause::AccessGranted } else { Cause::Start }, true);
                self.subscribe(&l, tx);
                if self.allowed {
                    self.status(format!("Allowed · {}", if self.event_mode { "live events" } else { "polling" }), true);
                }
            }
        }
    }

    fn look(&mut self, cause: Cause, sweep: bool) {
        let Some(l) = self.listener.clone() else { return };
        let at = stamp(); // (taken before asking: one that arrives while the list is read is new next time)
        let list = match wait!(l.GetNotificationsAsync(NotificationKinds::Toast), 5000) {
            Ok(list) => list,
            Err(e) => {
                // a list that couldn't be read says nothing: no notification is forgotten or made new by it
                if l.GetAccessStatus().is_ok_and(|a| a != UserNotificationListenerAccessStatus::Allowed) {
                    self.allowed = false;
                    self.status(access_name(l.GetAccessStatus().unwrap_or_default()).into(), false);
                } else if !std::mem::replace(&mut self.warned, true) {
                    pixo_core::log!("notifications: the list couldn't be read ({e})");
                }
                return;
            }
        };
        self.looked = true;
        // reading a notification's words is several calls to Windows each (3 ms a notification, measured), so not
        // every one is read on every look: a new one, a fresh one, a chat's on every active poll (one notification per
        // conversation, rewritten with each message), and all of them every minute or when asked
        let chats = sweep || !self.event_mode || at.mono_ms.saturating_sub(self.last_chats) >= 10_000;
        let sweep = sweep || at.mono_ms.saturating_sub(self.last_sweep) >= 60_000;
        if chats {
            self.last_chats = at.mono_ms;
        }
        if sweep {
            self.last_sweep = at.mono_ms;
        }
        let mut toasts = Vec::new();
        delivery::windows_read();
        let mut present = HashSet::new();
        for n in list {
            let (Ok(id), Ok(created)) = (n.Id(), n.CreationTime()) else { continue };
            let created_ms = unix_ms(created);
            present.insert(id);
            let cached = self.cache.get(&id).filter(|t| t.created_ms == created_ms);
            let (known, chat) = (cached.is_some(), cached.is_some_and(|t| crate::text::is_personal(&t.app) || crate::text::browser_name(&t.app)));
            if !known || sweep || (chats && chat) || at.wall_ms - created_ms < 300_000 {
                match self.read(&n, id, created_ms, known) {
                    Some(t) => drop(self.cache.insert(id, t)),
                    None if !known => continue, // unreadable this time: looked at again next time, nothing concluded
                    None => {}
                }
            }
            if let Some(t) = self.cache.get(&id) {
                toasts.push(t.clone());
            }
        }
        self.cache.retain(|id, _| present.contains(id));
        let news = self.shared.feed(at, cause, toasts);
        // the safety-net look found something the event never announced: events don't work here
        if news && cause == Cause::Poll && self.event_mode && at.mono_ms.saturating_sub(self.last_event) > 3000 {
            self.event_mode = false;
            pixo_core::log!("notifications: a notification came without its event, looking every few seconds from now");
            self.status("Allowed · polling".into(), true);
        }
    }

    /// A notification's words (read again each time: an app may rewrite it) and its app (read once: it doesn't
    /// change, and a read that fails for a moment must not make the notification look like another one).
    fn read(&mut self, n: &UserNotification, id: u32, created_ms: i64, known: bool) -> Option<Toast> {
        let visual = n.Notification().ok()?.Visual().ok()?;
        let read_words = |binding: windows::UI::Notifications::NotificationBinding| {
            let list = binding.GetTextElements().ok()?;
            // Reject partial reads. An omitted first line can turn a body into a sender.
            (0..list.Size().ok()?).map(|i| Some(list.GetAt(i).ok()?.Text().ok()?.to_string())).collect::<Option<Vec<_>>>()
        };
        let mut texts = match visual.GetBinding(&KnownNotificationBindings::ToastGeneric().ok()?) {
            Ok(binding) => read_words(binding)?,
            Err(_) => Vec::new(),
        };
        if texts.iter().all(|s| s.trim().is_empty()) {
            // Legacy desktop templates can carry all their text in a named
            // binding. Choose one complete representation, never merge them.
            let bindings = visual.Bindings().ok()?;
            for i in 0..bindings.Size().ok()? {
                let words = read_words(bindings.GetAt(i).ok()?)?;
                if words.iter().any(|s| !s.trim().is_empty()) {
                    texts = words;
                    break;
                }
            }
        }
        if let Some(t) = self.cache.get(&id).filter(|_| known) {
            return Some(Toast { texts, ..t.clone() });
        }
        let info = n.AppInfo().ok();
        let app_id = info.as_ref().and_then(|i| i.AppUserModelId().ok()).map(|s| s.to_string()).unwrap_or_default();
        let display = info.and_then(|i| i.DisplayInfo().ok());
        let app = display_for(display.as_ref().and_then(|d| d.DisplayName().ok()).map(|s| s.to_string()), &app_id);
        let key = if app_id.is_empty() { app.clone() } else { app_id.clone() };
        let icon = match self.icons.get(&key) {
            Some(icon) => icon.clone(),
            None => {
                // The fallback glyph covers a first sighting. Never delay a
                // toast scan by Windows' logo stream timeout (up to 2s per app).
                let icon = display.and_then(|d| self.prepare_logo(d, &key));
                if icon.is_some() { self.icons.insert(key, icon.clone()); }
                icon
            }
        };
        Some(Toast { id, app_id, app, created_ms, texts, icon })
    }

    fn prepare_logo(&mut self, display: AppDisplayInfo, key: &str) -> Option<PathBuf> {
        let path=logo_path(key);
        if std::fs::metadata(&path).and_then(|m|m.modified()).is_ok_and(|m|m.elapsed().is_ok_and(|age|age<Duration::from_secs(30*86_400))){
            return Some(path);
        }
        let mut job=(display,key.to_owned());
        if let Some(sender)=&self.logo_jobs {
            match sender.try_send(job){
                Ok(())=>return Some(path),
                Err(mpsc::TrySendError::Full(_))=>return None,
                Err(mpsc::TrySendError::Disconnected(unsent))=>job=unsent,
            }
        }
        let (tx,rx)=mpsc::sync_channel::<(AppDisplayInfo,String)>(32);
        tx.try_send(job).ok()?;
        std::thread::Builder::new().name("toast-logos".into()).spawn(move||{
            use windows::Win32::System::WinRT::{RoInitialize,RoUninitialize,RO_INIT_MULTITHREADED};
            if unsafe {RoInitialize(RO_INIT_MULTITHREADED)}.is_err(){return}
            while let Ok((display,key))=rx.recv_timeout(Duration::from_secs(10)){
                let _=save_logo(&display,&key);
            }
            unsafe {RoUninitialize()};
        }).ok()?;
        self.logo_jobs=Some(tx);
        Some(path)
    }

    fn save_marks(&mut self, now: bool) {
        let tick = time::tick_ms();
        if !now && tick.saturating_sub(self.marks_saved) < 15_000 {
            return;
        }
        self.marks_saved = tick;
        let marks = {
            let mut st = lock(&self.shared.state);
            st.center.take_dirty().then(|| st.center.marks())
        };
        if let Some(marks) = marks {
            store::save(MARKS_FILE, &marks);
        }
    }
}

/// The app's logo as a file in the data folder (`notification-icons`), written once a month at most.
fn logo_path(key:&str)->PathBuf {
    pixo_core::paths::data("notification-icons").join(format!("{:016x}.png",fnv64(&[key])))
}

fn save_logo(display: &AppDisplayInfo, key: &str) -> Option<PathBuf> {
    use windows::Win32::System::Com::IStream;
    use windows::Win32::System::WinRT::CreateStreamOverRandomAccessStream;
    let dir = pixo_core::paths::data("notification-icons");
    let path = logo_path(key);
    let fresh = std::fs::metadata(&path).and_then(|m| m.modified()).is_ok_and(|m| m.elapsed().is_ok_and(|age| age < Duration::from_secs(30 * 86_400)));
    if fresh {
        return Some(path);
    }
    let logo = display.GetLogo(Size { Width: 96.0, Height: 96.0 }).ok()?;
    let stream = wait!(logo.OpenReadAsync(), 2000).ok()?;
    let size = stream.Size().ok()?.min(4 << 20) as usize;
    let reader: IStream = unsafe { CreateStreamOverRandomAccessStream(&stream) }.ok()?;
    let mut bytes = vec![0u8; size];
    let mut filled = 0;
    while filled < size {
        let mut got = 0u32;
        let hr = unsafe { reader.Read(bytes[filled..].as_mut_ptr().cast(), (size - filled) as u32, Some(&mut got)) };
        if hr.is_err() || got == 0 {
            break;
        }
        filled += got as usize;
    }
    if filled == 0 {
        return path.exists().then_some(path);
    }
    let _ = std::fs::create_dir_all(&dir);
    store::write_bytes(&path, &bytes[..filled], false).then_some(path)
}

// ───────────────────────────── a look from outside (the probe) ─────────────────────────────

/// What Windows answers on this PC.
#[derive(Clone, Debug)]
pub struct Probe {
    /// "Allowed", "Denied", "Unspecified", or what went wrong.
    pub access: String,
    /// Could "tell me when notifications change" be registered (`Err`: why not)?
    pub live_events: Result<(), String>,
    /// How many notifications wait in Windows' list, by app (names only).
    pub per_app: Vec<(String, usize)>,
    /// How long reading the whole list (every notification's words and app) took the first time.
    pub read_ms: u64,
    /// How long listing them again and reading only their words took (what a look costs afterwards).
    pub again_ms: u64,
}

/// Asks Windows directly, once: access, live events, the list. Reads no file and writes none. **Blocks** (up to
/// several seconds): for a diagnostic, never the UI thread.
pub fn probe() -> Probe {
    use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    let mut out = Probe { access: String::new(), live_events: Err("not tried".into()), per_app: Vec::new(), read_ms: 0, again_ms: 0 };
    let l = match UserNotificationListener::Current() {
        Ok(l) => l,
        Err(e) => {
            out.access = format!("unavailable: {}", e.message());
            return out;
        }
    };
    match wait!(l.RequestAccessAsync(), 4000) {
        Ok(a) => out.access = access_name(a).into(),
        Err(e) => out.access = e,
    }
    if out.access != "Allowed" {
        return out;
    }
    let handler = TypedEventHandler::<UserNotificationListener, UserNotificationChangedEventArgs>::new(|_, _| Ok(()));
    out.live_events = match l.NotificationChanged(&handler) {
        Ok(token) => l.RemoveNotificationChanged(token).map_err(|e| e.message()),
        Err(e) => Err(format!("{:#010x} {}", e.code().0, e.message())),
    };
    let start = std::time::Instant::now();
    if let Ok(list) = wait!(l.GetNotificationsAsync(NotificationKinds::Toast), 5000) {
        for n in list {
            let _ = n.Notification().and_then(|x| x.Visual()).and_then(|v| v.GetBinding(&KnownNotificationBindings::ToastGeneric()?)).and_then(|b| b.GetTextElements()).map(|t| t.into_iter().filter_map(|t| t.Text().ok()).count());
            let app = n.AppInfo().and_then(|i| i.DisplayInfo()).and_then(|d| d.DisplayName()).map(|s| s.to_string()).unwrap_or_else(|_| "Notification".into());
            match out.per_app.iter_mut().find(|a| a.0 == app) {
                Some(a) => a.1 += 1,
                None => out.per_app.push((app, 1)),
            }
        }
    }
    out.read_ms = start.elapsed().as_millis() as u64;
    let start = std::time::Instant::now();
    if let Ok(list) = wait!(l.GetNotificationsAsync(NotificationKinds::Toast), 5000) {
        for n in list {
            let _ = (n.Id(), n.CreationTime());
            let _ = n.Notification().and_then(|x| x.Visual()).and_then(|v| v.GetBinding(&KnownNotificationBindings::ToastGeneric()?)).and_then(|b| b.GetTextElements()).map(|t| t.into_iter().filter_map(|t| t.Text().ok()).count());
        }
    }
    out.again_ms = start.elapsed().as_millis() as u64;
    out.per_app.sort_by(|a, b| b.1.cmp(&a.1));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::center::{Gate, Kind};
    use std::sync::atomic::AtomicUsize;

    const T0: i64 = 1_800_000_000_000;

    fn at(s: u64) -> Stamp {
        Stamp { mono_ms: 1_000_000 + s * 1000, wall_ms: T0 + s as i64 * 1000 }
    }

    fn toast(id: u32, app: &str, created_s: i64, title: &str, body: &str) -> Toast {
        Toast { id, app_id: format!("com.example.{app}"), app: app.into(), created_ms: T0 + created_s * 1000, texts: vec![title.into(), body.into()], icon: None }
    }

    /// The service without its worker: lists are fed by hand.
    fn service(name: &str) -> (Notifications, Arc<AtomicUsize>, PathBuf) {
        crate::sandbox();
        let dir = std::env::temp_dir().join(format!("pixo-notify-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let woke = Arc::new(AtomicUsize::new(0));
        let w = woke.clone();
        let history = History::in_folder(&dir);
        history.set_keep_days(365);
        let (n, _) = Notifications::new(Arc::new(move || {
            w.fetch_add(1, Ordering::Relaxed);
        }), Arc::new(history));
        (n, woke, dir)
    }

    #[test]
    fn missing_display_name_uses_only_known_app_ids() {
        assert_eq!(display_for(None, "com.squirrel.Discord.Discord"), "Discord");
        assert_eq!(display_for(Some(" ".into()), "MSTeams_8wekyb3d8bbwe!MSTeams"), "Microsoft Teams");
        assert_eq!(display_for(None, "chrome://com.squirrel.Discord.Discord"), "Notification");
        assert_eq!(display_for(Some("Firefox".into()), "Chrome"), "Firefox");
        assert_eq!(display_for(None, "Brave"), "Brave");
    }

    #[test]
    fn browser_chats_keep_their_origin_and_respect_browser_mutes() {
        let (n, _, dir) = service("web-chat");
        n.shared.feed(at(0), Cause::Start, vec![]);
        let mut dm = toast(1, "Microsoft Edge", 1, "Ada", "Can you review?");
        dm.texts.push("https://discord.com/".into());
        n.shared.feed(at(1), Cause::Changed, vec![dm.clone()]);
        let entries = n.history().recent();
        assert_eq!(entries.len(), 1);
        let e = &entries[0];
        assert_eq!(e.body, "Can you review?");
        assert!(crate::notif_history::from_person(e));
        assert_eq!(crate::text::web_chat_url(&e.app), Some("https://discord.com/channels/@me"));
        assert!(n.take_events().iter().any(|evt| matches!(evt, NotifyEvent::Pop(p) if p.reply_id.as_deref() == Some(e.id.as_str()))));
        n.center(|c| c.set_app_mode("Microsoft Edge", AppMode::Off));
        dm.texts[1] = "Second question?".into();
        n.shared.feed(at(2), Cause::Changed, vec![dm]);
        assert!(n.take_events().is_empty());
        assert_eq!(n.history().recent().len(), 1);
        n.history().flush(2000);
        drop(n);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn browser_origin_labels_reach_flow_and_the_banner_once() {
        let (n, _, dir) = service("web-chat-label");
        n.shared.feed(at(0), Cause::Start, vec![]);
        let mut dm = toast(1, "Brave", 1, "Ada", "Quick question");
        dm.texts.push("web.whatsapp.com • Brave".into());
        n.shared.feed(at(1), Cause::Changed, vec![dm.clone()]);
        n.shared.feed(at(2), Cause::Changed, vec![dm]);
        let entries = n.history().recent();
        assert_eq!(entries.len(), 1);
        assert!(crate::notif_history::from_person(&entries[0]));
        assert_eq!(entries[0].body, "Quick question");
        assert_eq!(n.take_events().iter().filter(|event| matches!(event, NotifyEvent::Pop(p) if p.reply_id.as_deref() == Some(&entries[0].id))).count(), 1);
        n.history().flush(2000);
        drop(n);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_message_link_or_lookalike_domain_is_not_browser_attribution() {
        for footer in ["discord.com.evil.com", "https://evil.com/?discord.com", "fake.slack.com.evil", "teams.microsoft.com:not-a-host"] {
            let mut lines = vec!["Sam".into(),"Hello".into(),footer.into()];
            assert!(crate::text::attributed_chat("Google Chrome", &mut lines).is_none());
            assert_eq!(lines.len(), 3);
        }
        let mut lines = vec!["Sam".into(),"discord.com".into()];
        assert!(crate::text::attributed_chat("Firefox", &mut lines).is_none());
        lines.push("teams.microsoft.com".into());
        assert!(crate::text::attributed_chat("Calculator", &mut lines).is_none());
        assert_eq!(crate::text::attributed_chat("Google Chrome", &mut lines).as_deref(), Some("Teams · Web · Google Chrome"));
    }

    #[test]
    fn reply_target_tracks_the_stored_dm_not_the_latest_toast() {
        let (n, _, dir) = service("chat-reply");
        n.shared.feed(at(0), Cause::Start, vec![]);
        let sam = toast(1,"Discord",1,"Sam","Can you check my code?");
        n.shared.feed(at(1), Cause::Poll, vec![sam.clone()]);
        let target = n.take_events().into_iter().find_map(|e| match e {
            NotifyEvent::Pop(p) => p.reply_id,
            _ => None,
        }).expect("reply target");
        n.shared.feed(at(3), Cause::Poll, vec![sam,toast(2,"Discord",3,"Alex","What about the offer?")]);
        let entries = n.history().recent();
        assert_eq!(entries[1].id,target);
        assert_eq!(entries[1].title,"Sam");
        assert_eq!(n.destination(&entries[1]), Some(Destination::Source("com.example.Discord".into())));
        let mut stale = entries[1].clone();
        stale.at_ms += 1;
        assert_eq!(n.destination(&stale), None);
        assert!(entries.iter().all(crate::notif_history::from_person));
        n.history().flush(2000);
        drop(n);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn messenger_template_app_prefix_keeps_the_sender_for_replies() {
        let (n, _, dir) = service("app-prefix");
        n.shared.feed(at(0), Cause::Start, vec![]);
        let mut t = toast(1, "Discord", 1, "Discord", "Sam");
        t.texts.push("Hello!".into());
        n.shared.feed(at(1), Cause::Changed, vec![t.clone()]);
        let entries = n.history().recent();
        assert_eq!(entries[0].title, "Sam");
        assert_eq!(entries[0].body, "Hello!");
        assert!(n.take_events().iter().any(|e| matches!(e,
            NotifyEvent::Pop(p) if p.reply_id.as_ref() == Some(&entries[0].id))));
        n.shared.feed(at(2), Cause::Changed, vec![t]);
        assert!(n.take_events().is_empty());
        n.history().flush(2000);
        drop(n);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn discord_updates_reach_flow_while_the_panel_is_open() {
        let (n,_,dir)=service("chat-update");
        let a=toast(1,"Discord",-3600,"Sam","hello");
        n.shared.feed(at(0),Cause::Start,vec![toast(2,"Mail",-8,"Test","later"),a.clone()]);
        assert_eq!(n.history().recent().len(),2);
        n.center(|c|c.set_gate(Gate{panel_open:true,..Gate::default()}));
        let mut chat=a;
        chat.texts.push("meet at 7?".into());
        n.shared.feed(at(2),Cause::Poll,vec![chat.clone()]);
        n.shared.feed(at(4),Cause::Poll,vec![chat]);
        let list=n.history().recent();
        assert_eq!(list.len(),3);
        assert_eq!((list[0].body.as_str(),list[0].at_ms),("meet at 7?",T0+2000));
        n.history().flush(2000);
        drop(n);
        let _=std::fs::remove_dir_all(dir);
    }

    #[test]
    fn only_the_matching_unread_transition_is_covered_by_a_discord_toast() {
        let (n, _, dir) = service("discord-pairing");
        n.shared.feed(at(0), Cause::Start, vec![toast(1, "Discord", 0, "Sam", "Old")]);
        assert!(!lock(&n.shared.state).take_discord_toast("Sam", at(1).mono_ms));
        let first = toast(2, "Discord", 2, "Sam", "Lunch?");
        n.shared.feed(at(2), Cause::Changed, vec![first.clone()]);
        n.shared.feed(at(3), Cause::Poll, vec![first]);
        {
            let mut st = lock(&n.shared.state);
            assert!(!st.take_discord_toast("Alex", at(3).mono_ms));
            assert!(st.take_discord_toast("Sam", at(3).mono_ms));
            assert!(!st.take_discord_toast("Sam", at(4).mono_ms));
        }
        n.shared.feed(at(8), Cause::Changed, vec![toast(2, "Discord", 2, "Sam", "Ready?")]);
        assert!(!lock(&n.shared.state).take_discord_toast("Sam", at(13).mono_ms));
        n.history().flush(2000);
        drop(n);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_list_becomes_events_and_history() {
        let (n, woke, dir) = service("events");
        // what waits in Windows as Pixo starts: kept, never shown
        n.shared.feed(at(0), Cause::Start, vec![toast(1, "Mail", -60, "Invoice", "from before")]);
        assert_eq!(n.take_events(), [NotifyEvent::Kept { app: "Mail".into(), app_id: "com.example.Mail".into(), time_ms: T0 - 60_000, reason: Reason::Baseline }]);
        // a new one pops; the UI is woken once per look
        let before = woke.load(Ordering::Relaxed);
        let list = vec![toast(1, "Mail", -60, "Invoice", "from before"), toast(2, "WhatsApp", 9, "Alex", "hello")];
        assert!(n.shared.feed(at(10), Cause::Changed, list.clone()));
        assert_eq!(woke.load(Ordering::Relaxed), before + 1);
        let events = n.take_events();
        assert!(matches!(&events[..], [NotifyEvent::Pop(p)] if p.kind == Kind::Message && p.sender == "Alex" && p.toast_id == Some(2)));
        // the same list again: nothing, nobody woken
        assert!(!n.shared.feed(at(12), Cause::Poll, list));
        assert!(n.take_events().is_empty() && woke.load(Ordering::Relaxed) == before + 1);
        // held back by Focus: kept, and told why; dismissed in Windows: gone
        n.center(|c| c.set_gate(Gate { focus: true, ..Gate::default() }));
        n.shared.feed(at(20), Cause::Changed, vec![toast(1, "Mail", -60, "Invoice", "from before"), toast(3, "Mail", 19, "Hello", "there")]);
        assert_eq!(n.take_events(), [NotifyEvent::Kept { app: "Mail".into(), app_id: "com.example.Mail".into(), time_ms: T0 + 19_000, reason: Reason::Focus }, NotifyEvent::Gone(2)]);
        assert_eq!(n.center(|c| c.take_held()), ["Mail"]);
        // all three are in the history, by their own time
        assert_eq!(n.history().recent().iter().map(|e| e.title.as_str()).collect::<Vec<_>>(), ["Hello", "Alex", "Invoice"]);
        drop(n);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn audio_only_does_not_silence_discord_and_the_reply_points_to_the_saved_dm() {
        let (n, _, dir) = service("audio-dm");
        n.shared.feed(at(0), Cause::Start, vec![]);
        let apps = vec![r"C:\Apps\Discord.exe".to_owned()];
        n.calls(|c, _| {
            c.on_capture(at(1).mono_ms, &apps, &|_| true);
            c.on_capture(at(2).mono_ms, &apps, &|_| true);
            assert!(c.on_call() && c.auto_open_start().is_none());
        });
        let dm = toast(5, "Discord", 20, "Sam", "Are you still there?");
        n.shared.feed(at(20), Cause::Poll, vec![dm.clone()]);
        let list = n.history().recent();
        assert_eq!(list.len(), 1);
        assert!(matches!(&n.take_events()[..], [NotifyEvent::Pop(p)] if p.reply_id.as_ref()==Some(&list[0].id)));
        n.shared.feed(at(21), Cause::Poll, vec![dm]);
        assert!(n.take_events().is_empty());
        n.history().flush(2000);
        drop(n);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_call_notice_rings_instead_of_popping() {
        let (n, _, dir) = service("ring");
        n.shared.feed(at(0), Cause::Start, vec![]);
        n.shared.feed(at(10), Cause::Changed, vec![toast(1, "WhatsApp", 10, "Alex", "Incoming voice call")]);
        assert_eq!(n.take_events(), [NotifyEvent::Call(CallEvent::RingStarted { app: "WhatsApp".into(), who: "Alex".into() })]);
        assert!(n.calls(|c, _| c.ringing()));
        // while it rings its app's other news waits; "Missed call" ends the ring and is kept as a message
        n.shared.feed(at(12), Cause::Changed, vec![toast(2, "WhatsApp", 12, "Sam", "hi")]);
        assert!(matches!(&n.take_events()[..], [NotifyEvent::Kept { reason: Reason::CallHolds, .. }, NotifyEvent::Gone(1)]));
        n.shared.feed(at(20), Cause::Changed, vec![toast(3, "WhatsApp", 20, "Alex", "Missed voice call")]);
        let events = n.take_events();
        assert_eq!(events[0], NotifyEvent::Call(CallEvent::RingStopped));
        assert!(!n.calls(|c, _| c.ringing()));
        // the ring is over: the app's notifications pop again
        n.shared.feed(at(30), Cause::Changed, vec![toast(4, "WhatsApp", 30, "Sam", "you there")]);
        assert!(matches!(&n.take_events()[..], [NotifyEvent::Pop(_), ..]));
        // in a game a call notice starts no ring
        n.center(|c| c.set_gate(Gate { game: true, ..Gate::default() }));
        n.shared.feed(at(200), Cause::Changed, vec![toast(5, "WhatsApp", 200, "Alex", "Incoming voice call")]);
        assert!(matches!(&n.take_events()[..], [NotifyEvent::Kept { reason: Reason::Game, .. }, ..]));
        assert!(!n.calls(|c, _| c.ringing()));
        drop(n);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn own_alerts_scripts_flashes_and_app_modes() {
        let (n, _, dir) = service("own");
        n.shared.feed(at(0), Cause::Start, vec![]);
        let file = PathBuf::from(r"C:\Downloads\a.zip");
        assert!(n.alert_with_file(OwnAlert { kind: "download".into(), title: "Download complete".into(), body: "a.zip".into(), force: false }, Some(&file)).is_pop());
        assert_eq!(n.destination(&n.history().recent()[0]), Some(Destination::Download(file)));
        assert!(n.alert(OwnAlert { kind: "volume".into(), title: "Volume".into(), body: "40%".into(), force: false }).is_pop());
        assert!(n.script(ScriptNotice { text: "Build done".into(), icon: "ok".into(), ..ScriptNotice::default() }).is_pop());
        assert_eq!(n.history().recent().iter().map(|e| (e.app.as_str(), e.title.as_str())).collect::<Vec<_>>(), [("Pixo", "Download complete")]);
        // Off: neither shown nor kept, its flashes neither, and remembered with the history's marks
        n.set_app_mode("Steam", AppMode::Off);
        n.shared.feed(at(10), Cause::Changed, vec![toast(1, "Steam", 10, "Sale", "now")]);
        n.shared.flash(at(30), Flash { hwnd: 5, exe: r"C:\Games\steam.exe".into(), app: "Steam".into(), ..Flash::default() });
        assert!(n.take_events().is_empty() && n.history().is_muted("steam") && n.history().recent().len() == 1);
        n.shared.flash(at(40), Flash { hwnd: 6, exe: r"C:\x\setup.exe".into(), app: "Setup".into(), title: "Setup".into(), ..Flash::default() });
        assert!(matches!(&n.take_events()[..], [NotifyEvent::Pop(p)] if p.kind == Kind::Attention && p.hwnd == 6));
        assert_eq!(n.status(), "starting");
        drop(n);
        let _ = std::fs::remove_dir_all(dir);
    }
}
