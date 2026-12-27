//! What the rest of Pixo calls: every function here returns at once (it decides, then hands the sound to the audio
//! thread) and none can fail loudly: no device, an unknown name, a sound switched off = silently nothing.
//!
//! The interface sounds come in sets ("kits"): `soft` the recorded ones (Kenney's Interface Sounds, CC0, embedded
//! and played in place), `warm` mallets and bells made in code, `synth` an 80s synth for the cues that carry it
//! (the recorded ones for the rest), `theme` = synth with the Dusk theme ("g6"), soft with the others.

use crate::mixer::{Kind, Mixer, Play, Src};
use crate::synth::Cue;
use crate::{ripple, voice::Voice};
pub use crate::synth::Key;
use crate::{engine, synth, voice, wav};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Preferences → Sounds, as the settings file has them.
#[derive(Clone, Debug, PartialEq)]
pub struct SoundConfig {
    /// "Interface sounds".
    pub ui_sounds: bool,
    /// "Face sounds".
    pub face_sounds: bool,
    /// "Typing sounds".
    pub typing_sounds: bool,
    /// The set: "theme", "soft", "warm" or "synth" (see [`kits`]).
    pub kit: String,
    /// The face's voice: "look" (the robot's with the Neon theme, the warm one with the others), "warm", "robot".
    pub face_voice: String,
    /// 0–200 (%), 100 = as made.
    pub ui_volume: u32,
    pub motion_volume: u32,
    pub face_volume: u32,
    pub typing_volume: u32,
    /// The sounds switched off one by one: a key of [`names`] ("Tap", "Wheel"...) or of [`face_names`] ("face:hello").
    pub sounds_off: Vec<String>,
    /// Relative tuning, in semitones. Unchanged cues require no storage.
    pub sound_pitch: std::collections::BTreeMap<String, i8>,
    /// The alert sound picked: a key of [`alert_names`].
    pub alert_sound: String,
    pub alert_volume: u32,
    /// The theme's key: "g6" (Dusk) has its own synth sounds, "neon" its robot voice.
    pub theme: String,
}

impl Default for SoundConfig {
    fn default() -> Self {
        SoundConfig {
            ui_sounds: true,
            face_sounds: true,
            typing_sounds: true,
            kit: "theme".into(),
            face_voice: "look".into(),
            ui_volume: 100,
            motion_volume: 100,
            face_volume: 100,
            typing_volume: 100,
            sounds_off: Vec::new(),
            sound_pitch: Default::default(),
            alert_sound: "soft".into(),
            alert_volume: 100,
            theme: String::new(),
        }
    }
}

/// A sound, a set or a voice as the preferences show it: its key (what the settings store and the functions here
/// take), its English name and what it's for (both keys for the translations).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Name {
    pub key: &'static str,
    pub label: &'static str,
    pub desc: &'static str,
}

const fn name(key: &'static str, label: &'static str, desc: &'static str) -> Name {
    Name { key, label, desc }
}

static UI_NAMES: [Name; 27] = [
    name("Page", "Page swipe", "Move between pages"),
    name("Tab", "Tab change", "Switch sections inside a page"),
    name("Scroll", "Scroll", "Moving through a list"),
    name("Wheel", "Wheel", "Turning a value"),
    name("Undo", "Undo", "Restore a deleted note"),
    name("Eat", "Delete", "One thing removed"),
    name("Clear", "Clear all", "A whole list removed"),
    name("Tap", "Tap", "Most buttons"),
    name("Press", "Press", "A page's main button"),
    name("Pick", "Pick", "Choosing something"),
    name("On", "Switch on", "Something turned on"),
    name("Off", "Switch off", "Something turned off"),
    name("Copy", "Copy", "Something copied"),
    name("Pin", "Pin", "Something pinned"),
    name("Unpin", "Unpin", "Something unpinned"),
    name("Done", "Done", "Something finished"),
    name("Oops", "Oops", "Something went wrong"),
    name("Nothing", "Nothing found", "A search with no result"),
    name("Snap", "Screenshot", "A picture of the screen"),
    name("Open", "Open", "A link or a window opened"),
    name("Love", "Love", "A favourite, a colour you like"),
    name("Spin", "New look", "A new theme or look"),
    name("Hush", "Hush", "Alerts quiet, a mute"),
    name("Start", "Timer start", "The timer starts"),
    name("Pause", "Timer pause", "The timer pauses"),
    name("Reset", "Timer reset", "The timer goes back to zero"),
    name("Timer", "Timer done", "The timer's alarm"),
];

static FACE_NAMES: [Name; 21] = [
    name("face:hello", "Hello", ""),
    name("face:happy", "Happy", ""),
    name("face:love", "Love", ""),
    name("face:surprised", "Surprised", ""),
    name("face:proud", "Proud", ""),
    name("face:done", "Done", ""),
    name("face:annoyed", "Annoyed", ""),
    name("face:tired", "Tired", ""),
    name("face:wink", "Wink", ""),
    name("face:dizzy", "Dizzy", ""),
    name("face:yawn", "Yawn", ""),
    name("face:poke", "Poke", ""),
    name("face:think", "Thinking", ""),
    name("face:sleep", "Asleep", ""),
    name("face:sad", "Sad", ""),
    name("face:alert", "Alert", ""),
    name("face:excited", "Excited", ""),
    name("face:gulp", "Gulp", ""),
    name("face:overload", "Overload", ""),
    name("face:curious", "Curious", "A question in AI chat"),
    name("face:listen", "Heard you", "Voice capture ends"),
];

static ALERT_NAMES: [Name; 8] = [
    name("soft", "Soft", ""),
    name("bubble", "Bubble", ""),
    name("glass", "Glass", ""),
    name("wood", "Wood", ""),
    name("pluck", "Pluck", ""),
    name("ding", "Ding", ""),
    name("rise", "Rise", ""),
    name("none", "None", ""),
];

static KITS: [Name; 5] = [
    name("theme", "Theme's", "Synth with Dusk, Soft with the others"),
    name("soft", "Soft", "Recorded taps and bells"),
    name("ripple", "Ripple", "Short drops and soft glides"),
    name("warm", "Warm", "Mallets and bells made by Pixo"),
    name("synth", "Synth", "An 80s synth"),
];

static VOICES: [Name; 5] = [name("pip", "Pip", "Bright and quick"), name("velvet", "Velvet", "Low and mellow"), name("look", "Automatic", "Robot with Neon, Warm with the others"), name("warm", "Warm", ""), name("robot", "Robot", "")];

/// The interface sounds, in the order the preferences list them (the keys of `sounds_off`, [`play`] and
/// [`preview`]; "Wheel" and "Scroll" are the two ticks: [`tick`] and [`scroll_tick`]).
pub fn names() -> &'static [Name] {
    &UI_NAMES
}

/// The face's feelings that have a sound ("face:hello"...: the keys of `sounds_off` and [`preview`]; [`face`]
/// takes them without "face:").
pub fn face_names() -> &'static [Name] {
    &FACE_NAMES
}

/// The alert sounds to pick from ("soft"... "none").
pub fn alert_names() -> &'static [Name] {
    &ALERT_NAMES
}

/// The sound sets (`SoundConfig::kit`).
pub fn kits() -> &'static [Name] {
    &KITS
}

/// The face's voices (`SoundConfig::face_voice`).
pub fn voices() -> &'static [Name] {
    &VOICES
}

macro_rules! wav {
    ($file:literal) => {
        include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/sounds/", $file)).as_slice()
    };
}

const TICK: &[u8] = wav!("tick.wav");

fn recorded(c: Cue) -> &'static [u8] {
    match c {
        Cue::Tap => wav!("Tap.wav"),
        Cue::Pick => wav!("Pick.wav"),
        Cue::On => wav!("On.wav"),
        Cue::Off => wav!("Off.wav"),
        Cue::Copy => wav!("Copy.wav"),
        Cue::Pin => wav!("Pin.wav"),
        Cue::Unpin => wav!("Unpin.wav"),
        Cue::Eat => wav!("Eat.wav"),
        Cue::Clear => wav!("Clear.wav"),
        Cue::Done => wav!("Done.wav"),
        Cue::Oops => wav!("Oops.wav"),
        Cue::Nothing => wav!("Nothing.wav"),
        Cue::Snap => wav!("Snap.wav"),
        Cue::Timer => wav!("Timer.wav"),
        Cue::Love => wav!("Love.wav"),
        Cue::Spin => wav!("Spin.wav"),
        Cue::Hush => wav!("Hush.wav"),
        Cue::Open => wav!("Open.wav"),
        Cue::Start => wav!("Start.wav"),
        Cue::Pause => wav!("Pause.wav"),
        Cue::Reset => wav!("Reset.wav"),
        Cue::Press => wav!("Press.wav"),
        Cue::Page | Cue::Tab | Cue::Undo => recorded(Cue::Pick),
        Cue::Scan => wav!("Scan.wav"),
    }
}

/// An alert's WAV ("none": nothing; a key it doesn't know: the soft one).
fn alert_wav(key: &str) -> Option<&'static [u8]> {
    Some(match key {
        "none" => return None,
        "bubble" => wav!("alerts/bubble.wav"),
        "glass" => wav!("alerts/glass.wav"),
        "wood" => wav!("alerts/wood.wav"),
        "pluck" => wav!("alerts/pluck.wav"),
        "ding" => wav!("alerts/ding.wav"),
        "rise" => wav!("alerts/rise.wav"),
        _ => wav!("alerts/soft.wav"),
    })
}

/// A sound made in code, by what it is: made the first time it's asked for, kept while the device is open.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Made {
    Ripple(Cue),
    Tick(bool),
    Warm(Cue),
    Synth(Cue),
    Key(Key, u8),
    /// The feeling (its place in `voice::FEELINGS`), voice, the variant.
    Face(u8, Voice, u8),
}

#[derive(Clone, Copy)]
enum Source {
    Wav(&'static [u8]),
    Made(Made),
}

fn make(m: Made) -> Vec<f32> {
    match m {
        Made::Ripple(c) => ripple::effect(c),
        Made::Tick(scroll) => ripple::tick(scroll),
        Made::Warm(c) => synth::warm(c),
        Made::Synth(c) => synth::synth(c).unwrap_or_default(),
        Made::Key(k, v) => wav::parse(TICK).map(|p| synth::key(&p.to_f32(), k, v)).unwrap_or_default(),
        Made::Face(i, voice, v) => voice::FEELINGS.get(i as usize).map(|w| voice::say(w, voice, v)).unwrap_or_default(),
    }
}

/// As loud as the C# sent everything out (its 16-bit path took a tenth off); alerts play as recorded.
const OUT: f32 = 0.9;

struct State {
    cfg: SoundConfig,
    hushed: bool,
    last_cue: [Option<Instant>; Cue::ALL.len()],
    recent: VecDeque<Instant>,
    held_back_logged: Option<Instant>,
    last_scroll: Option<Instant>,
    last_key: Option<Instant>,
    key_variant: u8,
    last_feeling: Option<(u8, Instant)>,
    dice: synth::Rng,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
// Browsing all voice variants shouldn't leave them resident for the session.
// Playing sounds retain their own Arc even if they leave this cache.
const CACHE_SAMPLES: usize = 4 * 1024 * 1024 / std::mem::size_of::<f32>();
#[derive(Default)]
struct SoundCache(Vec<(Made, Arc<[f32]>)>);

impl SoundCache {
    fn get(&mut self, key: Made) -> Option<Arc<[f32]>> {
        let i = self.0.iter().position(|(k, _)| *k == key)?;
        self.0[i..].rotate_left(1);
        Some(self.0.last()?.1.clone())
    }

    fn insert(&mut self, key: Made, samples: Arc<[f32]>) {
        if samples.len() > CACHE_SAMPLES || self.0.iter().any(|(k, _)| *k == key) {
            return;
        }
        let mut count = samples.len();
        let keep = self.0.iter().rev().take_while(|(_, buf)| {
            count += buf.len();
            count <= CACHE_SAMPLES
        }).count();
        self.0.drain(..self.0.len() - keep);
        self.0.push((key, samples));
    }
}

static CACHE: Mutex<SoundCache> = Mutex::new(SoundCache(Vec::new()));

fn lock<T>(m: &'static Mutex<T>) -> MutexGuard<'static, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    f(lock(&STATE).get_or_insert_with(|| State {
        cfg: SoundConfig::default(),
        hushed: false,
        last_cue: [None; Cue::ALL.len()],
        recent: VecDeque::new(),
        held_back_logged: None,
        last_scroll: None,
        last_key: None,
        key_variant: 0,
        last_feeling: None,
        dice: synth::Rng(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.subsec_nanos())),
    }))
}

fn within(last: Option<Instant>, now: Instant, ms: u64) -> bool {
    last.is_some_and(|t| now.duration_since(t) < Duration::from_millis(ms))
}

impl State {
    fn interactive(&self) -> bool {
        !self.hushed && ((self.cfg.ui_sounds && self.cfg.ui_volume > 0)
            || (self.cfg.face_sounds && self.cfg.face_volume > 0)
            || (self.cfg.typing_sounds && self.cfg.typing_volume > 0))
    }

    fn allow_face(&self, word: &str) -> bool {
        !self.hushed && self.cfg.face_sounds && self.cfg.face_volume > 0 &&
            !self.cfg.sounds_off.iter().any(|key| key.strip_prefix("face:") == Some(word))
    }

    fn off(&self, key: &str) -> bool {
        self.cfg.sounds_off.iter().any(|s| s == key)
    }

    fn pitch(&self, key: &str) -> f32 {
        match self.cfg.sound_pitch.get(key) {
            Some(n) => 2_f32.powf((*n).clamp(-12, 12) as f32 / 12.),
            None => 1.,
        }
    }

    fn volume(percent: u32) -> f32 {
        percent.min(200) as f32 / 100.0 * OUT
    }

    fn ui_gain(&self, key: &str) -> f32 {
        let gain = Self::volume(self.cfg.ui_volume);
        match key {
            "Page" | "Tab" | "Wheel" | "Scroll" => gain * self.cfg.motion_volume.min(100) as f32 / 100.,
            _ => gain,
        }
    }

    fn alert_mix(&self) -> (f32, f32) {
        // Alert WAVs already include their original output level.
        (self.cfg.alert_volume.min(100) as f32 / 100., self.pitch("Alert"))
    }

    /// Never a pile-up: at most 6 sounds a second, whatever asks for them (and it's written down, to be found).
    fn allow(&mut self, now: Instant) -> bool {
        while self.recent.front().is_some_and(|t| now.duration_since(*t) > Duration::from_secs(1)) {
            self.recent.pop_front();
        }
        if self.recent.len() >= 6 {
            if !within(self.held_back_logged, now, 10_000) {
                self.held_back_logged = Some(now);
                pixo_core::log!("sounds: too many at once, held back");
            }
            return false;
        }
        self.recent.push_back(now);
        true
    }

    fn source(&self, c: Cue) -> Source {
        if self.cfg.kit == "ripple" || matches!(c, Cue::Page | Cue::Tab | Cue::Undo) && self.cfg.kit != "warm" {
            return Source::Made(Made::Ripple(c));
        }
        let synth_kit = self.cfg.kit == "synth" || self.cfg.kit == "theme" && self.cfg.theme == "g6";
        if synth_kit && matches!(c, Cue::Tap | Cue::Press | Cue::Pick | Cue::On | Cue::Off | Cue::Copy | Cue::Pin | Cue::Open | Cue::Done | Cue::Oops) {
            Source::Made(Made::Synth(c))
        } else if self.cfg.kit == "warm" {
            Source::Made(Made::Warm(c))
        } else {
            Source::Wav(recorded(c))
        }
    }

    fn tick_source(&self, scroll: bool) -> Source {
        if self.cfg.kit == "ripple" { Source::Made(Made::Tick(scroll)) } else { Source::Wav(TICK) }
    }

    fn voice(&self) -> Voice {
        match self.cfg.face_voice.as_str() {
            "warm" => Voice::Warm,
            "robot" => Voice::Robot,
            "pip" => Voice::Pip,
            "velvet" => Voice::Velvet,
            _ if self.cfg.theme == "neon" => Voice::Robot,
            _ => Voice::Warm,
        }
    }

    fn roll(&mut self, sides: u8) -> u8 {
        (self.dice.next() * sides as f64) as u8 % sides
    }
}

/// The wheel's tick at a level (0..1): the soft click, up to an octave and a half higher the higher the value.
fn tick_pitch(level: f64) -> f32 {
    let i = (level.clamp(0.0, 1.0) * 8.0).round();
    (2f64.powf(i / 12.0 * 1.5) * 0.9) as f32
}

/// Starts a sound: a recorded one at once; one made in code at once when it's been made before, else as soon as
/// it's made (a few ms, on a thread of its own, while the device opens).
fn start(source: Source, gain: f32, pitch: f32, kind: Kind) {
    if gain.is_nan() || gain <= 0.0 {
        return;
    }
    let at = Instant::now();
    let made = match source {
        Source::Wav(bytes) => {
            if let Some(pcm) = wav::parse(bytes) {
                engine::submit(Some(Play { src: Src::Pcm(pcm), gain, pitch, kind, at }));
            }
            return;
        }
        Source::Made(m) => m,
    };
    let ready = lock(&CACHE).get(made);
    if let Some(buf) = ready {
        engine::submit(Some(Play { src: Src::Buf(buf), gain, pitch, kind, at }));
        return;
    }
    engine::wake();
    let maker = std::thread::Builder::new().name("pixo-sound-make".into()).spawn(move || {
        let buf: Arc<[f32]> = make(made).into();
        if buf.is_empty() {
            return;
        }
        lock(&CACHE).insert(made, buf.clone());
        engine::submit(Some(Play { src: Src::Buf(buf), gain, pitch, kind, at }));
    });
    if let Err(e) = maker {
        pixo_core::log!("sounds: no thread to make a sound on ({e})");
    }
}

/// The device closed: the sounds made in code go too (made again in a few ms when next needed).
pub(crate) fn forget() {
    *lock(&CACHE) = SoundCache::default();
}

/// The settings, at start and whenever they change.
pub fn configure(cfg: SoundConfig) {
    let (enabled, was_enabled) = with(|s| {
        let old = s.interactive();
        s.cfg = cfg;
        (s.interactive(), old)
    });
    engine::keep_ready(enabled);
    if enabled && !was_enabled { engine::wake(); }
}

/// Presenting or in a meeting: the interface sounds, the ticks and the typing clicks keep quiet (not the timer's
/// alarm stays independent). Face reactions remain visible while their voice is quiet.
pub fn set_hushed(hushed: bool) {
    let change = with(|s| {
        if s.hushed == hushed { return None; }
        s.hushed = hushed;
        Some(s.interactive())
    });
    if let Some(enabled) = change {
        engine::keep_ready(enabled);
        if enabled { engine::wake(); }
    }
}

/// Prepare the shared client without starting a silent playback stream.
pub fn wake() {
    if with(|s| s.interactive()) {
        engine::wake();
    }
}

/// Prepare the default output when the audio service first reports it.
pub fn prepare_interaction() {
    if !engine::ready() { wake(); }
}

/// A greeting can wait briefly for a sleeping headset without queuing stale cues.
pub fn greeting_ready() -> bool {
    engine::ready() || with(|s| s.hushed || !s.cfg.face_sounds || s.cfg.face_volume == 0 || s.off("face:hello"))
}

/// Windows can deliver both automatic and user resume for one wake. Renew
/// the parked client once, without playing a test tone or touching system volume.
pub fn resume_output() {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let now = Instant::now();
    let mut last = lock(&LAST);
    if within(*last, now, 1500) { return; }
    *last = Some(now);
    drop(last);
    device_changed();
}

/// Called by the audio service when the default endpoint changes.
pub fn device_changed() {
    engine::device_changed();
    wake();
}

thread_local! {
    static UI_CUE: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

/// A page-specific cue takes precedence over the shared button's default.
pub fn take_ui_cue() -> Option<&'static str> { UI_CUE.take() }

/// An interface sound by its name ("Tap", "Pick", "Done"...: [`names`], and "Scan"). "Timer" is the alarm: it
/// plays even with interface sounds off or hushed, unless switched off by name.
pub fn play(name: &str) {
    let Some(cue) = Cue::from_name(name) else {
        static TOLD: AtomicBool = AtomicBool::new(false);
        if !TOLD.swap(true, Relaxed) {
            pixo_core::log!("sounds: no sound is called {name:?}");
        }
        return;
    };
    UI_CUE.set(Some(cue.name()));
    let alarm = cue == Cue::Timer;
    let go = with(|s| {
        if !alarm && (!s.cfg.ui_sounds || s.hushed) || s.off(name) {
            return None;
        }
        // the same sound again within a moment (a key held, a double click): once is enough
        let now = Instant::now();
        if within(s.last_cue[cue as usize], now, 70) {
            return None;
        }
        s.last_cue[cue as usize] = Some(now);
        // Picks are already debounced per gesture. Wheel ticks and other
        // controls must not spend the next page transition's sound budget.
        (alarm || matches!(cue, Cue::Pick | Cue::Page | Cue::Tab) || s.allow(now)).then(|| (s.source(cue), s.ui_gain(name), s.pitch(name)))
    });
    if let Some((source, gain, pitch)) = go {
        start(source, gain, pitch, if alarm { Kind::Alarm } else { Kind::Ui });
    }
}

/// A wooden tick whose pitch follows a value (0..1): the wheel on the timer, a level being set.
pub fn tick(level: f64) {
    // A slider consuming the wheel must not also trigger the list tick.
    UI_CUE.set(Some("Wheel"));
    let gain = with(|s| (s.cfg.ui_sounds && !s.hushed && !s.off("Wheel") && s.allow(Instant::now())).then(|| (s.tick_source(false), s.ui_gain("Wheel"), s.pitch("Wheel"))));
    if let Some((source, gain, pitch)) = gain {
        start(source, gain, pitch * tick_pitch(level), Kind::Ui);
    }
}

/// Scrolling a list: the same tick, quieter, at most one every 90 ms, its pitch the place in the list (0..1).
pub fn scroll_tick(place: f64) {
    let gain = with(|s| {
        let now = Instant::now();
        if !s.cfg.ui_sounds || s.hushed || s.off("Scroll") || within(s.last_scroll, now, 90) {
            return None;
        }
        s.last_scroll = Some(now);
        Some((s.tick_source(true), s.ui_gain("Scroll") * 0.55, s.pitch("Scroll")))
    });
    if let Some((source, gain, pitch)) = gain {
        start(source, gain, pitch * tick_pitch(place), Kind::Ui);
    }
}

/// A key typed in one of Pixo's boxes: a soft, warm click like a phone's keyboard, very quiet (three slightly
/// different ones in turn for letters); space deeper, backspace lower, Enter its own. Caps Lock: a tiny tick up
/// when it turns on, down when it turns off.
pub fn typing(key: Key) {
    let go = with(|s| {
        let now = Instant::now();
        // a held key repeats faster than anyone types
        if !s.cfg.typing_sounds || s.hushed || within(s.last_key, now, 18) {
            return None;
        }
        s.last_key = Some(now);
        if key == Key::Letter {
            s.key_variant = (s.key_variant + 1) % 3;
        }
        Some((Made::Key(key, if key == Key::Letter { s.key_variant } else { 0 }), State::volume(s.cfg.typing_volume), s.pitch("Typing")))
    });
    if let Some((made, gain, pitch)) = go {
        start(Source::Made(made), gain, pitch, Kind::Ui);
    }
}

/// The face says how it feels ("hello", "happy", "love", "poke"...: [`face_names`] without "face:"; "wave" is
/// "hello"). Nothing for a feeling it has no sound for.
pub fn face(feeling: &str) {
    let word = feeling.to_ascii_lowercase();
    let word = if word == "wave" { "hello" } else { word.as_str() };
    let Some(i) = voice::FEELINGS.iter().position(|w| *w == word) else { return };
    let go = with(|s| {
        if !s.allow_face(word) {
            return None;
        }
        // the same feeling twice within a breath is said once (two different ones both play, mixed)
        let now = Instant::now();
        if s.last_feeling.is_some_and(|(w, t)| w == i as u8 && now.duration_since(t) < Duration::from_millis(120)) {
            return None;
        }
        s.last_feeling = Some((i as u8, now));
        s.allow(now).then(|| (Made::Face(i as u8, s.voice(), s.roll(voice::VARIANTS)), State::volume(s.cfg.face_volume), s.pitch(face_names()[i].key)))
    });
    if let Some((made, gain, pitch)) = go {
        start(Source::Made(made), gain, pitch, Kind::Ui);
    }
}

/// A notification's or a reminder's sound. `kind`: a key of [`alert_names`] to play that one; anything else ("",
/// "reminder"...) plays the one picked in the settings. One still sounding is left to finish: this one is skipped.
pub fn alert(kind: &str) {
    let key = if ALERT_NAMES.iter().any(|n| n.key == kind) { kind.to_string() } else { with(|s| s.cfg.alert_sound.clone()) };
    if let Some(bytes) = alert_wav(&key) {
        let (gain, pitch) = with(|s| s.alert_mix());
        start(Source::Wav(bytes), gain, pitch, Kind::Alert);
    }
}

/// Preferences → Sounds: a sound played to hear it, whatever is on or off. `key`: an interface sound ([`names`]),
/// "face:" and a feeling ([`face_names`]), or "alert:" and an alert ([`alert_names`]).
pub fn preview(key: &str) {
    if let Some(alert) = key.strip_prefix("alert:") {
        if let Some(bytes) = alert_wav(alert) {
            let (gain, pitch) = with(|s| s.alert_mix());
            start(Source::Wav(bytes), gain, pitch, Kind::AlertPreview);
        }
        return;
    }
    let go = with(|s| {
        // Explicit auditions have their own single voice, independent of interaction traffic.
        let ui = s.ui_gain(key);
        if key == "Typing" {
            return Some((Source::Made(Made::Key(Key::Letter, 0)), State::volume(s.cfg.typing_volume), 1.));
        }
        if let Some(feeling) = key.strip_prefix("face:") {
            let i = voice::FEELINGS.iter().position(|w| *w == feeling)?;
            return Some((Source::Made(Made::Face(i as u8, s.voice(), s.roll(voice::VARIANTS))), State::volume(s.cfg.face_volume), 1.0));
        }
        match key {
            "Wheel" => Some((s.tick_source(false), ui, tick_pitch(0.5))),
            "Scroll" => Some((s.tick_source(true), ui * 0.55, tick_pitch(0.5))), // as a list's tick: the wheel's, quieter
            _ => Cue::from_name(key).map(|c| (s.source(c), ui, 1.0)),
        }
    });
    if let Some((source, gain, pitch)) = go {
        start(source, gain, pitch * with(|s| s.pitch(key)), Kind::Preview);
    }
}

/// For `examples/probe.rs` and the tests: every sound there is, played through the mixer into memory (no device).
#[doc(hidden)]
pub mod probe {
    use super::*;

    pub struct Rendered {
        pub name: String,
        /// "recorded" (and its file's rate) or "made".
        pub from: String,
        pub secs: f32,
        pub peak: f32,
        pub finite: bool,
    }

    pub use crate::engine::{set_keep, status};

    fn through_the_mixer(src: Src, gain: f32, pitch: f32, rate: u32) -> (f32, f32, bool) {
        let mut mixer = Mixer::default();
        mixer.admit(Play { src, gain, pitch, kind: Kind::Alarm, at: Instant::now() });
        let (mut block, mut frames, mut peak, mut finite) = (vec![0.0f32; 512], 0usize, 0.0f32, true);
        while !mixer.is_empty() {
            mixer.mix(&mut block, 1, rate);
            if !mixer.is_empty() {
                frames += block.len();
            } else {
                frames += block.iter().rposition(|v| *v != 0.0).map_or(0, |i| i + 1);
            }
            finite &= block.iter().all(|v| v.is_finite());
            peak = block.iter().fold(peak, |m, v| m.max(v.abs()));
        }
        (frames as f32 / rate as f32, peak, finite)
    }

    /// Every sound as it would be heard on a device at `rate`, volumes at 100 %.
    pub fn render_all(rate: u32) -> Vec<Rendered> {
        let mut all = Vec::new();
        let mut add = |name: String, source: Source, gain: f32, pitch: f32| {
            let (src, from) = match source {
                Source::Wav(bytes) => match wav::parse(bytes) {
                    Some(p) => (Src::Pcm(p), format!("recorded {} Hz", p.rate)),
                    None => (Src::Buf(Vec::new().into()), "an unreadable file".to_string()),
                },
                Source::Made(m) => (Src::Buf(make(m).into()), "made".to_string()),
            };
            let (secs, peak, finite) = through_the_mixer(src, gain, pitch, rate);
            all.push(Rendered { name, from, secs, peak, finite });
        };
        for c in Cue::ALL {
            add(format!("soft/{}", c.name()), Source::Wav(recorded(c)), OUT, 1.0);
        }
        for c in Cue::ALL {
            add(format!("warm/{}", c.name()), Source::Made(Made::Warm(c)), OUT, 1.0);
        }
        for c in Cue::ALL.into_iter().filter(|c| synth::synth(*c).is_some()) {
            add(format!("synth/{}", c.name()), Source::Made(Made::Synth(c)), OUT, 1.0);
        }
        for i in 0..=8 {
            add(format!("tick/Wheel {i}"), Source::Wav(TICK), OUT, tick_pitch(i as f64 / 8.0));
        }
        add("tick/Scroll 4".into(), Source::Wav(TICK), OUT * 0.55, tick_pitch(0.5));
        for (k, variants) in [(Key::Letter, 3), (Key::Space, 1), (Key::Back, 1), (Key::Enter, 1), (Key::CapsOn, 1), (Key::CapsOff, 1)] {
            for v in 0..variants {
                add(format!("key/{k:?} {v}"), Source::Made(Made::Key(k, v)), OUT, 1.0);
            }
        }
        for c in Cue::ALL {
            add(format!("ripple/{}", c.name()), Source::Made(Made::Ripple(c)), OUT, 1.);
        }
        for scroll in [true, false] {
            add(format!("ripple/scroll={scroll}"), Source::Made(Made::Tick(scroll)), OUT, 1.);
        }
        for (voice, style) in [("warm", Voice::Warm), ("robot", Voice::Robot), ("pip", Voice::Pip), ("velvet", Voice::Velvet)] {
            for (i, w) in voice::FEELINGS.iter().enumerate() {
                for v in 0..voice::VARIANTS {
                    add(format!("face-{voice}/{w} {v}"), Source::Made(Made::Face(i as u8, style, v)), OUT, 1.0);
                }
            }
        }
        for n in ALERT_NAMES.iter().filter(|n| n.key != "none") {
            add(format!("alert/{}", n.key), Source::Wav(alert_wav(n.key).unwrap_or_default()), 1.0, 1.0);
        }
        all
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(cfg: SoundConfig) -> State {
        State { cfg, hushed: false, last_cue: [None; Cue::ALL.len()], recent: VecDeque::new(), held_back_logged: Some(Instant::now()), last_scroll: None, last_key: None, key_variant: 0, last_feeling: None, dice: synth::Rng(9) }
    }

    #[test]
    fn muted_face_does_not_block_ui_preparation() {
        let mut s = state(SoundConfig { face_sounds: false, typing_sounds: false, ..Default::default() });
        assert!(s.interactive());
        s.hushed = true;
        assert!(!s.interactive());
        s.hushed = false;
        s.cfg.ui_volume = 0;
        assert!(!s.interactive());
    }

    #[test]
    fn mixer_preserves_every_percentage_point() {
        let mut s = state(SoundConfig::default());
        for percent in 1..=200 {
            let delta = State::volume(percent) - State::volume(percent - 1);
            assert!((delta - OUT / 100.).abs() < 0.000001);
            s.cfg.alert_volume = percent;
            assert_eq!(s.alert_mix().0, percent.min(100) as f32 / 100.);
        }
        assert_eq!(State::volume(201), State::volume(200));
    }

    #[test]
    fn alert_volume_is_independent_and_preserves_pitch() {
        let mut s = state(SoundConfig::default());
        assert_eq!(s.alert_mix(), (1., 1.));
        s.cfg.ui_volume = 0;
        s.cfg.sound_pitch.insert("Alert".into(), 12);
        for (v, gain) in [(0, 0.), (25, 0.25), (100, 1.), (200, 1.)] {
            s.cfg.alert_volume = v;
            assert_eq!(s.alert_mix(), (gain, 2.));
        }
    }

    #[test]
    fn face_cues_obey_voice_gain_quiet_and_individual_mutes() {
        let mut s = state(SoundConfig::default());
        assert!(s.allow_face("hello"));
        s.cfg.sounds_off.push("face:hello".into());
        assert!(!s.allow_face("hello") && s.allow_face("poke"));
        s.hushed = true;
        assert!(!s.allow_face("poke"));
        s.hushed = false;
        s.cfg.face_volume = 0;
        assert!(!s.allow_face("poke"));
        s.cfg.face_volume = 100;
        s.cfg.face_sounds = false;
        assert!(!s.allow_face("poke"));
    }

    #[test]
    fn tuning_is_relative_bounded_and_independent() {
        let mut s = state(Default::default());
        s.cfg.sound_pitch.insert("Tap".into(), -12);
        s.cfg.sound_pitch.insert("face:happy".into(), 120);
        assert_eq!(s.pitch("Tap"), 0.5);
        assert_eq!(s.pitch("face:happy"), 2.);
        assert_eq!(s.pitch("Pick"), 1.);
    }

    #[test]
    fn the_lists_match_the_sounds() {
        // every listed interface sound is a cue or one of the two ticks; every cue but Scan is listed
        for n in names() {
            assert!(Cue::from_name(n.key).is_some() || n.key == "Wheel" || n.key == "Scroll", "{}", n.key);
        }
        assert!(Cue::ALL.into_iter().all(|c| c == Cue::Scan || names().iter().any(|n| n.key == c.name())));
        for (n, w) in face_names().iter().zip(voice::FEELINGS) {
            assert_eq!(n.key.strip_prefix("face:"), Some(w));
        }
        assert_eq!(face_names().len(), voice::FEELINGS.len());
        assert!(alert_names().iter().all(|n| (n.key == "none") == alert_wav(n.key).is_none()));
        assert_eq!(kits().len() + voices().len(), 10);
    }

    #[test]
    fn every_embedded_file_reads() {
        for bytes in Cue::ALL.into_iter().map(recorded).chain([TICK]).chain(ALERT_NAMES.iter().filter_map(|n| alert_wav(n.key))) {
            let p = wav::parse(bytes).expect("a 16-bit PCM WAV");
            assert!(p.channels == 1 && p.frames() > 500 && p.frames() < 3 * p.rate as usize);
        }
    }

    #[test]
    fn the_set_follows_the_kit_and_the_theme() {
        let is = |kit: &str, theme: &str, c: Cue| match state(SoundConfig { kit: kit.into(), theme: theme.into(), ..Default::default() }).source(c) {
            Source::Wav(_) => "soft",
            Source::Made(Made::Warm(_)) => "warm",
            Source::Made(_) => "synth",
        };
        assert_eq!((is("theme", "", Cue::Tap), is("theme", "g6", Cue::Tap), is("theme", "g6", Cue::Eat)), ("soft", "synth", "soft"));
        assert_eq!((is("soft", "g6", Cue::Tap), is("warm", "g6", Cue::Tap), is("warm", "", Cue::Timer)), ("soft", "warm", "warm"));
        assert_eq!((is("synth", "", Cue::Done), is("synth", "", Cue::Timer), is("what", "", Cue::Tap)), ("synth", "soft", "soft"));
        let robot = |voice: &str, theme: &str| state(SoundConfig { face_voice: voice.into(), theme: theme.into(), ..Default::default() }).voice() == Voice::Robot;
        assert_eq!((robot("look", "neon"), robot("look", "g6"), robot("warm", "neon"), robot("robot", "")), (true, false, false, true));
    }

    #[test]
    fn sound_cache_keeps_recent_cues_within_budget() {
        let mut cache = SoundCache::default();
        let buf: Arc<[f32]> = vec![0.; CACHE_SAMPLES / 2].into();
        let keys = [Cue::Tap, Cue::Page, Cue::Tab].map(Made::Ripple);
        cache.insert(keys[0], buf.clone());
        cache.insert(keys[1], buf.clone());
        assert!(cache.get(keys[0]).is_some());
        cache.insert(keys[2], buf);
        assert!(cache.get(keys[1]).is_none());
        assert!(cache.get(keys[0]).is_some());
        assert!(cache.get(keys[2]).is_some());
    }

    #[test]
    fn motion_level_only_scales_navigation_and_ticks() {
        let mut s = state(SoundConfig { kit: "ripple".into(), motion_volume: 25, ..Default::default() });
        for key in ["Scroll", "Wheel", "Tab", "Page"] {
            assert_eq!(s.ui_gain(key), s.ui_gain("Tap") * 0.25);
        }
        assert!(matches!(s.tick_source(true), Source::Made(Made::Tick(true))));
        assert!(matches!(s.source(Cue::Eat), Source::Made(Made::Ripple(Cue::Eat))));
        s.cfg.motion_volume = 0;
        assert_eq!(s.ui_gain("Page"), 0.);
        assert_eq!(s.ui_gain("Clear"), OUT);
        s.cfg.ui_volume = 0;
        assert_eq!(s.ui_gain("Tap"), 0.);
    }

    #[test]
    fn six_a_second_and_no_more() {
        let mut s = state(SoundConfig::default());
        let t = Instant::now();
        assert!((0..6).all(|i| s.allow(t + Duration::from_millis(i * 10))));
        assert!(!s.allow(t + Duration::from_millis(900)));
        assert!(s.allow(t + Duration::from_millis(1005)));
        assert!((0..100).map(|_| s.roll(3)).all(|v| v < 3));
        assert_eq!((State::volume(0), State::volume(100), State::volume(900)), (0.0, OUT, 2.0 * OUT));
        assert_eq!((tick_pitch(-3.0), tick_pitch(0.0)), (0.9, 0.9));
        assert!((tick_pitch(7.0) - 1.8).abs() < 1e-6);
    }

    #[test]
    fn everything_renders_finite_and_in_range() {
        for rate in [44_100] {
            // (not the made sounds' own 48 kHz: every one of them goes through the resampler here)
            let all = probe::render_all(rate);
            assert_eq!(all.len(), 3 * Cue::ALL.len() + 2 + 10 + 10 + 8 + 4 * voice::FEELINGS.len() * voice::VARIANTS as usize + 7);
            for r in all {
                assert!(r.finite && r.peak > 0.005 && r.peak <= 1.0 && r.secs > 0.004 && r.secs < 3.0, "{} at {rate}: {:.3} s, peak {:.3}", r.name, r.secs, r.peak);
            }
        }
    }
}
