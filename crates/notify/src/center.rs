//! The one place that decides whether something pops up. Everything that could raise a pop-up (a toast seen by the
//! listener, a taskbar flash, a script's notice, one of Pixo's own alerts) is an [`Event`] handed to
//! [`NotificationCenter::decide`], which answers [`Decision::Pop`], [`Decision::HistoryOnly`] or [`Decision::Drop`]
//! with the reason. It reads no clock, no file and no window: time comes in with the event, so every rule is tested.
//!
//! What makes a phantom pop-up impossible here:
//! - identity: a toast is its listener id + app + creation time; the same one with the same words is never news again,
//!   whatever Windows' list does (a toast missing from one listing is remembered, not forgotten);
//! - a baseline: nothing pops before a first look, and everything present at that first look (start, access granted)
//!   was already there: history at most;
//! - freshness: a new toast pops only if Windows created it within the last few minutes, by a clock checked against
//!   a monotonic one (a changed clock falls back to "it wasn't there a moment ago");
//! - update or new: a rewritten toast pops only for a chat's new message (the new part), never for a progress count
//!   or a text that merely grew;
//! - one news, one pop-up: a taskbar flash and a toast for the same app within a few seconds are the same news, and a
//!   window that keeps flashing pops once;
//! - repeats: the same words from the same app again (every boot, every sync) are history, not news;
//! - gates: Focus, a meeting, full screen, presenting, a game, a locked PC, an app set to Quiet or Off, the app
//!   you're already in: all checked here, for every path.

use crate::text::{self, fnv64, squash, SenseKind};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;

/// When something was seen: a clock that only goes forward (milliseconds, sleep included) and the wall clock (Unix
/// milliseconds, UTC).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stamp {
    pub mono_ms: u64,
    pub wall_ms: i64,
}

/// A toast as Windows lists it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Toast {
    /// The listener's id for it.
    pub id: u32,
    /// The app's id (AppUserModelId), "" when Windows doesn't say.
    pub app_id: String,
    /// The app's display name.
    pub app: String,
    /// When Windows created it (Unix milliseconds, UTC).
    pub created_ms: i64,
    /// Its text elements, in order, as they came.
    pub texts: Vec<String>,
    /// The app's logo saved as a file, when it has one.
    pub icon: Option<PathBuf>,
}

/// A window flashed its taskbar button.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Flash {
    pub hwnd: isize,
    /// The window's program (full path), "" when unknown.
    pub exe: String,
    /// The program's name as Windows describes it ("Discord").
    pub app: String,
    /// The window's title.
    pub title: String,
    /// It's the window in front.
    pub foreground: bool,
    /// It's one of Pixo's own windows.
    pub own: bool,
}

/// A notice from a script (`Pixo.exe --notify`), already cleaned.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ScriptNotice {
    #[serde(rename = "Text")]
    pub text: String,
    #[serde(rename = "Title", default)]
    pub title: Option<String>,
    #[serde(rename = "Icon", default)]
    pub icon: String,
    #[serde(rename = "Seconds", default)]
    pub seconds: f64,
}

/// One of Pixo's own alerts ("download", "battery", "reminder"…), raised by another service.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OwnAlert {
    pub kind: String,
    pub title: String,
    pub body: String,
    /// Shown whatever the gates say (low battery, focus on/off).
    pub force: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// A toast in the listener's list (decided against the last [`NotificationCenter::look`]).
    Toast(Toast),
    /// A toast left the list (dismissed, expired, cleared).
    Removed(u32),
    Flash(Flash),
    Script(ScriptNotice),
    Alert(OwnAlert),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub at: Stamp,
    pub what: What,
}

/// What a pop-up is about.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// An app telling you something.
    #[default]
    System,
    /// A person writing (a chat, a group, a channel).
    Message,
    /// An incoming call.
    Call,
    /// Something counting up (a download, an install).
    Progress,
    /// A window asking for attention (taskbar flash), with no words of its own.
    Attention,
    /// A notice from a script.
    Script,
    /// One of Pixo's own alerts.
    Alert,
}

/// A pop-up to show: plain fields, the UI decides how it looks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PopUp {
    pub kind: Kind,
    pub app: String,
    pub app_id: String,
    /// The program's path, when known (a flash).
    pub exe: Option<String>,
    pub icon: Option<PathBuf>,
    pub title: String,
    pub body: String,
    /// Who wrote it (a message), else "".
    pub sender: String,
    /// The group or channel it was said in.
    pub conversation: Option<String>,
    /// When it happened (Unix milliseconds).
    pub time_ms: i64,
    /// Exact stored chat record for an explicit Reply action.
    pub reply_id: Option<String>,
    pub toast_id: Option<u32>,
    /// Match the exact version of a Windows notification when the UI dequeues it.
    pub toast_version: u64,
    pub observed_ms: u64,
    /// The window to bring up on a click (a flash), else 0.
    pub hwnd: isize,
    /// A sign-in code found in it (digits).
    pub code: Option<String>,
    pub link: Option<String>,
    /// A meeting link (Teams, Zoom, Meet, Webex).
    pub join_url: Option<String>,
    pub urgent: bool,
    pub mention: bool,
    pub promo: bool,
    /// Should it make a sound (not for a flood, an offer, or a second one within two seconds).
    pub sound: bool,
    /// The same notification, rewritten: change the card on screen rather than raise a new one.
    pub update: bool,
    /// How many in a row from this app in the last seconds (1 for the first).
    pub count: u32,
    /// A "needs your attention" pop-up for this app went up a moment ago: this one takes its place.
    pub replaces_attention: bool,
    /// One of Windows' wordy alerts in a few words (English keys to translate): title, line under it.
    pub brief: Option<(String, Option<String>)>,
    /// A script's notice: "ok", "fail", "warn" or "info"; one of Pixo's alerts: its kind.
    pub tag: String,
    /// How long the sender asked it to stay (a script), else 0.
    pub seconds: f64,
}

/// Why something didn't pop up (or wasn't even kept).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    /// The same toast with the same words as last time.
    Unchanged,
    /// It was already there at the first look (start, or access just granted).
    Baseline,
    /// Already there at the first look, and older than what the last run had recorded.
    KnownBefore,
    /// Created too long ago to be news (after sleep, a late delivery).
    Stale,
    /// The clock changed and the list hadn't been looked at for a while: no telling how old it is.
    ClockChanged,
    /// No words at all, or only the app's own name.
    Empty,
    /// "New notification": words that say nothing.
    Placeholder,
    /// Pixo's own.
    Own,
    AppOff,
    AppQuiet,
    /// Muted for an hour from its card.
    AppMutedForNow,
    /// The same words from the same app again.
    Repeat,
    /// The same text, longer or shorter (an app rewriting its own notification).
    Rewrite,
    /// Only the numbers changed.
    Progress,
    /// The same news came by another path a moment ago.
    Duplicate,
    /// The window has been flashing all along.
    StillFlashing,
    /// It's from the app you're in.
    InFront,
    AlertsOff,
    Focus,
    Meeting,
    FullScreen,
    Presenting,
    Game,
    Locked,
    PanelOpen,
    /// The app is flooding (four or more in a minute and a half).
    Flood,
    /// An offer or a newsletter.
    Promo,
    /// Its app is ringing or on a call: the call's card stays in front.
    CallHolds,
    /// Pixo already says it in its own way (a screenshot, "Copied", the mic in use).
    Covered,
    /// A toast leaving the list is never news.
    Removed,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Decision {
    Pop(Box<PopUp>),
    /// Kept in the history, not shown.
    HistoryOnly(Reason),
    /// Neither shown nor kept.
    Drop(Reason),
}

impl Decision {
    pub fn is_pop(&self) -> bool {
        matches!(self, Decision::Pop(_))
    }
    /// It just happened (shown, or held back by a gate or a setting): not something old, already there, or said before.
    pub fn fresh(&self) -> bool {
        match self {
            Decision::Pop(_) => true,
            Decision::HistoryOnly(r) => !matches!(r, Reason::Baseline | Reason::Stale | Reason::ClockChanged | Reason::Repeat | Reason::Rewrite),
            Decision::Drop(_) => false,
        }
    }
    /// "pop", "kept (Focus)", "dropped (Stale)": for the log.
    pub fn label(&self) -> String {
        match self {
            Decision::Pop(p) if p.update => "pop (update)".into(),
            Decision::Pop(_) => "pop".into(),
            Decision::HistoryOnly(r) => format!("kept ({r:?})"),
            Decision::Drop(r) => format!("dropped ({r:?})"),
        }
    }
}

/// Why the list is being looked at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cause {
    /// The first look of this run.
    Start,
    /// Notification access was just granted (again).
    AccessGranted,
    /// Windows said something changed.
    Changed,
    /// The slow look.
    Poll,
    /// Back from sleep, or unlocked.
    Resume,
}

/// How an app's notifications come in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AppMode {
    #[default]
    Show,
    /// Kept, never popped.
    Quiet,
    /// Neither shown nor kept.
    Off,
}

/// What's going on around the notch (set by the app whenever it changes).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gate {
    /// Focus / Do not disturb.
    pub focus: bool,
    pub meeting: bool,
    /// A full-screen app hides the notch.
    pub fullscreen: bool,
    pub presenting: bool,
    pub game: bool,
    pub locked: bool,
    /// The control center is open.
    pub panel_open: bool,
    /// The app ringing, on a call, or just declined ([`text::chat_app_key`] of its name): its other news waits.
    /// (The notifications service fills it from its [`crate::calls::Calls`].)
    pub call_app: Option<String>,
}

/// The window in front.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Front {
    pub exe: String,
    pub name: String,
}

/// The numbers and switches behind the decisions.
#[derive(Clone, Debug, PartialEq)]
pub struct Rules {
    /// Notifications pop up at all.
    pub alerts: bool,
    /// Calm: offers and floods are kept, not shown.
    pub calm: bool,
    /// Taskbar flashes pop up as "needs your attention".
    pub flash_alerts: bool,
    /// A toast from the app in front isn't shown.
    pub skip_in_front: bool,
    /// Pixo shows screenshots, "Copied" and the mic / camera itself: the apps' own notices about them aren't shown.
    pub own_screenshot: bool,
    pub own_copied: bool,
    pub own_privacy: bool,
    /// How old a toast may be and still be news.
    pub fresh_ms: u64,
    /// A flash and a toast this close are the same news.
    pub cross_ms: u64,
    /// The same words again from a chat (or from Windows itself) within this many seconds are a repeat.
    pub repeat_chat_s: i64,
    /// The same words again from any other app within this many seconds are a repeat.
    pub repeat_app_s: i64,
    /// A window must stop flashing for this long before its next flash is news.
    pub flash_quiet_ms: u64,
    /// The same alert of Pixo's own within this long is one alert.
    pub own_repeat_ms: u64,
    /// Names and ids that are Pixo itself (compared without case or punctuation).
    pub own_apps: Vec<String>,
}

impl Default for Rules {
    fn default() -> Self {
        Rules {
            alerts: true,
            calm: true,
            flash_alerts: true,
            skip_in_front: true,
            own_screenshot: true,
            own_copied: true,
            own_privacy: true,
            fresh_ms: 180_000,
            cross_ms: 8_000,
            repeat_chat_s: 120,
            repeat_app_s: 36 * 3600,
            flash_quiet_ms: 60_000,
            own_repeat_ms: 30_000,
            own_apps: vec!["Pixo".into()],
        }
    }
}

/// What's kept from one run to the next (`notifications-marks.json`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Marks {
    /// The newest creation time of any toast ever looked at (Unix milliseconds).
    #[serde(default)]
    pub high_water_ms: i64,
    /// Words already shown: (key, when in Unix seconds).
    #[serde(default)]
    pub shown: Vec<(String, i64)>,
}

/// What one look at the list led to.
#[derive(Debug, Default)]
pub struct Looked {
    /// Every toast that was new or changed, with what was decided for it.
    pub decided: Vec<(Toast, Decision)>,
    /// Toasts that left the list since the last look.
    pub gone: Vec<u32>,
}

struct Known {
    app: u64,
    created: i64,
    hash: u64,
    text: String,
    gone: Option<u64>,
}

#[derive(Default)]
struct Recent {
    pop_ms: u64,
    pop_text: String,
    rush: VecDeque<u64>,
    burst: u32,
}

/// See the module's description. Not thread-safe by itself: its owner (the notifications service) keeps it behind a lock.
pub struct NotificationCenter {
    rules: Rules,
    gate: Gate,
    modes: HashMap<String, AppMode>,
    muted_until: HashMap<String, u64>,
    front: Option<Front>,
    my_name: Option<String>,

    known: HashMap<u32, Known>,
    prints: VecDeque<u64>,
    print_set: HashSet<u64>,
    high_water: i64,
    shown: HashMap<u64, i64>,
    dirty: bool,

    looked: Option<Stamp>,
    unlocked: Option<Stamp>,
    live: bool,
    gap_ms: u64,
    clock_ok: bool,

    recent: HashMap<String, Recent>,
    toast_seen: VecDeque<(u64, String, String)>,
    attention: VecDeque<(u64, String, String)>,
    flashes: HashMap<isize, u64>,
    last_pop_ms: Option<u64>,
    own_seen: HashMap<u64, u64>,
    held: Vec<String>,
}

impl Default for NotificationCenter {
    fn default() -> Self {
        Self::new(Rules::default())
    }
}

const FUTURE_MS: i64 = 60_000;
const KEEP_GONE_MS: u64 = 3_600_000;
const MAX_PRINTS: usize = 2048;
const MAX_SHOWN: usize = 512;

fn stem(exe: &str) -> &str {
    let file = exe.rsplit(['\\', '/']).next().unwrap_or(exe);
    file.rsplit_once('.').map_or(file, |(s, _)| s)
}

/// Is a toast's app (its name and id) the program with this file name and description?
pub(crate) fn apps_match(name: &str, id: &str, exe_stem: &str, exe_name: &str) -> bool {
    let (n, i, s, d) = (squash(name), squash(id), squash(exe_stem), squash(exe_name));
    if s.len() >= 3 && (i.contains(&s) || n.contains(&s)) {
        return true;
    }
    if d.len() >= 3 && n.len() >= 3 && (n.contains(&d) || d.contains(&n)) {
        return true;
    }
    let (a, b) = (text::chat_app_key(name), text::chat_app_key(if exe_name.is_empty() { exe_stem } else { exe_name }));
    a == b && ["discord", "slack", "teams", "whatsapp", "telegram", "signal", "messenger", "zoom", "skype"].contains(&a.as_str())
}

fn update_action(words: &str) -> bool {
    // Require a concrete action or state. A percentage or a bare mention of
    // "update" is not enough to promote a progress notification.
    if crate::rx::rx!(r"\b(?:لا (?:يوجد|توجد) تحديث(?:ات)?|التحديث غير (?:متاح|مطلوب|جاهز)|no (?:new |more |further |pending |software |app |security )*updates?|not (?:yet )?(?:available|required|ready)|up to date|aucune (?:nouvelle )?mise à jour|pas de (?:nouvelle )?mise à jour|pas (?:disponible|requise)|no (?:hay |se requiere )?(?:una )?(?:nueva )?actualizaci[oó]n|ninguna actualizaci[oó]n|kein(?:e)? (?:neues? )?updates?|nicht (?:verfügbar|erforderlich))\b").is_match(words) {
        return false;
    }
    crate::rx::rx!(r"\b(?:(?:ال)?تحديث (?:جديد )?(?:متاح|جاهز|مطلوب)|(?:software |app |security )?updates? (?:is |are )?(?:now )?(?:available|ready|required)|restart (?:now )?(?:to )?(?:finish|complete|install|apply) (?:the |an |this )?updates?|mise à jour (?:disponible|prête|requise)|actualizaci[oó]n (?:disponible|lista|necesaria)|update (?:verfügbar|erforderlich))\b").is_match(words)
}

/// The notification's title and the rest of its words, as Pixo 2 read them: the first non-empty text, then the others.
pub(crate) fn title_body(t: &Toast) -> (String, String) {
    let mut said = t.texts.iter().filter(|t| !t.trim().is_empty());
    let mut title = said.next().cloned().unwrap_or_default();
    // Some Windows templates prepend the app before the sender. Use the
    // same identity for detection, rewrite comparison, history and replies.
    if text::is_messenger(&t.app) && title.trim().eq_ignore_ascii_case(t.app.trim())
        && said.clone().take(2).count() == 2 {
        title = said.next().cloned().unwrap_or_default();
    }
    (title, said.cloned().collect::<Vec<_>>().join(" · "))
}

/// Is this kind of alert of Pixo's own worth looking back on (kept in the history when shown or held back)?
pub fn kept_alert(kind: &str) -> bool {
    matches!(kind, "download" | "download-failed" | "battery" | "reminder" | "timer" | "strain" | "full-charge" | "smart-charge" | "smart-drain") || kind.starts_with("app-alert:")
}

fn digits_only_change(old: &str, new: &str) -> bool {
    let strip = |s: &str| s.chars().filter(|c| !c.is_ascii_digit()).collect::<String>();
    old != new && old.chars().any(|c| c.is_ascii_digit()) && strip(old) == strip(new)
}

impl NotificationCenter {
    /// Instant.
    pub fn new(rules: Rules) -> Self {
        NotificationCenter {
            rules,
            gate: Gate::default(),
            modes: HashMap::new(),
            muted_until: HashMap::new(),
            front: None,
            my_name: None,
            known: HashMap::new(),
            prints: VecDeque::new(),
            print_set: HashSet::new(),
            high_water: 0,
            shown: HashMap::new(),
            dirty: false,
            looked: None,
            unlocked: None,
            live: false,
            gap_ms: 0,
            clock_ok: true,
            recent: HashMap::new(),
            toast_seen: VecDeque::new(),
            attention: VecDeque::new(),
            flashes: HashMap::new(),
            last_pop_ms: None,
            own_seen: HashMap::new(),
            held: Vec::new(),
        }
    }

    // ───────────────────────────── what the app tells it (all instant) ─────────────────────────────

    pub fn rules(&self) -> &Rules {
        &self.rules
    }
    pub fn set_rules(&mut self, rules: Rules) {
        self.rules = rules;
    }
    pub fn gate(&self) -> &Gate {
        &self.gate
    }
    /// Focus ending hands back what was held: see [`Self::take_held`].
    pub fn set_gate(&mut self, gate: Gate) {
        self.gate = gate;
    }
    /// A pending Windows read can finish after unlock. Keep the boundary
    /// until a full scan started on the unlocked desktop has completed.
    pub fn session_locked(&mut self, locked: bool, at: Stamp) {
        if self.gate.locked && !locked {
            self.unlocked = Some(at);
        }
        self.gate.locked = locked;
    }
    /// See [`Gate::call_app`].
    pub fn set_call_app(&mut self, app: Option<String>) {
        self.gate.call_app = app;
    }
    /// The window in front (`None`: the desktop, or unknown).
    pub fn set_front(&mut self, front: Option<Front>) {
        if let Some(f) = &front {
            // (you went to it: its flashing is over)
            let st = stem(&f.exe).to_string();
            self.attention.retain(|(_, s, _)| *s != st);
        }
        self.front = front;
    }
    /// The user's first name, for "it's for you".
    pub fn set_my_name(&mut self, name: Option<String>) {
        self.my_name = name.filter(|n| n.trim().chars().count() >= 2);
    }
    /// Show, Quiet or Off for an app, by its display name.
    pub fn set_app_mode(&mut self, app: &str, mode: AppMode) {
        let key = app.trim().to_lowercase();
        if mode == AppMode::Show {
            self.modes.remove(&key);
        } else {
            self.modes.insert(key, mode);
        }
    }
    /// A queued toast can be replaced, removed, muted or read before it reaches the screen.
    pub fn may_show_unread(&mut self, now:u64)->bool {
        self.rules.alerts && self.app_mode("Discord")==AppMode::Show && !self.muted_now("Discord","discord",now)
            && self.gated(false).is_none() && self.gate.call_app.as_deref() != Some("discord")
            && (!self.rules.skip_in_front
                || !self.front.as_ref().is_some_and(|f| apps_match("Discord","",stem(&f.exe),&f.name))
                || crate::discord::viewing_server())
    }

    pub fn still_showable(&mut self, p: &PopUp, now: u64) -> bool {
        now.saturating_sub(p.observed_ms) < 8000 && self.still_current(p, now)
    }

    /// Once displayed, duration belongs to the UI. The source, version and
    /// suppression rules still have to match until the notice leaves.
    pub fn still_current(&mut self, p: &PopUp, now: u64) -> bool {
        let Some(id) = p.toast_id else { return false };
        if !self.rules.alerts
            || self.mode_of(&p.app, "") != AppMode::Show || self.muted_now(&p.app, "", now)
            || self.gated(p.kind == Kind::Call).is_some() {
            return false;
        }
        if self.rules.skip_in_front && self.front.as_ref().is_some_and(|f| !crate::calls::is_browser(&f.exe)
            && apps_match(&p.app, &p.app_id, stem(&f.exe), &f.name))
            && !(p.app.eq_ignore_ascii_case("Discord") && p.kind == Kind::Message
                && p.conversation.is_none() && crate::discord::viewing_server()) {
            return false;
        }
        self.known.get(&id).is_some_and(|k| k.gone.is_none() && k.created == p.time_ms && k.hash == p.toast_version)
    }

    pub fn app_mode(&self, app: &str) -> AppMode {
        self.modes.get(&app.trim().to_lowercase()).copied().unwrap_or_default()
    }
    /// "Mute 1 h" on a card: kept, not shown, until `until_mono_ms` (0 lifts it).
    pub fn mute_until(&mut self, app: &str, until_mono_ms: u64) {
        let key = app.trim().to_lowercase();
        if until_mono_ms == 0 {
            self.muted_until.remove(&key);
        } else {
            self.muted_until.insert(key, until_mono_ms);
        }
    }
    /// The apps whose news was held by Focus since the last call, in order (one entry per held notification).
    pub fn take_held(&mut self) -> Vec<String> {
        std::mem::take(&mut self.held)
    }

    // ───────────────────────────── from one run to the next ─────────────────────────────

    /// What to save. Instant.
    pub fn marks(&self) -> Marks {
        let mut shown: Vec<(String, i64)> = self.shown.iter().map(|(k, at)| (format!("{k:016x}"), *at)).collect();
        shown.sort_by_key(|(_, at)| *at);
        Marks { high_water_ms: self.high_water, shown }
    }

    /// True once since the marks last changed (time to save them).
    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    /// What was saved by the last run. A mark from the future (the clock was wrong then) is not believed. Instant.
    pub fn restore(&mut self, marks: Marks, now_wall_ms: i64) {
        self.high_water = if marks.high_water_ms > now_wall_ms + FUTURE_MS { now_wall_ms } else { marks.high_water_ms.max(0) };
        let now_s = now_wall_ms / 1000;
        let oldest = now_s - self.rules.repeat_app_s.max(self.rules.repeat_chat_s);
        self.shown = marks.shown.iter().filter(|(_, at)| *at <= now_s + 60 && *at >= oldest).filter_map(|(k, at)| u64::from_str_radix(k, 16).ok().map(|k| (k, *at))).collect();
    }

    // ───────────────────────────── looking at Windows' list ─────────────────────────────

    /// The whole list as Windows gives it now. The first look ever, and one after access was granted, are baselines:
    /// nothing in them pops. Instant (no I/O).
    pub fn look(&mut self, at: Stamp, cause: Cause, toasts: Vec<Toast>) -> Looked {
        self.begin_look(at, cause);
        let mut out = Looked::default();
        let mut present = HashSet::with_capacity(toasts.len());
        // Windows does not guarantee order. Compare the startup batch against the
        // previous run's watermark, never against a newer sibling in the same batch.
        let mut toasts=toasts;
        if !self.live {toasts.sort_by_key(|t| t.created_ms);}
        for t in toasts {
            present.insert(t.id);
            let prior = self.known.get(&t.id).filter(|k| k.created==t.created_ms &&
                k.app==fnv64(&[&t.app_id,&t.app]) && text::is_messenger(&t.app)).map(|k| k.text.clone());
            let ev = Event { at, what: What::Toast(t) };
            let d = self.decide(&ev);
            if d != Decision::Drop(Reason::Unchanged) {
                if let What::Toast(mut t) = ev.what {
                    // The history copy needs the time of the new words. Keep the original
                    // Windows timestamp for identity and suppression in self.known.
                    if let Some(old)=prior.filter(|_| d.fresh() && !matches!(d,Decision::Drop(_))) {
                        t.created_ms=at.wall_ms;
                        let (title,body)=title_body(&t);
                        if let Some(extra)=format!("{title}\n{body}").strip_prefix(&old).and_then(|s|s.strip_prefix(" · ")) {
                            t.texts=vec![title,extra.to_owned()];
                        }
                    }
                    out.decided.push((t, d));
                }
            }
        }
        for (id, k) in self.known.iter_mut() {
            if !present.contains(id) && k.gone.is_none() {
                k.gone = Some(at.mono_ms);
                out.gone.push(*id);
            }
        }
        // (kept an hour after it left: a listing that misses it for a moment doesn't make it new again)
        self.known.retain(|_, k| k.gone.is_none_or(|g| at.mono_ms.saturating_sub(g) < KEEP_GONE_MS));
        if self.unlocked.is_some_and(|u| at.mono_ms >= u.mono_ms &&
            (matches!(cause, Cause::Resume) || at.mono_ms - u.mono_ms > self.rules.fresh_ms)) {
            self.unlocked = None;
        }
        self.looked = Some(at);
        out
    }

    fn begin_look(&mut self, at: Stamp, cause: Cause) {
        match self.looked {
            Some(prev) if !matches!(cause, Cause::Start | Cause::AccessGranted) => {
                self.live = true;
                self.gap_ms = at.mono_ms.saturating_sub(prev.mono_ms);
                // the wall clock moved as much as the monotonic one since the last look (within half a minute)
                self.clock_ok = ((at.wall_ms - prev.wall_ms) - self.gap_ms as i64).abs() <= 30_000;
            }
            _ => {
                self.live = false;
                self.gap_ms = 0;
                self.clock_ok = true;
            }
        }
    }

    // ───────────────────────────── the decision ─────────────────────────────

    /// Does this pop up? Pure: no clock, no file, no window is read; the same events always give the same answers.
    /// A toast is judged against the last [`Self::look`] (before any look, nothing pops). Instant.
    pub fn decide(&mut self, event: &Event) -> Decision {
        let at = event.at;
        match &event.what {
            What::Removed(_) => Decision::Drop(Reason::Removed),
            What::Toast(t) => self.decide_toast(at, t),
            What::Flash(f) => self.decide_flash(at, f),
            What::Script(n) => self.decide_script(at, n),
            What::Alert(a) => self.decide_alert(at, a),
        }
    }

    fn raise_high_water(&mut self, created: i64, at: Stamp) {
        if created > self.high_water && created <= at.wall_ms + FUTURE_MS {
            self.high_water = created;
            self.dirty = true;
        }
    }

    fn mode_of(&self, name: &str, exe_stem: &str) -> AppMode {
        if let Some(browser) = text::browser_of(name) {
            let inherited = self.mode_of(browser, "");
            if inherited == AppMode::Off { return AppMode::Off; }
            if inherited == AppMode::Quiet && self.app_mode(name) != AppMode::Off { return AppMode::Quiet; }
        }
        if let Some(m) = self.modes.get(&name.trim().to_lowercase()) {
            return *m;
        }
        // (a flash names the program, not the notification's app: "ms-teams" for "Microsoft Teams")
        if !exe_stem.is_empty() {
            return self.modes.iter().find(|(k, _)| apps_match(k, "", exe_stem, name)).map(|(_, m)| *m).unwrap_or_default();
        }
        AppMode::Show
    }

    /// Local app launch cues share the user's app and focus preferences.
    pub fn launch_allowed(&mut self, exe: &str, mono: u64) -> bool {
        self.rules.alerts && self.gated(false).is_none() && self.gate.call_app.is_none()
            && self.mode_of(exe, exe) == AppMode::Show && !self.muted_now(exe, exe, mono)
    }

    fn muted_now(&mut self, name: &str, exe_stem: &str, mono: u64) -> bool {
        self.muted_until.retain(|_, until| *until > mono);
        let key = name.trim().to_lowercase();
        self.muted_until.contains_key(&key) || text::browser_of(name).is_some_and(|b| self.muted_until.contains_key(&b.to_lowercase())) || (!exe_stem.is_empty() && self.muted_until.keys().any(|k| apps_match(k, "", exe_stem, name)))
    }

    fn is_own(&self, name: &str, id: &str) -> bool {
        let (n, i) = (squash(name), squash(id));
        self.rules.own_apps.iter().map(|o| squash(o)).any(|o| !o.is_empty() && (n == o || (!i.is_empty() && i.contains(&o))))
    }

    /// The gates every path goes through (`call`: a ringing call passes unless gaming or locked).
    fn gated(&self, call: bool) -> Option<Reason> {
        let g = &self.gate;
        if g.game {
            return Some(Reason::Game);
        }
        if g.locked {
            return Some(Reason::Locked);
        }
        if call {
            return None;
        }
        Some(if g.focus {
            Reason::Focus
        } else if g.meeting {
            Reason::Meeting
        } else if g.fullscreen {
            Reason::FullScreen
        } else if g.presenting {
            Reason::Presenting
        } else if g.panel_open {
            Reason::PanelOpen
        } else {
            return None;
        })
    }

    fn decide_toast(&mut self, at: Stamp, t: &Toast) -> Decision {
        use Decision::{Drop, HistoryOnly};
        let (title, body) = title_body(t);
        let parts: Vec<&str> = t.texts.iter().map(String::as_str).collect();
        let hash = fnv64(&parts);
        let app_h = fnv64(&[&t.app_id, &t.app]);
        let words = format!("{title}\n{body}");

        // ── which toast is this: one we know (same or rewritten), or a new one?
        let mut rewritten_from: Option<String> = None;
        match self.known.get_mut(&t.id) {
            Some(k) if k.app == app_h && k.created == t.created_ms => {
                k.gone = None;
                if k.hash == hash {
                    return Drop(Reason::Unchanged);
                }
                k.hash = hash;
                rewritten_from = Some(std::mem::replace(&mut k.text, words.clone()));
            }
            _ => {
                // new to this id (Windows may also give an old toast a new id: its print says so)
                let print = fnv64(&[&t.app_id, &t.app, &t.created_ms.to_string(), &format!("{hash:x}")]);
                self.known.insert(t.id, Known { app: app_h, created: t.created_ms, hash, text: words.clone(), gone: None });
                if !self.print_set.insert(print) {
                    return Drop(Reason::Unchanged);
                }
                self.prints.push_back(print);
                if self.prints.len() > MAX_PRINTS {
                    if let Some(old) = self.prints.pop_front() {
                        self.print_set.remove(&old);
                    }
                }
            }
        }
        let update = rewritten_from.is_some();

        // ── things that are never worth anything
        if title.trim().is_empty() && body.trim().is_empty() {
            return Drop(Reason::Empty);
        }
        let app = text::clean(&t.app);
        if body.trim().is_empty() && squash(&title) == squash(&app) {
            return Drop(Reason::Empty);
        }
        if body.trim().is_empty() && crate::rx::rx!(r"^(new notifications?|nouvelles? notifications?|nueva notificaci[óo]n|neue benachrichtigung|nuova notifica|notifications?)[.!…]*$").is_match(title.trim()) {
            return Drop(Reason::Placeholder);
        }
        if self.is_own(&t.app, &t.app_id) {
            return Drop(Reason::Own);
        }
        let mode = self.mode_of(&t.app, "");
        if mode == AppMode::Off {
            return Drop(Reason::AppOff);
        }

        // ── when did it happen?
        if !self.live {
            // the first look: it was already there
            if update {
                return HistoryOnly(Reason::Baseline);
            }
            let before = t.created_ms <= self.high_water;
            self.raise_high_water(t.created_ms, at);
            return if before { Drop(Reason::KnownBefore) } else { HistoryOnly(Reason::Baseline) };
        }
        if self.unlocked.is_some_and(|u| {
            at.mono_ms < u.mono_ms || t.created_ms < u.wall_ms &&
                (!update || self.looked.is_none_or(|last| last.mono_ms < u.mono_ms))
        }) {
            return HistoryOnly(Reason::Locked);
        }
        let fresh = self.rules.fresh_ms;
        if update {
            // rewritten at some point since the last look: news only if that look was a moment ago
            if self.gap_ms > fresh {
                return HistoryOnly(Reason::Stale);
            }
        } else {
            let age = at.wall_ms - t.created_ms;
            let by_age = self.clock_ok && age >= -FUTURE_MS && age <= fresh as i64;
            let by_watch = self.gap_ms <= fresh && (!self.clock_ok || age < -FUTURE_MS);
            self.raise_high_water(t.created_ms, at);
            if !by_age && !by_watch {
                return HistoryOnly(if self.clock_ok { Reason::Stale } else { Reason::ClockChanged });
            }
        }

        // ── what does it say?
        let (mut c_title, mut c_body) = (text::clean(&title), text::clean(&body));
        // the app's name as the title says nothing: the first line is the story then
        if c_title.is_empty() || c_title.eq_ignore_ascii_case(&app) {
            match c_body.find(" · ") {
                Some(dot) if dot > 0 => {
                    c_title = c_body[..dot].to_string();
                    c_body = c_body[dot + " · ".len()..].to_string();
                }
                _ => c_title = std::mem::take(&mut c_body),
            }
        }
        let all = format!("{c_title} {c_body}");
        let code = text::find_code(&all);
        let sense = text::sense(&t.app, &title, &body, &c_title, &c_body, self.my_name.as_deref());
        let person = matches!(sense.kind, SenseKind::Person | SenseKind::Group);
        let promo = sense.kind == SenseKind::Promo;
        let call = crate::calls::is_call_notice(&title, &body, &t.app);
        let kind = if call {
            Kind::Call
        } else if person {
            Kind::Message
        } else if !promo && crate::rx::rx!(r"\b\d{1,3}\s?%|\b\d+\s?(?:/|of|sur|de|von)\s?\d+\b").is_match(&all) {
            Kind::Progress
        } else {
            Kind::System
        };

        let tag = squash(if t.app.trim().is_empty() { &t.app_id } else { &t.app });
        self.toast_seen.push_back((at.mono_ms, t.app.clone(), t.app_id.clone()));
        while self.toast_seen.front().is_some_and(|(m, _, _)| at.mono_ms.saturating_sub(*m) > self.rules.cross_ms.max(60_000)) {
            self.toast_seen.pop_front();
        }

        // ── rewritten, or really new words?
        let actionable = !person && !promo && !call && !text::browser_name(&t.app) && update_action(&words);
        let new_action = actionable && rewritten_from.as_deref().is_none_or(|old| !update_action(old));
        let mut shown_body = if person { sense.text.clone() } else { c_body.clone() };
        if let Some(old) = &rewritten_from {
            if kind != Kind::Message && digits_only_change(old, &words) {
                return Drop(Reason::Progress);
            }
            // A progress notification that now requires user action is news.
            if let Some(added) = words.strip_prefix(old.as_str()).filter(|_| !new_action) {
                // Only split a transcript at the separator used by title_body.
                // A replacement message can start with the entire previous one.
                if kind != Kind::Message || added.trim().is_empty() {
                    return HistoryOnly(Reason::Rewrite);
                }
                if let Some(next) = added.strip_prefix(" · ") {
                    shown_body = text::clean(next);
                }
            } else if !new_action && old.strip_prefix(&words).is_some_and(|rest|
                kind != Kind::Message || body.trim().is_empty() || rest.starts_with(" · ")) {
                return Drop(Reason::Rewrite);
            }
        } else if kind != Kind::Message && kind != Kind::Call {
            // an app that replaces its notification by a longer one (a new id each time): the same news
            if let Some(r) = self.recent.get_mut(&tag) {
                if at.mono_ms.saturating_sub(r.pop_ms) <= 60_000 && !r.pop_text.is_empty() && r.pop_text != words && (words.starts_with(&r.pop_text) || r.pop_text.starts_with(&words))
                    && !(actionable && !update_action(&r.pop_text)) {
                    r.pop_text = words;
                    return HistoryOnly(Reason::Rewrite);
                }
            }
        }

        // ── the same words again?
        let key = fnv64(&[&tag, &c_title.to_lowercase(), &c_body.to_lowercase()]);
        let system = { let id = t.app_id.to_lowercase(); id.starts_with("windows.") || id.starts_with("microsoft.windows.") };
        let window_s = if matches!(kind, Kind::Message | Kind::Call) || system { self.rules.repeat_chat_s } else { self.rules.repeat_app_s };
        let now_s = at.wall_ms / 1000;
        let repeat = self.shown.get(&key).is_some_and(|last| *last <= now_s + 60 && now_s - *last < window_s);
        self.shown.insert(key, now_s);
        self.dirty = true;
        if self.shown.len() > MAX_SHOWN {
            let cut = now_s - self.rules.repeat_app_s.max(self.rules.repeat_chat_s);
            self.shown.retain(|_, at| *at >= cut);
            if self.shown.len() > MAX_SHOWN {
                let mut ages: Vec<i64> = self.shown.values().copied().collect();
                ages.sort_unstable();
                let keep_from = ages[ages.len() - MAX_SHOWN / 2];
                let mut room = MAX_SHOWN / 2; // (many at the very same second: any of them go)
                self.shown.retain(|_, at| {
                    let keep = *at >= keep_from && room > 0;
                    room -= usize::from(keep);
                    keep
                });
            }
        }
        if repeat {
            return HistoryOnly(Reason::Repeat);
        }

        // ── does Pixo say it itself already?
        match text::covered(&t.app_id, &all) {
            Some(text::Covered::Screenshot) if self.rules.own_screenshot => return HistoryOnly(Reason::Covered),
            Some(text::Covered::Copied) if self.rules.own_copied => return HistoryOnly(Reason::Covered),
            Some(text::Covered::MicOrCamera) if self.rules.own_privacy => return HistoryOnly(Reason::Covered),
            _ => {}
        }

        // ── may anything pop up right now?
        let rushing = {
            let r = self.recent.entry(tag.clone()).or_default();
            if !update {
                r.rush.push_back(at.mono_ms);
            }
            while r.rush.front().is_some_and(|m| at.mono_ms.saturating_sub(*m) > 90_000) {
                r.rush.pop_front();
            }
            r.rush.len() >= 4
        };
        if !self.rules.alerts {
            return HistoryOnly(Reason::AlertsOff);
        }
        let holds = self.gate.call_app.as_deref().is_some_and(|c| c == text::chat_app_key(&t.app));
        if !call {
            if holds {
                return HistoryOnly(Reason::CallHolds);
            }
            if self.muted_now(&t.app, "", at.mono_ms) {
                return HistoryOnly(Reason::AppMutedForNow);
            }
        }
        if let Some(reason) = self.gated(call) {
            if reason == Reason::Focus {
                self.held.push(t.app.clone());
            }
            return HistoryOnly(reason);
        }
        if !call {
            if mode == AppMode::Quiet {
                return HistoryOnly(Reason::AppQuiet);
            }
            if self.rules.skip_in_front {
                if let Some(f) = &self.front {
                    if !crate::calls::is_browser(&f.exe) && apps_match(&t.app, &t.app_id, stem(&f.exe), &f.name)
                        && !(t.app.eq_ignore_ascii_case("Discord") && sense.kind == SenseKind::Person
                            && sense.group.is_none() && crate::discord::viewing_server()) {
                        return HistoryOnly(Reason::InFront);
                    }
                }
            }
            let for_you = sense.urgent || sense.mention || code.is_some() || new_action;
            if self.rules.calm && !for_you {
                if promo {
                    return HistoryOnly(Reason::Promo);
                }
                if rushing && !person {
                    return HistoryOnly(Reason::Flood);
                }
            }
        }

        // ── it pops up
        while self.attention.front().is_some_and(|(m, _, _)| at.mono_ms.saturating_sub(*m) > self.rules.cross_ms) {
            self.attention.pop_front();
        }
        let replaces_attention = self.attention.iter().any(|(_, st, name)| apps_match(&t.app, &t.app_id, st, name));
        let quiet_gap = self.last_pop_ms.is_none_or(|m| at.mono_ms.saturating_sub(m) > 2_000);
        self.last_pop_ms = Some(at.mono_ms);
        let r = self.recent.entry(tag).or_default();
        r.burst = if r.pop_ms != 0 && at.mono_ms.saturating_sub(r.pop_ms) < 20_000 { r.burst + 1 } else { 1 };
        r.pop_ms = at.mono_ms.max(1);
        r.pop_text = words;
        let update = update || (call && holds); // (its call notice while it already rings: the same card)
        let sound = !(update && call) && quiet_gap && (sense.urgent || sense.mention || (!promo && !rushing));
        Decision::Pop(Box::new(PopUp {
            kind,
            app,
            app_id: t.app_id.clone(),
            exe: None,
            icon: t.icon.clone(),
            title: c_title,
            body: shown_body,
            sender: if person { sense.sender.clone() } else { String::new() },
            conversation: sense.group.clone(),
            time_ms: t.created_ms,
            reply_id: None,
            toast_id: Some(t.id),
            toast_version: hash,
            observed_ms: at.mono_ms,
            hwnd: 0,
            code,
            link: sense.link.clone(),
            join_url: sense.join_url.clone(),
            urgent: sense.urgent,
            mention: sense.mention,
            promo,
            sound,
            update,
            count: r.burst,
            replaces_attention,
            brief: if person { None } else { text::known_alert(&all).map(|(t, s)| (t.to_string(), s.map(str::to_string))) },
            tag: String::new(),
            seconds: 0.0,
        }))
    }

    fn decide_flash(&mut self, at: Stamp, f: &Flash) -> Decision {
        use Decision::Drop;
        if f.own || self.is_own(&f.app, "") {
            return Drop(Reason::Own);
        }
        if f.foreground {
            self.flashes.remove(&f.hwnd);
            return Drop(Reason::InFront);
        }
        // one pop-up per flashing: a window that keeps flashing is the same news until it stops for a while
        self.flashes.retain(|_, m| at.mono_ms.saturating_sub(*m) < self.rules.flash_quiet_ms.max(300_000));
        let last = self.flashes.insert(f.hwnd, at.mono_ms);
        if last.is_some_and(|m| at.mono_ms.saturating_sub(m) < self.rules.flash_quiet_ms) {
            return Drop(Reason::StillFlashing);
        }
        if !self.rules.alerts || !self.rules.flash_alerts {
            return Drop(Reason::AlertsOff);
        }
        let st = stem(&f.exe).to_string();
        // its notification already came (shown, or kept quietly: either way this flash is that same news)
        if self.toast_seen.iter().any(|(m, name, id)| at.mono_ms.saturating_sub(*m) <= self.rules.cross_ms && apps_match(name, id, &st, &f.app)) {
            return Drop(Reason::Duplicate);
        }
        match self.mode_of(&f.app, &st) {
            AppMode::Off => return Drop(Reason::AppOff),
            AppMode::Quiet => return Drop(Reason::AppQuiet),
            AppMode::Show => {}
        }
        if self.muted_now(&f.app, &st, at.mono_ms) {
            return Drop(Reason::AppMutedForNow);
        }
        if self.gate.call_app.as_deref().is_some_and(|c| c == text::chat_app_key(&f.app) || c == text::chat_app_key(&st)) {
            return Drop(Reason::CallHolds);
        }
        if let Some(reason) = self.gated(false) {
            if reason == Reason::Focus {
                self.held.push(f.app.clone());
            }
            return Drop(reason);
        }
        self.attention.push_back((at.mono_ms, st, f.app.clone()));
        let title = f.title.trim();
        Decision::Pop(Box::new(PopUp {
            kind: Kind::Attention,
            app: f.app.clone(),
            exe: (!f.exe.is_empty()).then(|| f.exe.clone()),
            title: f.app.clone(),
            body: if title.is_empty() || title.eq_ignore_ascii_case(f.app.trim()) { String::new() } else { title.to_string() },
            time_ms: at.wall_ms,
            hwnd: f.hwnd,
            sound: false,
            count: 1,
            ..PopUp::default()
        }))
    }

    fn decide_script(&mut self, at: Stamp, n: &ScriptNotice) -> Decision {
        if n.text.trim().is_empty() {
            return Decision::Drop(Reason::Empty);
        }
        let key = fnv64(&["script", &n.text, n.title.as_deref().unwrap_or(""), &n.icon]);
        if self.seen_own(key, at.mono_ms, 2_000) {
            return Decision::Drop(Reason::Duplicate);
        }
        if let Some(reason) = self.gated(false) {
            return Decision::HistoryOnly(reason);
        }
        let (title, body) = match &n.title {
            Some(t) => (t.clone(), n.text.clone()),
            None => (n.text.clone(), String::new()),
        };
        Decision::Pop(Box::new(PopUp { kind: Kind::Script, app: "Script".into(), title, body, time_ms: at.wall_ms, tag: n.icon.clone(), seconds: n.seconds, sound: false, count: 1, ..PopUp::default() }))
    }

    fn seen_own(&mut self, key: u64, mono: u64, within: u64) -> bool {
        self.own_seen.retain(|_, m| mono.saturating_sub(*m) < 600_000);
        self.own_seen.insert(key, mono).is_some_and(|m| mono.saturating_sub(m) < within)
    }

    fn decide_alert(&mut self, at: Stamp, a: &OwnAlert) -> Decision {
        // the ones worth looking back on are kept; the others just don't show
        let kept = kept_alert(&a.kind);
        let aside = |r: Reason| if kept { Decision::HistoryOnly(r) } else { Decision::Drop(r) };
        if a.title.trim().is_empty() {
            return Decision::Drop(Reason::Empty);
        }
        if self.seen_own(fnv64(&["alert", &a.kind, &a.title, &a.body]), at.mono_ms, self.rules.own_repeat_ms) {
            return Decision::Drop(Reason::Repeat);
        }
        let k = a.kind.as_str();
        let g = &self.gate;
        if g.game && k != "battery" {
            return aside(Reason::Game);
        }
        if !a.force {
            if g.meeting && !matches!(k, "meeting" | "battery" | "smart-charge") {
                return aside(Reason::Meeting);
            }
            if g.focus && !matches!(k, "caps" | "keyboard" | "call" | "call-end" | "mic" | "output" | "focus" | "meeting" | "timer" | "battery" | "smart-charge") {
                return aside(Reason::Focus);
            }
            if g.fullscreen {
                return aside(Reason::FullScreen);
            }
            if g.presenting && !matches!(k, "call" | "call-end") {
                return aside(Reason::Presenting);
            }
            if g.panel_open {
                return aside(Reason::PanelOpen);
            }
        }
        Decision::Pop(Box::new(PopUp { kind: Kind::Alert, app: "Pixo".into(), title: a.title.clone(), body: a.body.clone(), time_ms: at.wall_ms, tag: a.kind.clone(), sound: false, count: 1, ..PopUp::default() }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Decision::{Drop, HistoryOnly};

    const T0: i64 = 1_800_000_000_000; // some day in 2027, Unix ms

    /// `s` seconds after the tests' start, both clocks in step.
    fn at(s: u64) -> Stamp {
        Stamp { mono_ms: 1_000_000 + s * 1000, wall_ms: T0 + (s as i64) * 1000 }
    }

    /// A toast created `created_s` seconds after the tests' start.
    fn toast(id: u32, app: &str, created_s: i64, title: &str, body: &str) -> Toast {
        Toast { id, app_id: format!("com.example.{}", squash(app)), app: app.into(), created_ms: T0 + created_s * 1000, texts: vec![title.into(), body.into()], icon: None }
    }

    /// A center that already had its first look (an empty list) at second 0.
    fn started() -> NotificationCenter {
        let mut c = NotificationCenter::default();
        assert!(c.look(at(0), Cause::Start, vec![]).decided.is_empty());
        c
    }

    fn one(c: &mut NotificationCenter, s: u64, t: Toast) -> Decision {
        let mut l = c.look(at(s), Cause::Poll, vec![t]);
        assert!(l.decided.len() <= 1);
        l.decided.pop().map(|(_, d)| d).unwrap_or(Drop(Reason::Unchanged))
    }

    fn pop(d: Decision) -> PopUp {
        match d {
            Decision::Pop(p) => *p,
            other => panic!("expected a pop-up, got {other:?}"),
        }
    }

    fn flash(hwnd: isize, exe: &str, app: &str) -> What {
        What::Flash(Flash { hwnd, exe: exe.into(), app: app.into(), title: "A window".into(), foreground: false, own: false })
    }

    #[test]
    fn update_transition_is_news_once_and_respects_quiet() {
        let mut c = started();
        let _ = one(&mut c, 1, toast(1, "Editor", 1, "Installation", "Checking"));
        let ready = toast(1, "Editor", 1, "Installation", "Checking · Update ready");
        assert!(one(&mut c, 2, ready.clone()).is_pop());
        assert!(!one(&mut c, 3, ready).is_pop());
        assert!(!update_action("Downloading update 15%"));
        for negative in ["No updates available", "No update required", "No new software updates available",
            "Aucune mise à jour disponible", "No hay actualización disponible", "Kein Update verfügbar"] {
            assert!(!update_action(negative), "{negative}");
        }
        assert!(update_action("Update is now available"));
        assert!(update_action("Mise à jour disponible"));
        assert!(update_action("تحديث جاهز للتثبيت"));
        assert!(!update_action("لا يوجد تحديث متاح"));
        assert!(update_action("Restart to finish the update"));
        assert!(c.launch_allowed("Editor", at(3).mono_ms));
        c.set_app_mode("Editor", AppMode::Quiet);
        assert!(!c.launch_allowed("Editor", at(4).mono_ms));
        assert!(!one(&mut c, 4, toast(2, "Editor", 4, "Update required", "Restart now")).is_pop());
    }

    // (a) everything waiting in the Action Center at start is "already there"
    #[test]
    fn a_startup_baseline_never_pops() {
        let mut c = NotificationCenter::default();
        let waiting = vec![toast(1, "Mail", -7200, "Invoice", "from yesterday"), toast(2, "WhatsApp", -5, "Alex", "five seconds before Pixo started")];
        let l = c.look(at(0), Cause::Start, waiting.clone());
        assert_eq!(l.decided.iter().map(|(_, d)| d.clone()).collect::<Vec<_>>(), [HistoryOnly(Reason::Baseline), HistoryOnly(Reason::Baseline)]);
        // every later look at the same list: nothing at all
        for s in [2, 4, 60, 600] {
            assert!(c.look(at(s), Cause::Poll, waiting.clone()).decided.is_empty());
        }
        // and a real new one still pops
        let mut list = waiting.clone();
        list.push(toast(3, "WhatsApp", 601, "Alex", "new one"));
        let l = c.look(at(602), Cause::Poll, list);
        assert_eq!(l.decided.len(), 1);
        assert!(l.decided[0].1.is_pop());
    }

    #[test]
    fn a_nothing_pops_before_a_first_look() {
        let mut c = NotificationCenter::default();
        let d = c.decide(&Event { at: at(5), what: What::Toast(toast(1, "WhatsApp", 5, "Alex", "hi")) });
        assert_eq!(d, HistoryOnly(Reason::Baseline));
    }

    #[test]
    fn a_access_granted_again_is_a_baseline_too() {
        let mut c = started();
        assert!(one(&mut c, 10, toast(1, "Mail", 9, "Hello", "first")).is_pop());
        // access was taken away for a while, then granted: Windows hands over the whole Action Center
        let l = c.look(at(300), Cause::AccessGranted, vec![toast(1, "Mail", 9, "Hello", "first"), toast(2, "Mail", 299, "Fresh", "but part of the hand-over")]);
        assert_eq!(l.decided.len(), 1, "the known one says nothing");
        assert_eq!(l.decided[0].1, HistoryOnly(Reason::Baseline));
    }

    // (h) what the last run already recorded isn't recorded (or announced) again at the next start
    #[test]
    fn h_restart_does_not_record_or_announce_again() {
        let mut first = started();
        assert!(one(&mut first, 10, toast(1, "Mail", 9, "Hello", "first")).is_pop());
        let marks = first.marks();
        assert_eq!(marks.high_water_ms, T0 + 9000);

        let mut second = NotificationCenter::default();
        second.restore(serde_json::from_str(&serde_json::to_string(&marks).unwrap()).unwrap(), at(1000).wall_ms);
        let l = second.look(at(1000), Cause::Start, vec![toast(1, "Mail", 9, "Hello", "first"), toast(2, "Mail", 500, "Came", "while Pixo was closed")]);
        assert_eq!(l.decided[0].1, Drop(Reason::KnownBefore));
        assert_eq!(l.decided[1].1, HistoryOnly(Reason::Baseline));
    }

    #[test]
    fn i_a_high_water_mark_from_the_future_is_not_believed() {
        let mut c = NotificationCenter::default();
        c.restore(Marks { high_water_ms: T0 + 10 * 365 * 86_400_000, shown: vec![("00000000000000ff".into(), T0 / 1000 + 999_999)] }, T0);
        assert_eq!(c.marks(), Marks { high_water_ms: T0, shown: vec![] });
    }

    // (b) polling and diffing: the same toast, a list that hiccups, an id used again
    #[test]
    fn b_the_same_toast_is_news_once() {
        let mut c = started();
        let t = toast(7, "Discord", 20, "Sam", "hello");
        assert!(one(&mut c, 21, t.clone()).is_pop());
        for s in 22..40 {
            assert_eq!(one(&mut c, s, t.clone()), Drop(Reason::Unchanged));
        }
    }

    #[test]
    fn b_a_listing_that_misses_it_for_a_moment_does_not_make_it_new() {
        let mut c = started();
        let t = toast(7, "Discord", 20, "Sam", "hello");
        assert!(one(&mut c, 21, t.clone()).is_pop());
        let l = c.look(at(23), Cause::Poll, vec![]); // Windows returned an empty list this once
        assert_eq!(l.gone, [7]);
        assert_eq!(one(&mut c, 25, t.clone()), Drop(Reason::Unchanged));
        // even hours later, long after it was forgotten by id: its age says it isn't news
        c.look(at(30), Cause::Poll, vec![]);
        c.look(at(30 + 2 * 3600), Cause::Poll, vec![]);
        assert_eq!(one(&mut c, 31 + 2 * 3600, t), Drop(Reason::Unchanged), "its print is remembered");
    }

    #[test]
    fn b_the_same_toast_under_a_new_id_is_not_new() {
        let mut c = started();
        assert!(one(&mut c, 21, toast(7, "Discord", 20, "Sam", "hello")).is_pop());
        assert_eq!(one(&mut c, 23, toast(8, "Discord", 20, "Sam", "hello")), Drop(Reason::Unchanged));
    }

    #[test]
    fn b_an_id_used_again_for_another_toast_is_new() {
        let mut c = started();
        assert!(one(&mut c, 21, toast(7, "Discord", 20, "Sam", "hello")).is_pop());
        c.look(at(30), Cause::Poll, vec![]);
        let p = pop(one(&mut c, 500, toast(7, "Mail", 499, "Invoice", "ready")));
        assert_eq!((p.app.as_str(), p.update), ("Mail", false));
    }

    #[test]
    fn b_a_progress_count_never_pops_again() {
        let mut c = started();
        let p = pop(one(&mut c, 10, toast(3, "Store", 10, "Downloading Paint", "12% of 300 MB")));
        assert_eq!(p.kind, Kind::Progress);
        for (s, pct) in [(12, 35), (14, 70), (16, 100)] {
            assert_eq!(one(&mut c, s, toast(3, "Store", 10, "Downloading Paint", &format!("{pct}% of 300 MB"))), Drop(Reason::Progress));
        }
    }

    #[test]
    fn b_a_text_that_only_grew_is_not_news_again() {
        let mut c = started();
        // rewritten in place (same id)
        assert!(one(&mut c, 10, toast(3, "ChatGPT", 10, "Task", "The answer is")).is_pop());
        assert_eq!(one(&mut c, 12, toast(3, "ChatGPT", 10, "Task", "The answer is forty-two.")), HistoryOnly(Reason::Rewrite));
        // replaced by a longer one (new id, new creation time)
        assert!(one(&mut c, 100, toast(4, "ChatGPT", 100, "Other task", "Done: the first part")).is_pop());
        assert_eq!(one(&mut c, 110, toast(5, "ChatGPT", 109, "Other task", "Done: the first part and the second")), HistoryOnly(Reason::Rewrite));
        assert_eq!(one(&mut c, 120, toast(6, "ChatGPT", 119, "Other task", "Done: the first part and the second, and more")), HistoryOnly(Reason::Rewrite));
    }

    #[test]
    fn visible_toast_follows_foreground_mute_and_replacement_without_queue_timeout() {
        let mut c = started();
        let p = pop(one(&mut c, 10, toast(3, "WhatsApp", 10, "Sam", "hello")));
        assert!(c.still_current(&p, at(19).mono_ms));
        assert!(!c.still_showable(&p, at(19).mono_ms));
        c.set_front(Some(Front { exe: r"C:\Apps\WhatsApp.exe".into(), name: "WhatsApp".into() }));
        assert!(!c.still_current(&p, at(20).mono_ms));
        c.set_front(None);
        c.set_app_mode("WhatsApp", AppMode::Quiet);
        assert!(!c.still_current(&p, at(21).mono_ms));
        c.set_app_mode("WhatsApp", AppMode::Show);
        assert!(c.still_current(&p, at(22).mono_ms));
        let _ = one(&mut c, 23, toast(3, "WhatsApp", 23, "Sam", "updated"));
        assert!(!c.still_current(&p, at(23).mono_ms));
    }

    #[test]
    fn unlock_suppresses_delayed_windows_reads_but_allows_new_messages() {
        let mut c = started();
        c.session_locked(true, at(8));
        assert_eq!(c.gated(true), Some(Reason::Locked));
        c.session_locked(false, at(10));
        let pending = toast(5, "Mail", 9, "Sam", "during lock");
        assert_eq!(c.look(at(9), Cause::Resume, vec![pending]).decided[0].1, HistoryOnly(Reason::Locked));
        let late = toast(6, "Mail", 9, "Alex", "also during lock");
        let new = toast(7, "Discord", 11, "Kate", "after unlock");
        let l = c.look(at(12), Cause::Resume, vec![late, new]);
        assert_eq!(l.decided[0].1, HistoryOnly(Reason::Locked));
        assert!(l.decided[1].1.is_pop());
        assert!(c.unlocked.is_none());
    }

    #[test]
    fn queued_toast_must_still_be_current_and_allowed() {
        let mut c = started();
        let p = pop(one(&mut c, 10, toast(3, "Discord", 10, "Sam", "hello")));
        assert!(c.still_showable(&p, at(11).mono_ms));
        assert!(!c.still_showable(&p, at(18).mono_ms));
        c.set_app_mode("Discord", AppMode::Quiet);
        assert!(!c.still_showable(&p, at(12).mono_ms));
        c.set_app_mode("Discord", AppMode::Show);
        let mut next = toast(3, "Discord", 10, "Sam", "hello");
        next.texts.push("are you there?".into());
        let revised = pop(one(&mut c, 14, next));
        assert!(!c.still_showable(&p, at(14).mono_ms));
        assert!(c.still_showable(&revised, at(14).mono_ms));
        c.look(at(15), Cause::Poll, vec![]);
        assert!(!c.still_showable(&revised, at(15).mono_ms));
    }

    #[test]
    fn b_a_chat_rewriting_its_toast_pops_only_the_new_message() {
        let mut c = started();
        assert!(one(&mut c, 10, toast(3, "Discord", 10, "Sam", "hello")).is_pop());
        let mut next = toast(3, "Discord", 10, "Sam", "hello");
        next.texts.push("are you there?".into());
        let p = pop(one(&mut c, 14, next.clone()));
        assert_eq!((p.kind, p.update, p.body.as_str(), p.sender.as_str()), (Kind::Message, true, "are you there?", "Sam"));
        assert_eq!(one(&mut c, 16, next), Drop(Reason::Unchanged));
    }

    #[test]
    fn a_reused_chat_card_can_receive_longer_and_shorter_replies() {
        let mut c = started();
        for (s, body) in [(10, "Hi"), (12, "Hi there"), (14, "Hi th")] {
            let p = pop(one(&mut c, s, toast(3, "Discord", 10, "Sam", body)));
            assert_eq!(p.body, body);
            assert!(c.still_showable(&p, at(s).mono_ms));
        }
        let mut transcript = toast(3, "Discord", 10, "Sam", "Hi th");
        transcript.texts.push("Meet at six?".into());
        assert_eq!(pop(one(&mut c, 16, transcript)).body, "Meet at six?");
        assert_eq!(one(&mut c, 17, toast(3, "Discord", 10, "Sam", "Hi th")), Drop(Reason::Rewrite));
    }

    #[test]
    fn discord_badges_follow_same_app_call_rules() {
        let mut c = started();
        c.set_call_app(Some("teams".into()));
        assert!(c.may_show_unread(1000));
        c.set_call_app(Some("discord".into()));
        assert!(!c.may_show_unread(1001));
    }

    #[test]
    fn b_a_rewrite_noticed_long_after_is_history() {
        let mut c = started();
        assert!(one(&mut c, 10, toast(3, "Discord", 10, "Sam", "hello")).is_pop());
        // nobody looked for an hour (sleep): whenever it was rewritten, it's no longer news
        assert_eq!(one(&mut c, 3700, toast(3, "Discord", 10, "Sam", "something else entirely")), HistoryOnly(Reason::Stale));
    }

    // (c) a removal is never an arrival
    #[test]
    fn c_removed_is_never_news() {
        let mut c = started();
        assert!(one(&mut c, 10, toast(3, "Discord", 10, "Sam", "hello")).is_pop());
        assert_eq!(c.decide(&Event { at: at(11), what: What::Removed(3) }), Drop(Reason::Removed));
        let l = c.look(at(12), Cause::Changed, vec![]);
        assert!(l.decided.is_empty());
        assert_eq!(l.gone, [3]);
        assert!(c.look(at(13), Cause::Changed, vec![]).gone.is_empty(), "told once");
    }

    // (d) one news by two paths
    #[test]
    fn d_a_flash_after_its_toast_is_the_same_news() {
        let mut c = started();
        assert!(one(&mut c, 10, toast(3, "Discord", 10, "Sam", "hello")).is_pop());
        let d = c.decide(&Event { at: at(11), what: flash(77, r"C:\Users\x\AppData\Local\Discord\app-1.0\Discord.exe", "Discord") });
        assert_eq!(d, Drop(Reason::Duplicate));
    }

    #[test]
    fn d_a_toast_after_its_flash_takes_the_flash_s_place() {
        let mut c = started();
        let f = pop(c.decide(&Event { at: at(10), what: flash(77, r"C:\Program Files\WindowsApps\MSTeams_1\ms-teams.exe", "Microsoft Teams") }));
        assert_eq!((f.kind, f.hwnd, f.title.as_str()), (Kind::Attention, 77, "Microsoft Teams"));
        let mut t = toast(3, "Microsoft Teams", 10, "Lina", "meeting moved to 3");
        t.app_id = "MSTeams_8wekyb3d8bbwe!MSTeams".into();
        let p = pop(one(&mut c, 12, t));
        assert!(p.replaces_attention);
        // a toast from another app doesn't
        assert!(!pop(one(&mut c, 13, toast(4, "Mail", 13, "Hello", "there"))).replaces_attention);
    }

    #[test]
    fn d_a_flash_never_leaks_a_toast_that_was_held() {
        let mut c = started();
        c.set_app_mode("Discord", AppMode::Quiet);
        assert_eq!(one(&mut c, 10, toast(3, "Discord", 10, "Sam", "hello")), HistoryOnly(Reason::AppQuiet));
        assert_eq!(c.decide(&Event { at: at(11), what: flash(77, r"C:\x\Discord.exe", "Discord") }), Drop(Reason::Duplicate));
        // and without any toast: the app's own setting still holds for its flash
        assert_eq!(c.decide(&Event { at: at(500), what: flash(78, r"C:\x\Discord.exe", "Discord") }), Drop(Reason::AppQuiet));
        c.set_app_mode("Microsoft Teams", AppMode::Off);
        assert_eq!(c.decide(&Event { at: at(501), what: flash(79, r"C:\x\ms-teams.exe", "Microsoft Teams") }), Drop(Reason::AppOff));
    }

    #[test]
    fn d_a_window_that_keeps_flashing_pops_once() {
        let mut c = started();
        assert!(c.decide(&Event { at: at(10), what: flash(5, r"C:\x\setup.exe", "Setup") }).is_pop());
        // it flashes every second for five minutes
        for s in 11..310 {
            assert_eq!(c.decide(&Event { at: at(s), what: flash(5, r"C:\x\setup.exe", "Setup") }), Drop(Reason::StillFlashing));
        }
        // quiet for more than a minute, then it flashes again: news
        assert!(c.decide(&Event { at: at(400), what: flash(5, r"C:\x\setup.exe", "Setup") }).is_pop());
        // the window in front, or Pixo's own: never
        let front = What::Flash(Flash { hwnd: 6, exe: r"C:\x\a.exe".into(), app: "A".into(), foreground: true, ..Flash::default() });
        assert_eq!(c.decide(&Event { at: at(401), what: front }), Drop(Reason::InFront));
        let own = What::Flash(Flash { hwnd: 7, own: true, ..Flash::default() });
        assert_eq!(c.decide(&Event { at: at(402), what: own }), Drop(Reason::Own));
    }

    // (e) old news after sleep, a lock, a late delivery
    #[test]
    fn e_after_sleep_only_what_is_fresh_pops() {
        let mut c = started();
        c.look(at(60), Cause::Poll, vec![]);
        // eight hours asleep; on wake the list holds what came meanwhile
        let wake = 60 + 8 * 3600;
        let list = vec![
            toast(1, "WhatsApp", 3600, "Alex", "seven hours ago"),
            toast(2, "Mail", wake as i64 - 600, "Report", "ten minutes ago"),
            toast(3, "WhatsApp", wake as i64 - 20, "Alex", "twenty seconds ago"),
        ];
        let l = c.look(at(wake), Cause::Resume, list);
        assert_eq!(l.decided[0].1, HistoryOnly(Reason::Stale));
        assert_eq!(l.decided[1].1, HistoryOnly(Reason::Stale));
        assert!(l.decided[2].1.is_pop());
    }

    #[test]
    fn e_an_old_toast_listed_late_is_history() {
        let mut c = started();
        c.look(at(600), Cause::Poll, vec![]);
        // looked at two seconds ago, and now a toast created ten minutes ago shows up
        assert_eq!(one(&mut c, 602, toast(9, "Phone Link", 2, "Mum", "sent a while ago")), HistoryOnly(Reason::Stale));
    }

    // (i) the clock
    #[test]
    fn i_a_clock_set_back_does_not_hide_new_ones() {
        let mut c = started();
        c.look(at(100), Cause::Poll, vec![]);
        // the wall clock jumps back an hour; a toast is created (stamped by the new clock) and seen two seconds later
        let look = Stamp { mono_ms: at(102).mono_ms, wall_ms: at(102).wall_ms - 3_600_000 };
        let mut t = toast(1, "WhatsApp", 0, "Alex", "hi");
        t.created_ms = look.wall_ms - 1000;
        let l = c.look(look, Cause::Poll, vec![t]);
        assert!(l.decided[0].1.is_pop(), "it wasn't there two seconds ago: new, whatever the clock says");
        // and from then on ages are right again
        let next = Stamp { mono_ms: at(110).mono_ms, wall_ms: at(110).wall_ms - 3_600_000 };
        let mut t2 = toast(2, "WhatsApp", 0, "Alex", "again");
        t2.created_ms = next.wall_ms - 500;
        assert!(c.look(next, Cause::Poll, vec![t2]).decided[0].1.is_pop());
    }

    #[test]
    fn i_a_clock_set_forward_does_not_pop_old_ones() {
        let mut c = NotificationCenter::default();
        let old = toast(1, "Mail", -30, "Old", "one");
        c.look(at(0), Cause::Start, vec![old.clone()]);
        // the clock jumps a day ahead: the toast that was there is still just there
        let look = Stamp { mono_ms: at(2).mono_ms, wall_ms: at(2).wall_ms + 86_400_000 };
        assert!(c.look(look, Cause::Poll, vec![old]).decided.is_empty());
        // a toast stamped before the jump, first listed now: it wasn't there two seconds ago, so it is new
        let l = c.look(Stamp { mono_ms: look.mono_ms + 2000, wall_ms: look.wall_ms + 2000 }, Cause::Poll, vec![toast(2, "Mail", 3, "New", "one")]);
        assert_eq!(l.decided[0].1, HistoryOnly(Reason::Stale), "by the new clock it's a day old: kept, not shown");
    }

    #[test]
    fn i_clock_changed_while_nobody_looked() {
        let mut c = started();
        // back after ten minutes, and the clock moved an hour meanwhile: no way to tell how old this is
        let look = Stamp { mono_ms: at(600).mono_ms, wall_ms: at(600).wall_ms + 3_600_000 };
        let mut t = toast(1, "Mail", 0, "When", "?");
        t.created_ms = look.wall_ms - 1000;
        assert_eq!(c.look(look, Cause::Resume, vec![t]).decided[0].1, HistoryOnly(Reason::ClockChanged));
    }

    #[test]
    fn i_a_toast_stamped_in_the_future_pops_only_if_it_just_appeared() {
        let mut c = started();
        c.look(at(100), Cause::Poll, vec![]);
        assert!(one(&mut c, 102, toast(1, "Mail", 100_000, "From", "the future")).is_pop());
        let mut late = started();
        assert_eq!(one(&mut late, 5000, toast(1, "Mail", 100_000, "From", "the future")), HistoryOnly(Reason::Stale));
    }

    // (f) Pixo's own, and the app you're in
    #[test]
    fn f_own_and_in_front() {
        let mut c = started();
        assert_eq!(one(&mut c, 10, toast(1, "Pixo", 10, "Build done", "ok")), Drop(Reason::Own));
        let mut own_id = toast(2, "Notch", 10, "Hi", "there");
        own_id.app_id = "Prism.Pixo".into();
        assert_eq!(one(&mut c, 11, own_id), Drop(Reason::Own));

        c.set_front(Some(Front { exe: r"C:\Apps\WhatsApp.exe".into(), name: "WhatsApp".into() }));
        assert_eq!(one(&mut c, 20, toast(3, "WhatsApp", 20, "Alex", "you're looking at it")), HistoryOnly(Reason::InFront));
        assert!(one(&mut c, 21, toast(4, "Discord", 21, "Sam", "another app")).is_pop());
        // a browser in front isn't "that chat": its notifications come from any site
        c.set_front(Some(Front { exe: r"C:\Program Files\Google\Chrome\Application\chrome.exe".into(), name: "Google Chrome".into() }));
        assert!(one(&mut c, 30, toast(5, "Google Chrome", 30, "web.whatsapp.com", "Alex: hi")).is_pop());
        c.set_front(None);
        assert!(one(&mut c, 40, toast(6, "WhatsApp", 40, "Alex", "now you're elsewhere")).is_pop());
    }

    // (j) quiet, off, muted, focus and the rest
    #[test]
    fn j_app_settings_hold() {
        let mut c = started();
        c.set_app_mode("  Discord ", AppMode::Quiet);
        c.set_app_mode("Steam", AppMode::Off);
        // even "urgent" words and a mention don't get a Quiet app through
        assert_eq!(one(&mut c, 10, toast(1, "Discord", 10, "Sam", "URGENT!!! @everyone call me")), HistoryOnly(Reason::AppQuiet));
        assert_eq!(one(&mut c, 11, toast(2, "Steam", 11, "Sale", "everything must go")), Drop(Reason::AppOff));
        c.mute_until("Mail", at(3600).mono_ms);
        assert_eq!(one(&mut c, 12, toast(3, "Mail", 12, "Hello", "there")), HistoryOnly(Reason::AppMutedForNow));
        assert!(one(&mut c, 3700, toast(4, "Mail", 3699, "Hello", "an hour later")).is_pop());
        c.set_app_mode("Discord", AppMode::Show);
        assert!(one(&mut c, 3800, toast(5, "Discord", 3799, "Sam", "back")).is_pop());
    }

    #[test]
    fn j_every_gate_holds_and_says_why() {
        let gates: [(Gate, Reason); 7] = [
            (Gate { focus: true, ..Gate::default() }, Reason::Focus),
            (Gate { meeting: true, ..Gate::default() }, Reason::Meeting),
            (Gate { fullscreen: true, ..Gate::default() }, Reason::FullScreen),
            (Gate { presenting: true, ..Gate::default() }, Reason::Presenting),
            (Gate { game: true, ..Gate::default() }, Reason::Game),
            (Gate { locked: true, ..Gate::default() }, Reason::Locked),
            (Gate { panel_open: true, ..Gate::default() }, Reason::PanelOpen),
        ];
        for (i, (gate, reason)) in gates.into_iter().enumerate() {
            let mut c = started();
            c.set_gate(gate);
            let id = i as u32 + 1;
            assert_eq!(one(&mut c, 10, toast(id, "WhatsApp", 10, "Alex", "hi")), HistoryOnly(reason));
            assert_eq!(c.decide(&Event { at: at(100), what: flash(9, r"C:\x\app.exe", "App") }), Drop(reason));
            assert_eq!(c.decide(&Event { at: at(101), what: What::Script(ScriptNotice { text: "Build done".into(), icon: "ok".into(), ..ScriptNotice::default() }) }), HistoryOnly(reason));
            // the gate lifts: what was held stays history (it never pops late)
            c.set_gate(Gate::default());
            assert_eq!(one(&mut c, 200, toast(id, "WhatsApp", 10, "Alex", "hi")), Drop(Reason::Unchanged));
            if reason == Reason::Focus {
                assert_eq!(c.take_held(), ["WhatsApp", "App"]);
            }
        }
    }

    #[test]
    fn j_alerts_off_keeps_everything_quietly() {
        let mut c = started();
        c.set_rules(Rules { alerts: false, ..Rules::default() });
        assert_eq!(one(&mut c, 10, toast(1, "WhatsApp", 10, "Alex", "hi")), HistoryOnly(Reason::AlertsOff));
        assert_eq!(c.decide(&Event { at: at(11), what: flash(9, r"C:\x\app.exe", "App") }), Drop(Reason::AlertsOff));
    }

    #[test]
    fn j_a_call_rings_through_focus_but_not_a_game() {
        let mut c = started();
        c.set_gate(Gate { focus: true, fullscreen: true, ..Gate::default() });
        let p = pop(one(&mut c, 10, toast(1, "WhatsApp", 10, "Alex", "Incoming voice call")));
        assert_eq!(p.kind, Kind::Call);
        c.set_gate(Gate { game: true, ..Gate::default() });
        assert_eq!(one(&mut c, 200, toast(2, "WhatsApp", 200, "Alex", "Incoming voice call")), HistoryOnly(Reason::Game));
    }

    #[test]
    fn j_the_ringing_app_s_other_news_waits() {
        let mut c = started();
        c.set_gate(Gate { call_app: Some("discord".into()), ..Gate::default() });
        assert_eq!(one(&mut c, 10, toast(1, "Discord", 10, "Sam", "pick up")), HistoryOnly(Reason::CallHolds));
        assert_eq!(c.decide(&Event { at: at(30), what: flash(9, r"C:\x\Discord.exe", "Discord") }), Drop(Reason::CallHolds));
        // its call notice while it already rings: the same card, with the caller's name now
        let p = pop(one(&mut c, 40, toast(2, "Discord", 40, "Sam", "Incoming call")));
        assert!(p.update && !p.sound);
        assert!(one(&mut c, 50, toast(3, "Mail", 50, "Hello", "other apps go on")).is_pop());
    }

    // (k) toasts that say nothing
    #[test]
    fn k_empty_and_placeholder_toasts_are_dropped() {
        let mut c = started();
        let mut empty = toast(1, "Mail", 10, "", "");
        assert_eq!(one(&mut c, 10, empty.clone()), Drop(Reason::Empty));
        empty.id = 2;
        empty.texts = vec![];
        assert_eq!(one(&mut c, 11, empty), Drop(Reason::Empty));
        assert_eq!(one(&mut c, 12, toast(3, "Mail", 12, "  ", " \n ")), Drop(Reason::Empty));
        assert_eq!(one(&mut c, 13, toast(4, "WhatsApp", 13, "WhatsApp", "")), Drop(Reason::Empty));
        assert_eq!(one(&mut c, 14, toast(5, "Mail", 14, "New notification", "")), Drop(Reason::Placeholder));
        assert_eq!(one(&mut c, 15, toast(6, "Courrier", 15, "Nouvelle notification", "")), Drop(Reason::Placeholder));
        // the app's name as the title, with real words under it: the words are the story
        let p = pop(one(&mut c, 16, toast(7, "Mail", 16, "Mail", "Lunch at noon?")));
        assert_eq!((p.title.as_str(), p.body.as_str()), ("Lunch at noon?", ""));
    }

    // the same words again (seen on this PC: one app's identical toast after every boot)
    #[test]
    fn repeats_are_history_not_news() {
        let mut c = started();
        assert!(one(&mut c, 50, toast(1, "NVIDIA App", 49, "Driver", "A new driver is available")).is_pop());
        // dismissed, then the app sends the very same one at every boot (a new id, a new creation time)
        let mut marks = c.marks();
        for day in 1..=5i64 {
            let mut next = NotificationCenter::default();
            let boot = (day * 86_400) as u64;
            next.restore(marks, at(boot).wall_ms);
            next.look(at(boot), Cause::Start, vec![]);
            assert_eq!(one(&mut next, boot + 50, toast(10 + day as u32, "NVIDIA App", boot as i64 + 49, "Driver", "A new driver is available")), HistoryOnly(Reason::Repeat), "day {day}");
            marks = next.marks();
        }
        // different words from the same app are news
        let mut next = NotificationCenter::default();
        next.restore(marks, at(600_000).wall_ms);
        next.look(at(600_000), Cause::Start, vec![]);
        assert!(one(&mut next, 600_010, toast(99, "NVIDIA App", 600_009, "Driver", "Version 600 is out")).is_pop());
    }

    #[test]
    fn a_chat_may_say_the_same_thing_again_later() {
        let mut c = started();
        assert!(one(&mut c, 10, toast(1, "WhatsApp", 10, "Alex", "ok")).is_pop());
        assert_eq!(one(&mut c, 40, toast(2, "WhatsApp", 40, "Alex", "ok")), HistoryOnly(Reason::Repeat), "re-sent within two minutes");
        assert!(one(&mut c, 400, toast(3, "WhatsApp", 400, "Alex", "ok")).is_pop(), "said again later: a new message");
        // Windows' own alerts too (low battery is news each time)
        let mut sys = toast(4, "Battery", 500, "Battery low", "20%");
        sys.app_id = "Windows.SystemToast.BatterySaver".into();
        assert!(one(&mut c, 500, sys.clone()).is_pop());
        sys.id = 5;
        sys.created_ms += 3_600_000;
        assert!(one(&mut c, 500 + 3600, sys).is_pop());
    }

    #[test]
    fn calm_keeps_offers_and_floods_quiet() {
        let mut c = started();
        assert_eq!(one(&mut c, 10, toast(1, "Store", 10, "Weekend deals", "Up to 50% off this weekend")), HistoryOnly(Reason::Promo));
        // an app flooding: the fourth within a minute and a half stops popping
        for i in 0..3u32 {
            assert!(one(&mut c, 20 + i as u64, toast(10 + i, "Launcher", 20 + i as i64, &format!("Step {}", ["one", "two", "three"][i as usize]), "done")).is_pop());
        }
        assert_eq!(one(&mut c, 24, toast(14, "Launcher", 24, "Step four", "done")), HistoryOnly(Reason::Flood));
        // people never count as a flood, and a code always shows
        for i in 0..6u32 {
            let p = pop(one(&mut c, 100 + i as u64, toast(20 + i, "WhatsApp", 100 + i as i64, "Alex", &format!("message {}", ["a", "b", "c", "d", "e", "f"][i as usize]))));
            assert_eq!((p.count, p.sound), (i + 1, i == 0), "a burst counts up and rings once");
        }
        let p = pop(one(&mut c, 130, toast(30, "Launcher", 130, "Your code", "Your code: 482913")));
        assert_eq!(p.code.as_deref(), Some("482913"));
        // calm off: offers pop
        c.set_rules(Rules { calm: false, ..Rules::default() });
        assert!(pop(one(&mut c, 300, toast(40, "Store", 300, "Flash sale", "Everything 20% off today"))).promo);
    }

    #[test]
    fn what_pixo_says_itself_is_not_said_twice() {
        let mut c = started();
        let mut snip = toast(1, "Outil Capture d’écran", 10, "Capture d’écran copiée dans le Presse-papiers", "Enregistrement automatique dans le dossier");
        snip.app_id = "Microsoft.ScreenSketch_8wekyb3d8bbwe!App".into();
        assert_eq!(one(&mut c, 10, snip), HistoryOnly(Reason::Covered));
        assert_eq!(one(&mut c, 20, toast(2, "Editor", 20, "Link copied to clipboard", "")), HistoryOnly(Reason::Covered));
        c.set_rules(Rules { own_copied: false, ..Rules::default() });
        assert!(one(&mut c, 30, toast(3, "Other", 30, "Text copied to clipboard", "")).is_pop());
    }

    #[test]
    fn a_pop_up_carries_clean_fields() {
        let mut c = started();
        c.set_my_name(Some("Karim".into()));
        let mut t = toast(1, "Discord", 10, "Sam (#general, Design Club)", "hey Karim\nsee https://www.example.com/notes now");
        t.icon = Some(PathBuf::from("icons/discord.png"));
        let p = pop(one(&mut c, 11, t));
        assert_eq!(p.kind, Kind::Message);
        assert_eq!((p.app.as_str(), p.sender.as_str(), p.conversation.as_deref()), ("Discord", "Sam", Some("#general")));
        assert_eq!(p.body, "hey Karim · see example.com now");
        assert_eq!(p.link.as_deref(), Some("https://www.example.com/notes"));
        assert!(p.mention && p.sound && !p.update && p.count == 1);
        assert_eq!((p.time_ms, p.toast_id, p.icon.as_deref()), (T0 + 10_000, Some(1), Some(std::path::Path::new("icons/discord.png"))));
        let p = pop(one(&mut c, 20, toast(2, "Windows Update", 20, "Restart required", "Restart to finish installing the update")));
        assert_eq!((p.kind, p.brief), (Kind::System, Some(("Update ready".to_string(), Some("Restart to finish".to_string())))));
    }

    #[test]
    fn script_notices_and_own_alerts() {
        let mut c = started();
        let n = ScriptNotice { text: "Build done".into(), title: Some("CI".into()), icon: "ok".into(), seconds: 4.0 };
        let p = pop(c.decide(&Event { at: at(10), what: What::Script(n.clone()) }));
        assert_eq!((p.kind, p.title.as_str(), p.body.as_str(), p.tag.as_str(), p.seconds), (Kind::Script, "CI", "Build done", "ok", 4.0));
        assert_eq!(c.decide(&Event { at: at(11), what: What::Script(n.clone()) }), Drop(Reason::Duplicate), "sent twice in a second");
        assert!(c.decide(&Event { at: at(20), what: What::Script(n) }).is_pop());

        let low = OwnAlert { kind: "bt-battery".into(), title: "Headset battery low".into(), body: "0% left".into(), force: false };
        assert!(c.decide(&Event { at: at(30), what: What::Alert(low.clone()) }).is_pop());
        assert_eq!(c.decide(&Event { at: at(40), what: What::Alert(low.clone()) }), Drop(Reason::Repeat));
        c.set_gate(Gate { focus: true, ..Gate::default() });
        assert_eq!(c.decide(&Event { at: at(100), what: What::Alert(low) }), Drop(Reason::Focus));
        let done = OwnAlert { kind: "download".into(), title: "Download complete".into(), body: "a.zip".into(), force: false };
        assert_eq!(c.decide(&Event { at: at(101), what: What::Alert(done) }), HistoryOnly(Reason::Focus), "worth looking back on: kept");
        let battery = OwnAlert { kind: "battery".into(), title: "Battery low".into(), body: "20%".into(), force: true };
        assert_eq!(pop(c.decide(&Event { at: at(102), what: What::Alert(battery) })).tag, "battery");
    }

    #[test]
    fn hundreds_of_toasts_stay_bounded() {
        let mut c = started();
        let mut list = Vec::new();
        for i in 0..600u32 {
            list.push(toast(i + 1, &format!("App {}", i % 40), 10, &format!("Title {i}"), "body"));
        }
        let l = c.look(at(11), Cause::Poll, list.clone());
        assert_eq!(l.decided.len(), 600);
        assert!(c.look(at(13), Cause::Poll, list).decided.is_empty());
        assert!(c.shown.len() <= MAX_SHOWN && c.prints.len() <= MAX_PRINTS);
        assert!(c.marks().shown.len() <= MAX_SHOWN);
        assert!(c.take_dirty() && !c.take_dirty());
    }

    #[test]
    fn apps_are_matched_by_program_or_name() {
        assert!(apps_match("Discord", "com.squirrel.Discord.Discord", "Discord", "Discord"));
        assert!(apps_match("Microsoft Teams", "MSTeams_8wekyb3d8bbwe!MSTeams", "ms-teams", ""));
        assert!(apps_match("Google Chrome", "Chrome", "chrome", "Google Chrome"));
        assert!(apps_match("WhatsApp", "5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App", "WhatsApp.Root", "WhatsApp"));
        assert!(!apps_match("Mail", "microsoft.windowscommunicationsapps", "Discord", "Discord"));
        assert!(!apps_match("X", "", "ab", ""));
    }
}
