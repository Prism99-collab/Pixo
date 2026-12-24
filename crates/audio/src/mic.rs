//! The mic check between calls ("do I sound right?"), and telling a voice from the room.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use pixo_core::Wake;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Media::Audio::{
    eCapture, eCommunications, eMultimedia, eRender, IAudioCaptureClient, IAudioClient, IAudioRenderClient, IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT,
    AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
};
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

use crate::com::{lock, Com};

type Win<T> = windows::core::Result<T>;

/// Where a mic check is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    /// Opening the microphone.
    #[default]
    Starting,
    /// Live: you hear yourself as you speak.
    Live,
    /// Replay: listening; say something, then pause.
    Listen,
    /// Replay: playing back what it heard.
    Play,
    /// Over: [`MicCheck::verdict`] has what it heard.
    Done,
    /// The microphone (or the speakers) couldn't be opened.
    Error,
}

const PHASES: [Phase; 6] = [Phase::Starting, Phase::Live, Phase::Listen, Phase::Play, Phase::Done, Phase::Error];

/// What the test heard: whether you spoke, how loud (0-1), how much of it clipped (0-1).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Verdict {
    pub heard: bool,
    pub loudness: f32,
    pub clipping: f32,
}

struct Shared {
    stop: AtomicBool,
    phase: AtomicU8,
    /// The loudest peak since the UI last asked (f32 bits: for values ≥ 0 they order like the values).
    level: AtomicU32,
    verdict: Mutex<Option<Verdict>>,
    wake: Wake,
}

impl Shared {
    fn phase(&self, p: Phase) {
        self.phase.store(p as u8, Ordering::Relaxed);
        (self.wake)();
    }
    fn level(&self, p: f32) {
        self.level.fetch_max(p.to_bits(), Ordering::Relaxed);
    }
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

/// "Do I sound right?" before a call, two ways:
///  • Live: your microphone straight into your headset, as you speak (a few hundredths of a second
///    behind), until you stop it (or after 20 seconds);
///  • Replay: you speak, and as soon as you pause it plays back what it heard (at most five seconds):
///    how the others will hear you, and safe on speakers (no echo).
///
/// Either way it reports how loud you are as you go, and a verdict at the end. Nothing is saved or sent
/// anywhere; the audio lives in memory for those few seconds only. One short-lived thread per check.
pub struct MicCheck {
    sh: Arc<Shared>,
}

impl MicCheck {
    /// Instant. Starts a check on a thread of its own; `wake` is called at each change of phase (not for
    /// the level: read that while drawing). A muted microphone records silence: unmute it first.
    pub fn start(live: bool, wake: Wake) -> MicCheck {
        let sh = Arc::new(Shared { stop: AtomicBool::new(false), phase: AtomicU8::new(0), level: AtomicU32::new(0), verdict: Mutex::new(None), wake });
        let s = sh.clone();
        let run = move || {
            let _com = Com::init();
            let mut stats = Stats::default();
            match if live { run_live(&s, &mut stats) } else { run_replay(&s, &mut stats) } {
                Ok(()) => {
                    *lock(&s.verdict) = Some(stats.result());
                    s.phase(Phase::Done);
                }
                Err(e) => {
                    pixo_core::log!("mic check: {e}");
                    s.phase(Phase::Error);
                }
            }
        };
        if let Err(e) = std::thread::Builder::new().name("pixo-mic-check".into()).spawn(run) {
            pixo_core::log!("mic check: no thread: {e}");
            sh.phase(Phase::Error);
        }
        MicCheck { sh }
    }

    /// Instant.
    pub fn phase(&self) -> Phase {
        PHASES[self.sh.phase.load(Ordering::Relaxed) as usize % PHASES.len()]
    }

    /// Instant. The loudest it heard (or played back) since the last call, 0-1: ask once per frame.
    pub fn level(&self) -> f32 {
        f32::from_bits(self.sh.level.swap(0, Ordering::Relaxed))
    }

    /// Instant. What it heard, once the phase is [`Phase::Done`].
    pub fn verdict(&self) -> Option<Verdict> {
        *lock(&self.sh.verdict)
    }

    /// Instant. Ends the check early; the verdict (of what was heard so far) follows within a moment.
    pub fn stop(&self) {
        self.sh.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for MicCheck {
    fn drop(&mut self) {
        self.stop();
    }
}

// the sound itself ---------------------------------------------------------------------------------

/// The shape of the microphone's samples.
#[derive(Clone, Copy)]
struct Format {
    rate: u32,
    block: usize,
    bits: u16,
    float: bool,
}

impl Format {
    fn frames(&self, ms: u32) -> u32 {
        self.rate * ms / 1000
    }
}

/// The microphone's format, as Windows allocated it.
struct Wave(*mut WAVEFORMATEX);
impl Drop for Wave {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.0 as _)) }
    }
}

struct Event(HANDLE);
impl Drop for Event {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// The microphone people on a call hear (the default for communications), open and delivering.
struct Capture {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    event: Event,
    wave: Wave,
    format: Format,
}

impl Capture {
    fn open(en: &IMMDeviceEnumerator) -> Win<Capture> {
        unsafe {
            let mic = en.GetDefaultAudioEndpoint(eCapture, eCommunications)?;
            let client: IAudioClient = mic.Activate(CLSCTX_ALL, None)?;
            let wave = Wave(client.GetMixFormat()?);
            let w = *wave.0;
            let mut float = w.wFormatTag == 3; // WAVE_FORMAT_IEEE_FLOAT
            if w.wFormatTag == 0xFFFE && w.cbSize >= 22 {
                let sub = (*(wave.0 as *const WAVEFORMATEXTENSIBLE)).SubFormat;
                float = sub.data1 == 3; // KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
            }
            let format = Format { rate: w.nSamplesPerSec, block: (w.nBlockAlign as usize).max(1), bits: w.wBitsPerSample, float };
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, 1_000_000, 0, wave.0, None)?;
            let event = Event(CreateEventW(None, false, false, PCWSTR::null())?);
            client.SetEventHandle(event.0)?;
            Ok(Capture { capture: client.GetService()?, client, event, wave, format })
        }
    }

    /// Waits (briefly) for sound, then hands every packet that arrived to `each`: its bytes, its frames.
    fn read(&self, mut each: impl FnMut(&[u8], u32) -> Win<()>) -> Win<()> {
        unsafe {
            WaitForSingleObject(self.event.0, 200);
            while self.capture.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
                self.capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                let len = frames as usize * self.format.block;
                // WASAPI may supply no backing buffer for a silent packet.
                let done = if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    each(&vec![0; len], frames)
                } else {
                    each(std::slice::from_raw_parts(data, len), frames)
                };
                self.capture.ReleaseBuffer(frames)?;
                done?;
            }
            Ok(())
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

/// The speakers or headset, taking the microphone's own format: Windows converts the channels and the
/// rate on the way.
struct Playback {
    client: IAudioClient,
    render: IAudioRenderClient,
    size: u32,
    block: usize,
    started: bool,
}

impl Playback {
    fn open(en: &IMMDeviceEnumerator, mic: &Capture) -> Win<Playback> {
        unsafe {
            let speaker = en.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
            let client: IAudioClient = speaker.Activate(CLSCTX_ALL, None)?;
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, 2_000_000, 0, mic.wave.0, None)?;
            Ok(Playback { render: client.GetService()?, size: client.GetBufferSize()?, client, block: mic.format.block, started: false })
        }
    }

    /// Frames waiting to be heard.
    fn queued(&self) -> Win<u32> {
        unsafe { self.client.GetCurrentPadding() }
    }

    /// Queues sound (`None`: that much silence); what doesn't fit is dropped. The frames taken.
    fn write(&mut self, bytes: Option<&[u8]>, frames: u32) -> Win<u32> {
        unsafe {
            let frames = frames.min(self.size.saturating_sub(self.queued()?));
            if frames > 0 {
                let to = self.render.GetBuffer(frames)?;
                match bytes {
                    Some(b) => {
                        std::ptr::copy_nonoverlapping(b.as_ptr(), to, frames as usize * self.block);
                        self.render.ReleaseBuffer(frames, 0)?;
                    }
                    None => self.render.ReleaseBuffer(frames, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)?,
                }
            }
            if !self.started {
                self.client.Start()?;
                self.started = true;
            }
            Ok(frames)
        }
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

mod dictation;
pub use dictation::{dictate, dictate_metered};

fn enumerator() -> Win<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

/// Mic → headset, with as little delay as Windows allows.
fn run_live(sh: &Shared, stats: &mut Stats) -> Win<()> {
    let en = enumerator()?;
    let mic = Capture::open(&en)?;
    let mut out = Playback::open(&en, &mic)?;
    let f = mic.format;
    unsafe { mic.client.Start()? };
    sh.phase(Phase::Live);
    let until = Instant::now() + Duration::from_secs(20);
    while !sh.stopped() && Instant::now() < until {
        mic.read(|bytes, frames| {
            let p = peak(bytes, &f);
            stats.add(p);
            sh.level(p);
            let queued = out.queued()?;
            if queued == 0 {
                out.write(None, f.frames(20))?; // a cushion, so a late packet isn't a click
            } else if queued > f.frames(80) {
                return Ok(()); // anything older than ~80 ms is dropped, so the delay can never build up
            }
            out.write(Some(bytes), frames).map(|_| ())
        })?;
    }
    Ok(())
}

/// Speak; the moment you pause (or after five seconds), you hear it back.
fn run_replay(sh: &Shared, stats: &mut Stats) -> Win<()> {
    let en = enumerator()?;
    let mic = Capture::open(&en)?;
    let f = mic.format;
    let mut recorded: Vec<u8> = Vec::new();
    let started = Instant::now();
    let (mut spoke, mut quiet_since): (Option<(Instant, usize)>, Option<Instant>) = (None, None);
    unsafe { mic.client.Start()? };
    sh.phase(Phase::Listen);
    loop {
        if sh.stopped() {
            return Ok(());
        }
        mic.read(|bytes, _| {
            let p = peak(bytes, &f);
            stats.add(p);
            sh.level(p);
            let now = Instant::now();
            if p > 0.03 {
                spoke.get_or_insert((now, recorded.len()));
                quiet_since = None;
            } else if spoke.is_some() {
                quiet_since.get_or_insert(now);
            }
            recorded.extend_from_slice(bytes);
            Ok(())
        })?;
        // you've said something and paused for a beat: play it now; or it's been five seconds
        let paused = matches!((spoke, quiet_since), (Some((s, _)), Some(q)) if q.elapsed() > Duration::from_millis(550) && s.elapsed() > Duration::from_millis(500));
        if paused || started.elapsed() >= Duration::from_secs(5) {
            break;
        }
    }
    unsafe { mic.client.Stop()? };
    let Some((_, spoke_at)) = spoke else { return Ok(()) };

    // play it back from just before you started speaking, with its loudness as it goes
    let lead = f.frames(150) as usize * f.block;
    let mut at = spoke_at.saturating_sub(lead) / f.block * f.block;
    let mut out = Playback::open(&en, &mic)?;
    sh.phase(Phase::Play);
    let step = (f.frames(40) as usize * f.block).max(f.block);
    recorded.truncate(recorded.len() / f.block * f.block);
    loop {
        if sh.stopped() {
            return Ok(());
        }
        if at < recorded.len() {
            let rest = &recorded[at..];
            at += out.write(Some(rest), (rest.len() / f.block) as u32)? as usize * f.block;
        }
        let queued = out.queued()? as usize * f.block;
        if at >= recorded.len() && queued == 0 {
            return Ok(());
        }
        let heard = at.saturating_sub(queued).min(recorded.len());
        sh.level(peak(&recorded[heard..(heard + step).min(recorded.len())], &f));
        std::thread::sleep(Duration::from_millis(40));
    }
}

#[derive(Default)]
struct Stats {
    all: u32,
    spoke: u32,
    clipped: u32,
    sum: f64,
}

impl Stats {
    fn add(&mut self, p: f32) {
        self.all += 1;
        if p > 0.03 {
            self.spoke += 1;
            self.sum += (p as f64).sqrt();
        }
        if p >= 0.985 {
            self.clipped += 1;
        }
    }
    fn result(&self) -> Verdict {
        let n = self.spoke.max(1) as f64;
        Verdict { heard: self.spoke >= 3, loudness: (self.sum / n) as f32, clipping: (self.clipped as f64 / n) as f32 }
    }
}

/// The loudest sample in a stretch of audio, 0-1 (32-bit float, or 16/24/32-bit whole samples).
fn peak(buf: &[u8], f: &Format) -> f32 {
    let max = match (f.float, f.bits) {
        (true, 32) => buf.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]).abs()).fold(0.0, f32::max),
        (false, 16) => buf.chunks_exact(2).map(|c| (i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).abs()).fold(0.0, f32::max),
        (false, 24) => buf.chunks_exact(3).map(|c| (i32::from_le_bytes([0, c[0], c[1], c[2]]) as f32 / 2147483648.0).abs()).fold(0.0, f32::max),
        (false, 32) => buf.chunks_exact(4).map(|c| (i32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f32 / 2147483648.0).abs()).fold(0.0, f32::max),
        _ => 0.0,
    };
    max.clamp(0.0, 1.0)
}

// a voice or the room ------------------------------------------------------------------------------

/// Above the floor by this much (dB) to count as voice; below the second to let go of it.
const OPEN: f64 = 9.0;
const CLOSE: f64 = 5.0;
const HOLD_SECONDS: f64 = 0.22;

/// Tells a voice from the room. Works in decibels against a noise floor it keeps learning (it drops at
/// once to the quietest sound, and creeps up slowly, so a fan, a hum or a PC's fans sink into it after a
/// few seconds while speech, which always has pauses, never does). A voice opens the gate when it stands
/// clearly above that floor, and keeps it open through the short gaps between words. The level is scaled
/// between the floor and how loud you've been lately, so a quiet mic and a loud one both fill the bars
/// without pinning them at the top. Plain arithmetic: instant, any thread.
#[derive(Clone, Debug)]
pub struct VoiceGate {
    floor: f64,
    top: f64,
    hold: f64,
    primed: bool,
    /// How loud you are, 0-1, between the room's noise and your recent loudest.
    pub level: f64,
    /// Whether that's a voice (true) or just the room (false).
    pub voiced: bool,
    /// The raw sound above the floor, voice or not, 0-1 (for faint noise bars).
    pub noise: f64,
}

impl Default for VoiceGate {
    fn default() -> Self {
        VoiceGate { floor: -60.0, top: -30.0, hold: 0.0, primed: false, level: 0.0, voiced: false, noise: 0.0 }
    }
}

impl VoiceGate {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// `peak`: the mic's peak, 0-1, for the last `dt` seconds.
    pub fn feed(&mut self, peak: f64, dt: f64) {
        let dt = if dt.is_finite() { dt.clamp(0.001, 0.5) } else { 0.001 };
        let db = 20.0 * if peak.is_finite() { peak.max(1e-5) } else { 1e-5 }.log10(); // -100…0
        if !self.primed {
            self.floor = db.min(-45.0);
            self.top = self.floor + 30.0;
            self.primed = true;
        }

        // the floor: down fast to anything quieter, up slowly (about 2 dB a second) while it's louder
        if db < self.floor {
            self.floor += (db - self.floor) * (1.0 - (-dt / 0.25).exp());
        } else if !self.voiced {
            self.floor += (db - self.floor).min(2.0 * dt);
        } else {
            self.floor += (db - self.floor).min(0.4 * dt); // speaking: barely moves
        }
        self.floor = self.floor.clamp(-80.0, -22.0);

        let above = db - self.floor;
        let loud_enough = db > -58.0; // a whisper into a decent mic is around -45
        if loud_enough && above > OPEN {
            self.voiced = true;
            self.hold = HOLD_SECONDS;
        } else if self.voiced && (above < CLOSE || !loud_enough) {
            self.hold -= dt;
            if self.hold <= 0.0 {
                self.voiced = false;
            }
        } else if self.voiced {
            self.hold = HOLD_SECONDS;
        }

        // your recent loudest: jumps up with you, eases down (3 dB a second), never closer than 22 dB to the floor
        if self.voiced && db > self.top {
            self.top = db;
        } else {
            self.top -= 3.0 * dt;
        }
        self.top = self.top.max(self.floor + 22.0);

        let span = self.top - self.floor - 3.0;
        let x = ((db - self.floor - 3.0) / span).clamp(0.0, 1.0);
        self.noise = (above / 24.0).clamp(0.0, 1.0);
        self.level = if self.voiced { x.powf(0.75) } else { 0.0 };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_opens_for_a_voice_and_not_for_the_room() {
        let mut g = VoiceGate::new();
        for _ in 0..100 {
            g.feed(0.003, 0.05); // a fan: steady
        }
        assert!(!g.voiced && g.level == 0.0);
        g.feed(0.3, 0.05);
        assert!(g.voiced && g.level > 0.5);
        // held through the gap between two words, let go after it
        g.feed(0.003, 0.05);
        assert!(g.voiced);
        for _ in 0..6 {
            g.feed(0.003, 0.05);
        }
        assert!(!g.voiced && g.level == 0.0);
        g.feed(f64::NAN, f64::NAN); // (never a panic, never a NaN out)
        assert!(g.level.is_finite() && g.noise.is_finite());
    }

    #[test]
    fn peaks_of_each_sample_kind() {
        let f = |bits, float| Format { rate: 48000, block: 4, bits, float };
        let floats: Vec<u8> = [0.1f32, -0.5, 0.25].iter().flat_map(|v| v.to_le_bytes()).collect();
        assert_eq!(peak(&floats, &f(32, true)), 0.5);
        let ints: Vec<u8> = [100i16, -16384, 5].iter().flat_map(|v| v.to_le_bytes()).collect();
        assert_eq!(peak(&ints, &f(16, false)), 0.5);
        assert_eq!(peak(&[0, 0, 0xC0], &f(24, false)), 0.5);
        assert_eq!(peak(&[1, 2, 3], &f(8, false)), 0.0);
    }

    #[test]
    fn verdict_counts_what_was_spoken() {
        let mut s = Stats::default();
        for p in [0.0, 0.01, 0.25, 0.25, 1.0, 0.25] {
            s.add(p);
        }
        let v = s.result();
        assert!(v.heard && (v.clipping - 0.25).abs() < 1e-6 && (v.loudness - 0.625).abs() < 1e-6);
        assert_eq!(Stats::default().result(), Verdict::default());
    }
}
