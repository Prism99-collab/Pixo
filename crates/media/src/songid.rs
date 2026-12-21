//! "What's this song?": listens to what the PC is playing (or, when the PC is silent, to the room through the mic),
//! makes an audio fingerprint of it and asks Shazam's recognition service. No key, no account.
//! The fingerprint is Shazam's own format (spectrogram peaks in four frequency bands), ported from the open-source
//! shazam-for-real (ISC licence, Aleksey Martynov) and SongRec (Marin M.). It asks after 3 seconds, then again when
//! the service says to (it may want more), up to about 12 seconds of sound.

use crate::util::{base64, uuid};
use pixo_core::{http, store, Wake};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED};

/// One receiver per recognition result. Changing the song drops the old
/// receiver, so a late response cannot replace the current cover.
#[derive(Default)]
pub struct CoverRequest {
    url: String,
    pending: Option<mpsc::Receiver<Vec<u8>>>,
}

pub enum CoverUpdate {
    Unchanged,
    Clear,
    Ready(Vec<u8>),
}

impl CoverRequest {
    pub fn poll(&mut self, url: Option<&str>, wake: &Wake) -> CoverUpdate {
        let url = url.unwrap_or_default();
        if url != self.url {
            self.pending = None;
            self.url = url.to_owned();
            if !url.is_empty() {
                let (tx, rx) = mpsc::channel();
                let (url, wake) = (self.url.clone(), wake.clone());
                let worker = std::thread::Builder::new().name("pixo-song-cover".into()).spawn(move || {
                    let mut bytes = Vec::new();
                    let mut too_large = false;
                    let result = http::send_stream(&http::Request::get(&url).timeout(8000), &mut |chunk| {
                        if bytes.len() + chunk.len() > 8 * 1024 * 1024 {
                            too_large = true;
                            return false;
                        }
                        bytes.extend_from_slice(chunk);
                        true
                    });
                    if !too_large && result.is_ok_and(|r| r.ok()) && !bytes.is_empty() && tx.send(bytes).is_ok() {
                        wake();
                    }
                });
                if worker.is_ok() {
                    self.pending = Some(rx);
                }
            }
            return CoverUpdate::Clear;
        }
        let Some(rx) = &self.pending else { return CoverUpdate::Unchanged };
        match rx.try_recv() {
            Ok(bytes) => {
                self.pending = None;
                CoverUpdate::Ready(bytes)
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.pending = None;
                CoverUpdate::Clear
            }
            Err(mpsc::TryRecvError::Empty) => CoverUpdate::Unchanged,
        }
    }
}

#[test]
fn cover_is_consumed_once_and_late_results_cannot_return() {
    let wake: Wake = Arc::new(|| {});
    let (tx, rx) = mpsc::channel();
    let mut cover = CoverRequest { url: "first".into(), pending: Some(rx) };
    assert!(matches!(cover.poll(None, &wake), CoverUpdate::Clear));
    assert!(tx.send(vec![1, 2]).is_err());
    let (tx, rx) = mpsc::channel();
    cover = CoverRequest { url: "second".into(), pending: Some(rx) };
    tx.send(vec![3, 4]).unwrap();
    assert!(matches!(cover.poll(Some("second"), &wake), CoverUpdate::Ready(v) if v == [3, 4]));
    assert!(matches!(cover.poll(Some("second"), &wake), CoverUpdate::Unchanged));
    assert!(matches!(cover.poll(None, &wake), CoverUpdate::Clear));
}

/// Where the sound comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Source {
    #[default]
    Pc,
    Mic,
}

/// How the listening goes (about ten a second).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Progress {
    pub source: Source,
    pub seconds: f64,
    /// 0..1, how loud what it hears is (for the rings).
    pub level: f64,
}

/// A song that was recognised.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SongMatch {
    pub title: String,
    pub artist: String,
    /// The song's page.
    pub url: String,
    pub cover_url: Option<String>,
    pub album: Option<String>,
}

/// Listens and asks. `Ok(None)`: not found (or `cancel` was set). `Err`: no connection, no way to listen (the
/// message says which, ready to show). `allow_mic`: when the PC is silent, listen to the room instead.
/// BLOCKS for up to ~17 s (plus a slow answer): a worker thread's job. See [`Finder`] for the ready-made one.
pub fn identify(progress: &mut dyn FnMut(Progress), cancel: &AtomicBool, allow_mic: bool) -> Result<Option<SongMatch>, String> {
    let tag_id = uuid();
    let cancelled = || cancel.load(Ordering::Relaxed);
    // the PC first: if nothing comes out of the speakers for a moment, the room (the mic)
    let listen = match Listener::start(Source::Pc) {
        Ok(l) => {
            let started = Instant::now();
            loop {
                std::thread::sleep(Duration::from_millis(60));
                if cancelled() {
                    return Ok(None);
                }
                if l.peak() > 0.004 {
                    break l; // sound from the PC (it arrives within a few milliseconds when something plays)
                }
                if started.elapsed() >= Duration::from_millis(800) {
                    break if allow_mic { Listener::start(Source::Mic)? } else { l };
                }
            }
        }
        Err(_) if allow_mic => Listener::start(Source::Mic)?, // (no speakers at all: the room it is)
        Err(e) => return Err(e),
    };

    let (mut ask_at, limit) = (3.2, 13.0);
    let began = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(100));
        if cancelled() {
            return Ok(None);
        }
        if let Some(e) = listen.error() {
            return Err(e.to_string());
        }
        let secs = listen.seconds();
        progress(Progress { source: listen.kind, seconds: secs, level: listen.recent_level() });
        // the PC's sound only arrives while something plays: a long silence ends the wait
        let stuck = began.elapsed().as_secs_f64() > limit + 4.0;
        if secs < ask_at && !stuck {
            continue;
        }
        let pcm = level(listen.take_16k());
        if pcm.len() < SAMPLE_RATE {
            // barely anything heard yet
            if stuck {
                return Ok(None);
            }
            ask_at = secs + 1.0;
            continue;
        }
        let (found, retry_ms) = ask(&tag_id, pcm.len() * 1000 / SAMPLE_RATE, &signature(&pcm))?;
        if found.is_some() {
            return Ok(found);
        }
        if stuck || retry_ms <= 0 || secs >= limit || cancelled() {
            return Ok(None);
        }
        // (it kept listening meanwhile: the capture runs on its own thread)
        ask_at = limit.min((secs + 1.0).max(retry_ms as f64 / 1000.0));
    }
}

/// For the probe: listens to the PC alone for `ms` (never the mic, nothing sent anywhere) and says what it heard:
/// (seconds of sound, the loudest moment 0..1, the size of the fingerprint it would send).
#[doc(hidden)]
pub fn listen_check(ms: u64) -> Result<(f64, f32, usize), String> {
    let l = Listener::start(Source::Pc)?;
    std::thread::sleep(Duration::from_millis(ms));
    let pcm = level(l.take_16k());
    Ok((l.seconds(), l.peak(), if pcm.len() < SAMPLE_RATE { 0 } else { signature(&pcm).len() }))
}

/// For the probe: asks the service about a made-up chord (nothing of the user's), to see that it still takes the
/// fingerprint as this code writes it. The answer in a few words.
#[doc(hidden)]
pub fn ask_check() -> Result<String, String> {
    let pcm: Vec<f32> = (0..SAMPLE_RATE * 4)
        .map(|i| {
            let t = i as f64 / SAMPLE_RATE as f64;
            [(330.0, 0.7), (880.0, 0.9), (2000.0, 1.1), (4200.0, 1.3)].iter().map(|(f, pace)| (std::f64::consts::TAU * f * t).sin() * (0.55 + 0.45 * (std::f64::consts::TAU * pace * t).sin())).sum::<f64>() as f32 / 4.0
        })
        .collect();
    let sig = signature(&pcm);
    let (found, retry_ms) = ask(&uuid(), 4000, &sig)?;
    Ok(match found {
        Some(song) => format!("{} bytes sent; it says: {} by {}", sig.len(), song.title, song.artist),
        None => format!("{} bytes sent; no match, hear more in {retry_ms} ms", sig.len()),
    })
}

// ───────────────────────────── the ready-made finder ─────────────────────────────

/// Where a search for the song stands.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum FindState {
    #[default]
    Idle,
    Listening(Progress),
    Found(SongMatch),
    /// Nothing recognised; the source says what to suggest (closer to the sound, or let it play longer).
    NotFound(Source),
    /// A message ready to show ("No internet connection", "No microphone to listen with"…).
    Failed(String),
}

struct Find {
    state: FindState,
    run: u64,
    cancel: Arc<AtomicBool>,
}

/// One search at a time, on a thread of its own that lives only while it listens; `wake` after each change.
#[derive(Clone)]
pub struct Finder {
    wake: Wake,
    find: Arc<Mutex<Find>>,
}

impl Finder {
    /// Instant.
    pub fn new(wake: Wake) -> Finder {
        Finder { wake, find: Arc::new(Mutex::new(Find { state: FindState::Idle, run: 0, cancel: Arc::default() })) }
    }

    /// Starts listening (a search already running is dropped). Instant.
    pub fn start(&self, allow_mic: bool) {
        let (run, cancel) = {
            let mut f = self.find.lock().unwrap_or_else(|e| e.into_inner());
            f.cancel.store(true, Ordering::Relaxed);
            f.cancel = Arc::default();
            f.run += 1;
            f.state = FindState::Listening(Progress::default());
            (f.run, f.cancel.clone())
        };
        let me = self.clone();
        let spawned = std::thread::Builder::new().name("pixo-songid".into()).spawn(move || {
            let mut heard = Source::Pc;
            let result = identify(
                &mut |p| {
                    heard = p.source;
                    me.set(run, FindState::Listening(p));
                },
                &cancel,
                allow_mic,
            );
            me.set(
                run,
                match result {
                    Ok(Some(song)) => FindState::Found(song),
                    Ok(None) => FindState::NotFound(heard),
                    Err(e) => FindState::Failed(e),
                },
            );
        });
        if spawned.is_err() {
            self.set(run, FindState::Failed("Couldn't start listening".into()));
        }
    }

    /// Stops listening and goes back to idle. Instant.
    pub fn cancel(&self) {
        let mut f = self.find.lock().unwrap_or_else(|e| e.into_inner());
        f.cancel.store(true, Ordering::Relaxed);
        f.run += 1;
        f.state = FindState::Idle;
    }

    /// Instant.
    pub fn state(&self) -> FindState {
        self.find.lock().unwrap_or_else(|e| e.into_inner()).state.clone()
    }

    fn set(&self, run: u64, state: FindState) {
        {
            let mut f = self.find.lock().unwrap_or_else(|e| e.into_inner());
            if f.run != run {
                return; // an older search, cancelled or replaced since
            }
            f.state = state;
        }
        (self.wake)();
    }
}

// ───────────────────────────── listening ─────────────────────────────

#[derive(Default)]
struct Heard {
    mono: Vec<f32>,
    rate: u32,
    peak: f32,
    recent: f32,
    error: Option<&'static str>,
}

/// Captures the default speakers' sound (loopback) or the default microphone, as mono, on a thread of its own
/// until it's dropped.
struct Listener {
    kind: Source,
    heard: Arc<Mutex<Heard>>,
    stop: Arc<AtomicBool>,
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Listener {
    /// Opening a sound device can take a moment (a Bluetooth mic especially): waits for it, 5 s at most.
    fn start(kind: Source) -> Result<Listener, String> {
        let l = Listener { kind, heard: Arc::default(), stop: Arc::default() };
        let (heard, stop) = (l.heard.clone(), l.stop.clone());
        let (tx, rx) = mpsc::channel();
        let cant = if kind == Source::Mic { "No microphone to listen with" } else { "Can't hear the PC's sound" };
        std::thread::Builder::new().name("pixo-songid-capture".into()).spawn(move || capture(kind, &heard, &stop, tx)).map_err(|_| cant.to_string())?;
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(l),
            Ok(Err(e)) => Err(e.to_string()),
            Err(_) => Err(cant.to_string()),
        }
    }

    fn heard(&self) -> std::sync::MutexGuard<'_, Heard> {
        self.heard.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn seconds(&self) -> f64 {
        let h = self.heard();
        h.mono.len() as f64 / h.rate.max(1) as f64
    }
    fn peak(&self) -> f32 {
        self.heard().peak
    }
    fn error(&self) -> Option<&'static str> {
        self.heard().error
    }
    fn recent_level(&self) -> f64 {
        let mut h = self.heard();
        let r = h.recent;
        h.recent *= 0.6;
        (r as f64 * 4.0).min(1.0)
    }
    /// Everything heard so far, as 16 kHz mono.
    fn take_16k(&self) -> Vec<f32> {
        let (src, rate) = {
            let h = self.heard();
            (h.mono.clone(), h.rate)
        };
        resample(src, rate as usize, SAMPLE_RATE)
    }
}

/// How the device hands its samples over.
#[derive(Clone, Copy)]
struct Format {
    rate: u32,
    channels: usize,
    bits: usize,
    float: bool,
}

impl Format {
    fn sample(&self, b: &[u8]) -> f32 {
        match (self.bits, self.float) {
            (32, true) => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            (16, _) => i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0,
            (24, _) => (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32 / 8_388_608.0,
            (32, false) => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2_147_483_648.0,
            _ => 0.0,
        }
    }

    /// Whole frames from the device into mono, with the loudest moment so far and lately.
    fn mix(&self, data: &[u8], heard: &mut Heard) {
        let bytes = self.bits / 8;
        let frame = bytes * self.channels;
        if frame == 0 || heard.mono.len() > self.rate as usize * 14 {
            return; // enough
        }
        for f in data.chunks_exact(frame) {
            let sum: f32 = f.chunks_exact(bytes).map(|s| self.sample(s)).sum();
            let v = sum / self.channels as f32;
            let v = if v.is_finite() { v } else { 0.0 };
            heard.mono.push(v);
            heard.peak = heard.peak.max(v.abs());
            heard.recent = heard.recent.max(v.abs());
        }
    }
}

fn capture(kind: Source, heard: &Mutex<Heard>, stop: &AtomicBool, ready: mpsc::Sender<Result<(), &'static str>>) {
    let mic = kind == Source::Mic;
    unsafe {
        let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let open = || -> windows_core::Result<(IAudioClient, IAudioCaptureClient, Format)> {
            let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = devices.GetDefaultAudioEndpoint(if mic { eCapture } else { eRender }, eMultimedia)?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let mix = client.GetMixFormat()?;
            let wf = mix.read_unaligned();
            // shared mode mixes in float; the long form of the format says so in its sub-format
            let float = wf.wFormatTag == 3 || (wf.wFormatTag == 0xFFFE && wf.cbSize >= 22 && (mix as *const WAVEFORMATEXTENSIBLE).read_unaligned().SubFormat.data1 == 3);
            let format = Format { rate: wf.nSamplesPerSec, channels: wf.nChannels as usize, bits: wf.wBitsPerSample as usize, float };
            let started = client.Initialize(AUDCLNT_SHAREMODE_SHARED, if mic { 0 } else { AUDCLNT_STREAMFLAGS_LOOPBACK }, 2_000_000, 0, mix, None);
            CoTaskMemFree(Some(mix as *const _));
            started?;
            let reader: IAudioCaptureClient = client.GetService()?;
            client.Start()?;
            Ok((client, reader, format))
        };
        match open() {
            Err(e) => {
                pixo_core::log!("song id: can't listen to the {} ({e})", if mic { "mic" } else { "PC" });
                let _ = ready.send(Err(if mic { "The microphone couldn't be used (Windows privacy settings?)" } else { "Can't hear the PC's sound" }));
            }
            Ok((client, reader, format)) => {
                heard.lock().unwrap_or_else(|e| e.into_inner()).rate = format.rate;
                let _ = ready.send(Ok(()));
                let frame = format.bits / 8 * format.channels;
                let read = || -> windows_core::Result<()> {
                    while reader.GetNextPacketSize()? > 0 {
                        let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
                        reader.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                        if !data.is_null() && frames > 0 {
                            let bytes = std::slice::from_raw_parts(data, frames as usize * frame);
                            let mut h = heard.lock().unwrap_or_else(|e| e.into_inner());
                            if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                                format.mix(&vec![0u8; bytes.len()], &mut h);
                            } else {
                                format.mix(bytes, &mut h);
                            }
                        }
                        reader.ReleaseBuffer(frames)?;
                    }
                    Ok(())
                };
                // (a short nap between reads, for the dozen seconds this lives: the device's buffer holds 200 ms)
                while !stop.load(Ordering::Relaxed) {
                    if let Err(e) = read() {
                        pixo_core::log!("song id: listening stopped ({e})");
                        heard.lock().unwrap_or_else(|e| e.into_inner()).error = Some(if mic { "The microphone couldn't be used" } else { "The PC's sound couldn't be heard" });
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                let _ = client.Stop();
            }
        }
        if com {
            CoUninitialize();
        }
    }
}

/// Quiet sound (a song far from the mic, a player turned down) is brought up to a healthy level, so its frequency
/// peaks clear the fingerprint's floor. Loud sound is left as it is.
fn level(mut pcm: Vec<f32>) -> Vec<f32> {
    let peak = pcm.iter().fold(0f32, |m, v| m.max(v.abs()));
    if (1e-5..0.3).contains(&peak) {
        let gain = (0.6 / peak).min(40.0);
        pcm.iter_mut().for_each(|v| *v *= gain);
    }
    pcm
}

/// Windowed-sinc resampling (a clean low-pass under the new rate's limit, no aliasing), with the filter worked out
/// once into a table: a dozen seconds of sound take a few milliseconds.
fn resample(src: Vec<f32>, from: usize, to: usize) -> Vec<f32> {
    if from == to || from == 0 {
        return src;
    }
    let n = src.len() * to / from;
    let step = from as f64 / to as f64;
    let cutoff = (to as f64 / from as f64).min(1.0) * 0.92; // relative to the source's Nyquist
    let half = (12.0 / cutoff).ceil() as usize;
    let taps = 2 * half;
    const PHASES: usize = 256;
    let mut table = vec![0f32; (PHASES + 1) * taps];
    for p in 0..=PHASES {
        let frac = p as f64 / PHASES as f64;
        let row = &mut table[p * taps..(p + 1) * taps];
        let mut sum = 0.0;
        for (j, w) in row.iter_mut().enumerate() {
            let d = frac - (j as f64 - half as f64 + 1.0);
            let x = std::f64::consts::PI * d * cutoff;
            let sinc = if x.abs() < 1e-9 { 1.0 } else { x.sin() / x };
            let win = if d.abs() >= half as f64 { 0.0 } else { 0.5 + 0.5 * (std::f64::consts::PI * d / half as f64).cos() }; // Hann
            *w = (sinc * win) as f32;
            sum += sinc * win;
        }
        if sum.abs() > 1e-9 {
            row.iter_mut().for_each(|w| *w = (*w as f64 / sum) as f32);
        }
    }
    (0..n)
        .map(|i| {
            let t = i as f64 * step;
            let c = t as usize;
            let row = &table[((t - c as f64) * PHASES as f64).round() as usize * taps..][..taps];
            let k0 = c as isize - half as isize + 1;
            row.iter().enumerate().map(|(j, w)| src.get((k0 + j as isize) as usize).map_or(0.0, |s| s * w)).sum()
        })
        .collect()
}

// ───────────────────────────── the fingerprint ─────────────────────────────

const SAMPLE_RATE: usize = 16000;
const CHUNK: usize = 128;
const WINDOW: usize = CHUNK * 16;
const BINS: usize = WINDOW / 2 + 1;

/// The spectrogram: 2048-sample Hann windows every 128 samples (125 a second) at 16 kHz, one row of `BINS`
/// magnitudes per window.
struct Analysis {
    stripes: Vec<f32>,
    processed: usize,
}

impl Analysis {
    fn new(pcm: &[f32]) -> Analysis {
        let hann: Vec<f32> = (0..WINDOW).map(|i| (0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (WINDOW - 1) as f64).cos()) as f32).collect();
        let (mut re, mut im) = (vec![0f64; WINDOW], vec![0f64; WINDOW]);
        let mut a = Analysis { stripes: Vec::with_capacity(pcm.len() / CHUNK * BINS), processed: 0 };
        let mut p = CHUNK;
        while p <= pcm.len() {
            a.processed = p;
            if p >= WINDOW {
                for (i, s) in pcm[p - WINDOW..p].iter().enumerate() {
                    re[i] = (s * hann[i]) as f64;
                    im[i] = 0.0;
                }
                fft(&mut re, &mut im);
                a.stripes.extend((0..BINS).map(|b| (2.0 * (re[b] * re[b] + im[b] * im[b])) as f32));
            }
            p += CHUNK;
        }
        a
    }

    fn count(&self) -> usize {
        self.stripes.len() / BINS
    }
    fn at(&self, stripe: usize, bin: usize) -> f32 {
        self.stripes[stripe * BINS + bin]
    }
}

/// In-place radix-2 FFT (forward, unscaled).
fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * std::f64::consts::PI / len as f64;
        let (wr, wi) = (ang.cos(), ang.sin());
        for i in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0, 0.0);
            for k in 0..len / 2 {
                let (a, b) = (i + k, i + k + len / 2);
                let (tr, ti) = (re[b] * cr - im[b] * ci, re[b] * ci + im[b] * cr);
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                (cr, ci) = (cr * wr - ci * wi, cr * wi + ci * wr);
            }
        }
        len <<= 1;
    }
}

#[derive(Clone, Copy)]
struct Peak {
    stripe: usize,
    bin: f32,
    log_magnitude: f32,
}

const BANDS: [f32; 5] = [250.0, 520.0, 1450.0, 3500.0, 5500.0];
const MIN_MAG: f32 = 1.0 / 512.0 / 512.0;

fn freq_to_bin(freq: f32) -> usize {
    (freq as f64 * WINDOW as f64 / SAMPLE_RATE as f64).round_ties_even() as usize
}

/// The spectrogram's peaks (louder than everything round them, in time and in pitch), by frequency band.
fn peaks(a: &Analysis) -> [Vec<Peak>; 4] {
    const H_STRIPE: usize = 45;
    const H_BIN: usize = 1;
    const V_STRIPE: usize = 3;
    const V_BIN: usize = 10;
    let (min_bin, max_bin) = (freq_to_bin(BANDS[0]).max(V_BIN), freq_to_bin(BANDS[4]).min(BINS - V_BIN));
    let log_min = MIN_MAG.ln();
    let log = |m: f32| 18.0 * 1024.0 * (1.0 - m.ln() / log_min);
    let is_peak = |stripe: usize, bin: usize, sd: usize, bd: usize| {
        let c = a.at(stripe, bin);
        (stripe - sd..=stripe + sd).all(|s| (bin - bd..=bin + bd).all(|b| (s == stripe && b == bin) || a.at(s, b) < c))
    };
    let mut bands: [Vec<Peak>; 4] = Default::default();
    let count = a.count();
    // the same stripes the streaming version looks at: each once 45 newer ones exist
    for stripe in H_STRIPE..count.saturating_sub(H_STRIPE) {
        for bin in min_bin..max_bin {
            let c = a.at(stripe, bin);
            if c < MIN_MAG || !is_peak(stripe, bin, H_STRIPE, H_BIN) || !is_peak(stripe, bin, V_STRIPE, V_BIN) {
                continue;
            }
            let (al, be, ga) = (log(a.at(stripe, bin - 1)), log(c), log(a.at(stripe, bin + 1)));
            let interp = bin as f32 + (al - ga) / (al - 2.0 * be + ga) / 2.0;
            let freq = interp * SAMPLE_RATE as f32 / WINDOW as f32;
            if freq >= BANDS[0] {
                if let Some(band) = (1..BANDS.len()).find(|&i| freq < BANDS[i]) {
                    bands[band - 1].push(Peak { stripe, bin: interp, log_magnitude: be });
                }
            }
        }
    }
    // as many as Shazam's own app keeps: the loudest
    let allowed = 12 + count / 12;
    for band in &mut bands {
        if band.len() > allowed {
            band.sort_by(|x, y| y.log_magnitude.total_cmp(&x.log_magnitude));
            band.truncate(allowed);
            band.sort_by_key(|p| p.stripe);
        }
    }
    bands
}

/// The fingerprint of 16 kHz mono sound, in the bytes the service takes.
fn signature(pcm_16k: &[f32]) -> Vec<u8> {
    let a = Analysis::new(pcm_16k);
    let bands = peaks(&a);
    let mut out: Vec<u8> = Vec::new();
    let put = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
    let version = (((10 << 25) + (1 << 20) + (3 << 15) + (7 << 10)) as u32) ^ 0x8000_0000;
    for v in [0xCAFE_2580, u32::MAX, u32::MAX, version, 0, 0, 0, 3 << 27, 0, 0, a.processed as u32, 0x007C_0000, 0x4000_0000, u32::MAX] {
        put(&mut out, v);
    }
    for (i, band) in bands.iter().enumerate() {
        let mut data = Vec::new();
        let mut at = 0;
        for p in band {
            if p.stripe - at >= 100 {
                at = p.stripe;
                data.push(255);
                data.extend_from_slice(&(at as u32).to_le_bytes());
            }
            data.push((p.stripe - at) as u8);
            let short = |v: f32| ((v as f64).round_ties_even().clamp(0.0, u16::MAX as f64) as u16).to_le_bytes();
            data.extend_from_slice(&short(p.log_magnitude));
            data.extend_from_slice(&short(64.0 * p.bin));
            at = p.stripe;
        }
        data.resize(data.len().next_multiple_of(4), 0);
        put(&mut out, 0x6003_0040 + i as u32);
        put(&mut out, data.len() as u32);
        out.extend_from_slice(&data);
    }
    let content = (out.len() as u32 - 48).to_le_bytes();
    out[8..12].copy_from_slice(&content);
    out[52..56].copy_from_slice(&content);
    let crc = crc32(&out[8..]).to_le_bytes();
    out[4..8].copy_from_slice(&crc);
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = u32::MAX;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

// ───────────────────────────── asking ─────────────────────────────

/// A random id for this PC (the service wants one), kept so it stays the same.
fn install_id() -> String {
    let looks_right = |s: &str| s.len() == 36 && s.bytes().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { b == b'-' } else { b.is_ascii_hexdigit() });
    if let Some(kept) = store::read_text("song-id").map(|s| s.trim().to_string()).filter(|s| looks_right(s)) {
        return kept;
    }
    let id = uuid();
    store::write_text("song-id", &id);
    id
}

/// One question to the service: (the song, or none) and in how many milliseconds it wants to hear more (0: don't).
fn ask(tag_id: &str, sample_ms: usize, sig: &[u8]) -> Result<(Option<SongMatch>, i64), String> {
    let body = json!({
        "signatures": [{ "uri": format!("data:audio/vnd.shazam.sig;base64,{}", base64(sig)), "samplems": sample_ms }],
        "timezone": "GMT",
    });
    // (the country only changes the links; this one always answers)
    let url = format!("https://amp.shazam.com/match/v1/en/US/android/{}/{tag_id}", install_id());
    let res = http::send(&http::Request::post(&url, Vec::new()).json(&body).header("User-Agent", "curl/7").timeout(10_000))
        .map_err(|e| if e.contains("timed out") { "The song service didn't answer" } else { "No internet connection" }.to_string())?;
    if !res.ok() {
        pixo_core::log!("song id: {}", res.status);
        return Err("The song service didn't answer".into());
    }
    Ok(res.json::<Value>().map(|v| parse(&v)).unwrap_or((None, 0)))
}

/// The service's answer: the song when it matched one, else how long until it wants more.
fn parse(root: &Value) -> (Option<SongMatch>, i64) {
    let results = &root["results"];
    let id = match &results["matches"][0]["id"] {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    };
    if id.is_empty() {
        return (None, results["retry"]["retryInMilliseconds"].as_i64().unwrap_or(0));
    }
    let at = &root["resources"]["shazam-songs"][&id]["attributes"];
    let text = |v: &Value| v.as_str().filter(|s| !s.is_empty()).map(str::to_string);
    let Some(title) = text(&at["title"]) else { return (None, 0) };
    // the song's own page (not the e-mail snippet, not the one with the match's timing in it)
    let url = text(&at["share"]["href"]).or_else(|| text(&at["webUrl"]).map(|w| w.split('?').next().unwrap_or("").to_string())).unwrap_or(format!("https://www.shazam.com/track/{id}"));
    // the album, from the Apple Music part when it's there
    let album = root["resources"]["albums"].as_object().and_then(|albums| albums.values().find_map(|al| text(&al["attributes"]["name"])));
    let song = SongMatch { title, artist: text(&at["artist"]).unwrap_or_default(), url, cover_url: text(&at["images"]["coverArtHq"]).or_else(|| text(&at["images"]["coverArt"])), album };
    (Some(song), 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TAU: f64 = std::f64::consts::TAU;

    fn tone(freqs: &[f64], secs: f64, rate: usize) -> Vec<f32> {
        (0..(secs * rate as f64) as usize).map(|i| freqs.iter().map(|f| (TAU * f * i as f64 / rate as f64).sin()).sum::<f64>() as f32 / freqs.len() as f32).collect()
    }

    /// Tones that each swell and fade at their own pace (a steady tone has no loudest moment, so no peak).
    fn swells(tones: &[(f64, f64)], secs: f64) -> Vec<f32> {
        (0..(secs * SAMPLE_RATE as f64) as usize)
            .map(|i| {
                let t = i as f64 / SAMPLE_RATE as f64;
                tones.iter().map(|(f, pace)| (TAU * f * t).sin() * (0.55 + 0.45 * (TAU * pace * t).sin())).sum::<f64>() as f32 / tones.len() as f32
            })
            .collect()
    }

    #[test]
    fn crc32_known_answer() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn fft_finds_a_tone_in_its_bin() {
        let n = 2048;
        let mut re: Vec<f64> = (0..n).map(|i| (2.0 * std::f64::consts::PI * 64.0 * i as f64 / n as f64).cos()).collect();
        let mut im = vec![0.0; n];
        fft(&mut re, &mut im);
        let mag = |b: usize| (re[b] * re[b] + im[b] * im[b]).sqrt();
        assert!((mag(64) - n as f64 / 2.0).abs() < 1e-6);
        assert!(mag(63) < 1e-6 && mag(65) < 1e-6 && mag(0) < 1e-6);
    }

    #[test]
    fn resampling_keeps_the_tone_and_drops_what_cant_be_kept() {
        let out = resample(tone(&[1000.0], 1.0, 48000), 48000, SAMPLE_RATE);
        assert_eq!(out.len(), SAMPLE_RATE);
        // still a 1 kHz tone at full level, away from the edges
        let peak = out[2000..14000].iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!((0.97..1.03).contains(&peak), "{peak}");
        let crossings = out[2000..14000].windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        assert!((749..=751).contains(&crossings), "{crossings}");
        // 12 kHz can't live at 16 kHz: gone rather than folded down to 4 kHz
        let gone = resample(tone(&[12000.0], 1.0, 48000), 48000, SAMPLE_RATE);
        assert!(gone[2000..14000].iter().all(|v| v.abs() < 0.01));
        assert_eq!(resample(vec![1.0, 2.0], 16000, 16000), [1.0, 2.0]);
    }

    #[test]
    fn quiet_sound_is_brought_up_and_loud_sound_left() {
        let up = level(vec![0.01, -0.02]);
        assert!((up[0] - 0.3).abs() < 1e-6 && (up[1] + 0.6).abs() < 1e-6, "{up:?}");
        assert_eq!(level(vec![0.5, -0.1]), [0.5, -0.1]);
        assert_eq!(level(vec![0.0, 0.0]), [0.0, 0.0]);
        assert!((level(vec![0.001])[0] - 0.04).abs() < 1e-6); // 40× at most
    }

    #[test]
    fn samples_are_read_in_every_format() {
        let f = |bits, float| Format { rate: 48000, channels: 2, bits, float };
        assert_eq!(f(16, false).sample(&(-16384i16).to_le_bytes()), -0.5);
        assert_eq!(f(24, false).sample(&[0x00, 0x00, 0xC0]), -0.5);
        assert_eq!(f(24, false).sample(&[0x00, 0x00, 0x40]), 0.5);
        assert_eq!(f(32, false).sample(&(1i32 << 30).to_le_bytes()), 0.5);
        assert_eq!(f(32, true).sample(&0.25f32.to_le_bytes()), 0.25);
        let mut heard = Heard::default();
        let stereo: Vec<u8> = [0.5f32, -0.1, 0.2, 0.4].iter().flat_map(|v| v.to_le_bytes()).collect();
        f(32, true).mix(&stereo, &mut heard);
        assert_eq!(heard.mono.len(), 2);
        assert!((heard.mono[0] - 0.2).abs() < 1e-6 && (heard.mono[1] - 0.3).abs() < 1e-6 && (heard.peak - 0.3).abs() < 1e-6);
    }

    #[test]
    fn a_signature_has_the_shape_the_service_takes() {
        // five seconds of a chord, one tone per frequency band
        let pcm = swells(&[(330.0, 0.7), (880.0, 0.9), (2000.0, 1.1), (4200.0, 1.3)], 5.0);
        let sig = signature(&pcm);
        let word = |i: usize| u32::from_le_bytes([sig[i * 4], sig[i * 4 + 1], sig[i * 4 + 2], sig[i * 4 + 3]]);
        assert_eq!(word(0), 0xCAFE_2580);
        assert_eq!(word(1), crc32(&sig[8..]));
        assert_eq!(word(2) as usize, sig.len() - 48);
        assert_eq!(word(13) as usize, sig.len() - 48);
        assert_eq!(word(3), 0x9411_9C00);
        assert_eq!(word(7), 3 << 27);
        assert_eq!(word(10) as usize, pcm.len() / CHUNK * CHUNK);
        // the four bands follow, each with its tag, its size (in whole words) and its peaks
        let mut at = 56;
        let mut found = 0;
        for band in 0..4 {
            assert_eq!(u32::from_le_bytes(sig[at..at + 4].try_into().unwrap()), 0x6003_0040 + band);
            let size = u32::from_le_bytes(sig[at + 4..at + 8].try_into().unwrap()) as usize;
            assert_eq!(size % 4, 0);
            found += size;
            at += 8 + size;
        }
        assert_eq!(at, sig.len());
        assert!(found > 0, "a clear chord has peaks");
        // silence has none, and still makes a well-formed (empty) signature
        assert_eq!(signature(&vec![0.0; SAMPLE_RATE * 4]).len(), 56 + 4 * 8);
    }

    #[test]
    fn a_tone_peaks_in_its_own_band_at_its_own_pitch() {
        // 1000 Hz is bin 128 exactly, in band 1 (520–1450 Hz); it swells once a second, so it peaks in time as well
        let bands = peaks(&Analysis::new(&swells(&[(1000.0, 1.0)], 4.0)));
        let loudest = bands.iter().flatten().max_by(|a, b| a.log_magnitude.total_cmp(&b.log_magnitude)).expect("a peak");
        assert!((loudest.bin - 128.0).abs() < 0.5, "{}", loudest.bin);
        assert!(bands[1].iter().any(|p| p.stripe == loudest.stripe && p.bin == loudest.bin), "in the 520–1450 Hz band");
        assert!(bands[1].len() >= 2, "one peak a swell");
    }

    #[test]
    fn the_services_answers_are_understood() {
        let found: Value = serde_json::from_str(
            r#"{"results":{"matches":[{"id":"54321","offset":12.5}]},
                "resources":{"shazam-songs":{"54321":{"attributes":{"title":"Get Lucky","artist":"Daft Punk",
                    "images":{"coverArt":"https://a/400.jpg","coverArtHq":"https://a/800.jpg"},
                    "share":{"href":"https://www.shazam.com/track/54321/get-lucky"},"webUrl":"https://www.shazam.com/track/54321?x=1"}}},
                  "albums":{"9":{"attributes":{"name":"Random Access Memories"}}}}}"#,
        )
        .unwrap();
        let (song, retry) = parse(&found);
        assert_eq!(retry, 0);
        assert_eq!(
            song,
            Some(SongMatch {
                title: "Get Lucky".into(),
                artist: "Daft Punk".into(),
                url: "https://www.shazam.com/track/54321/get-lucky".into(),
                cover_url: Some("https://a/800.jpg".into()),
                album: Some("Random Access Memories".into()),
            })
        );
        let more: Value = serde_json::from_str(r#"{"results":{"matches":[],"retry":{"retryInMilliseconds":7000}}}"#).unwrap();
        assert_eq!(parse(&more), (None, 7000));
        assert_eq!(parse(&serde_json::from_str(r#"{"results":{"matches":[]}}"#).unwrap()), (None, 0));
        assert_eq!(parse(&Value::Null), (None, 0));
        // a numeric id, no share link: the plain page; no title: no song
        let bare: Value = serde_json::from_str(r#"{"results":{"matches":[{"id":77}]},"resources":{"shazam-songs":{"77":{"attributes":{"title":"X","webUrl":"https://s/77?co=US"}}}}}"#).unwrap();
        assert_eq!(parse(&bare).0.map(|s| (s.url, s.artist, s.album)), Some(("https://s/77".into(), String::new(), None)));
        assert_eq!(parse(&serde_json::from_str(r#"{"results":{"matches":[{"id":"5"}]}}"#).unwrap()), (None, 0));
    }

    #[test]
    fn the_finder_starts_idle_and_cancels() {
        let f = Finder::new(pixo_core::no_wake());
        assert_eq!(f.state(), FindState::Idle);
        f.set(99, FindState::Failed("stale".into())); // an old search's news is dropped
        assert_eq!(f.state(), FindState::Idle);
        f.cancel();
        assert_eq!(f.state(), FindState::Idle);
    }
}
