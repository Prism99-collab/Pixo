//! Volume, mute, microphone, devices and every app's own volume, through Windows Core Audio.
//!
//! [`Audio`] is a handle to the audio thread. Reads come from a [`Snapshot`] kept up to date by Windows'
//! own notifications; writes are queued to the audio thread (a write is a call into Windows' audio, and
//! down to a Bluetooth headset's own volume: 5-50 ms) and shown in the snapshot at once.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use pixo_core::Wake;
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;

use crate::com::{file_name, lock, Free};
use crate::worker::{self, Msg};

/// A speaker, headset or microphone.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    /// Windows' id for it: what [`Audio::set_default_device`] takes.
    pub id: String,
    pub name: String,
    pub is_headphones: bool,
    pub is_default: bool,
}

/// One app in the mixer: all of its sound sessions on the current output, as one volume.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    /// What the mixer calls take: the exe path, `"system"` for Windows' own sounds, or `"pid:N"` for an app
    /// Windows won't name.
    pub key: String,
    /// The exe (its icon lives there); None for system sounds and apps we may not ask about.
    pub path: Option<String>,
    /// Ready to show: "Spotify", "Google Chrome", "System Sounds".
    pub name: String,
    /// An icon the app chose for its sound, as Windows gives it (`file,-id`, often with `@` and `%vars%`);
    /// usually empty: then use the exe's.
    pub icon: String,
    /// The process making the sound (the first one, when several do).
    pub pid: u32,
    /// Windows' session id: it holds the exe's device path, for matching when `path` is unknown.
    pub ident: String,
    pub is_system: bool,
    /// The loudest of its sessions, 0-1.
    pub volume: f32,
    /// All of its sessions are muted.
    pub muted: bool,
    /// One of its sessions is running a stream right now (even a silent one).
    pub active: bool,
}

/// Everything the UI shows about sound, as of the last change. Cheap to take; never waits on Windows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    /// False until the audio thread has attached to the devices once (a moment after start).
    pub ready: bool,

    /// There is a default speaker or headset.
    pub has_output: bool,
    pub volume: f32,
    pub muted: bool,
    pub output_id: String,
    pub output_name: String,
    pub output_is_headphones: bool,

    /// There is a default microphone.
    pub has_mic: bool,
    /// Windows' own input level, 0-1.
    pub mic_volume: f32,
    pub mic_muted: bool,
    pub mic_id: String,
    pub mic_name: String,

    pub outputs: Vec<Device>,
    pub inputs: Vec<Device>,

    /// The mixer: every app with a sound session on the default output, in the order they appeared.
    pub apps: Vec<App>,
    /// Exe paths of the apps recording from any microphone right now.
    pub recording: Vec<String>,
    /// Exe paths of the apps with a running sound stream on any speaker or headset (even a silent one;
    /// an app in a call always has one). The default output's alone: `apps` with `active`.
    pub playing: Vec<String>,

    /// Goes up when something other than Pixo changed the volume or mute (the volume keys, another app):
    /// the moment for the volume pop-up.
    pub volume_rev: u32,
    /// Goes up when the default output became another device.
    pub output_rev: u32,
    /// Goes up when the microphone was muted or unmuted from outside, or the default microphone changed.
    pub mic_rev: u32,
}

/// Values waiting to be written to Windows. Only the newest of each is kept: a dragged slider sends many.
#[derive(Default)]
pub(crate) struct Wanted {
    pub volume: Option<f32>,
    pub mute: Option<bool>,
    pub mic_volume: Option<f32>,
    pub mic_mute: Option<bool>,
    pub apps: Vec<(String, Option<f32>, Option<bool>)>,
}

/// What the UI thread and the audio thread share.
pub(crate) struct State {
    pub snap: Mutex<Arc<Snapshot>>,
    pub wanted: Mutex<Wanted>, // (taken before `snap` when both are held)
    pub out_meter: Mutex<Option<(Free<IAudioMeterInformation>, u32)>>,
    pub mic_meter: Mutex<Option<Free<IAudioMeterInformation>>>,
    pub app_meters: Mutex<Vec<(String, Free<IAudioMeterInformation>)>>,
    /// A meter said Windows' audio is gone, and the audio thread has been asked to attach again.
    pub sick: AtomicBool,
    pub wake: Wake,
}

impl State {
    pub fn edit(&self, f: impl FnOnce(&mut Snapshot)) {
        f(Arc::make_mut(&mut lock(&self.snap)));
    }
}

/// A slider's value shown on an app before (and while) Windows is told.
pub(crate) fn overlay(app: &mut App, volume: Option<f32>, mute: Option<bool>) {
    if let Some(v) = volume {
        app.volume = v;
        if v > 0.0 {
            app.muted = false; // dragging up unmutes, like Windows' own mixer
        }
    }
    if let Some(m) = mute {
        app.muted = m;
    }
}

/// Sound on this PC. Make one, keep it for the life of the app.
pub struct Audio {
    st: Arc<State>,
    tx: Sender<Msg>,
    thread: Option<JoinHandle<()>>,
}

impl Audio {
    /// Instant. Starts the audio thread, which attaches to the devices in the background and calls `wake`
    /// when the first snapshot is ready, and after every change from then on.
    pub fn new(wake: Wake) -> Audio {
        let st = Arc::new(State {
            snap: Mutex::default(),
            wanted: Mutex::default(),
            out_meter: Mutex::new(None),
            mic_meter: Mutex::new(None),
            app_meters: Mutex::default(),
            sick: AtomicBool::new(false),
            wake,
        });
        let (tx, rx) = channel();
        let thread = worker::spawn(st.clone(), tx.clone(), rx);
        Audio { st, tx, thread }
    }

    fn send(&self, m: Msg) {
        let _ = self.tx.send(m);
    }

    /// Instant. Lets go of every device and attaches again: call it after sleep or unlock, when Windows'
    /// audio may have restarted underneath. The snapshot keeps its values until the new ones are in.
    pub fn reinit(&self) {
        self.send(Msg::Reinit);
    }

    /// Instant. The state as of the last change.
    pub fn snapshot(&self) -> Arc<Snapshot> {
        lock(&self.st.snap).clone()
    }

    // levels ---------------------------------------------------------------------------------------

    /// How loud the speakers are right now (left, right peak, 0-1), what Windows' own volume meter shows.
    /// None without an output, or while its meter can't be read (an app holds the device exclusively).
    /// Instant in practice: one direct read of the audio engine's meter, no allocation. Call it only
    /// while something on screen draws it.
    pub fn peaks(&self) -> Option<(f32, f32)> {
        let g = lock(&self.st.out_meter);
        let (meter, channels) = g.as_ref()?;
        let read = unsafe {
            if (2..=8).contains(channels) {
                let mut v = [0f32; 8];
                meter.0.GetChannelsPeakValues(&mut v[..*channels as usize]).map(|_| (v[0], v[1]))
            } else {
                meter.0.GetPeakValue().map(|p| (p, p))
            }
        };
        if let Err(e) = &read {
            // Windows' audio went away underneath (its service restarted, the device was pulled) and nothing
            // will tell us: attach again, once
            const GONE: [u32; 5] = [0x800706BA, 0x800706BE, 0x80010108, 0x88890004, 0x88890010];
            if GONE.contains(&(e.code().0 as u32)) && !self.st.sick.swap(true, Ordering::Relaxed) {
                self.send(Msg::Heal);
            }
        }
        read.ok()
    }

    /// How loud the microphone hears you right now (0-1); 0 while it's muted, None without a microphone.
    /// Windows only measures a microphone some app is recording from (a call, the mic check): otherwise 0.
    /// Instant in practice, like [`Audio::peaks`].
    pub fn mic_peak(&self) -> Option<f32> {
        let g = lock(&self.st.mic_meter);
        let meter = g.as_ref()?;
        if lock(&self.st.snap).mic_muted {
            return Some(0.0);
        }
        Some(unsafe { meter.0.GetPeakValue() }.unwrap_or(0.0))
    }

    /// How loud one app sounds right now on the default output (0-1, its loudest session); 0 when silent
    /// or absent. `key` is an [`App::key`] (an exe path works: it is the key). A browser tells Windows
    /// about one tab's media only, which may be paused while another plays: this is what's really heard.
    /// Instant in practice, like [`Audio::peaks`].
    pub fn app_peak(&self, key: &str) -> f32 {
        let g = lock(&self.st.app_meters);
        g.iter().filter(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, m)| unsafe { m.0.GetPeakValue() }.unwrap_or(0.0)).fold(0.0, f32::max)
    }

    // the speakers ---------------------------------------------------------------------------------

    fn write(&self, set: impl FnOnce(&mut Wanted), show: impl FnOnce(&mut Snapshot)) {
        {
            let mut w = lock(&self.st.wanted);
            set(&mut w);
            self.st.edit(show); // (under the same lock as the wish: the audio thread never shows an older value over it)
        }
        self.send(Msg::Writes);
    }

    /// Instant. Sets the output volume (0-1); raising it from zero while muted unmutes. Call it as often
    /// as a slider moves: only the newest value still waiting is written.
    pub fn set_volume(&self, v: f32) {
        let snap = self.snapshot();
        if !snap.has_output || !v.is_finite() {
            return;
        }
        let v = v.clamp(0.0, 1.0);
        let unmute = snap.muted && v > 0.0;
        self.write(
            |w| {
                w.volume = Some(v);
                if unmute {
                    w.mute = Some(false);
                }
            },
            |s| {
                s.volume = v;
                if unmute {
                    s.muted = false;
                }
            },
        );
    }

    /// Instant. Mutes or unmutes the output.
    pub fn set_muted(&self, muted: bool) {
        if self.snapshot().has_output {
            self.write(|w| w.mute = Some(muted), |s| s.muted = muted);
        }
    }

    /// Instant.
    pub fn toggle_mute(&self) {
        self.set_muted(!self.snapshot().muted);
    }

    // the microphone -------------------------------------------------------------------------------

    /// Instant. Sets Windows' input level for the default microphone (0-1).
    pub fn set_mic_volume(&self, v: f32) {
        if self.snapshot().has_mic && v.is_finite() {
            let v = v.clamp(0.0, 1.0);
            self.write(|w| w.mic_volume = Some(v), |s| s.mic_volume = v);
        }
    }

    /// Instant. Mutes or unmutes the default microphone (for every app).
    pub fn set_mic_muted(&self, muted: bool) {
        if self.snapshot().has_mic {
            self.write(|w| w.mic_mute = Some(muted), |s| s.mic_muted = muted);
        }
    }

    /// Instant.
    pub fn toggle_mic(&self) {
        self.set_mic_muted(!self.snapshot().mic_muted);
    }

    /// May block (it waits for the audio thread: normally a few ms, 2 s at the very most): call it off the
    /// UI thread. Mutes or unmutes one app's own microphone streams, on every microphone, leaving the
    /// microphone itself on: the call hears nothing, yet the notch can still hear you (to tell you you're
    /// talking while muted). True if the app had a stream to mute. Streams the app opens later are muted
    /// too, until it is unmuted here; everything muted this way is unmuted when `Audio` is dropped
    /// (Windows remembers an app's mute, and nothing in Windows shows it).
    pub fn set_app_mic_muted(&self, path: &str, mute: bool) -> bool {
        let (reply, answer) = channel();
        self.send(Msg::AppMicMute(path.to_string(), mute, reply));
        answer.recv_timeout(Duration::from_secs(2)).unwrap_or(false)
    }

    // devices --------------------------------------------------------------------------------------

    /// Instant. Reads the device lists again (they follow Windows by themselves; this is "just in case").
    pub fn refresh_devices(&self) {
        self.send(Msg::Scan);
    }

    /// Instant. Makes a speaker, headset or microphone the Windows default (for every role: sounds, media
    /// and calls). The lists show the new choice at once; Windows confirms through the usual wake, and a
    /// refusal puts the tick back.
    pub fn set_default_device(&self, id: &str) {
        self.st.edit(|s| {
            for list in [&mut s.outputs, &mut s.inputs] {
                if list.iter().any(|d| d.id == id) {
                    list.iter_mut().for_each(|d| d.is_default = d.id == id);
                }
            }
        });
        self.send(Msg::SetDefault(id.to_string()));
    }

    // the mixer ------------------------------------------------------------------------------------

    fn write_app(&self, key: &str, volume: Option<f32>, mute: Option<bool>) {
        self.write(
            |w| match w.apps.iter_mut().find(|a| a.0.eq_ignore_ascii_case(key)) {
                Some(a) => {
                    a.1 = volume.or(a.1);
                    a.2 = mute.or(a.2);
                }
                None => w.apps.push((key.to_string(), volume, mute)),
            },
            |s| {
                if let Some(a) = s.apps.iter_mut().find(|a| a.key.eq_ignore_ascii_case(key)) {
                    overlay(a, volume, mute);
                }
            },
        );
    }

    /// Instant. Sets one app's volume on the default output (0-1); raising it while muted unmutes, like
    /// Windows' own mixer. Call it as often as a slider moves.
    pub fn set_app_volume(&self, key: &str, v: f32) {
        if v.is_finite() {
            self.write_app(key, Some(v.clamp(0.0, 1.0)), None);
        }
    }

    /// Instant. Mutes or unmutes one app on the default output.
    pub fn set_app_muted(&self, key: &str, muted: bool) {
        self.write_app(key, None, Some(muted));
    }

    /// Temporary call attenuation, independent of normal (unmuting) mixer writes.
    pub fn quiet_others(&self, call: Option<(&str, i32)>) {
        self.send(Msg::Quiet(call.map(|(key, percent)| (key.to_owned(), percent.clamp(0, 100) as u8))));
    }

    /// Instant. The mixer entry of the app behind a media session (the id Windows' media controls report:
    /// "Spotify.exe", "MSEdge", "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"...), or None when it has no
    /// sound session on the current output. Its `key` then drives [`Audio::set_app_volume`] and
    /// [`Audio::app_peak`].
    pub fn find_app(&self, media_app_id: &str) -> Option<App> {
        let keys = app_keys(media_app_id);
        let snap = self.snapshot();
        // (in order: a key further down the list is a wider guess)
        keys.iter().find_map(|k| snap.apps.iter().find(|a| !a.is_system && (contains(a.path.as_deref().unwrap_or(""), k) || contains(&a.ident, k)))).cloned()
    }
}

impl Drop for Audio {
    /// Waits for the audio thread to let go of Windows' callbacks (and unmute what it muted).
    fn drop(&mut self) {
        self.send(Msg::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn contains(hay: &str, needle: &str) -> bool {
    hay.to_lowercase().contains(&needle.to_lowercase())
}

/// What to look for in an audio session's id / exe path for a media app id, most certain first.
fn app_keys(app_id: &str) -> Vec<String> {
    let app_id = app_id.trim();
    if app_id.is_empty() {
        return vec![];
    }
    if let Some(bang) = app_id.find('!').filter(|i| *i > 0) {
        // Store app ("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"): its exe lives in a folder named after the package
        let family = &app_id[..bang];
        return vec![format!("{}_", family.split('_').next().unwrap_or(family))];
    }
    let name = file_name(app_id);
    let exe = |n: &str| if n.to_lowercase().ends_with(".exe") { format!("\\{n}") } else { format!("\\{n}.exe") };
    // browsers report a short name; Firefox reports a hash of its install folder
    if name.eq_ignore_ascii_case("MSEdge") {
        return vec!["\\msedge.exe".into()];
    }
    if name.len() == 16 && name.chars().all(|c| c.is_ascii_hexdigit()) {
        return vec!["\\firefox.exe".into()];
    }
    let mut keys = vec![exe(name)];
    // "com.squirrel.Discord.Discord": the app is the last word
    if !name.to_lowercase().ends_with(".exe") {
        if let Some(last) = name.rsplit('.').next().filter(|l| !l.is_empty() && *l != name) {
            keys.push(exe(last));
        }
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn media_ids_to_session_keys() {
        assert_eq!(app_keys("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"), ["SpotifyAB.SpotifyMusic_"]);
        assert_eq!(app_keys("Spotify.exe"), ["\\Spotify.exe"]);
        assert_eq!(app_keys("chrome"), ["\\chrome.exe"]);
        assert_eq!(app_keys("MSEdge"), ["\\msedge.exe"]);
        assert_eq!(app_keys("308046B0AF4A39CB"), ["\\firefox.exe"]);
        assert_eq!(app_keys("C:\\Apps\\vlc.exe"), ["\\vlc.exe"]);
        assert_eq!(app_keys("com.squirrel.Discord.Discord"), ["\\com.squirrel.Discord.Discord.exe", "\\Discord.exe"]);
        assert!(app_keys("  ").is_empty());
    }

    #[test]
    fn a_dragged_slider_unmutes() {
        let mut a = App { muted: true, ..Default::default() };
        overlay(&mut a, Some(0.0), None);
        assert!(a.muted);
        overlay(&mut a, Some(0.4), None);
        assert!(!a.muted && a.volume == 0.4);
        overlay(&mut a, None, Some(true));
        assert!(a.muted);
    }
}
