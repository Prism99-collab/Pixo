//! Now-playing for any app that talks to Windows' media controls (Spotify, browsers, Media Player…) and, with the
//! "Pixo Media" extension, for every browser tab that plays.
//!
//! One worker thread owns everything Windows hands out. It sleeps until Windows (or the extension, or a button)
//! says something changed, updates a plain [`Snapshot`] behind a mutex, and calls the `wake` it was given. The UI
//! reads `snapshot()` (cheap) and counts the seconds itself with `position_now()`: nothing here ticks.
//!
//! Which player is "the" one in front, in order:
//! 1. the one you picked, while it's open;
//! 2. the one in front that you just paused, for 45 s (its play button stays where you left it) unless another
//!    player starts meanwhile;
//! 3. the player Windows just moved its own media keys to, if it plays;
//! 4. the one in front, while it plays;
//! 5. whatever else plays: Windows' own choice first, then the one that started last;
//! 6. nothing plays: the one in front stays; else Windows' choice, an app, a tab.
//!
//! A player that starts while the one in front is paused takes the front at once (you moved on).

use crate::art::{self, ArtInfo};
use crate::tidy;
use crate::util::wait;
use crate::weblink::{WebLink, WebTab};
use pixo_core::{http, Wake};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::{
    CurrentSessionChangedEventArgs, GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionMediaProperties as Props, GlobalSystemMediaTransportControlsSessionPlaybackControls as Controls,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status, MediaPropertiesChangedEventArgs, PlaybackInfoChangedEventArgs, SessionsChangedEventArgs,
    TimelinePropertiesChangedEventArgs,
};
use windows::Media::MediaPlaybackAutoRepeatMode as RepeatMode;
use windows::Storage::Streams::{Buffer, DataReader, InputStreamOptions};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

// ───────────────────────────── what the UI sees ─────────────────────────────

/// The player's repeat mode, when it says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Repeat {
    /// The app doesn't say.
    #[default]
    Unknown,
    Off,
    /// The whole list.
    All,
    /// This song.
    One,
}

/// One app or browser tab that can play: what it shows and whether it's playing right now.
#[derive(Clone, Debug, Default)]
pub struct Player {
    /// Stays the same while the player is open; never reused.
    pub id: u32,
    /// "Spotify.exe", "Chrome", "SpotifyAB.SpotifyMusic_…!Spotify"; for a tab, its browser ("Brave").
    pub app_id: String,
    /// "Brave", "Spotify", "Media Player"; for a tab, its site ("youtube.com").
    pub app_name: String,
    /// The process to look for ("chrome", "spotify"): its volume, its window. A best guess for Store apps.
    pub exe: String,
    /// A browser tab the extension reports (not a session of Windows').
    pub is_web: bool,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    /// The cover as the app gave it (JPEG, PNG… bytes), and what it looks like. `art_serial` changes with it.
    pub art: Option<Arc<Vec<u8>>>,
    pub art_info: ArtInfo,
    pub art_serial: u64,
}

/// Everything about what's playing, at one moment. Plain data: keep it, compare it, read it on any thread.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    /// False until Windows has answered once (a moment after start).
    pub ready: bool,
    /// Every player, in the order it appeared.
    pub players: Vec<Player>,
    /// The one the notch follows (`None`: nothing has a media session open). The fields below are its own.
    pub current: Option<u32>,
    /// Its app id (see [`Player::app_id`]) and process.
    pub source_app: String,
    pub exe: String,
    pub is_web: bool,
    pub title: String,
    pub artist: String,
    /// The album, when the app says.
    pub album: String,
    pub playing: bool,
    /// False: the app gives no timeline (no length, no position): show no progress bar.
    pub has_timeline: bool,
    /// The song's length (zero: unknown, or a live stream).
    pub duration: Duration,
    /// Where it was at `position_at`; see [`Snapshot::position_now`].
    pub position: Duration,
    pub position_at: Option<Instant>,
    /// The playback speed (1 normally; 1.5, 2 in a video player): the position counts at that speed.
    pub rate: f64,
    /// What the player lets you do (an app that can't seek or skip says so).
    pub can_seek: bool,
    pub can_next: bool,
    pub can_previous: bool,
    pub can_shuffle: bool,
    pub can_repeat: bool,
    /// Shuffle and repeat, when the app offers them (`None` / `Unknown`: it doesn't say).
    pub shuffle: Option<bool>,
    pub repeat: Repeat,
    /// The cover (the app's, or for a song that came without one its album's, found by name), and its colours.
    pub art: Option<Arc<Vec<u8>>>,
    pub art_info: ArtInfo,
    /// Changes whenever `art` does: decode the picture again only then.
    pub art_serial: u64,
    /// Goes up by one when a new song starts (not when another player merely comes to the front): the moment to
    /// announce it.
    pub track_serial: u64,
}

impl Snapshot {
    /// Something has a media session open.
    pub fn has_session(&self) -> bool {
        self.current.is_some()
    }

    /// The player in front.
    pub fn current_player(&self) -> Option<&Player> {
        self.players.iter().find(|p| Some(p.id) == self.current)
    }

    /// Where the song is right now: counted on from the last report at the player's speed, never past its end.
    /// Instant; call it every frame if you like.
    pub fn position_now(&self) -> Duration {
        position_at(self.position, self.position_at.filter(|_| self.playing), self.rate, self.duration, Instant::now())
    }
}

fn position_at(pos: Duration, since: Option<Instant>, rate: f64, duration: Duration, now: Instant) -> Duration {
    let rate = if rate.is_finite() && rate > 0.0 { rate.min(16.0) } else { 1.0 };
    let p = match since {
        Some(at) => pos.saturating_add(now.saturating_duration_since(at).mul_f64(rate)),
        None => pos,
    };
    if !duration.is_zero() && p > duration { duration } else { p }
}

/// Now-playing. Cheap to clone; every method is instant (safe on the UI thread): commands are handed to the worker.
#[derive(Clone)]
pub struct Media(Arc<Handle>);

struct Handle {
    shared: Arc<Shared>,
    tx: Sender<Msg>,
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Stop);
    }
}

struct Shared {
    front: Mutex<Front>,
    cover_lookup: AtomicBool,
}

struct Front {
    snap: Arc<Snapshot>,
    /// Buttons pressed that the worker hasn't got to yet: until it has, what the UI showed at the press (playing
    /// or not, the position sought) stands.
    pending: u32,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Media {
    /// Starts watching, on a worker thread of its own. `wake` is called (from that thread) after the snapshot
    /// changed in a way worth drawing. With `link`, the extension's browser tabs join the players. Instant.
    pub fn start(wake: Wake, link: Option<WebLink>) -> Media {
        let (tx, rx) = mpsc::channel();
        let shared = Arc::new(Shared { front: Mutex::new(Front { snap: Arc::default(), pending: 0 }), cover_lookup: AtomicBool::new(true) });
        if let Some(link) = &link {
            let tx = tx.clone();
            link.hook(Arc::new(move || {
                let _ = tx.send(Msg::Web);
            }));
        }
        let worker = (shared.clone(), tx.clone());
        let spawned = std::thread::Builder::new().name("pixo-media".into()).spawn(move || Worker::new(worker.0, wake, worker.1, link).run(rx));
        if let Err(e) = spawned {
            pixo_core::log!("media: no thread ({e})");
        }
        Media(Arc::new(Handle { shared, tx }))
    }

    /// Readers share one immutable player list until the worker publishes a change.
    pub fn snapshot(&self) -> Arc<Snapshot> {
        lock(&self.0.shared.front).snap.clone()
    }

    /// Only the visible media pill needs a cover. Avoid cloning the full player
    /// list, metadata and paused covers on unrelated service events.
    pub fn playing_cover(&self) -> Option<(u64, u64, Option<Arc<Vec<u8>>>, [u8; 3])> {
        let front = lock(&self.0.shared.front);
        let snap = &front.snap;
        (snap.playing && snap.has_session()).then(|| (snap.track_serial, snap.art_serial, snap.art.clone(), snap.art_info.accent))
    }

    /// Where the song in front is right now, without copying the snapshot. Instant.
    pub fn position_now(&self) -> Duration {
        lock(&self.0.shared.front).snap.position_now()
    }

    /// Play or pause the player in front. Shown at once; the player confirms (or not) a moment later. False:
    /// nothing to play. Instant.
    pub fn set_playing(&self, playing: bool) -> bool {
        self.play_command(Some(playing), None)
    }

    /// Only pause the session the caller observed, even if the front changed since.
    pub fn pause_if_current(&self, player: u32) -> bool {
        self.play_command(Some(false), Some(player))
    }

    fn play_command(&self, requested: Option<bool>, expected: Option<u32>) -> bool {
        let mut f = lock(&self.0.shared.front);
        let Some(id) = f.snap.current else { return false };
        if expected.is_some_and(|player| player != id || !f.snap.playing) {
            return false;
        }
        let playing = requested.unwrap_or(!f.snap.playing);
        if !self.send(Msg::Play(id, playing)) {
            return false;
        }
        let snap = Arc::make_mut(&mut f.snap);
        snap.position = snap.position_now();
        snap.position_at = snap.position_at.map(|_| Instant::now());
        snap.playing = playing;
        f.pending += 1;
        true
    }

    /// Instant.
    pub fn toggle_play_pause(&self) -> bool {
        self.play_command(None, None)
    }

    /// Instant.
    pub fn next(&self) -> bool {
        self.snapshot().current.is_some_and(|id| self.send(Msg::Skip(id, true)))
    }

    /// Instant.
    pub fn previous(&self) -> bool {
        self.snapshot().current.is_some_and(|id| self.send(Msg::Skip(id, false)))
    }

    /// Moves to a place in the song. Shown at once; many in a row (a slider being dragged) reach the player as the
    /// last one. Instant.
    pub fn seek(&self, to: Duration) -> bool {
        let mut f = lock(&self.0.shared.front);
        let Some(id) = f.snap.current else { return false };
        let to = if f.snap.duration.is_zero() { to } else { to.min(f.snap.duration) };
        // Target the player on screen. A source switch can overtake coalesced seeks.
        if !self.send(Msg::Seek(id, to)) {
            return false;
        }
        let snap = Arc::make_mut(&mut f.snap);
        snap.position = to;
        snap.position_at = Some(Instant::now());
        f.pending += 1;
        true
    }

    /// Shuffle on or off (the app's own; when it offers it). Instant.
    pub fn toggle_shuffle(&self) -> bool {
        self.snapshot().current.is_some_and(|id| self.send(Msg::Shuffle(id)))
    }

    /// Repeat: off, then the whole list, then this song, then off again. Instant.
    pub fn cycle_repeat(&self) -> bool {
        self.snapshot().current.is_some_and(|id| self.send(Msg::Repeat(id)))
    }

    /// You picked this player ([`Player::id`]): the notch follows it until it closes, or until another one starts
    /// while it's paused. Instant.
    pub fn select(&self, player: u32) -> bool {
        self.send(Msg::Select(player))
    }

    /// A browser can finish loading art long after its last metadata event.
    /// Opening Music is an opportunity to check again, without an idle timer.
    pub fn refresh_missing_art(&self) {
        let snap = self.snapshot();
        if let Some(id) = snap.current.filter(|_| snap.art.is_none() && !snap.is_web) {
            self.send(Msg::RefreshArt(id));
        }
    }

    /// Brings the tab in front to the front of its browser. False: the player in front isn't a browser tab (open
    /// its app's window instead). Instant.
    pub fn focus_tab(&self) -> bool {
        let snap = self.snapshot();
        snap.is_web && snap.current.is_some_and(|id| self.send(Msg::Focus(id)))
    }

    /// Whether a song that comes without a cover gets its album's, looked up by name in Apple's public music
    /// search (the song's and the artist's names are sent; on by default). Instant.
    pub fn set_cover_lookup(&self, on: bool) {
        self.0.shared.cover_lookup.store(on, Ordering::Relaxed);
    }

    fn send(&self, msg: Msg) -> bool {
        self.0.tx.send(msg).is_ok()
    }
}

// ───────────────────────────── the worker ─────────────────────────────

/// A cover's bytes and what it looks like.
type Art = (Vec<u8>, ArtInfo);

enum Msg {
    Sessions,
    Current,
    Playback(u32),
    Props(u32),
    RefreshArt(u32),
    Timeline(u32),
    Web,
    WebArt { id: u32, from: String, art: Option<Art> },
    /// `Err`: no answer (offline): asked again another time.
    Cover { key: String, art: Result<Option<Art>, ()> },
    Play(u32, bool),
    Skip(u32, bool),
    Seek(u32, Duration),
    Shuffle(u32),
    Repeat(u32),
    Select(u32),
    Focus(u32),
    Stop,
}

const HOLD: Duration = Duration::from_secs(45);
const SETTLE: Duration = Duration::from_millis(150);
/// Windows' clock (100 ns since 1601) on 1 January 2000: an older "last updated" means the app gave none.
const YEAR_2000: i64 = 125_911_584_000_000_000;

fn windows_time_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as i64 / 100) + 116_444_736_000_000_000
}

fn ticks(t: i64) -> Duration {
    let t = t.max(0) as u64;
    Duration::new(t / 10_000_000, (t % 10_000_000) as u32 * 100)
}

/// One player, as the worker keeps it.
struct P {
    id: u32,
    app_id: String,
    session: Option<Session>,
    inactive: bool,
    image_only: bool,
    tokens: [Option<i64>; 3],
    web: Option<WebTab>,
    title: String,
    artist: String,
    album: String,
    playing: bool,
    /// Goes up each time it starts: among several that play, the latest is the one you moved to.
    seq: u64,
    /// Its title or cover changed: read them at `load_at` (apps fire several changes in a row; settle first),
    /// `load_by` at the latest.
    load_at: Option<Instant>,
    load_by: Option<Instant>,
    /// Bounded retries for players which publish text before the picture.
    art_attempt: usize,
    last_read: Option<Instant>,
    /// A matched extension tab can have the cover even when Windows has only the title.
    tab_art: Option<String>,
    art: Option<Arc<Vec<u8>>>,
    art_info: ArtInfo,
    art_serial: u64,
    /// The app gave the cover itself (else it was looked up by name, or there's none).
    own_art: bool,
    /// Where a cover that isn't the app's own came from (a tab's picture addresses, a lookup's key).
    art_from: String,
    rate: f64,
    can_seek: bool,
    can_next: bool,
    can_previous: bool,
    can_shuffle: bool,
    can_repeat: bool,
    can_play: bool,
    can_pause: bool,
    shuffle: Option<bool>,
    repeat: Repeat,
    timeline: bool,
    duration: Duration,
    /// The position at `pos_at`; it counts on from there while playing.
    pos: Duration,
    pos_at: Instant,
    /// The timeline's start (the position to seek to is counted from it), and the last one read as it came.
    start: i64,
    raw: [i64; 4],
    /// When it was last seen to start playing.
    resumed: Option<Instant>,
    /// When a button here last changed it (a seek, a pause): a report from before that is old news.
    local_at: Option<Instant>,
}

impl P {
    fn new(id: u32, app_id: String) -> P {
        P {
            id,
            app_id,
            session: None,
            inactive: false,
            image_only: false,
            tokens: [None; 3],
            web: None,
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            playing: false,
            seq: 0,
            load_at: None,
            load_by: None,
            art_attempt: 0,
            last_read: None,
            tab_art: None,
            art: None,
            art_info: ArtInfo::default(),
            art_serial: 0,
            own_art: false,
            art_from: String::new(),
            rate: 1.0,
            can_seek: false,
            can_next: true,
            can_previous: true,
            can_shuffle: false,
            can_repeat: false,
            can_play: false,
            can_pause: false,
            shuffle: None,
            repeat: Repeat::Unknown,
            timeline: false,
            duration: Duration::ZERO,
            pos: Duration::ZERO,
            pos_at: Instant::now(),
            start: 0,
            raw: [i64::MIN; 4],
            resumed: None,
            local_at: None,
        }
    }

    fn pos_now(&self, now: Instant) -> Duration {
        position_at(self.pos, Some(self.pos_at).filter(|_| self.playing && self.timeline), self.rate, self.duration, now)
    }

    /// It started or stopped (seen, or asked for here): the position stops or goes on counting from this moment,
    /// whether or not the app sends a fresh timeline with it. True: that's a change.
    fn set_playing(&mut self, playing: bool, now: Instant) -> bool {
        if playing == self.playing {
            return false;
        }
        self.pos = self.pos_now(now);
        self.pos_at = now;
        if playing {
            self.resumed = Some(now);
        }
        self.playing = playing;
        true
    }

    fn set_rate(&mut self, rate: f64, now: Instant) {
        if rate != self.rate {
            self.pos = self.pos_now(now);
            self.pos_at = now;
            self.rate = rate;
        }
    }

    /// A timeline as the app gave it: [start, end, position, last updated], in Windows' 100 ns ticks.
    fn set_timeline(&mut self, raw: [i64; 4], now_ticks: i64, now: Instant) {
        if raw == self.raw {
            return; // nothing new from the app: the count kept here stands
        }
        self.raw = raw;
        let [start, end, position, updated] = raw;
        self.start = start;
        self.duration = ticks(end.saturating_sub(start));
        self.timeline = end > start || position != 0;
        if !self.timeline {
            (self.pos, self.pos_at) = (Duration::ZERO, now);
            return;
        }
        // the position was true when the app last updated it: it has moved on since (an app may not say for minutes)
        let age = if updated < YEAR_2000 { 0 } else { now_ticks.saturating_sub(updated) }; // (a clock running ahead: 0)
        let mut at = now.checked_sub(ticks(age)).unwrap_or(now);
        // a timeline from before it was seen to resume is the paused position: it counts from the resume
        if let Some(resumed) = self.resumed.filter(|_| self.playing) {
            at = at.max(resumed);
        }
        (self.pos, self.pos_at) = (ticks(position.saturating_sub(start)), at);
    }

    fn retry_art(&mut self, now: Instant) {
        // Reuse the metadata deadline. Never poll continuously or displace an earlier event.
        const DELAYS_MS: [u64; 3] = [400, 1200, 3200];
        if let Some(&ms) = DELAYS_MS.get(self.art_attempt) {
            let next = now + Duration::from_millis(ms);
            self.load_at = Some(self.load_at.map_or(next, |at| at.min(next)));
            self.art_attempt += 1;
        }
    }

    fn refresh_if_missing(&mut self, now: Instant) {
        if self.load_at.is_none() && !self.own_art && !self.image_only
            && self.last_read.is_some_and(|last| now.saturating_duration_since(last) >= Duration::from_secs(10))
        {
            self.load_at = Some(now);
        }
    }

    fn update_art(&mut self, thumb: Option<Vec<u8>>, new_track: bool, serial: &mut u64) -> bool {
        if new_track {
            self.art_attempt = 0;
            self.tab_art = None;
        }
        if !self.image_only {
            if let Some(bytes) = thumb {
                if self.own_art && self.art.as_deref() == Some(&bytes) {
                    // Chromium sometimes keeps the previous picture through a track change.
                    // It could also be a shared album cover. Recheck once without flicker.
                    if new_track && tidy::is_browser(&self.app_id) {
                        self.retry_art(Instant::now());
                    }
                    return false;
                }
                if let Some(info) = cover_info(&bytes) {
                    self.set_art(Some((Arc::new(bytes), info)), serial);
                    self.own_art = true;
                    self.art_attempt = 0;
                    self.art_from.clear();
                    return true;
                }
            }
            self.retry_art(Instant::now());
            // An empty stream on a volume or metadata refresh doesn't invalidate the cover.
            if !new_track {
                return false;
            }
        }
        self.own_art = false;
        self.art_from.clear();
        if self.art.is_some() {
            self.set_art(None, serial);
            return true;
        }
        false
    }

    fn set_art(&mut self, art: Option<(Arc<Vec<u8>>, ArtInfo)>, serial: &mut u64) {
        *serial += 1;
        self.art_serial = *serial;
        match art {
            Some((bytes, info)) => (self.art, self.art_info) = (Some(bytes), info),
            None => (self.art, self.art_info) = (None, ArtInfo::default()),
        }
    }

    fn available(&self) -> bool {
        !self.inactive && !self.image_only && (!self.title.trim().is_empty() || self.web.is_some()
            || self.timeline && !self.duration.is_zero() && (self.can_seek || self.can_pause || self.can_play))
    }

    fn public(&self) -> Player {
        Player {
            id: self.id,
            app_id: self.app_id.clone(),
            app_name: match &self.web {
                Some(t) if !t.site.is_empty() => t.site.clone(), // a tab: its site ("youtube.com")
                _ => tidy::app_name(&self.app_id),
            },
            exe: tidy::app_exe(&self.app_id),
            is_web: self.web.is_some(),
            title: self.title.clone(),
            artist: self.artist.clone(),
            playing: self.playing,
            art: self.art.clone(),
            art_info: self.art_info,
            art_serial: self.art_serial,
        }
    }
}

/// A player, as far as choosing the one in front goes.
#[derive(Clone, Copy)]
struct Candidate {
    id: u32,
    playing: bool,
    seq: u64,
    web: bool,
}

// Reject only explicit game / overlay executable identities. A song title, a
// browser domain or a game's soundtrack in a real media app is never a veto.
fn non_player(app: &str) -> bool {
    app.eq_ignore_ascii_case("Minecraft.Windows.exe") || matches!(tidy::app_exe(app).as_str(), "gamebar" | "gamebarftserver" | "gamebarpresencewriter"
        | "gameoverlayui" | "nvidia share" | "riotclientux" | "valorant-win64-shipping"
        | "valorant" | "cs2" | "fortniteclient-win64-shipping" | "robloxplayerbeta" | "league of legends"
        | "overwatch" | "gta5" | "cyberpunk2077" | "r5apex" | "dota2")
}

// Claim a Windows session only once, even when two tabs play the same title.
// An extended title ("Home" vs "Home Alone") is a separate video.
fn same_recording(p: &P, title: &str, artist: &str, duration: f64, playing: bool) -> bool {
    p.available() && !title.is_empty() && p.title.trim().to_lowercase() == title
        && (artist.is_empty() || p.artist.is_empty() || p.artist.trim().to_lowercase() == artist)
        && (duration == 0. || p.duration.is_zero() || (p.duration.as_secs_f64() - duration).abs() < 2.)
        && p.playing == playing
}

/// The player to put in front (the rules at the top of this file). `hold`: the one in front was just paused.
/// `prefer`: Windows just moved to this one, or it just started. `system`: the one Windows' media keys go to.
fn choose(all: &[Candidate], chosen: Option<u32>, front: Option<u32>, hold: bool, prefer: Option<u32>, system: Option<u32>) -> Option<u32> {
    let open = |id: Option<u32>| id.and_then(|id| all.iter().find(|c| c.id == id));
    if let Some(c) = open(chosen) {
        return Some(c.id);
    }
    let front = open(front);
    if let Some(c) = front.filter(|_| hold) {
        return Some(c.id);
    }
    if let Some(c) = open(prefer).filter(|c| c.playing).or(front.filter(|c| c.playing)) {
        return Some(c.id);
    }
    let playing = all.iter().filter(|c| c.playing).max_by_key(|c| (Some(c.id) == system, c.seq, !c.web, Reverse(c.id)));
    playing.or(front).or(open(system)).or_else(|| all.iter().find(|c| !c.web)).or(all.first()).map(|c| c.id)
}

type SharedArt = (Arc<Vec<u8>>, ArtInfo);

/// Album lookups vary in size. Count the retained allocation, including spare
/// capacity, and evict the least recently used covers one at a time.
#[derive(Default)]
struct CoverCache {
    entries: HashMap<String, (Option<SharedArt>, Instant)>,
}

impl CoverCache {
    fn source(&self, p: &P, catalog: bool) -> (String, bool) {
        if let Some(url) = p.tab_art.as_ref() {
            if !matches!(self.entries.get(url), Some((None, _))) {
                return (url.clone(), true);
            }
        }
        // Give a browser one chance to finish publishing the native image
        // before sending the artist and title to a music catalog.
        let waiting = p.art_attempt == 1 && p.load_at.is_some() && tidy::is_browser(&p.app_id);
        if catalog && !waiting {
            let (a, t) = (tidy::key(&p.artist), tidy::key(&p.title));
            if a.chars().count() >= 2 && t.chars().count() >= 2 {
                return (format!("{a}|{t}"), false);
            }
        }
        (String::new(), false)
    }

    fn get(&mut self, key: &str) -> Option<Option<SharedArt>> {
        let (art, used) = self.entries.get_mut(key)?;
        *used = Instant::now();
        Some(art.clone())
    }

    fn insert(&mut self, key: String, art: Option<Art>, budget: usize) {
        let size = |art: &Option<SharedArt>| art.as_ref().map_or(0, |(bytes, _)| bytes.capacity());
        let art = art.map(|(mut bytes, info)| {
            if bytes.capacity() > budget {
                bytes.shrink_to_fit();
            }
            (Arc::new(bytes), info)
        });
        if size(&art) > budget {
            return;
        }
        self.entries.remove(&key);
        let mut bytes = size(&art) + self.entries.values().map(|(a, _)| size(a)).sum::<usize>();
        while self.entries.len() >= 200 || bytes > budget {
            let Some(oldest) = self.entries.iter().min_by_key(|(_, (_, used))| *used).map(|(k, _)| k.clone()) else { break };
            if let Some((old, _)) = self.entries.remove(&oldest) {
                bytes -= size(&old);
            }
        }
        self.entries.insert(key, (art, Instant::now()));
    }
}

struct Worker {
    shared: Arc<Shared>,
    wake: Wake,
    tx: Sender<Msg>,
    link: Option<WebLink>,
    mgr: Option<Manager>,
    mgr_tokens: [Option<i64>; 2],
    retry_at: Option<Instant>,
    players: Vec<P>,
    next_id: u32,
    seq: u64,
    art_serial: u64,
    front: Option<u32>,
    chosen: Option<u32>,
    hold_until: Option<Instant>,
    /// Until then a change of title isn't a new song to announce (another player came to the front, the first look).
    quiet_until: Instant,
    shown: (String, String),
    track_serial: u64,
    /// Covers looked up by name this session (a miss too), and the lookups under way.
    covers: CoverCache,
    asking: HashSet<String>,
    /// The latest place asked for, and how many asks it stands for.
    seek: Option<(u32, Duration)>,
    seeks: u32,
    /// Publish and wake the UI / publish only (a position set right by a hair isn't worth a frame).
    dirty: bool,
    soft: bool,
}

impl Worker {
    fn new(shared: Arc<Shared>, wake: Wake, tx: Sender<Msg>, link: Option<WebLink>) -> Worker {
        Worker {
            shared,
            wake,
            tx,
            link,
            mgr: None,
            mgr_tokens: [None; 2],
            retry_at: None,
            players: Vec::new(),
            next_id: 0,
            seq: 0,
            art_serial: 0,
            front: None,
            chosen: None,
            hold_until: None,
            quiet_until: Instant::now() + Duration::from_secs(3600),
            shown: Default::default(),
            track_serial: 0,
            covers: CoverCache::default(),
            asking: HashSet::new(),
            seek: None,
            seeks: 0,
            dirty: false,
            soft: false,
        }
    }

    fn run(mut self, rx: Receiver<Msg>) {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        self.connect();
        self.sync_sessions(true);
        self.sync_web();
        self.pick(None);
        self.tick(); // titles and covers before the first look: no blank moment
        // (what's already playing when the notch starts isn't "a new song": its title arrives within this)
        self.quiet_until = Instant::now() + Duration::from_millis(1500);
        self.dirty = true;
        'run: loop {
            self.flush();
            let first = match self.deadline() {
                Some(at) => match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                    Ok(m) => Some(m),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                },
                None => match rx.recv() {
                    Ok(m) => Some(m),
                    Err(_) => break,
                },
            };
            // everything that's waiting, then one look at the result
            let (mut next, mut left) = (first, 64);
            while let Some(msg) = next {
                if !self.handle(msg) {
                    break 'run;
                }
                left -= 1;
                next = if left > 0 { rx.try_recv().ok() } else { None };
            }
            self.do_seek();
            self.tick();
        }
        self.disconnect();
    }

    fn index(&self, id: u32) -> Option<usize> {
        self.players.iter().position(|p| p.id == id)
    }

    fn front_index(&self) -> Option<usize> {
        self.front.and_then(|id| self.index(id))
    }

    fn front_playing(&self) -> bool {
        self.front_index().is_some_and(|i| self.players[i].playing)
    }

    fn quiet(&mut self) {
        self.quiet_until = Instant::now() + Duration::from_secs(3);
    }

    // ── Windows' sessions ──

    fn connect(&mut self) {
        match wait!(Manager::RequestAsync(), 10_000) {
            Some(mgr) => {
                let (a, b) = (self.tx.clone(), self.tx.clone());
                self.mgr_tokens = [
                    mgr.SessionsChanged(&TypedEventHandler::<Manager, SessionsChangedEventArgs>::new(move |_, _| {
                        let _ = a.send(Msg::Sessions);
                        Ok(())
                    }))
                    .ok(),
                    mgr.CurrentSessionChanged(&TypedEventHandler::<Manager, CurrentSessionChangedEventArgs>::new(move |_, _| {
                        let _ = b.send(Msg::Current);
                        Ok(())
                    }))
                    .ok(),
                ];
                self.mgr = Some(mgr);
                self.retry_at = None;
            }
            None => {
                if self.retry_at.is_none() {
                    pixo_core::log!("media: Windows' media sessions aren't there yet");
                }
                self.retry_at = Some(Instant::now() + Duration::from_secs(30));
            }
        }
    }

    fn disconnect(&mut self) {
        for p in &self.players {
            unsubscribe(p);
        }
        if let Some(mgr) = &self.mgr {
            if let Some(t) = self.mgr_tokens[0] {
                let _ = mgr.RemoveSessionsChanged(t);
            }
            if let Some(t) = self.mgr_tokens[1] {
                let _ = mgr.RemoveCurrentSessionChanged(t);
            }
        }
    }

    /// The player Windows' own media keys go to.
    fn system_current(&self) -> Option<u32> {
        let s = self.mgr.as_ref()?.GetCurrentSession().ok()?;
        if let Some(p) = self.players.iter().find(|p| p.session.as_ref() == Some(&s)) {
            return Some(p.id);
        }
        // Windows hands out another object for the same session here: told apart by its app, then (two windows of
        // one app) by whether it plays
        let app = s.SourceAppUserModelId().ok()?.to_string();
        let playing = s.GetPlaybackInfo().and_then(|i| i.PlaybackStatus()).ok() == Some(Status::Playing);
        let same = |p: &&P| p.session.is_some() && p.app_id == app;
        self.players.iter().filter(same).find(|p| p.playing == playing).or_else(|| self.players.iter().find(same)).map(|p| p.id)
    }

    fn sync_sessions(&mut self, first: bool) {
        let Some(list) = self.mgr.as_ref().and_then(|m| m.GetSessions().ok()) else { return };
        let sessions: Vec<Session> = list.into_iter().collect();
        let mut changed = false;
        let closed: Vec<u32> = self.players.iter().filter(|p| p.session.as_ref().is_some_and(|s| !sessions.contains(s))).map(|p| p.id).collect();
        for id in closed {
            self.close(id);
            changed = true;
        }
        let now = Instant::now();
        let mut started = Vec::new();
        for s in sessions {
            // several windows of one app share its id: the session itself is what counts
            if self.players.iter().any(|p| p.session.as_ref() == Some(&s)) {
                continue;
            }
            self.next_id += 1;
            let mut p = P::new(self.next_id, s.SourceAppUserModelId().map(|h| h.to_string()).unwrap_or_default());
            if non_player(&p.app_id) { continue; }
            p.tokens = subscribe(&s, p.id, &self.tx);
            p.session = Some(s);
            read_playback(&mut p, true, now);
            read_timeline(&mut p, now);
            p.load_at = Some(if first { now } else { now + SETTLE });
            if p.playing && !first {
                started.push(p.id);
            }
            self.players.push(p);
            changed = true;
        }
        if !changed {
            return;
        }
        pixo_core::log!("media players: {} ({})", self.players.len(), self.players.iter().map(|p| tidy::app_name(&p.app_id)).collect::<Vec<_>>().join(", "));
        self.dirty = true;
        for id in started {
            self.started(id);
        }
        self.sync_web(); // a tab Windows now shows itself drops out of the extension's list (and back)
        self.pick(None);
    }

    /// A player is gone: forgotten, and no longer the pick or the one in front.
    fn close(&mut self, id: u32) {
        let Some(i) = self.index(id) else { return };
        unsubscribe(&self.players.remove(i));
        if self.chosen == Some(id) {
            self.chosen = None;
        }
        if self.front == Some(id) {
            self.front = None;
            self.hold_until = None;
            self.quiet(); // the same songs, another player in front: nothing to announce
        }
        self.dirty = true;
    }

    /// A player started. While the one in front is paused, that's you moving on: it takes the front.
    fn started(&mut self, id: u32) {
        self.seq += 1;
        if let Some(i) = self.index(id) {
            self.players[i].seq = self.seq;
            if !self.players[i].available() { return; }
        }
        if self.front == Some(id) {
            self.hold_until = None;
        } else if !self.front_playing() {
            self.chosen = None;
            self.hold_until = None;
            self.pick(Some(id));
        }
    }

    /// A player paused. The one in front stays there for a while (its play button right where you left it) instead
    /// of jumping to whatever else plays.
    fn paused(&mut self, id: u32) {
        if self.front == Some(id) && self.hold_until.is_none() {
            self.hold_until = Some(Instant::now() + HOLD); // counted from the pause, not from the latest update
        }
    }

    fn pick(&mut self, prefer: Option<u32>) {
        let all: Vec<Candidate> = self.players.iter().filter(|p| p.available()).map(|p| Candidate { id: p.id, playing: p.playing, seq: p.seq, web: p.web.is_some() }).collect();
        let to = choose(&all, self.chosen, self.front, self.hold_until.is_some(), prefer, self.system_current());
        if to == self.front {
            return;
        }
        self.front = to;
        self.hold_until = None;
        self.dirty = true;
        self.cover_for_front();
    }

    fn playback_changed(&mut self, id: u32) {
        let Some(i) = self.index(id) else { return };
        let now = Instant::now();
        let available = self.players[i].available();
        let change = read_playback(&mut self.players[i], false, now);
        read_timeline(&mut self.players[i], now);
        if available != self.players[i].available() {
            self.dirty = true;
            self.pick(None);
        }
        if change.is_some() || self.front == Some(id) {
            self.dirty = true;
        }
        match change {
            Some(true) => {
                self.players[i].refresh_if_missing(now);
                self.started(id);
            }
            Some(false) => self.paused(id),
            None => {}
        }
        if change.is_some() && self.link.is_some() && tidy::is_browser(&self.players[i].app_id) {
            self.sync_web();
        }
    }

    fn timeline_changed(&mut self, id: u32) {
        let Some(i) = self.index(id) else { return };
        let now = Instant::now();
        let p = &mut self.players[i];
        let available = p.available();
        let before = (p.pos_now(now), p.duration, p.timeline);
        read_timeline(p, now);
        if available != p.available() {
            self.dirty = true;
            self.pick(None);
            return;
        }
        if self.front == Some(id) {
            // a jump (a seek in the app, a new song) is worth a frame; the count set right by a hair isn't
            let jumped = before.0.abs_diff(p.pos_now(now)) > Duration::from_millis(900) || before.1 != p.duration || before.2 != p.timeline;
            if jumped {
                self.dirty = true;
            } else {
                self.soft = true;
            }
        }
    }

    /// Reads a player's title, artist, album and cover (asked for a moment after it said they changed).
    fn load(&mut self, id: u32) {
        let Some(i) = self.index(id) else { return };
        let Some(s) = self.players[i].session.clone() else { return };
        self.players[i].last_read = Some(Instant::now());
        let Some(props) = wait!(s.TryGetMediaPropertiesAsync(), 3000) else {
            self.players[i].retry_art(Instant::now());
            return;
        };
        let text = |r: windows_core::Result<windows_core::HSTRING>| r.map(|h| h.to_string()).unwrap_or_default();
        let mut by = text(props.Artist());
        if by.is_empty() {
            by = text(props.AlbumArtist());
        }
        let image_only = props.PlaybackType().and_then(|v| v.Value()).ok() == Some(windows::Media::MediaPlaybackType::Image);
        let thumb = if image_only { None } else { thumbnail(&props) };
        let p = &mut self.players[i];
        let (title, artist) = tidy::tidy(&text(props.Title()), &by, tidy::is_browser(&p.app_id));
        let album = text(props.AlbumTitle());
        let available = p.available();
        p.image_only = image_only;
        let new_track = title != p.title || artist != p.artist || (!album.is_empty() && !p.album.is_empty() && album != p.album);
        let album_changed = album != p.album;
        (p.title, p.artist, p.album) = (title, artist, album);
        let changed = p.update_art(thumb, new_track, &mut self.art_serial) || new_track || album_changed;
        if available != p.available() {
            let newly_playing = p.available() && p.playing;
            self.dirty = true;
            if newly_playing && !self.front_playing() {
                self.started(id);
            }
            self.pick(None);
        }
        if changed {
            self.dirty = true;
        }
        self.sync_web(); // its title is known now: the same tab from the extension stays hidden
        self.cover_for_front();
    }

    /// Prefer the playing tab's artwork over a catalog guess, without replacing Windows controls.
    fn cover_for_front(&mut self) {
        let Some(i) = self.front_index() else { return };
        let p = &self.players[i];
        if p.session.is_none() || p.own_art || p.image_only {
            return;
        }
        let (key, direct) = self.covers.source(p, self.shared.cover_lookup.load(Ordering::Relaxed));
        let cached = self.covers.get(&key);
        let lookup = !key.is_empty() && cached.is_none();
        let found = cached.flatten();
        if p.art_from != key || p.art.is_some() != found.is_some() {
            let p = &mut self.players[i];
            p.art_from = key.clone();
            p.set_art(found, &mut self.art_serial);
            self.dirty = true;
        }
        // Rapid track changes on a slow connection must not spawn unbounded
        // workers. Each completion rechecks the currently visible track.
        if lookup && self.asking.len() < 4 && self.asking.insert(key.clone()) {
            let pending = key.clone();
            let (tx, title, artist) = (self.tx.clone(), self.players[i].title.clone(), self.players[i].artist.clone());
            let asked = std::thread::Builder::new().name("pixo-media-cover".into()).spawn(move || {
                // A missing or unreadable tab image should still allow the catalog fallback.
                let art = if direct { Ok(download_cover(&key)) } else { look_up_cover(&title, &artist) };
                let _ = tx.send(Msg::Cover { key, art });
            });
            if asked.is_err() {
                self.asking.remove(&pending);
            }
        }
    }

    // ── browser tabs (the optional extension) ──

    /// The tab Windows already shows (its browser's own session) stays Windows': that one has all the buttons.
    fn sync_web(&mut self) {
        let Some(link) = &self.link else { return };
        let mut claimed = HashMap::new();
        let want: Vec<WebTab> = link.tabs().into_iter().filter(|t| {
            if t.title.trim().is_empty() && !t.playing && t.dur == 0. { return false; }
            let (title, artist) = tidy::tidy(&t.title, &t.artist, true);
            let (title, artist) = (title.trim().to_lowercase(), artist.trim().to_lowercase());
            let matched = self.players.iter().find(|p| {
                p.session.is_some() && !claimed.contains_key(&p.id)
                    && WebLink::link_name_of(&p.app_id) == Some(t.browser.as_str())
                    && same_recording(p, &title, &artist, t.dur, t.playing)
            });
            if let Some(p) = matched {
                claimed.insert(p.id, t.art.clone());
            }
            matched.is_none()
        }).collect();
        let mut art_changed = false;
        for p in self.players.iter_mut().filter(|p| p.session.is_some()) {
            let art = claimed.remove(&p.id).flatten();
            if p.tab_art != art {
                p.tab_art = art;
                art_changed |= Some(p.id) == self.front;
            }
        }
        let gone: Vec<u32> = self.players.iter().filter(|p| p.web.as_ref().is_some_and(|w| !want.iter().any(|t| t.key == w.key))).map(|p| p.id).collect();
        let mut changed = !gone.is_empty();
        for id in gone {
            self.close(id);
        }
        let now = Instant::now();
        let mut events = Vec::new();
        for t in want {
            let (title, by) = tidy::tidy(&t.title, &t.artist, true);
            let artist = if by.is_empty() { t.site.clone() } else { by };
            let i = match self.players.iter().position(|p| p.web.as_ref().is_some_and(|w| w.key == t.key)) {
                Some(i) => i,
                None => {
                    self.next_id += 1;
                    self.players.push(P::new(self.next_id, t.browser.clone())); // the browser's sound: the app volume slider follows it
                    changed = true;
                    self.players.len() - 1
                }
            };
            let front = self.front == Some(self.players[i].id);
            let p = &mut self.players[i];
            changed |= p.title != title || p.artist != artist;
            (p.title, p.artist) = (title, artist);
            // what a button here just asked for (a seek, a pause) is newer than a report from before it
            let old_news = p.local_at.is_some_and(|l| t.at < l && now.saturating_duration_since(l) < Duration::from_secs(2));
            if !old_news {
                let before = (p.pos_now(now), p.duration);
                if p.web.is_none() {
                    p.playing = t.playing;
                    if t.playing {
                        events.push((p.id, true));
                    }
                } else if p.set_playing(t.playing, now) {
                    events.push((p.id, t.playing));
                    changed = true;
                }
                (p.pos, p.pos_at, p.duration) = (Duration::from_secs_f64(t.pos), t.at, Duration::from_secs_f64(t.dur));
                p.timeline = t.dur > 0.0 || t.pos > 0.0;
                if front {
                    if before.0.abs_diff(p.pos_now(now)) > Duration::from_millis(900) || before.1 != p.duration {
                        self.dirty = true;
                    } else {
                        self.soft = true;
                    }
                }
            }
            let controls = (t.dur > 0.0, t.can_next, true); // previous: the site's button, or back to the start
            self.dirty |= front && (p.can_seek, p.can_next, p.can_previous) != controls;
            (p.can_seek, p.can_next, p.can_previous) = controls;
            // the tab's cover; if there's none or it won't load (a dead link, an .svg), the site's icon
            let pictures = format!("{}|{}", t.art.as_deref().unwrap_or(""), t.icon.as_deref().unwrap_or(""));
            if pictures != p.art_from {
                p.art_from = pictures.clone();
                // Never show a previous track's artwork during a new download.
                if p.art.is_some() {
                    p.set_art(None, &mut self.art_serial);
                    self.dirty = true;
                }
                if t.art.is_none() && t.icon.is_none() {
                    p.web = Some(t);
                    continue;
                }
                // a few covers load at a time: tabs that change pictures in a loop can't start threads without end
                static LOADING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
                if LOADING.fetch_add(1, std::sync::atomic::Ordering::AcqRel) >= 4 {
                    LOADING.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
                    p.art_from.clear(); // tried again with the tab's next news
                    p.web = Some(t);
                    continue;
                }
                let (tx, id, urls) = (self.tx.clone(), p.id, [t.art.clone(), t.icon.clone()]);
                let spawned = std::thread::Builder::new().name("pixo-media-art".into()).spawn(move || {
                    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
                    let art = urls.iter().flatten().find_map(|url| download(url, 6000).and_then(|b| cover_info(&b).map(|info| (b, info))));
                    let _ = tx.send(Msg::WebArt { id, from: pictures, art });
                    if com {
                        unsafe { windows::Win32::System::Com::CoUninitialize() };
                    }
                    LOADING.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
                });
                if spawned.is_err() {
                    LOADING.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
                    p.art_from.clear();
                }
            }
            p.web = Some(t);
        }
        if changed {
            // (how many, never which sites: the log isn't a browsing history)
            pixo_core::log!("browser tabs: {}", self.players.iter().filter(|p| p.web.is_some()).count());
            self.dirty = true;
        }
        for (id, started) in events {
            if started {
                self.started(id);
            } else {
                self.paused(id);
            }
        }
        if changed {
            self.pick(None);
        }
        if art_changed {
            self.cover_for_front();
        }
    }

    // ── buttons ──

    fn unpend(&mut self, n: u32) {
        let mut f = lock(&self.shared.front);
        f.pending = f.pending.saturating_sub(n);
    }

    fn play(&mut self, target: bool) {
        self.unpend(1);
        let Some(i) = self.front_index() else { return };
        let now = Instant::now();
        let id = self.players[i].id;
        if self.players[i].set_playing(target, now) {
            if target {
                self.started(id);
            } else {
                self.paused(id);
            }
        }
        self.dirty = true;
        self.flush(); // shown before the player has answered
        let p = &mut self.players[i];
        let done = if let Some(tab) = &p.web {
            p.local_at = Some(now);
            self.link.as_ref().is_some_and(|l| l.send(tab, if target { "play" } else { "pause" }, 0.0))
        } else if let Some(s) = &p.session {
            // said outright when the player takes it (pressing twice can't undo itself); else its one play/pause button
            let asked = if target && p.can_play {
                wait!(s.TryPlayAsync(), 2000)
            } else if !target && p.can_pause {
                wait!(s.TryPauseAsync(), 2000)
            } else {
                wait!(s.TryTogglePlayPauseAsync(), 2000)
            };
            asked == Some(true)
        } else {
            false
        };
        if !done {
            // it refused: back to what it really does
            if self.players[i].web.is_some() {
                self.players[i].local_at = None;
                self.sync_web();
            } else {
                self.playback_changed(id);
            }
            self.dirty = true;
        }
    }

    fn skip(&mut self, next: bool) {
        let Some(i) = self.front_index() else { return };
        let p = &self.players[i];
        if let Some(tab) = &p.web {
            if let Some(l) = &self.link {
                l.send(tab, if next { "next" } else { "prev" }, 0.0);
            }
        } else if let Some(s) = &p.session {
            let _ = wait!(if next { s.TrySkipNextAsync() } else { s.TrySkipPreviousAsync() }, 2000);
        }
    }

    fn do_seek(&mut self) {
        let Some((id, to)) = self.seek.take() else { return };
        let asks = std::mem::take(&mut self.seeks);
        self.unpend(asks);
        if self.front != Some(id) { return; }
        let Some(i) = self.front_index() else { return };
        let now = Instant::now();
        let p = &mut self.players[i];
        let to = if p.duration.is_zero() { to } else { to.min(p.duration) };
        let accepted = if let Some(tab) = &p.web {
            self.link.as_ref().is_some_and(|l| l.send(tab, "seek", to.as_secs_f64()))
        } else if let Some(s) = &p.session {
            let offset = i64::try_from(to.as_nanos() / 100).unwrap_or(i64::MAX);
            wait!(s.TryChangePlaybackPositionAsync(p.start.saturating_add(offset)), 2000) == Some(true)
        } else {
            false
        };
        if accepted {
            (p.pos, p.pos_at, p.local_at) = (to, now, Some(now));
            self.soft = true;
        } else {
            // Undo the optimistic UI position, even for paused players.
            self.dirty = true;
        }
    }

    /// Shuffle or repeat (the app's own; shown at once, the app confirms with its next update).
    fn mode(&mut self, shuffle: bool) {
        let Some(i) = self.front_index() else { return };
        let p = &mut self.players[i];
        let Some(s) = p.session.clone() else { return }; // (a tab has neither)
        let done = if shuffle {
            if !p.can_shuffle {
                return;
            }
            let to = !p.shuffle.unwrap_or(false);
            p.shuffle = Some(to);
            self.dirty = true;
            self.flush();
            wait!(s.TryChangeShuffleActiveAsync(to), 2000)
        } else {
            if !p.can_repeat {
                return;
            }
            let (to, mode) = match p.repeat {
                Repeat::All => (Repeat::One, RepeatMode::Track),
                Repeat::One => (Repeat::Off, RepeatMode::None),
                _ => (Repeat::All, RepeatMode::List),
            };
            p.repeat = to;
            self.dirty = true;
            self.flush();
            wait!(s.TryChangeAutoRepeatModeAsync(mode), 2000)
        };
        if done != Some(true) {
            self.playback_changed(self.players[i].id);
            self.dirty = true;
        }
    }

    fn select(&mut self, id: u32) {
        if !self.players.iter().any(|p| p.id == id && p.available()) {
            return;
        }
        self.chosen = Some(id);
        if let Some(i) = self.index(id) {
            self.players[i].refresh_if_missing(Instant::now());
        }
        if self.front != Some(id) {
            self.quiet(); // a switch, not a new song
        }
        self.pick(None);
    }

    // ── the loop's own work ──

    /// False: time to stop.
    fn handle(&mut self, msg: Msg) -> bool {
        match msg {
            Msg::Sessions => self.sync_sessions(false),
            Msg::Current => {
                // Windows moved its media keys to another player: if that one plays, the notch follows
                let prefer = self.system_current();
                self.pick(prefer);
            }
            Msg::Playback(id) => self.playback_changed(id),
            Msg::RefreshArt(id) => {
                if let Some(i) = self.front_index().filter(|&i| self.players[i].id == id) {
                    self.players[i].refresh_if_missing(Instant::now());
                }
            }
            Msg::Props(id) => {
                if let Some(i) = self.index(id) {
                    let (p, now) = (&mut self.players[i], Instant::now());
                    let by = *p.load_by.get_or_insert(now + SETTLE * 4);
                    p.load_at = Some((now + SETTLE).min(by));
                }
            }
            Msg::Timeline(id) => self.timeline_changed(id),
            Msg::Web => self.sync_web(),
            Msg::WebArt { id, from, art } => {
                if let Some(i) = self.index(id).filter(|&i| self.players[i].art_from == from) {
                    self.players[i].set_art(art.map(|(b, info)| (Arc::new(b), info)), &mut self.art_serial);
                    self.dirty = true;
                }
            }
            Msg::Cover { key, art } => {
                self.asking.remove(&key);
                // (no answer: not kept, so it's asked again the next time this song is in front)
                if let Ok(found) = art {
                    self.covers.insert(key, found, 8 << 20);
                    self.cover_for_front();
                } else if self.front_index().is_some_and(|i| self.players[i].art_from != key) {
                    // A different song may have been deferred by the worker limit.
                    self.cover_for_front();
                }
            }
            // Do not apply pending controls to a different app after a switch.
            Msg::Play(id, _) if self.front != Some(id) => self.unpend(1),
            Msg::Skip(id, _) | Msg::Shuffle(id) | Msg::Repeat(id) | Msg::Focus(id)
                if self.front != Some(id) => {}
            Msg::Play(_, target) => self.play(target),
            Msg::Skip(_, next) => self.skip(next),
            Msg::Seek(id, to) => {
                self.seek = Some((id, to));
                self.seeks += 1;
            }
            Msg::Shuffle(_) => self.mode(true),
            Msg::Repeat(_) => self.mode(false),
            Msg::Select(id) => self.select(id),
            Msg::Focus(_) => {
                if let (Some(tab), Some(l)) = (self.front_index().and_then(|i| self.players[i].web.as_ref()), &self.link) {
                    l.send(tab, "focus", 0.0);
                }
            }
            Msg::Stop => return false,
        }
        true
    }

    fn deadline(&self) -> Option<Instant> {
        self.players.iter().filter_map(|p| p.load_at).chain(self.hold_until).chain(self.retry_at).min()
    }

    fn tick(&mut self) {
        let now = Instant::now();
        let due: Vec<u32> = self.players.iter().filter(|p| p.load_at.is_some_and(|t| t <= now)).map(|p| p.id).collect();
        for id in due {
            if let Some(i) = self.index(id) {
                (self.players[i].load_at, self.players[i].load_by) = (None, None);
                self.load(id);
            }
        }
        if self.hold_until.is_some_and(|t| t <= now) {
            // paused for a while: whatever else has been playing alongside may take the front now
            self.hold_until = None;
            if !self.front_playing() && self.chosen.is_none_or(|id| self.index(id).is_none()) {
                self.quiet(); // the same songs, another player in front: nothing to announce
                self.pick(None);
            }
        }
        if self.retry_at.is_some_and(|t| t <= now) {
            self.connect();
            self.sync_sessions(false);
        }
    }

    /// Hands the state out, and wakes the UI when it's worth a frame.
    fn flush(&mut self) {
        if !self.dirty && !self.soft {
            return;
        }
        let wake = std::mem::take(&mut self.dirty);
        self.soft = false;
        let front = self.front.and_then(|id| self.players.iter().find(|p| p.id == id));
        let mut snap = Snapshot { ready: true, players: self.players.iter().filter(|p| p.available()).map(P::public).collect(), rate: 1.0, ..Default::default() };
        if let Some(p) = front {
            snap.current = Some(p.id);
            snap.source_app = p.app_id.clone();
            snap.exe = tidy::app_exe(&p.app_id);
            snap.is_web = p.web.is_some();
            (snap.title, snap.artist, snap.album) = (p.title.clone(), p.artist.clone(), p.album.clone());
            snap.playing = p.playing;
            (snap.has_timeline, snap.duration, snap.rate) = (p.timeline, p.duration, p.rate);
            (snap.position, snap.position_at) = (p.pos, p.timeline.then_some(p.pos_at));
            (snap.can_seek, snap.can_next, snap.can_previous) = (p.can_seek, p.can_next, p.can_previous);
            (snap.can_shuffle, snap.can_repeat, snap.shuffle, snap.repeat) = (p.can_shuffle, p.can_repeat, p.shuffle, p.repeat);
            (snap.art, snap.art_info, snap.art_serial) = (p.art.clone(), p.art_info, p.art_serial);
        }
        // a new title in front is a new song to announce, unless the front itself just changed hands
        let shown = front.map(|p| (p.title.clone(), p.artist.clone())).unwrap_or_default();
        if shown != self.shown {
            if !shown.0.is_empty() && Instant::now() >= self.quiet_until {
                self.track_serial += 1;
            }
            self.shown = shown;
        }
        snap.track_serial = self.track_serial;
        {
            let mut f = lock(&self.shared.front);
            if f.pending > 0 && f.snap.current == snap.current {
                (snap.playing, snap.position, snap.position_at) = (f.snap.playing, f.snap.position, f.snap.position_at);
            }
            f.snap = Arc::new(snap);
        }
        if wake {
            (self.wake)();
        }
    }
}

fn subscribe(s: &Session, id: u32, tx: &Sender<Msg>) -> [Option<i64>; 3] {
    let (a, b, c) = (tx.clone(), tx.clone(), tx.clone());
    [
        s.PlaybackInfoChanged(&TypedEventHandler::<Session, PlaybackInfoChangedEventArgs>::new(move |_, _| {
            let _ = a.send(Msg::Playback(id));
            Ok(())
        }))
        .ok(),
        s.MediaPropertiesChanged(&TypedEventHandler::<Session, MediaPropertiesChangedEventArgs>::new(move |_, _| {
            let _ = b.send(Msg::Props(id));
            Ok(())
        }))
        .ok(),
        s.TimelinePropertiesChanged(&TypedEventHandler::<Session, TimelinePropertiesChangedEventArgs>::new(move |_, _| {
            let _ = c.send(Msg::Timeline(id));
            Ok(())
        }))
        .ok(),
    ]
}

/// (A player closing that very moment can refuse: never mind.)
fn unsubscribe(p: &P) {
    let Some(s) = &p.session else { return };
    if let Some(t) = p.tokens[0] {
        let _ = s.RemovePlaybackInfoChanged(t);
    }
    if let Some(t) = p.tokens[1] {
        let _ = s.RemoveMediaPropertiesChanged(t);
    }
    if let Some(t) = p.tokens[2] {
        let _ = s.RemoveTimelinePropertiesChanged(t);
    }
}

/// Reads whether it plays, its speed and what it lets you do. `Some(true)`: it just started; `Some(false)`: it
/// just stopped (`first`: the first look at it is neither).
fn read_playback(p: &mut P, first: bool, now: Instant) -> Option<bool> {
    let info = p.session.as_ref()?.GetPlaybackInfo().ok();
    let status = info.as_ref().and_then(|i| i.PlaybackStatus().ok());
    if let Some(status) = status {
        p.inactive = matches!(status, Status::Closed | Status::Stopped);
    }
    // "changing" is the gap between two songs: still playing, not a pause (no flicker of the pill or bars)
    let playing = status == Some(Status::Playing) || (status == Some(Status::Changing) && p.playing);
    if let Some(i) = &info {
        let rate = i.PlaybackRate().and_then(|r| r.Value()).ok().filter(|r| *r > 0.05 && *r < 16.0).unwrap_or(1.0);
        p.set_rate(rate, now);
        let c = i.Controls().ok();
        let can = |f: fn(&Controls) -> windows_core::Result<bool>, or: bool| c.as_ref().and_then(|c| f(c).ok()).unwrap_or(or);
        p.can_seek = can(Controls::IsPlaybackPositionEnabled, false);
        p.can_next = can(Controls::IsNextEnabled, true);
        p.can_previous = can(Controls::IsPreviousEnabled, true);
        p.can_shuffle = can(Controls::IsShuffleEnabled, false);
        p.can_repeat = can(Controls::IsRepeatEnabled, false);
        p.can_play = can(Controls::IsPlayEnabled, false);
        p.can_pause = can(Controls::IsPauseEnabled, false);
        p.shuffle = i.IsShuffleActive().and_then(|r| r.Value()).ok();
        p.repeat = match i.AutoRepeatMode().and_then(|r| r.Value()).ok() {
            Some(RepeatMode::List) => Repeat::All,
            Some(RepeatMode::Track) => Repeat::One,
            Some(RepeatMode::None) => Repeat::Off,
            _ => Repeat::Unknown,
        };
    }
    if first {
        p.playing = playing;
        return None;
    }
    p.set_playing(playing, now).then_some(playing)
}

fn read_timeline(p: &mut P, now: Instant) {
    let Some(t) = p.session.as_ref().and_then(|s| s.GetTimelineProperties().ok()) else { return };
    let span = |r: windows_core::Result<windows::Foundation::TimeSpan>| r.map_or(0, |d| d.Duration);
    let raw = [span(t.StartTime()), span(t.EndTime()), span(t.Position()), t.LastUpdatedTime().map_or(0, |d| d.UniversalTime)];
    p.set_timeline(raw, windows_time_now(), now);
}

/// The cover's bytes, as the app gave them (8 MB at most).
fn thumbnail(props: &Props) -> Option<Vec<u8>> {
    let stream = wait!(props.Thumbnail().and_then(|t| t.OpenReadAsync()), 3000)?;
    let size = stream.Size().ok().filter(|n| (1..=8 << 20).contains(n))? as u32;
    if stream.Position().is_ok_and(|pos| pos != 0) {
        stream.Seek(0).ok()?;
    }
    let mut bytes = Vec::with_capacity(size as usize);
    while bytes.len() < size as usize {
        let want = size - bytes.len() as u32;
        let got = wait!(Buffer::Create(want).and_then(|b| stream.ReadAsync(&b, want, InputStreamOptions::None)), 3000)?;
        let n = got.Length().ok().filter(|n| *n > 0)? as usize;
        if n > want as usize {
            return None;
        }
        let start = bytes.len();
        bytes.resize(start + n, 0);
        DataReader::FromBuffer(&got).and_then(|r| r.ReadBytes(&mut bytes[start..])).ok()?;
    }
    Some(bytes)
}

/// A picture from the web, 4 MB at most. Blocks (its own short-lived thread).
fn download(url: &str, timeout_ms: u32) -> Option<Vec<u8>> {
    const MAX: usize = 4_000_000;
    let mut body = Vec::new();
    let res = http::send_stream(&http::Request::get(url).timeout(timeout_ms), &mut |chunk| {
        body.extend_from_slice(chunk);
        body.len() <= MAX
    })
    .ok()?;
    (res.ok() && !body.is_empty() && body.len() <= MAX).then_some(body)
}

/// The album cover of a song that came without one, from Apple's public music search (no account): only when the
/// result is that song by that artist. `Err`: no answer. Blocks (its own short-lived thread).
fn look_up_cover(title: &str, artist: &str) -> Result<Option<Art>, ()> {
    let url = format!("https://itunes.apple.com/search?entity=song&limit=12&term={}", http::url_encode(&format!("{artist} {title}")));
    let res = http::send(&http::Request::get(&url).timeout(5000)).map_err(|e| pixo_core::log!("cover lookup: {e}"))?;
    if !res.ok() {
        return Err(());
    }
    let found: serde_json::Value = res.json().map_err(|_| ())?;
    let Some(picture) = catalog_picture(&found, title, artist) else { return Ok(None) };
    download_cover(&picture.replace("100x100bb", "600x600bb")).map(Some).ok_or(())
}

fn catalog_picture<'a>(found: &'a serde_json::Value, title: &str, artist: &str) -> Option<&'a str> {
    let (want_t, want_a) = (tidy::key(title), tidy::key(artist));
    // A substring can be a different release entirely, particularly a remix or a live version.
    // Prefer the exact credit, then accept individual artists listed on a collaboration.
    let mut collaboration = None;
    for r in found["results"].as_array()? {
        let (Some(name), Some(by), Some(url)) = (r["trackName"].as_str(), r["artistName"].as_str(), r["artworkUrl100"].as_str()) else { continue };
        if !url.starts_with("https://") || tidy::key(name) != want_t {
            continue;
        }
        let a = tidy::key(by);
        if a == want_a {
            return Some(url);
        }
        let includes = |list: &str, who: &str| list.split([',', '&', ';']).any(|part| tidy::key(part) == who);
        if collaboration.is_none() && (includes(by, &want_a) || includes(artist, &a)) {
            collaboration = Some(url);
        }
    }
    collaboration
}

fn cover_info(bytes: &[u8]) -> Option<ArtInfo> {
    // Some players publish 1×1 tracking pixels before their real artwork.
    art::analyze(bytes).filter(|info| info.width >= 8 && info.height >= 8)
}

fn download_cover(url: &str) -> Option<Art> {
    let bytes = download(url, 5000)?;
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
    let art = cover_info(&bytes).map(|info| (bytes, info));
    if com {
        unsafe { windows::Win32::System::Com::CoUninitialize() };
    }
    art
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_art_can_arrive_late_without_another_windows_event() {
        let mut p = P::new(1, "Brave".into());
        p.title = "Song".into();
        p.artist = "Artist".into();
        let mut serial = 0;
        let cache = CoverCache::default();
        assert!(!p.update_art(None, true, &mut serial));
        assert!(p.load_at.is_some());
        assert_eq!(cache.source(&p, true), (String::new(), false));
        let earlier = p.load_at;
        p.retry_art(Instant::now());
        assert_eq!(p.load_at, earlier);
        assert_eq!(cache.source(&p, true), ("artist|song".into(), false));
        p.load_at = None;
        p.update_art(None, false, &mut serial);
        assert!(p.load_at.take().is_some());
        p.update_art(None, false, &mut serial);
        assert!(p.load_at.is_none(), "no perpetual polling");
        p.update_art(None, true, &mut serial);
        assert!(p.load_at.is_some(), "new song gets its own retry window");
    }

    #[test]
    fn reopening_music_checks_once_and_a_real_picture_replaces_a_missed_thumbnail() {
        let mut p = P::new(1, "Brave".into());
        let now = Instant::now();
        p.last_read = Some(now);
        p.refresh_if_missing(now + Duration::from_secs(1));
        assert!(p.load_at.is_none());
        p.refresh_if_missing(now + Duration::from_secs(11));
        assert!(p.load_at.take().is_some());

        // An 8 × 8 uncompressed 24-bit BMP, decoded through the real Windows renderer.
        let mut bmp = vec![0u8; 54 + 8 * 8 * 3];
        bmp[..2].copy_from_slice(b"BM");
        bmp[2] = 246;
        bmp[10] = 54;
        bmp[14] = 40;
        bmp[18] = 8;
        bmp[22] = 8;
        bmp[26] = 1;
        bmp[28] = 24;
        bmp[54..].fill(160);
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        let mut serial = 0;
        assert!(p.update_art(Some(bmp.clone()), false, &mut serial));
        assert_eq!(p.art_info.width, 8);
        assert!(p.own_art);
        assert!(!p.update_art(Some(bmp), false, &mut serial));
        assert_eq!(serial, 1);
        p.refresh_if_missing(now + Duration::from_secs(22));
        assert!(p.load_at.is_none());
        if com {
            unsafe { windows::Win32::System::Com::CoUninitialize() };
        }
    }

    #[test]
    fn same_track_keeps_its_art_but_other_tracks_never_inherit_it() {
        let mut p = P::new(1, "Brave".into());
        let mut serial = 0;
        p.set_art(Some((Arc::new(vec![1]), ArtInfo::default())), &mut serial);
        p.own_art = true;
        assert!(!p.update_art(None, false, &mut serial));
        assert!(p.art.is_some() && p.own_art);
        assert_eq!(serial, 1);
        p.tab_art = Some("https://example.com/old.jpg".into());
        assert!(p.update_art(None, true, &mut serial));
        assert!(p.art.is_none() && p.tab_art.is_none() && !p.own_art);
        assert_eq!(serial, 2);
    }

    #[test]
    fn matched_tab_precedes_catalog_and_a_broken_picture_falls_back() {
        let mut cache = CoverCache::default();
        let mut p = P::new(1, "Brave".into());
        p.title = "Song".into();
        p.artist = "Artist".into();
        let url = "https://example.com/cover.jpg";
        p.tab_art = Some(url.into());
        assert_eq!(cache.source(&p, true), (url.into(), true));
        cache.insert(url.into(), None, 1024);
        assert_eq!(cache.source(&p, true), ("artist|song".into(), false));
        assert_eq!(cache.source(&p, false), (String::new(), false));
    }

    #[test]
    fn catalog_does_not_substitute_original_for_remix_or_partial_artist() {
        let list = serde_json::json!({"results":[
            {"trackName":"Home","artistName":"Sunny","artworkUrl100":"https://example.com/other"},
            {"trackName":"Home","artistName":"Sun","artworkUrl100":"https://example.com/studio"},
            {"trackName":"Home (Night Remix)","artistName":"Sun & Moon","artworkUrl100":"https://example.com/both"},
            {"trackName":"Home (Night Remix)","artistName":"Sun","artworkUrl100":"https://example.com/night"}
        ]});
        assert_eq!(catalog_picture(&list, "Home", "Sun"), Some("https://example.com/studio"));
        assert_eq!(catalog_picture(&list, "Home - Night Remix", "Sun"), Some("https://example.com/night"));
        assert_eq!(catalog_picture(&list, "Home (Night Remix)", "Moon"), Some("https://example.com/both"));
        assert_eq!(catalog_picture(&list, "Home (Another Remix)", "Sun"), None);
    }

    #[test]
    fn commands_never_cross_players_or_leave_a_failed_seek_visible() {
        let (tx, rx) = mpsc::channel();
        let shared = Arc::new(Shared {
            front: Mutex::new(Front { snap: Arc::default(), pending: 0 }),
            cover_lookup: AtomicBool::new(false),
        });
        let media = Media(Arc::new(Handle { shared: shared.clone(), tx: tx.clone() }));
        let mut worker = Worker::new(shared.clone(), Arc::new(|| {}), tx, None);
        for id in 1..=2 {
            let mut p = P::new(id, "test".into());
            p.title = format!("track {id}");
            p.pos = secs(5.);
            p.timeline = true;
            worker.players.push(p);
        }
        worker.select(1);
        worker.flush();
        assert!(media.seek(secs(60.)));
        assert!(media.toggle_play_pause());
        worker.handle(rx.try_recv().unwrap());
        worker.select(2);
        worker.handle(rx.try_recv().unwrap());
        worker.do_seek();
        worker.flush();
        assert_eq!(lock(&shared.front).pending, 0);
        let snap = media.snapshot();
        assert_eq!(snap.current, Some(2));
        assert!(!snap.playing);
        assert_eq!(snap.position, secs(5.));
        assert!(!media.pause_if_current(1));
        assert!(!media.pause_if_current(2));

        // Simulate a player that rejects seek by leaving its transport absent.
        assert!(media.seek(secs(25.)));
        assert_eq!(media.snapshot().position, secs(25.));
        worker.handle(rx.try_recv().unwrap());
        worker.do_seek();
        worker.flush();
        assert_eq!(media.snapshot().position, secs(5.));
        drop(rx);
        assert!(!media.seek(secs(30.)));
        assert!(!media.toggle_play_pause());
        assert_eq!(lock(&shared.front).pending, 0);
        assert_eq!(media.snapshot().position, secs(5.));
    }

    #[test]
    fn extreme_windows_timestamps_do_not_wrap_or_panic() {
        assert_eq!(ticks(i64::MAX).as_nanos(), i64::MAX as u128 * 100);
        assert_eq!(ticks(i64::MIN), Duration::ZERO);
        let now = Instant::now();
        assert_eq!(position_at(Duration::MAX, Some(now), 2., secs(90.), now + secs(1.)), secs(90.));
    }

    #[test]
    fn cover_cache_limits_retained_bytes_and_keeps_recent_hits_and_misses() {
        let mut cache = CoverCache::default();
        let cover = || Some((Vec::with_capacity(16), ArtInfo::default()));
        cache.insert("first".into(), cover(), 32);
        cache.insert("second".into(), cover(), 32);
        cache.insert("absent".into(), None, 32);
        cache.entries.get_mut("second").unwrap().1 -= Duration::from_secs(1);
        assert!(cache.get("first").unwrap().is_some());
        cache.insert("third".into(), cover(), 32);
        cache.insert("oversize".into(), Some((vec![0; 33], ArtInfo::default())), 32);
        assert!(cache.get("oversize").is_none());
        assert!(cache.get("second").is_none());
        assert!(cache.get("absent").unwrap().is_none());
        assert!(cache.get("third").unwrap().is_some());
        assert!(cache.get("first").unwrap().is_some());
    }

    #[test]
    fn frames_share_media_until_playback_changes() {
        let (tx, _rx) = mpsc::channel();
        let snap = Arc::new(Snapshot { current: Some(7), title: "Track".into(), ..Snapshot::default() });
        let shared = Arc::new(Shared {
            front: Mutex::new(Front { snap, pending: 0 }),
            cover_lookup: AtomicBool::new(false),
        });
        let media = Media(Arc::new(Handle { shared, tx }));
        let paused = media.snapshot();
        assert!(Arc::ptr_eq(&paused, &media.snapshot()));
        assert!(media.set_playing(true));
        let playing = media.snapshot();
        assert!(!paused.playing && playing.playing);
        assert!(media.seek(Duration::from_secs(9)));
        assert_eq!(playing.position, Duration::ZERO);
        assert_eq!(media.snapshot().position, Duration::from_secs(9));
    }

    const SEC: i64 = 10_000_000;

    fn secs(n: f64) -> Duration {
        Duration::from_secs_f64(n)
    }
    fn near(a: Duration, b: f64) -> bool {
        (a.as_secs_f64() - b).abs() < 0.001
    }
    fn app(id: u32, playing: bool, seq: u64) -> Candidate {
        Candidate { id, playing, seq, web: false }
    }
    fn tab(id: u32, playing: bool, seq: u64) -> Candidate {
        Candidate { id, playing, seq, web: true }
    }

    #[test]
    fn session_evidence_ignores_game_overlays_and_respects_real_tabs() {
        assert!(non_player("GameBar.exe"));
        assert!(non_player("VALORANT-Win64-Shipping.exe"));
        assert!(!non_player("Brave.exe"));
        let mut p = P::new(42, "Chrome".into());
        assert!(!p.available());
        p.title = "Home".into();
        p.artist = "Example".into();
        p.duration = Duration::from_secs(180);
        assert!(!same_recording(&p, "home", "", 180., true));
        p.playing = true;
        assert!(same_recording(&p, "home", "example", 180., true));
        assert!(!same_recording(&p, "home alone", "", 180., true));
        assert!(!same_recording(&p, "home", "someone else", 180., true));
        assert!(!same_recording(&p, "home", "", 220., true));
        p.image_only = true;
        assert!(!p.available());
        p.image_only = false;
        p.inactive = true;
        assert!(!p.available());
    }

    #[test]
    fn your_pick_wins_while_it_is_open() {
        let all = [app(1, false, 0), app(2, true, 5), tab(3, true, 9)];
        assert_eq!(choose(&all, Some(1), Some(2), false, Some(3), Some(2)), Some(1));
        assert_eq!(choose(&all, Some(3), Some(2), true, None, Some(2)), Some(3));
        // closed: forgotten, the rest of the rules decide
        assert_eq!(choose(&all, Some(7), Some(2), false, None, None), Some(2));
    }

    #[test]
    fn a_paused_player_in_front_stays_while_another_plays() {
        // you paused Spotify (1); the browser (2) has been playing alongside all the time
        let all = [app(1, false, 3), app(2, true, 1)];
        assert_eq!(choose(&all, None, Some(1), true, None, Some(2)), Some(1));
        // even when Windows moves its media keys to the one that plays
        assert_eq!(choose(&all, None, Some(1), true, Some(2), Some(2)), Some(1));
        // 45 s later (no hold any more) the one that plays takes the front
        assert_eq!(choose(&all, None, Some(1), false, None, Some(2)), Some(2));
        // and if the paused one closes meanwhile, at once
        assert_eq!(choose(&all[1..], None, Some(1), true, None, None), Some(2));
    }

    #[test]
    fn a_player_that_starts_while_the_front_is_paused_takes_it() {
        // (the caller drops the pick and the hold, and prefers the one that started)
        let all = [app(1, false, 1), app(2, true, 2), tab(3, true, 4)];
        assert_eq!(choose(&all, None, Some(1), false, Some(3), Some(2)), Some(3));
        // while the front plays, a start elsewhere changes nothing…
        let all = [app(1, true, 1), app(2, true, 2)];
        assert_eq!(choose(&all, None, Some(1), false, None, Some(1)), Some(1));
        // …until Windows itself moves to it
        assert_eq!(choose(&all, None, Some(1), false, Some(2), Some(2)), Some(2));
        // Windows moving to a paused one doesn't pull the front off what plays
        let all = [app(1, true, 1), app(2, false, 2)];
        assert_eq!(choose(&all, None, Some(1), false, Some(2), Some(2)), Some(1));
    }

    #[test]
    fn several_browsers_and_players_at_once() {
        // nothing in front yet (start-up): Windows' own choice among those that play
        let all = [app(1, true, 0), app(2, true, 0), tab(3, true, 0)];
        assert_eq!(choose(&all, None, None, false, None, Some(2)), Some(2));
        // Windows points at a paused one: of those that play, the one that started last
        let all = [app(1, false, 0), app(2, true, 3), app(3, true, 7), tab(4, true, 5)];
        assert_eq!(choose(&all, None, None, false, None, Some(1)), Some(3));
        // nothing Windows knows plays, but a tab does
        let all = [app(1, false, 0), tab(2, false, 0), tab(3, true, 1)];
        assert_eq!(choose(&all, None, None, false, None, Some(1)), Some(3));
        // a tie: apps before tabs, the older first
        let all = [tab(1, true, 0), app(2, true, 0), app(3, true, 0)];
        assert_eq!(choose(&all, None, None, false, None, None), Some(2));
    }

    #[test]
    fn when_nothing_plays_the_front_does_not_move() {
        let all = [app(1, false, 0), app(2, false, 9), tab(3, false, 0)];
        assert_eq!(choose(&all, None, Some(3), false, None, Some(1)), Some(3));
        assert_eq!(choose(&all, None, Some(2), false, Some(1), Some(1)), Some(2));
        // no front (it closed): Windows' choice, else an app, else a tab
        assert_eq!(choose(&all, None, None, false, None, Some(2)), Some(2));
        assert_eq!(choose(&all, None, Some(8), false, None, None), Some(1));
        assert_eq!(choose(&all[2..], None, None, false, None, None), Some(3));
        assert_eq!(choose(&[], Some(1), Some(1), true, Some(1), Some(1)), None);
    }

    #[test]
    fn the_position_counts_on_from_when_the_app_last_said() {
        let now = Instant::now();
        let clock = YEAR_2000 + 1_000_000 * SEC;
        // found already playing; the app last updated its timeline 20 s ago, at 1:00 of 4:00
        let mut p = P::new(1, "Chrome".into());
        p.playing = true;
        p.set_timeline([0, 240 * SEC, 60 * SEC, clock - 20 * SEC], clock, now);
        assert!(p.timeline && p.duration == secs(240.0));
        assert!(near(p.pos_now(now), 80.0), "{:?}", p.pos_now(now));
        assert!(near(p.pos_now(now + secs(5.0)), 85.0));
        // never past the end
        assert_eq!(p.pos_now(now + secs(500.0)), secs(240.0));
        // at double speed it counts twice as fast from here
        p.set_rate(2.0, now + secs(5.0));
        assert!(near(p.pos_now(now + secs(10.0)), 95.0));
    }

    #[test]
    fn a_pause_and_a_resume_without_a_fresh_timeline_still_count_right() {
        let t0 = Instant::now();
        let clock = YEAR_2000 + 1_000_000 * SEC;
        let raw = [0, 200 * SEC, 30 * SEC, clock];
        let mut p = P::new(1, "Spotify.exe".into());
        p.playing = true;
        p.set_timeline(raw, clock, t0);
        // it pauses 10 s later and says nothing new about its timeline: the count stops at 0:40
        assert!(p.set_playing(false, t0 + secs(10.0)));
        p.set_timeline(raw, clock + 10 * SEC, t0 + secs(10.0));
        assert!(near(p.pos_now(t0 + secs(60.0)), 40.0));
        // it resumes a minute later, again without a word: it goes on from 0:40, not from 1:30
        assert!(p.set_playing(true, t0 + secs(70.0)));
        p.set_timeline(raw, clock + 70 * SEC, t0 + secs(70.0));
        assert!(near(p.pos_now(t0 + secs(75.0)), 45.0));
        assert!(!p.set_playing(true, t0 + secs(76.0)));
        // a timeline stamped before the resume (the paused position, sent late) counts from the resume
        p.set_timeline([0, 200 * SEC, 41 * SEC, clock + 12 * SEC], clock + 76 * SEC, t0 + secs(76.0));
        assert!(near(p.pos_now(t0 + secs(80.0)), 51.0), "{:?}", p.pos_now(t0 + secs(80.0)));
        // a fresh one is taken as it is
        p.set_timeline([0, 200 * SEC, 100 * SEC, clock + 80 * SEC], clock + 80 * SEC, t0 + secs(80.0));
        assert!(near(p.pos_now(t0 + secs(81.0)), 101.0));
    }

    #[test]
    fn timelines_that_start_elsewhere_have_no_stamp_or_are_missing() {
        let now = Instant::now();
        let clock = YEAR_2000 + 1_000_000 * SEC;
        // a timeline that doesn't start at zero: the position is counted from its start
        let mut p = P::new(1, "x".into());
        p.set_timeline([100 * SEC, 400 * SEC, 130 * SEC, clock], clock, now);
        assert_eq!((p.duration, p.pos_now(now), p.start), (secs(300.0), secs(30.0), 100 * SEC));
        // no "last updated" at all (year 1601): the position is taken as of now
        let mut p = P::new(2, "x".into());
        p.playing = true;
        p.set_timeline([0, 100 * SEC, 10 * SEC, 0], clock, now);
        assert!(near(p.pos_now(now + secs(3.0)), 13.0));
        // a clock ahead of ours: as of now too
        p.set_timeline([0, 100 * SEC, 20 * SEC, clock + 50 * SEC], clock, now);
        assert!(near(p.pos_now(now + secs(1.0)), 21.0));
        // an app that gives no timeline: no position, however long it plays
        let mut p = P::new(3, "x".into());
        p.playing = true;
        p.set_timeline([0, 0, 0, 0], clock, now);
        assert!(!p.timeline);
        assert_eq!(p.pos_now(now + secs(90.0)), Duration::ZERO);
        // a live stream: a position but no length
        p.set_timeline([0, 0, 50 * SEC, clock], clock, now);
        assert!(p.timeline && p.duration.is_zero());
        assert!(near(p.pos_now(now + secs(2.0)), 52.0));
    }

    #[test]
    fn the_snapshot_counts_the_seconds_itself() {
        let mut s = Snapshot { playing: true, position: secs(10.0), position_at: Some(Instant::now() - secs(2.0)), rate: 1.0, duration: secs(11.5), ..Default::default() };
        assert_eq!(s.position_now(), secs(11.5)); // not past the end
        s.duration = Duration::ZERO;
        assert!((12.0..12.5).contains(&s.position_now().as_secs_f64()));
        s.playing = false;
        assert_eq!(s.position_now(), secs(10.0));
        assert_eq!(Snapshot::default().position_now(), Duration::ZERO);
        assert!(!Snapshot::default().has_session());
    }
}
