//! Calls: telling a real call notice from a message that mentions one, the memory of what is ringing and which call
//! is on ([`Calls`], pure: it is told what was heard and answers with [`CallEvent`]s), the call apps' own shortcuts,
//! and pressing an app's own Answer / Decline / Leave button through Windows' accessibility tree.
//!
//! Nothing here listens to sound: who holds the microphone and how loud an app plays come from the audio crate; the
//! app hands those in ([`Calls::on_capture`], [`Calls::ring_tick`], [`FlashListen`]).

use crate::text::chat_app_key;
use std::collections::HashMap;

// ───────────────────────────── words (Pixo 2's CallText) ─────────────────────────────

// a notice that begins with these ("Incoming voice call", "Incoming call from Alex")
const STARTS: &[&str] = &[
    "incoming call", "incoming voice call", "incoming video call", "incoming audio call", "appel entrant", "appel vocal entrant", "appel vidéo entrant",
    "llamada entrante", "chiamata in arrivo", "eingehender anruf", "chamada recebida", "مكالمة واردة", "مكالمة صوتية واردة", "مكالمة فيديو واردة",
];

// a notice that ends with these, after who is calling ("Alex is calling you", "alex started a call.")
const ENDS: &[&str] = &[
    "is calling you", "is calling", "wants to call you", "started a call", "started a video call", "vous appelle", "a démarré un appel", "a lancé un appel",
    "a commencé un appel", "te está llamando", "inició una llamada", "ha iniziato una chiamata", "hat einen anruf gestartet", "iniciou uma chamada", "يتصل بك",
];

const OVER: &[&str] = &["missed", "manqué", "perdida", "persa", "verpasst", "فائتة", "ended", "terminé", "a duré", "lasted"];

// apps whose use of the microphone means "a call" (by the program's name: Discord, DiscordPTB, ms-teams, Zoom...)
const CALL_APPS: &[&str] = &["discord", "teams", "zoom", "slack", "skype", "whatsapp", "telegram", "signal", "webex", "messenger", "viber", "element"];
const BROWSERS: &[&str] = &["chrome", "msedge", "brave", "firefox", "opera", "vivaldi", "arc"];

/// A call that is over or was missed: a message, not a ring. Instant.
pub fn is_over(text: &str) -> bool {
    let t = text.to_lowercase();
    OVER.iter().any(|w| t.contains(w))
}

fn trim_notice(s: &str) -> &str {
    s.trim().trim_end_matches(['.', '…', '!', ' ', '\u{a0}']).trim()
}

/// Does this notification announce a call? Its title, or one line of its text, must be a call notice: short, and
/// shaped like one ("Incoming call…", "<who> is calling you" where <who> is the sender or the app). A friend writing
/// "who is calling you lol" is a message. Instant.
pub fn is_call_notice(title: &str, body: &str, app: &str) -> bool {
    if is_over(&format!("{title} {body}")) {
        return false;
    }
    is_call_line(title, title, app) || body.split('\n').flat_map(|l| l.split(" · ")).any(|line| is_call_line(line, title, app))
}

/// One line: is it a call notice? (The title and the app say who may be named in it.) Instant.
pub fn is_call_line(line: &str, title: &str, app: &str) -> bool {
    let s = trim_notice(line).to_lowercase();
    // a long line or a question is a message that mentions a call
    if s.is_empty() || s.chars().count() > 64 || s.contains('?') {
        return false;
    }
    if STARTS.iter().any(|w| s.starts_with(w)) {
        return true;
    }
    let (t, a) = (trim_notice(title).to_lowercase(), app.trim().to_lowercase());
    for w in ENDS {
        let Some(who) = s.strip_suffix(w) else { continue };
        let who = who.trim();
        if who.is_empty() || who.chars().count() > 40 {
            return false;
        }
        // the line is the title itself, the sender is who's calling, or the notice comes from the app (Teams: "Alex is calling you")
        return s == t || who == t || t.starts_with(&format!("{who} ")) || t.starts_with(&format!("{who}(")) || t.is_empty() || (!a.is_empty() && (t.contains(&a) || a.contains(&t)));
    }
    false
}

// a path's program name; a Store package's name as it is ("MSTeams_8wekyb3d8bbwe")
fn program(key: &str) -> &str {
    if !key.contains('\\') {
        return key;
    }
    let file = key.rsplit('\\').next().unwrap_or(key);
    file.rsplit_once('.').map_or(file, |(stem, _)| stem)
}

/// A web browser (Meet, Teams on the web...), by its program. Instant.
pub fn is_browser(path: &str) -> bool {
    BROWSERS.contains(&program(path).to_lowercase().as_str())
}

/// A calling app (or a browser), by its program's own name: a user or a folder called "Zoom" or "Signal" doesn't
/// make every program in it a calling app, nor does ZoomIt (a screen tool that records the microphone). Instant.
pub fn is_call_program(key: &str) -> bool {
    let name = program(key).to_lowercase();
    !name.starts_with("zoomit") && (CALL_APPS.iter().any(|a| name.contains(a)) || is_browser(key))
}

// ───────────────────────────── what's ringing, what call is on ─────────────────────────────

/// A sound level above this is "the app is playing something" (an open but silent stream doesn't count).
pub const AUDIBLE: f32 = 0.004;

const RING_MAX_MS: u64 = 45_000;
const DECLINED_MS: u64 = 45_000;

/// What the UI shows or stops showing.
#[derive(Clone, Debug, PartialEq)]
pub enum CallEvent {
    /// "Incoming call": `who` is the caller when known, else the app's name.
    RingStarted { app: String, who: String },
    /// The ring was heard before its notification came: now we know who's calling.
    RingNamed { who: String },
    /// Answered, declined, went quiet, or 45 s passed.
    RingStopped,
    /// A calling app holds the microphone. `switched`: the call moved to another app (same call, same timer).
    /// `announce`: worth a card ("On a call"): not when it was answered from its ring, nor when it was already going
    /// as Pixo started.
    CallStarted { key: String, switched: bool, announce: bool },
    CallEnded { key: String, lasted_ms: u64 },
}

/// What a notification meant to the calls.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Heard {
    /// It is about a call: not to be shown as a message.
    pub call: bool,
    pub event: Option<CallEvent>,
}

#[derive(Clone, Debug, PartialEq)]
struct Ring {
    app: String,
    who: String,
    path: Option<String>,
    since: u64,
    loud: bool,
    quiet: u32,
}

/// The call that is on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Call {
    /// The program holding the microphone: its path, or a Store app's package name.
    pub key: String,
    /// Its name as shown, once the app found it ([`Calls::name_call`]).
    pub name: Option<String>,
    /// When it began (the monotonic clock handed in, milliseconds).
    pub started_ms: u64,
}

/// One call, one card: the memory behind "is it ringing", "who", "is a call on". Pure: every method is instant, takes
/// the time (a monotonic clock, milliseconds) and what was heard, and answers with what changed.
#[derive(Debug, Default)]
pub struct Calls {
    ring: Option<Ring>,
    declined: Option<(String, u64)>,
    // A ringtone can stop just before Windows reports microphone activity.
    recent_ring: Option<(String, u64)>,
    call: Option<Call>,
    candidate: Option<String>,
    auto_open: bool,
    misses: u32,
    born: Option<u64>,
    toast_at: HashMap<String, u64>,
}

fn within(at: Option<u64>, now: u64, ms: u64) -> bool {
    at.is_some_and(|t| now.saturating_sub(t) < ms)
}

impl Calls {
    /// `now_ms`: when Pixo started (a call already going then gets no card).
    pub fn new(now_ms: u64) -> Self {
        Calls { born: Some(now_ms), ..Calls::default() }
    }

    pub fn ringing(&self) -> bool {
        self.ring.is_some()
    }
    /// (app, who) of the ring on screen.
    pub fn ring(&self) -> Option<(&str, &str)> {
        self.ring.as_ref().map(|r| (r.app.as_str(), r.who.as_str()))
    }
    /// The ringing app's program, when known (its ringtone is listened to: see [`Self::ring_tick`]).
    pub fn ring_path(&self) -> Option<&str> {
        self.ring.as_ref().and_then(|r| r.path.as_deref())
    }
    /// Found by [`ring_app_path`], or the program that flashed.
    pub fn set_ring_path(&mut self, path: Option<String>) {
        if let Some(r) = &mut self.ring {
            r.path = path;
        }
    }
    pub fn on_call(&self) -> bool {
        self.call.is_some()
    }
    /// Only an incoming call matched to the recording app can displace the saved page.
    /// Capture alone still enables call controls and normal call announcements.
    pub fn auto_open_start(&self) -> Option<u64> {
        self.call.as_ref().filter(|_| self.auto_open).map(|c| c.started_ms)
    }

    pub fn call(&self) -> Option<&Call> {
        self.call.as_ref()
    }
    /// The call app's name as shown ("Google Chrome"), once known: its notifications are told by it.
    pub fn name_call(&mut self, name: &str) {
        if let Some(c) = &mut self.call {
            c.name = Some(name.to_string());
        }
    }

    fn call_app_key(&self) -> Option<String> {
        self.call.as_ref().map(|c| chat_app_key(c.name.as_deref().unwrap_or_else(|| program(&c.key))))
    }

    /// The app whose other notifications wait ([`chat_app_key`] form): the one ringing, the one on the call, or the
    /// one just declined (45 s).
    pub fn holding(&self, now_ms: u64) -> Option<String> {
        if let Some(r) = &self.ring {
            return Some(chat_app_key(&r.app));
        }
        self.call_app_key().or_else(|| self.declined.as_ref().filter(|(_, at)| now_ms.saturating_sub(*at) < DECLINED_MS).map(|(app, _)| app.clone()))
    }

    /// A notification came (any, from any app). Only a real call notice rings; "Missed call" from the ringing app
    /// stops the ring. `may_ring`: nothing holds pop-ups back right now (in a game, a call notice starts no ring).
    pub fn on_toast(&mut self, now_ms: u64, app: &str, title: &str, body: &str, may_ring: bool) -> Heard {
        let key = chat_app_key(app);
        self.toast_at.retain(|_, at| now_ms.saturating_sub(*at) < 60_000);
        self.toast_at.insert(key.clone(), now_ms);
        if !is_call_notice(title, body, app) {
            let mut event = None;
            if is_over(&format!("{title} {body}")) {
                if self.recent_ring.as_ref().is_some_and(|(app, _)| app == &key) {
                    self.recent_ring = None;
                }
                if self.ring.as_ref().is_some_and(|r| chat_app_key(&r.app) == key) {
                    event = self.discard_ring();
                }
            }
            return Heard { call: false, event };
        }
        // you declined it: the app may tell of the same call again
        if self.declined.as_ref().is_some_and(|(a, at)| *a == key && now_ms.saturating_sub(*at) < DECLINED_MS) {
            return Heard { call: true, event: None };
        }
        let names = !title.trim().is_empty() && !is_call_line(title, title, app);
        if let Some(r) = &mut self.ring {
            // already ringing: the card on screen says it all (and now maybe who)
            if r.who == r.app && names && chat_app_key(&r.app) == key {
                r.who = title.trim().to_string();
                return Heard { call: true, event: Some(CallEvent::RingNamed { who: r.who.clone() }) };
            }
            return Heard { call: true, event: None };
        }
        if self.call.is_some() {
            // about the call you're in: nothing more to say; from another app: an ordinary notification
            return Heard { call: self.call_app_key().as_deref() == Some(key.as_str()), event: None };
        }
        let who = if names { title.trim().to_string() } else { app.to_string() };
        Heard { call: true, event: may_ring.then(|| self.start_ringing(now_ms, None, app, &who)) }
    }

    fn start_ringing(&mut self, now_ms: u64, path: Option<String>, app: &str, who: &str) -> CallEvent {
        self.recent_ring = None;
        self.ring = Some(Ring { app: app.to_string(), who: who.to_string(), path, since: now_ms, loud: false, quiet: 0 });
        CallEvent::RingStarted { app: app.to_string(), who: who.to_string() }
    }

    /// Stops the ring (the card was clicked, the app was opened). `Some(RingStopped)` if it was ringing.
    pub fn stop_ringing(&mut self, now_ms: u64) -> Option<CallEvent> {
        let ring = self.ring.take()?;
        if now_ms.saturating_sub(ring.since) < RING_MAX_MS {
            self.recent_ring = Some((chat_app_key(&ring.app), now_ms));
        }
        Some(CallEvent::RingStopped)
    }

    fn discard_ring(&mut self) -> Option<CallEvent> {
        self.recent_ring = None;
        self.ring.take().map(|_| CallEvent::RingStopped)
    }

    /// "Answer" was pressed: the ring stops, and the call that begins is this one (no second card).
    pub fn answered(&mut self, now_ms: u64) -> Option<CallEvent> {
        self.stop_ringing(now_ms)
    }

    /// "Decline" was pressed: the ring stops and the app's call notices stay quiet for 45 s.
    pub fn declined(&mut self, now_ms: u64) -> Option<CallEvent> {
        if let Some(r) = &self.ring {
            self.declined = Some((chat_app_key(&r.app), now_ms));
        }
        self.discard_ring()
    }

    /// Every second and a half while it rings. `loud`: did the ringing app play sound just now (the loudest of a
    /// few samples, a ringtone has gaps); `None` when its program isn't known (then the ring lasts as long as its
    /// alert, up to 45 s). Stops when a call is on, after 45 s, or when it went quiet for three checks after it rang.
    pub fn ring_tick(&mut self, now_ms: u64, loud: Option<bool>) -> Option<CallEvent> {
        let on_call = self.call.is_some();
        let r = self.ring.as_mut()?;
        if on_call || now_ms.saturating_sub(r.since) >= RING_MAX_MS {
            return self.discard_ring();
        }
        if let (Some(loud), true) = (loud, r.path.is_some()) {
            r.loud |= loud;
            r.quiet = if loud { 0 } else { r.quiet + 1 };
            if r.loud && r.quiet >= 3 {
                return self.stop_ringing(now_ms);
            }
        }
        None
    }

    /// A program flashed its taskbar button: could that be a call ringing (then listen: [`FlashListen`])?
    pub fn flash_may_ring(&self, path: &str) -> bool {
        self.call.is_none() && self.ring.is_none() && is_call_program(path) && !is_browser(path)
    }

    /// The flashing app kept sounding ([`FlashListen`] said yes): it rings, unless it sent a notification with the
    /// flash (that was a message, its sound was the ping). `flashed_ms`: when it flashed.
    pub fn ring_from_flash(&mut self, now_ms: u64, flashed_ms: u64, path: &str, app: &str) -> Option<CallEvent> {
        if self.call.is_some() || self.ring.is_some() {
            return None;
        }
        if self.toast_at.get(&chat_app_key(app)).is_some_and(|said| *said + 2000 > flashed_ms) {
            return None;
        }
        Some(self.start_ringing(now_ms, Some(path.to_string()), app, app))
    }

    /// How long until the next look at who holds the microphone: brisk on a call, while Windows says an app holds
    /// one (and the notch can be seen), or after a first hit; else a slow look as a safety net.
    pub fn pace_ms(&self, mic_in_use: bool, unseen: bool, eco: bool) -> u64 {
        if self.call.is_some() || self.candidate.is_some() || (mic_in_use && !unseen) {
            if eco { 5000 } else { 2500 }
        } else {
            15_000
        }
    }

    /// The programs recording from a microphone right now (paths, or package names for Store apps). `plays`: is this
    /// program also playing sound (a call plays the other side; recording a voice message doesn't)? A call starts
    /// after two looks in a row and ends after two misses.
    pub fn on_capture(&mut self, now_ms: u64, apps: &[String], plays: &dyn Fn(&str) -> bool) -> Option<CallEvent> {
        let calling: Vec<&String> = apps.iter().filter(|a| is_call_program(a)).collect();
        if let Some(c) = &self.call {
            if calling.iter().any(|p| p.eq_ignore_ascii_case(&c.key)) {
                self.misses = 0;
                self.candidate = None;
                return None;
            }
        }
        match calling.into_iter().find(|p| !p.contains('\\') || plays(p)) {
            Some(key) => {
                self.misses = 0;
                if !self.candidate.as_ref().is_some_and(|prev| prev.eq_ignore_ascii_case(key)) {
                    self.candidate = Some(key.clone());
                    return None;
                }
                self.candidate = None;
                let switched = self.call.is_some();
                // Consume the evidence once. A stream restarting, even in the same
                // app, cannot reuse an old ring to take over the next opening.
                let app = chat_app_key(program(key));
                let ringing = self.ring.take().is_some_and(|r| {
                    now_ms.saturating_sub(r.since) < RING_MAX_MS && chat_app_key(&r.app) == app
                });
                let recent = self.recent_ring.take().is_some_and(|(source, at)| {
                    source == app && now_ms.saturating_sub(at) < 20_000
                });
                let answered = !switched && (ringing || recent);
                let started_ms = self.call.as_ref().map_or(now_ms, |c| c.started_ms);
                self.call = Some(Call { key: key.clone(), name: None, started_ms });
                let announce = !switched && !answered && !within(self.born, now_ms, 20_000);
                self.auto_open = answered;
                Some(CallEvent::CallStarted { key: key.clone(), switched, announce })
            }
            None => {
                self.candidate = None;
                self.misses += u32::from(self.call.is_some());
                if self.misses < 2 {
                    return None;
                }
                self.misses = 0;
                let c = self.call.take()?;
                Some(CallEvent::CallEnded { key: c.key, lasted_ms: now_ms.saturating_sub(c.started_ms) })
            }
        }
    }
}

/// Is a flashing call app ringing, or was that a message's ping? Listen twice for two seconds (eight samples of the
/// app's sound level, 250 ms apart, the rounds a second apart): a ringtone is audible in at least half of the samples
/// both times.
#[derive(Clone, Copy, Debug, Default)]
pub struct FlashListen {
    samples: u32,
    audible: u32,
}

impl FlashListen {
    /// One sample of the app's level. `Some(true)`: it rings; `Some(false)`: it doesn't; `None`: keep listening
    /// (after the eighth sample: wait a second first).
    pub fn feed(&mut self, peak: f32) -> Option<bool> {
        self.samples += 1;
        self.audible += u32::from(peak > AUDIBLE);
        if self.samples % 8 != 0 {
            return None;
        }
        let heard = std::mem::take(&mut self.audible) >= 4;
        match (heard, self.samples) {
            (false, _) => Some(false),
            (true, 16) => Some(true),
            _ => None,
        }
    }
}

// ───────────────────────────── the call apps' own shortcuts (Pixo 2's CallKeys) ─────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Camera,
    Share,
    HangUp,
    Hand,
    Deafen,
    Chat,
    Answer,
    Decline,
}

/// A keyboard shortcut: the keys held (virtual-key codes) and the key pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub mods: &'static [u16],
    pub key: u16,
}

const CTRL: u16 = 0x11;
const SHIFT: u16 = 0x10;
const ALT: u16 = 0x12;

/// Which call app this is, as far as shortcuts go ("teams", "zoom", "meet", "discord"), or `None`. Instant.
pub fn app_of(key: &str, name: &str) -> Option<&'static str> {
    let k = format!("{key} {name}").to_lowercase();
    if k.contains("teams") {
        Some("teams")
    } else if k.contains("zoom") {
        Some("zoom")
    } else if k.contains("discord") {
        Some("discord")
    } else if ["chrome", "msedge", "brave", "firefox", "opera", "vivaldi", "arc.exe"].iter().any(|b| k.contains(b)) {
        Some("meet") // a call in a browser: Meet is the one with shortcuts (check the tab's title before any key)
    } else {
        None
    }
}

/// The documented shortcut for an action in an app ([`app_of`]), or `None` when the app has none. Instant.
pub fn shortcut(app: Option<&str>, act: Act) -> Option<Shortcut> {
    let (mods, key): (&'static [u16], u16) = match (app?, act) {
        ("teams", Act::Camera) => (&[CTRL, SHIFT], b'O' as u16),
        ("teams", Act::Share) => (&[CTRL, SHIFT], b'E' as u16),
        ("teams", Act::HangUp) => (&[CTRL, SHIFT], b'H' as u16),
        ("teams", Act::Hand) => (&[CTRL, SHIFT], b'K' as u16),
        ("teams", Act::Answer) => (&[CTRL, SHIFT], b'S' as u16), // accept (audio)
        ("teams", Act::Decline) => (&[CTRL, SHIFT], b'D' as u16),
        ("discord", Act::Answer) => (&[CTRL], 0x0D), // Ctrl+Enter: answer the incoming call
        ("discord", Act::Decline) => (&[], 0x1B),    // Esc: decline it
        ("zoom", Act::Camera) => (&[ALT], b'V' as u16),
        ("zoom", Act::Share) => (&[ALT], b'S' as u16),
        ("zoom", Act::HangUp) => (&[ALT], b'Q' as u16),
        ("zoom", Act::Hand) => (&[ALT], b'Y' as u16),
        ("meet", Act::Camera) => (&[CTRL], b'E' as u16),
        ("meet", Act::Hand) => (&[CTRL, ALT], b'H' as u16),
        ("discord", Act::Deafen) => (&[CTRL, SHIFT], b'D' as u16),
        // the call's own chat panel (only where the app has a documented shortcut for it)
        ("zoom", Act::Chat) => (&[ALT], b'H' as u16),
        ("meet", Act::Chat) => (&[CTRL, ALT], b'C' as u16),
        _ => return None,
    };
    Some(Shortcut { mods, key })
}

/// Presses the shortcut in the window, which the caller already brought to the front: `false` (and no key at all) if
/// it isn't the window in front. Any key being held (Ctrl, Shift, Alt, Win) is let go first, so the shortcut is
/// exactly this one. Instant.
pub fn press(window: isize, shortcut: Shortcut) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    fn key(vk: u16, up: bool) -> INPUT {
        let scan = unsafe { MapVirtualKeyW(vk as u32, MAPVK_VK_TO_VSC) } as u16;
        let ki = KEYBDINPUT { wVk: VIRTUAL_KEY(vk), wScan: scan, dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, time: 0, dwExtraInfo: 0 };
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }
    }
    if window == 0 || unsafe { GetForegroundWindow() }.0 as isize != window {
        return false;
    }
    let mut inputs = Vec::new();
    for held in [CTRL, SHIFT, ALT, 0x5B, 0x5C] {
        if unsafe { GetAsyncKeyState(held as i32) } as u16 & 0x8000 != 0 {
            inputs.push(key(held, true));
        }
    }
    inputs.extend(shortcut.mods.iter().map(|m| key(*m, false)));
    inputs.push(key(shortcut.key, false));
    inputs.push(key(shortcut.key, true));
    inputs.extend(shortcut.mods.iter().rev().map(|m| key(*m, true)));
    unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) == inputs.len() as u32 }
}

// ───────────────────────────── the apps' own buttons (Pixo 2's CallAnswer, CallLeave) ─────────────────────────────

// a name that is exactly one of these (after "(Ctrl+…)" and trailing dots are cut), whatever the case
const ANSWER: &[&str] = &[
    "Accept", "Answer", "Join call", "Join voice", "Accept call", "Answer call", "Pick up", "Accept with audio", "Accept call with audio", "Accept voice call",
    "Join with audio", "Accepter", "Répondre", "Décrocher", "Rejoindre", "Rejoindre l'appel", "Rejoindre l’appel", "Accepter l'appel", "Accepter l’appel",
    "Accepter avec l'audio", "Accepter avec l’audio", "Aceptar", "Contestar", "Responder", "Atender", "Aceitar", "Accetta", "Rispondi", "Annehmen",
    "Anruf annehmen", "قبول", "رد", "الرد",
];
// video answers: only when no audio-only one is there
const ANSWER_VIDEO: &[&str] = &["Accept with video", "Accept call with video", "Join with video", "Join Video", "Accepter avec la vidéo", "Aceptar con video", "Mit Video annehmen"];
const DECLINE: &[&str] = &[
    "Decline", "Decline call", "Reject", "Reject call", "Ignore call", "Dismiss call", "Refuser", "Refuser l'appel", "Refuser l’appel", "Rejeter", "Rechazar",
    "Recusar", "Rejeitar", "Rifiuta", "Ablehnen", "Anruf ablehnen", "رفض",
];
const LEAVE: &[&str] = &[
    "Disconnect", "Leave", "Leave call", "Leave meeting", "Hang up", "End call", "Leave the call",
    "Déconnecter", "Se déconnecter", "Quitter", "Quitter l'appel", "Quitter l’appel", "Quitter la réunion", "Raccrocher", "Terminer l'appel", "Terminer l’appel",
    "Mettre fin à l'appel", "Mettre fin à l’appel",
    "Desconectar", "Salir", "Salir de la llamada", "Colgar", "Finalizar llamada", "Abandonar la llamada", "Sair", "Sair da chamada", "Desligar", "Encerrar chamada",
    "Disconnetti", "Esci", "Abbandona chiamata", "Riaggancia", "Termina chiamata", "Trennen", "Verlassen", "Anruf verlassen", "Auflegen", "Anruf beenden",
    "Besprechung verlassen", "قطع الاتصال", "مغادرة", "مغادرة المكالمة", "إنهاء المكالمة", "مغادرة الاجتماع",
];
// the "are you sure?" step some apps add (Zoom: Leave → Leave meeting)
const LEAVE_CONFIRM: &[&str] = &[
    "Leave meeting", "Leave call", "End call", "Quitter la réunion", "Quitter l'appel", "Quitter l’appel", "Salir de la reunión", "Sair da reunião",
    "Abbandona riunione", "Besprechung verlassen", "مغادرة الاجتماع",
];

// where a plain "Accept" can mean something else (a friend request, an invite): only names that say "call"
fn strict_answer(name: &str) -> bool {
    let n = name.to_lowercase();
    ["call", "appel", "voice", "audio", "anruf"].iter().any(|w| n.contains(w)) || name == "Answer"
}

/// "Accept (Ctrl+Shift+S)" → "accept": stray spaces and dots trimmed, lower case.
fn button_name(s: &str) -> String {
    let s = match s.find(" (") {
        Some(cut) if cut > 0 => &s[..cut],
        _ => s,
    };
    s.replace('\u{a0}', " ").trim().trim_end_matches(['.', '…']).trim().to_lowercase()
}

fn named(name: &str, names: &[&str], strict: bool) -> bool {
    let n = button_name(name);
    names.iter().any(|x| (!strict || strict_answer(x)) && x.to_lowercase() == n)
}

pub(crate) mod uia {
    use super::named;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::*;

    /// Runs `f` with Windows' accessibility service (COM is set up for this thread if it wasn't).
    pub fn with<T>(f: impl FnOnce(&IUIAutomation) -> Option<T>) -> Option<T> {
        unsafe {
            let init = CoInitializeEx(None, COINIT_MULTITHREADED);
            let out = CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok().and_then(|a| f(&a));
            if init.is_ok() {
                CoUninitialize();
            }
            out
        }
    }

    /// The enabled button in the window whose name is one of `names` (one on screen first).
    pub fn find(uia: &IUIAutomation, window: isize, names: &[&str], strict: bool, split_buttons: bool) -> Option<IUIAutomationElement> {
        unsafe {
            let root = uia.ElementFromHandle(HWND(window as *mut _)).ok()?;
            let mut kind = uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_ButtonControlTypeId.0)).ok()?;
            if split_buttons {
                let split = uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(UIA_SplitButtonControlTypeId.0)).ok()?;
                kind = uia.CreateOrCondition(&kind, &split).ok()?;
            }
            let enabled = uia.CreatePropertyCondition(UIA_IsEnabledPropertyId, &VARIANT::from(true)).ok()?;
            let buttons = root.FindAll(TreeScope_Descendants, &uia.CreateAndCondition(&kind, &enabled).ok()?).ok()?;
            let mut hidden = None;
            for i in 0..buttons.Length().ok()? {
                let Ok(b) = buttons.GetElement(i) else { continue };
                if !named(&b.CurrentName().map(|n| n.to_string()).unwrap_or_default(), names, strict) {
                    continue;
                }
                if !b.CurrentIsOffscreen().map(|o| o.as_bool()).unwrap_or(false) {
                    return Some(b);
                }
                hidden.get_or_insert(b);
            }
            hidden
        }
    }

    /// Presses it; its name, or `None` when it can't be pressed.
    pub fn invoke(b: &IUIAutomationElement) -> Option<String> {
        unsafe {
            let name = b.CurrentName().ok()?.to_string();
            if let Ok(p) = b.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
                return p.Invoke().ok().map(|_| name);
            }
            let p = b.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId).ok()?;
            p.Toggle().ok().map(|_| name)
        }
    }
}

fn press_button(windows: &[isize], names: &[&str], strict: bool, fallback: &[&str], looks: u32) -> Option<String> {
    if windows.is_empty() {
        return None;
    }
    uia::with(|a| {
        // Chromium-based apps build their accessibility tree on the first look: look a few times
        for attempt in 0..looks {
            for (set, strict) in [(names, strict), (fallback, false)] {
                for w in windows {
                    if let Some(name) = uia::find(a, *w, set, strict, true).and_then(|b| uia::invoke(&b)) {
                        return Some(name);
                    }
                }
            }
            if attempt + 1 < looks {
                std::thread::sleep(std::time::Duration::from_millis(350));
            }
        }
        None
    })
}

/// Presses the app's own Answer button (Accept, Answer, Join call… in a few languages) in one of the windows; its
/// name, or `None` when none was found. `strict`: only names that say "call" (Discord's main window has other
/// "Accept" buttons). **Blocks** (up to a few seconds: `looks` looks, 350 ms apart): call it from a worker thread.
pub fn answer(windows: &[isize], looks: u32, strict: bool) -> Option<String> {
    press_button(windows, ANSWER, strict, ANSWER_VIDEO, looks)
}

/// Presses the app's own Decline button in one of the windows; its name, or `None`. **Blocks** like [`answer`].
pub fn decline(windows: &[isize], looks: u32) -> Option<String> {
    press_button(windows, DECLINE, false, &[], looks)
}

/// Leaves a call by pressing the app's own leave button (Disconnect, Leave, End call, Hang up…) in one of the call's
/// windows, and confirms "leave the meeting?" when the app asks. No key is typed, no window comes forward. `current`
/// is asked before each press: is this still the call to leave? The button's name, or `None`. **Blocks** (up to
/// ~2.5 s): call it from a worker thread.
pub fn leave(windows: &[isize], current: &dyn Fn() -> bool) -> Option<String> {
    if windows.is_empty() {
        return None;
    }
    let pause = |ms| std::thread::sleep(std::time::Duration::from_millis(ms));
    uia::with(|a| {
        for _ in 0..3 {
            if !current() {
                return None;
            }
            for w in windows {
                let Some(b) = uia::find(a, *w, LEAVE, false, false) else { continue };
                let Some(name) = current().then(|| uia::invoke(&b)).flatten() else { continue };
                for _ in 0..4 {
                    if !current() {
                        break;
                    }
                    pause(300);
                    if let Some(b) = windows.iter().find_map(|w| uia::find(a, *w, LEAVE_CONFIRM, false, false)) {
                        if current() {
                            uia::invoke(&b);
                        }
                        break;
                    }
                }
                return Some(name);
            }
            pause(350);
        }
        None
    })
}

// ───────────────────────────── the call's windows ─────────────────────────────

/// A visible top-level window of another program.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Win {
    pub hwnd: isize,
    pub pid: u32,
    /// Its program's full path.
    pub path: String,
    pub title: String,
    /// Width × height, in pixels.
    pub area: i64,
}

/// Every visible top-level window whose program can be told (Pixo's own left out). Quick (a few milliseconds), but
/// it asks Windows about each window: not for every frame.
pub fn visible_windows() -> Vec<Win> {
    use windows::core::{BOOL, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT};
    use windows::Win32::System::Threading::{GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible};

    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> BOOL {
        let list = unsafe { &mut *(out.0 as *mut Vec<HWND>) };
        if unsafe { IsWindowVisible(h) }.as_bool() {
            list.push(h);
        }
        true.into()
    }
    fn path_of(pid: u32) -> Option<String> {
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buf = [0u16; 1024];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).is_ok();
            let _ = CloseHandle(process);
            ok.then(|| String::from_utf16_lossy(&buf[..len as usize]))
        }
    }

    let mut handles: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut handles as *mut _ as isize)) };
    let me = unsafe { GetCurrentProcessId() };
    let mut paths: HashMap<u32, Option<String>> = HashMap::new();
    let mut out = Vec::new();
    for h in handles {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        if pid == me || pid == 0 {
            continue;
        }
        let Some(path) = paths.entry(pid).or_insert_with(|| path_of(pid)).clone() else { continue };
        let mut text = [0u16; 512];
        let n = unsafe { GetWindowTextW(h, &mut text) }.max(0) as usize;
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(h, &mut r) };
        out.push(Win { hwnd: h.0 as isize, pid, path, title: String::from_utf16_lossy(&text[..n]), area: (r.right - r.left) as i64 * (r.bottom - r.top) as i64 });
    }
    out
}

const CALL_SITES: &[&str] = &["Meet", "Teams", "Zoom", "Discord", "WhatsApp", "Slack", "Messenger", "Telegram", "Skype", "Jitsi", "Webex", "Signal"];

fn first_word(app: &str) -> String {
    chat_app_key(app).split(' ').find(|w| !w.is_empty()).unwrap_or("").to_string()
}

/// The ringing app's windows among `all`, smallest first (a call's own pop-up before the main window): by its
/// program when known, else by name; a browser's only when its title names a calling site (Meet, WhatsApp,
/// Messenger…). Instant.
pub fn ring_windows(all: &[Win], path: Option<&str>, app: &str) -> Vec<isize> {
    let first = first_word(app);
    let app_l = app.to_lowercase();
    let mut found: Vec<&Win> = all
        .iter()
        .filter(|w| {
            let title = w.title.to_lowercase();
            // its program, or one named after the app (Teams rings through a helper, its windows are ms-teams.exe)
            let mine = path.is_some_and(|p| p.eq_ignore_ascii_case(&w.path)) || (first.chars().count() >= 3 && program(&w.path).to_lowercase().contains(&first));
            let site = || CALL_SITES.iter().map(|s| s.to_lowercase()).any(|s| title.contains(&s) && (app_l.contains(&s) || title.contains(&first) || (s == "meet" && ["google", "meet", "chrome"].contains(&first.as_str()))));
            (mine || (is_browser(&w.path) && !title.is_empty() && site())) && w.area >= 80 * 40 // (smaller: a hidden helper, not a window)
        })
        .collect();
    found.sort_by_key(|w| w.area);
    found.iter().map(|w| w.hwnd).collect()
}

/// The ringing app's program (for its windows, and to hear when it stops), from its name. Instant.
pub fn ring_app_path(all: &[Win], app: &str) -> Option<String> {
    let first = first_word(app);
    let wins = ring_windows(all, None, app);
    wins.iter().filter_map(|h| all.iter().find(|w| w.hwnd == *h)).find(|w| !is_browser(&w.path) && program(&w.path).to_lowercase().contains(&first)).map(|w| w.path.clone())
}

/// Every window of the call's app among `all` (`key`: [`Call::key`]; `path`: its program when found). `browser`:
/// only windows whose tab in front is a call. Instant.
pub fn call_windows(all: &[Win], key: &str, path: Option<&str>, browser: bool) -> Vec<isize> {
    let parts: Vec<String> = key.split('_').filter(|p| !p.is_empty()).map(str::to_lowercase).collect();
    all.iter()
        .filter(|w| !w.title.is_empty())
        .filter(|w| match path {
            Some(p) => p.eq_ignore_ascii_case(&w.path),
            None => parts.iter().all(|p| w.path.to_lowercase().contains(p)),
        })
        .filter(|w| !browser || CALL_SITES[..11].iter().any(|s| w.title.to_lowercase().contains(&s.to_lowercase())))
        .map(|w| w.hwnd)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_notice_is_short_and_shaped_like_one() {
        assert!(is_call_notice("Alex", "Incoming voice call", "WhatsApp"));
        assert!(is_call_notice("Incoming call from Alex", "", "Skype"));
        assert!(is_call_notice("Alex", "Alex is calling you", "Microsoft Teams"));
        assert!(is_call_notice("Microsoft Teams", "Sam is calling you.", "Microsoft Teams"));
        assert!(is_call_notice("sam (Design Club)", "sam started a call", "Discord"));
        assert!(is_call_notice("Zoé", "Appel vocal entrant…", "WhatsApp"));
        assert!(is_call_notice("", "someone is calling", "App"));
        assert!(is_call_notice("Alex", "hello · Incoming video call", "Signal"), "one of its lines");
        // messages that only mention a call
        assert!(!is_call_notice("Alex", "who is calling you lol", "WhatsApp"));
        assert!(!is_call_notice("Alex", "is someone calling you?", "WhatsApp"));
        assert!(!is_call_notice("Alex", "Sam is calling you", "WhatsApp"), "said by someone else");
        assert!(!is_call_notice("Alex", "Missed voice call", "WhatsApp"));
        assert!(!is_call_notice("Alex", "Incoming call ended", "WhatsApp"));
        assert!(!is_call_notice("Alex", "incoming call from the office about the thing we discussed yesterday, call them back", "Mail"));
        assert!(!is_call_notice("Alex", "see you", "WhatsApp"));
    }

    #[test]
    fn call_programs_by_their_own_name() {
        assert!(is_call_program(r"C:\Users\x\AppData\Local\Discord\app-1.0.9\Discord.exe"));
        assert!(is_call_program("MSTeams_8wekyb3d8bbwe"));
        assert!(is_call_program(r"C:\Program Files\Google\Chrome\Application\chrome.exe"));
        assert!(!is_call_program(r"C:\Users\Zoom\Documents\notepad.exe"), "a folder's name doesn't count");
        assert!(!is_call_program(r"C:\Tools\ZoomIt64.exe"));
        assert!(is_browser(r"C:\x\msedge.exe") && !is_browser(r"C:\x\Discord.exe") && !is_browser("chromedriver"));
    }

    #[test]
    fn a_notice_rings_once_and_learns_who() {
        let mut c = Calls::new(0);
        let h = c.on_toast(100_000, "WhatsApp", "Alex", "Incoming voice call", true);
        assert_eq!(h, Heard { call: true, event: Some(CallEvent::RingStarted { app: "WhatsApp".into(), who: "Alex".into() }) });
        assert_eq!(c.holding(100_001).as_deref(), Some("whatsapp"));
        // told again: the card on screen says it all
        assert_eq!(c.on_toast(101_000, "WhatsApp", "Alex", "Incoming voice call", true), Heard { call: true, event: None });
        // a message from the same app while it rings: not a call, no event
        assert_eq!(c.on_toast(102_000, "WhatsApp", "Alex", "pick up!", true), Heard::default());
        // "Missed call": the ring stops, the notice is a message
        assert_eq!(c.on_toast(110_000, "WhatsApp", "Alex", "Missed voice call", true), Heard { call: false, event: Some(CallEvent::RingStopped) });
        assert!(!c.ringing());

        // heard by its ringtone first (no name), then its notification names the caller
        let mut c = Calls::new(0);
        assert!(c.flash_may_ring(r"C:\x\Discord.exe") && !c.flash_may_ring(r"C:\x\chrome.exe") && !c.flash_may_ring(r"C:\x\notepad.exe"));
        assert_eq!(c.ring_from_flash(205_000, 200_000, r"C:\x\Discord.exe", "Discord"), Some(CallEvent::RingStarted { app: "Discord".into(), who: "Discord".into() }));
        assert_eq!(c.ring_path(), Some(r"C:\x\Discord.exe"));
        assert_eq!(c.on_toast(206_000, "Discord", "Sam", "Incoming call", true).event, Some(CallEvent::RingNamed { who: "Sam".into() }));
        assert_eq!(c.ring(), Some(("Discord", "Sam")));
    }

    #[test]
    fn a_flash_with_a_notification_is_a_message() {
        let mut c = Calls::new(0);
        c.on_toast(199_500, "Discord", "Sam", "hello", true);
        assert_eq!(c.ring_from_flash(205_000, 200_000, r"C:\x\Discord.exe", "Discord"), None);
        // listening: a ringtone is audible in half of the samples, both rounds
        let mut l = FlashListen::default();
        let mut verdict = None;
        for i in 0..16 {
            verdict = l.feed(if i % 2 == 0 { 0.2 } else { 0.0 });
        }
        assert_eq!(verdict, Some(true));
        let mut l = FlashListen::default();
        let ping: Vec<Option<bool>> = (0..8).map(|i| l.feed(if i < 2 { 0.3 } else { 0.0 })).collect();
        assert_eq!(ping[7], Some(false), "a ping is over in half a second");
        assert!(ping[..7].iter().all(Option::is_none));
        let mut l = FlashListen::default();
        let burst: Vec<Option<bool>> = (0..16).map(|i| l.feed(if i < 8 { 0.3 } else { 0.001 })).collect();
        assert_eq!((burst[7], burst[15]), (None, Some(false)), "a burst that stopped");
    }

    #[test]
    fn a_ring_stops_by_itself() {
        // from a notification (no program known): as long as its alert, 45 s at most
        let mut c = Calls::new(0);
        c.on_toast(100_000, "WhatsApp", "Alex", "Incoming voice call", true);
        assert_eq!(c.ring_tick(130_000, None), None);
        assert_eq!(c.ring_tick(145_500, None), Some(CallEvent::RingStopped));
        // by its ringtone: quiet for three checks after it was heard
        let mut c = Calls::new(0);
        c.ring_from_flash(100_000, 99_000, r"C:\x\Discord.exe", "Discord");
        assert_eq!(c.ring_tick(101_500, Some(false)), None, "not heard yet: its ringtone may be off");
        assert_eq!(c.ring_tick(103_000, Some(false)), None);
        assert_eq!(c.ring_tick(104_500, Some(false)), None);
        assert_eq!(c.ring_tick(106_000, Some(true)), None);
        assert_eq!(c.ring_tick(107_500, Some(false)), None, "a gap in the ringtone");
        assert_eq!(c.ring_tick(109_000, Some(true)), None);
        for t in [110_500, 112_000] {
            assert_eq!(c.ring_tick(t, Some(false)), None);
        }
        assert_eq!(c.ring_tick(113_500, Some(false)), Some(CallEvent::RingStopped));
        assert_eq!(c.ring_tick(115_000, Some(false)), None, "nothing rings");
    }

    #[test]
    fn declined_stays_quiet_for_a_while() {
        let mut c = Calls::new(0);
        c.on_toast(100_000, "Microsoft Teams", "Lina", "Lina is calling you", true);
        assert_eq!(c.declined(103_000), Some(CallEvent::RingStopped));
        assert_eq!(c.on_toast(105_000, "Microsoft Teams", "Lina", "Lina is calling you", true), Heard { call: true, event: None });
        assert_eq!(c.holding(105_000).as_deref(), Some("teams"));
        assert!(c.on_toast(160_000, "Microsoft Teams", "Lina", "Lina is calling you", true).event.is_some(), "a new call later rings");
    }

    #[test]
    fn two_unrelated_recorders_do_not_make_a_call() {
        let mut c = Calls::new(0);
        let a = vec![r"C:\Discord.exe".to_owned()];
        let b = vec![r"C:\zoom.exe".to_owned()];
        for (i, apps) in [&a, &b, &a, &b].into_iter().enumerate() {
            assert!(c.on_capture(1000 * i as u64, apps, &|_| true).is_none());
        }
        assert!(c.on_capture(4000, &b, &|_| true).is_some());
        for (i, apps) in [&a, &b, &a].into_iter().enumerate() {
            assert!(c.on_capture(5000 + 1000 * i as u64, apps, &|_| true).is_none());
        }
        assert_eq!(c.call().unwrap().key, b[0]);
    }

    #[test]
    fn ongoing_audio_at_startup_never_hijacks_the_saved_page() {
        let mut calls = Calls::new(0);
        let apps = [r"C:\x\Discord.exe".to_string()];
        let plays = |_: &str| true;
        for ms in [1000, 2000, 24000] {
            calls.on_capture(ms, &apps, &plays);
            assert_eq!(calls.auto_open_start(), None);
        }
        assert!(calls.on_call());
        for ms in [25000, 26000] { calls.on_capture(ms, &[], &plays); }
        for ms in [27000, 28000] { calls.on_capture(ms, &apps, &plays); }
        assert_eq!(calls.auto_open_start(), None, "restarting audio is not an incoming call");
        for ms in [29000, 30000] { calls.on_capture(ms, &[], &plays); }
        assert_eq!(calls.auto_open_start(), None);
    }

    #[test]
    fn auto_open_needs_a_fresh_matching_ring_used_only_once() {
        let discord = [r"C:\x\Discord.exe".to_string()];
        let mut c = Calls::new(0);
        c.on_toast(30_000, "Discord", "Sam", "Incoming call", true);
        for ms in [31_000, 32_000] { c.on_capture(ms, &discord, &|_| true); }
        assert_eq!(c.auto_open_start(), Some(32_000));
        for ms in [33_000, 34_000] { c.on_capture(ms, &[], &|_| true); }
        for ms in [35_000, 36_000] { c.on_capture(ms, &discord, &|_| true); }
        assert!(c.on_call());
        assert_eq!(c.auto_open_start(), None);
    }

    #[test]
    fn auto_open_rejects_missed_declined_stale_or_unrelated_rings() {
        for case in ["missed", "declined", "expired", "stale", "other", "other_answer", "late_missed"] {
            let mut c = Calls::new(0);
            let app = if case.starts_with("other") { "WhatsApp" } else { "Discord" };
            c.on_toast(30_000, app, "Sam", "Incoming call", true);
            match case {
                "missed" => { c.on_toast(31_000, app, "Sam", "Missed call", true); }
                "declined" => { c.declined(31_000); }
                "stale" | "other_answer" => { c.answered(31_000); }
                "late_missed" => {
                    c.stop_ringing(31_000);
                    c.on_toast(32_000, app, "Sam", "Missed call", true);
                }
                _ => {}
            }
            let start = match case { "expired" => 76_000, "stale" => 52_000, _ => 33_000 };
            let discord = [r"C:\x\Discord.exe".to_string()];
            for ms in [start, start + 1000] { c.on_capture(ms, &discord, &|_| true); }
            assert!(c.on_call());
            assert_eq!(c.auto_open_start(), None, "{case}");
        }
    }

    #[test]
    fn a_call_needs_two_looks_and_ends_after_two_misses() {
        let discord = vec![r"C:\x\Discord.exe".to_string()];
        let none: Vec<String> = vec![];
        let plays = |_: &str| true;
        let mut c = Calls::new(0);
        assert_eq!(c.pace_ms(false, false, false), 15_000);
        assert_eq!(c.on_capture(100_000, &discord, &plays), None);
        assert_eq!(c.pace_ms(false, false, false), 2500, "after a first hit the second look comes quickly");
        assert_eq!(c.on_capture(102_500, &discord, &plays), Some(CallEvent::CallStarted { key: discord[0].clone(), switched: false, announce: true }));
        assert!(c.on_call() && c.pace_ms(false, true, true) == 5000);
        assert_eq!(c.holding(103_000).as_deref(), Some("discord"));
        assert_eq!(c.on_capture(105_000, &none, &plays), None, "one miss isn't the end");
        assert_eq!(c.on_capture(107_500, &discord, &plays), None);
        assert_eq!(c.on_capture(110_000, &none, &plays), None);
        assert_eq!(c.on_capture(112_500, &none, &plays), Some(CallEvent::CallEnded { key: discord[0].clone(), lasted_ms: 10_000 }));
        assert!(!c.on_call());

        // recording a voice message (the app records but plays nothing) isn't a call; a quick voice search neither
        let mut c = Calls::new(0);
        for t in [100_000, 102_500, 105_000] {
            assert_eq!(c.on_capture(t, &discord, &|_| false), None);
        }
        assert_eq!(c.on_capture(107_500, &discord, &plays), None);
        assert_eq!(c.on_capture(110_000, &none, &plays), None);
        assert_eq!(c.on_capture(112_500, &discord, &plays), None, "two in a row, not two in all");
        // a program that isn't a calling app holding the mic is nothing
        assert_eq!(c.on_capture(200_000, &[r"C:\x\obs64.exe".to_string()], &plays), None);
        assert_eq!(c.on_capture(202_500, &[r"C:\x\obs64.exe".to_string()], &plays), None);
    }

    #[test]
    fn no_second_card_for_a_call_already_known() {
        let teams = vec!["MSTeams_8wekyb3d8bbwe".to_string()];
        let plays = |_: &str| false; // (a Store app is taken at its word)
        // already going when Pixo started
        let mut c = Calls::new(100_000);
        c.on_capture(101_000, &teams, &plays);
        assert_eq!(c.on_capture(103_500, &teams, &plays), Some(CallEvent::CallStarted { key: teams[0].clone(), switched: false, announce: false }));
        // answered from its ring
        let mut c = Calls::new(0);
        c.on_toast(100_000, "Microsoft Teams", "Lina", "Lina is calling you", true);
        assert_eq!(c.answered(102_000), Some(CallEvent::RingStopped));
        c.on_capture(103_000, &teams, &plays);
        assert_eq!(c.on_capture(105_500, &teams, &plays), Some(CallEvent::CallStarted { key: teams[0].clone(), switched: false, announce: false }));
        assert_eq!(c.auto_open_start(), Some(105_500));
        // its own "call" notices during the call: nothing to add; another app's: an ordinary notification
        assert_eq!(c.on_toast(110_000, "Microsoft Teams", "Sam", "Sam is calling you", true), Heard { call: true, event: None });
        assert_eq!(c.on_toast(111_000, "WhatsApp", "Alex", "Incoming voice call", true), Heard { call: false, event: None });
        // the call moves to another app: the same call
        let zoom = vec![r"C:\x\Zoom.exe".to_string()];
        c.on_capture(120_000, &zoom, &|_| true);
        assert_eq!(c.on_capture(122_500, &zoom, &|_| true), Some(CallEvent::CallStarted { key: zoom[0].clone(), switched: true, announce: false }));
        assert_eq!(c.call().map(|k| k.started_ms), Some(105_500));
        assert_eq!(c.auto_open_start(), None, "the new app never rang");
        c.name_call("Zoom Workplace");
        assert_eq!(c.holding(123_000).as_deref(), Some("zoom"));
    }

    #[test]
    fn shortcuts_are_the_documented_ones() {
        assert_eq!(app_of(r"C:\x\ms-teams.exe", "Microsoft Teams"), Some("teams"));
        assert_eq!(app_of(r"C:\x\chrome.exe", "Google Chrome"), Some("meet"));
        assert_eq!(app_of(r"C:\x\WhatsApp.exe", "WhatsApp"), None);
        assert_eq!(shortcut(Some("teams"), Act::HangUp), Some(Shortcut { mods: &[0x11, 0x10], key: b'H' as u16 }));
        assert_eq!(shortcut(Some("discord"), Act::Decline), Some(Shortcut { mods: &[], key: 0x1B }));
        assert_eq!(shortcut(Some("meet"), Act::HangUp), None);
        assert_eq!(shortcut(None, Act::Camera), None);
        // no window: no key is ever sent
        assert!(!press(0, Shortcut { mods: &[], key: 0x1B }));
    }

    #[test]
    fn only_buttons_with_exactly_these_names() {
        assert!(named("Accept (Ctrl+Shift+S)", ANSWER, false));
        assert!(named("  join call… ", ANSWER, false));
        assert!(named("Accepter l’appel", ANSWER, true));
        assert!(!named("Accept", ANSWER, true), "a friend request's Accept, where strict");
        assert!(named("Answer", ANSWER, true));
        assert!(!named("Accept all cookies", ANSWER, false));
        assert!(named("Leave", LEAVE, false) && !named("Leave a comment", LEAVE, false));
        assert!(named("DECLINE", DECLINE, false));
        // nothing to look in: nothing pressed, no wait
        assert_eq!(answer(&[], 3, false), None);
        assert_eq!(decline(&[], 3), None);
        assert_eq!(leave(&[], &|| true), None);
    }

    #[test]
    fn the_call_s_windows() {
        let w = |hwnd, path: &str, title: &str, area| Win { hwnd, pid: hwnd as u32, path: path.into(), title: title.into(), area };
        let all = vec![
            w(1, r"C:\Apps\Discord\Discord.exe", "#general | Design Club - Discord", 1_200_000),
            w(2, r"C:\Apps\Discord\Discord.exe", "Incoming call", 90_000),
            w(3, r"C:\Apps\Discord\Discord.exe", "", 100),
            w(4, r"C:\Program Files\Google\Chrome\Application\chrome.exe", "Meet - abc-defg-hij - Google Chrome", 2_000_000),
            w(5, r"C:\Program Files\Google\Chrome\Application\chrome.exe", "Inbox - Google Chrome", 2_000_000),
            w(6, r"C:\Program Files\WindowsApps\MSTeams_24_x64__8wekyb3d8bbwe\ms-teams.exe", "Chat | Microsoft Teams", 1_500_000),
            w(7, r"C:\Windows\notepad.exe", "discord notes.txt - Notepad", 500_000),
        ];
        assert_eq!(ring_windows(&all, None, "Discord"), [2, 1], "smallest first, the helper left out");
        assert_eq!(ring_windows(&all, Some(r"c:\apps\discord\discord.exe"), "Something"), [2, 1]);
        assert_eq!(ring_windows(&all, None, "Microsoft Teams"), [6]);
        assert_eq!(ring_windows(&all, None, "Google Meet"), [4], "a browser only by its tab");
        assert_eq!(ring_windows(&all, None, "Mail"), Vec::<isize>::new());
        assert_eq!(ring_app_path(&all, "Discord").as_deref(), Some(r"C:\Apps\Discord\Discord.exe"));
        assert_eq!(ring_app_path(&all, "Google Meet"), None);
        assert_eq!(call_windows(&all, "MSTeams_8wekyb3d8bbwe", None, false), [6]);
        assert_eq!(call_windows(&all, r"C:\Apps\Discord\Discord.exe", Some(r"C:\Apps\Discord\Discord.exe"), false), [1, 2]);
        assert_eq!(call_windows(&all, "chrome", Some(r"C:\Program Files\Google\Chrome\Application\chrome.exe"), true), [4]);
    }
}
