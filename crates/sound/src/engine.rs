//! The one way Pixo's own sounds reach the speakers: WASAPI shared mode on the default output, event-driven, in
//! the device's own mix format (the mixer resamples; Windows converts nothing).
//!
//! One thread, and only while it's needed: the first sound (or [`wake`]) starts it and opens the device; it mixes
//! what plays, keeps the stream running in silence for two minutes after the last sound or wake (a wireless
//! headset falls asleep in silence and takes seconds to come back), then closes the device and ends. Silent and
//! closed, Pixo's sounds cost nothing at all: no thread, no stream, no timer.

use crate::mixer::{Mixer, Play};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};
use windows::core::{Result, GUID, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioClient, IAudioRenderClient, IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED};
use windows::Win32::System::Threading::{CreateEventW, GetCurrentThread, SetThreadPriority, WaitForSingleObject, THREAD_PRIORITY_HIGHEST};

/// After a failure to open any device: nothing is tried again for this long (no device = silently nothing).
const RETRY: Duration = Duration::from_secs(5);
/// Queued ahead in the device, at most: a click is heard within this (plus the device's own latency).
const LEAD_MS: u32 = 20;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

struct Shared {
    pending: Vec<Play>,
    running: bool,
    needed: Option<Instant>,
    failed: Option<Instant>,
    moved: bool,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared { pending: Vec::new(), running: false, needed: None, failed: None, moved: false });
/// How long the device stays open after the last sound or wake.
static KEEP_MS: AtomicU64 = AtomicU64::new(120_000);
static QUIET: AtomicBool = AtomicBool::new(false); // "no device" is logged once, not at every click
static OPEN_RATE: AtomicU32 = AtomicU32::new(0);
static OPEN_CHANNELS: AtomicU32 = AtomicU32::new(0);
static OPENS: AtomicU32 = AtomicU32::new(0);
static STARTED: AtomicU32 = AtomicU32::new(0);
static LET_GO: AtomicU32 = AtomicU32::new(0);

fn shared() -> MutexGuard<'static, Shared> {
    SHARED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Hands a sound to the audio thread (starting it, and so opening the device, when it isn't there). Never waits.
pub fn submit(play: Option<Play>) {
    let now = Instant::now();
    let mut s = shared();
    if !s.running {
        if s.failed.is_some_and(|t| now.duration_since(t) < RETRY) {
            return;
        }
        if let Err(e) = std::thread::Builder::new().name("pixo-sound".into()).stack_size(128 * 1024).spawn(run) {
            s.failed = Some(now);
            drop(s);
            pixo_core::log!("sounds: the audio thread didn't start ({e})");
            return;
        }
        s.running = true;
    }
    s.needed = Some(now);
    if let Some(p) = play {
        if s.pending.len() < 32 {
            s.pending.push(p);
        }
    }
}

/// Opens the device now (the pointer came near, a box got the keyboard): the next sound has nothing to wait for.
pub fn wake() {
    submit(None);
}

pub(crate) fn ready() -> bool {
    OPEN_RATE.load(Relaxed) != 0
}

/// The speakers or headset in use changed: the stream moves to the new one (at once if it's open).
pub fn device_changed() {
    let mut s = shared();
    s.moved = s.running;
}

/// For tests and the probe: how long the device is kept after the last sound.
pub fn set_keep(keep: Duration) {
    KEEP_MS.store(keep.as_millis() as u64, Relaxed);
}

/// For the probe: what the engine is doing, in words.
pub fn status() -> String {
    let rate = OPEN_RATE.load(Relaxed);
    let device = if rate == 0 { "closed".to_string() } else { format!("open at {rate} Hz, {} channels", OPEN_CHANNELS.load(Relaxed)) };
    format!("thread {}, device {device}; opened {} times, {} sounds started, {} let go", if shared().running { "running" } else { "gone" }, OPENS.load(Relaxed), STARTED.load(Relaxed), LET_GO.load(Relaxed))
}

enum End {
    /// Nothing for two minutes: the thread ends.
    Idle,
    /// The default output changed: the same again on the new one.
    Moved,
}

fn run() {
    unsafe {
        let com = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST); // a sound is never late behind the drawing
        let mut mixer = Mixer::default(); // what's playing survives a move to another device
        let mut fails = 0;
        loop {
            let began = Instant::now();
            let result = play_on_default(&mut mixer);
            OPEN_RATE.store(0, Relaxed);
            match result {
                Ok(End::Idle) => break,
                Ok(End::Moved) => fails = 0,
                Err(e) => {
                    if began.elapsed() > Duration::from_secs(2) {
                        fails = 0; // it had been playing fine: a device unplugged, a format changed
                    }
                    fails += 1;
                    if fails >= 3 {
                        let mut s = shared();
                        s.pending.clear();
                        s.running = false;
                        s.failed = Some(Instant::now());
                        drop(s);
                        if !QUIET.swap(true, Relaxed) {
                            pixo_core::log!("sounds: no output to play on ({e}): quiet until there is one");
                        }
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(150));
                }
            }
        }
        if com.is_ok() {
            CoUninitialize();
        }
    }
    crate::sound::forget(); // the sounds made in code are let go with the device: silent, Pixo holds none of them
}

/// The device's event, closed when dropped.
struct Event(HANDLE);

impl Drop for Event {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// A running stream on the default output, stopped when dropped.
struct Device {
    client: IAudioClient,
    render: IAudioRenderClient,
    event: Event,
    id: Vec<u16>,
    rate: u32,
    channels: usize,
    buffer: u32,
}

impl Drop for Device {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

unsafe fn default_id(devices: &IMMDeviceEnumerator) -> Result<Vec<u16>> {
    unsafe {
        let id = devices.GetDefaultAudioEndpoint(eRender, eConsole)?.GetId()?;
        let wide = id.as_wide().to_vec();
        CoTaskMemFree(Some(id.0 as _));
        Ok(wide)
    }
}

impl Device {
    unsafe fn open(devices: &IMMDeviceEnumerator) -> Result<Device> {
        unsafe {
            let device = devices.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let id = device.GetId()?;
            let wide = id.as_wide().to_vec();
            CoTaskMemFree(Some(id.0 as _));
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;

            // the device's own format: float nearly always, and then nothing is converted on the way
            let mix = client.GetMixFormat()?;
            let f = mix.read_unaligned();
            let (tag, rate, channels, bits) = (f.wFormatTag, f.nSamplesPerSec, f.nChannels, f.wBitsPerSample);
            let sub_format = if tag == WAVE_FORMAT_EXTENSIBLE && f.cbSize >= 22 { (mix as *const WAVEFORMATEXTENSIBLE).read_unaligned().SubFormat } else { GUID::zeroed() };
            let float = bits == 32 && (tag == WAVE_FORMAT_IEEE_FLOAT || sub_format == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT);
            let hns = LEAD_MS as i64 * 10_000;
            let (opened, channels) = if float {
                (client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, hns, 0, mix, None), channels as usize)
            } else {
                // an odd one (16-bit PCM engines exist): float stereo at its rate, and Windows fits it
                let own = WAVEFORMATEX { wFormatTag: WAVE_FORMAT_IEEE_FLOAT, nChannels: 2, nSamplesPerSec: rate, nAvgBytesPerSec: rate * 8, nBlockAlign: 8, wBitsPerSample: 32, cbSize: 0 };
                let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
                (client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, hns, 0, &own, None), 2)
            };
            CoTaskMemFree(Some(mix as _));
            opened?;
            if rate == 0 || channels == 0 {
                return Err(windows::core::Error::empty());
            }

            let event = Event(CreateEventW(None, false, false, PCWSTR::null())?);
            client.SetEventHandle(event.0)?;
            let buffer = client.GetBufferSize()?;
            let render: IAudioRenderClient = client.GetService()?;
            client.Start()?;
            Ok(Device { client, render, event, id: wide, rate, channels, buffer })
        }
    }
}

unsafe fn play_on_default(mixer: &mut Mixer) -> Result<End> {
    unsafe {
        let began = Instant::now();
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let dev = Device::open(&devices)?;
        QUIET.store(false, Relaxed);
        if began.elapsed() > Duration::from_millis(400) {
            pixo_core::log!("sounds: the device took {} ms to open", began.elapsed().as_millis()); // (asleep: a first sound after a long silence)
        }
        OPENS.fetch_add(1, Relaxed);
        OPEN_CHANNELS.store(dev.channels as u32, Relaxed);
        OPEN_RATE.store(dev.rate, Relaxed);

        let lead = (dev.rate / 1000 * LEAD_MS).min(dev.buffer);
        let (mut last_sound, mut looked, mut timeouts) = (Instant::now(), Instant::now(), 0);
        loop {
            // the device asks for more every 10 ms or so (it's the only thing this thread ever waits for)
            if WaitForSingleObject(dev.event.0, 500) != WAIT_OBJECT_0 {
                timeouts += 1;
                if timeouts >= 4 {
                    return Err(windows::core::Error::new(windows::core::HRESULT(0x88890004_u32 as i32), "the device stopped asking for sound")); // AUDCLNT_E_DEVICE_INVALIDATED
                }
                continue;
            }
            timeouts = 0;

            let (new, moved, needed) = {
                let mut s = shared();
                (std::mem::take(&mut s.pending), std::mem::take(&mut s.moved), s.needed)
            };
            let was_silent = mixer.is_empty();
            for p in new {
                if mixer.admit(p) {
                    STARTED.fetch_add(1, Relaxed);
                } else {
                    LET_GO.fetch_add(1, Relaxed);
                }
            }
            // a sound after a silence: is this still the output in use? (asked once a second at most, and only then)
            if moved || was_silent && !mixer.is_empty() && looked.elapsed() > Duration::from_secs(1) {
                looked = Instant::now();
                if default_id(&devices).map_or(true, |id| id != dev.id) {
                    return Ok(End::Moved);
                }
            }

            let frames = lead.saturating_sub(dev.client.GetCurrentPadding()?);
            if frames == 0 {
                continue;
            }
            let data = dev.render.GetBuffer(frames)?;
            if mixer.is_empty() {
                dev.render.ReleaseBuffer(frames, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)?;
                let keep = Duration::from_millis(KEEP_MS.load(Relaxed));
                if last_sound.elapsed() > keep && needed.is_none_or(|t| t.elapsed() > keep) {
                    let mut s = shared();
                    if s.pending.is_empty() && s.needed.is_none_or(|t| t.elapsed() > keep) {
                        s.running = false; // (under the lock: a sound asked for from now on starts a new thread)
                        return Ok(End::Idle);
                    }
                }
            } else {
                mixer.mix(std::slice::from_raw_parts_mut(data as *mut f32, frames as usize * dev.channels), dev.channels, dev.rate);
                dev.render.ReleaseBuffer(frames, 0)?;
                last_sound = Instant::now();
            }
        }
    }
}
