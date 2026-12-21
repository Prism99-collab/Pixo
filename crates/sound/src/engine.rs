//! The one way Pixo's own sounds reach the speakers: WASAPI shared mode on the default output, event-driven, in
//! the device's own mix format (the mixer resamples; Windows converts nothing).
//!
//! Prepare a shared client without starting playback. Between bursts of cues
//! the worker sleeps with the client stopped. Moving the pointer or opening
//! the notch must never start a silent stream on the user's music device.

use crate::mixer::{Mixer, Play};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use windows::core::{Result, GUID, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    eConsole, eRender, IAudioClient, IAudioRenderClient, IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED};
use windows::Win32::System::Threading::{CreateEventW, GetCurrentThread, SetThreadPriority, WaitForSingleObject, THREAD_PRIORITY_ABOVE_NORMAL, THREAD_PRIORITY_NORMAL};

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
    failed: Option<Instant>,
    moved: bool,
    keep_ready: bool,
}

impl Shared {
    fn can_park(&self) -> bool {
        self.keep_ready && !self.moved && self.pending.is_empty()
    }
}

static SHARED: Mutex<Shared> = Mutex::new(Shared { pending: Vec::new(), running: false, failed: None, moved: false, keep_ready: false });
static RESUME: Condvar = Condvar::new();

pub(crate) fn keep_ready(enabled: bool) {
    let mut s = shared();
    s.keep_ready = enabled;
    if !enabled {
        RESUME.notify_one();
    }
}
/// Drain the last buffer and group closely spaced clicks into one stream.
const IDLE_MS: u64 = 2_000;
static KEEP_MS: AtomicU64 = AtomicU64::new(IDLE_MS);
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
    if let Some(p) = play {
        if s.pending.len() < 32 {
            s.pending.push(p);
            RESUME.notify_one();
        }
    }
}

/// Prepare the client. Only a queued sound can wake a parked renderer.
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
    s.failed = None;
    RESUME.notify_one();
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
    /// No longer needed: the thread ends.
    Idle,
    /// The default output changed: the same again on the new one.
    Moved,
}

fn run() {
    unsafe {
        let com = CoInitializeEx(None, COINIT_MULTITHREADED);
        let mut mixer = Mixer::default(); // what's playing survives a move to another device
        let mut fails = 0;
        loop {
            let began = Instant::now();
            let result = play_on_default(&mut mixer);
            OPEN_RATE.store(0, Relaxed);
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_NORMAL);
            mixer.output_lost();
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
    streaming: bool,
}

impl Drop for Device {
    fn drop(&mut self) {
        if self.streaming {
            unsafe { let _ = self.client.Stop(); }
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
            Ok(Device { client, render, event, id: wide, rate, channels, buffer, streaming: false })
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BufferAction {
    Wait,
    Prime,
    Render,
    Drain,
    Park,
}

fn buffer_action(streaming: bool, empty: bool, idle: Duration, keep: Duration) -> BufferAction {
    match (streaming, empty) {
        (false, true) => BufferAction::Wait,
        (false, false) => BufferAction::Prime,
        (true, false) => BufferAction::Render,
        (true, true) if idle >= keep => BufferAction::Park,
        (true, true) => BufferAction::Drain,
    }
}

unsafe fn play_on_default(mixer: &mut Mixer) -> Result<End> {
    unsafe {
        let began = Instant::now();
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let mut dev = Device::open(&devices)?;
        QUIET.store(false, Relaxed);
        if began.elapsed() > Duration::from_millis(400) {
            pixo_core::log!("sounds: the device took {} ms to open", began.elapsed().as_millis()); // (asleep: a first sound after a long silence)
        }
        OPENS.fetch_add(1, Relaxed);
        OPEN_CHANNELS.store(dev.channels as u32, Relaxed);
        OPEN_RATE.store(dev.rate, Relaxed);

        let lead = ((dev.rate as u64 * LEAD_MS as u64 / 1000) as u32).min(dev.buffer);
        if lead == 0 { return Err(windows::core::Error::empty()); }
        let mut last_sound = Instant::now();
        let mut timeouts = 0;
        let mut batch = Vec::new();
        loop {
            if dev.streaming {
                if WaitForSingleObject(dev.event.0, 500) != WAIT_OBJECT_0 {
                    timeouts += 1;
                    if timeouts >= 4 {
                        return Err(windows::core::Error::new(windows::core::HRESULT(0x88890004_u32 as i32), "the device stopped asking for sound"));
                    }
                    continue;
                }
                timeouts = 0;
            }

            let keep = KEEP_MS.load(Relaxed);
            let mut s = shared();
            if !dev.streaming && mixer.is_empty() {
                // The predicate and the queue use the same lock. A click during
                // Stop/Reset is visible even if its notification preceded wait.
                if keep == IDLE_MS {
                    s = RESUME.wait_while(s, |s| s.can_park()).unwrap_or_else(|e| e.into_inner());
                } else {
                    // The standalone probe requests a finite client lifetime.
                    s = RESUME.wait_timeout_while(s, Duration::from_millis(keep), |s| s.can_park())
                        .unwrap_or_else(|e| e.into_inner()).0;
                }
                if s.pending.is_empty() && (!s.keep_ready || !s.moved) {
                    s.running = false;
                    s.moved = false;
                    return Ok(End::Idle);
                }
            }
            if std::mem::take(&mut s.moved) {
                drop(s);
                if default_id(&devices).map_or(true, |id| id != dev.id) {
                    return Ok(End::Moved);
                }
                continue;
            }
            std::mem::swap(&mut batch, &mut s.pending);
            drop(s);
            for p in batch.drain(..) {
                if mixer.admit(p) {
                    STARTED.fetch_add(1, Relaxed);
                } else {
                    LET_GO.fetch_add(1, Relaxed);
                }
            }

            let action = buffer_action(dev.streaming, mixer.is_empty(), last_sound.elapsed(), Duration::from_millis(keep));
            match action {
                BufferAction::Wait => continue,
                BufferAction::Park => {
                    dev.client.Stop()?;
                    dev.streaming = false;
                    dev.client.Reset()?;
                    let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_NORMAL);
                    continue;
                }
                _ => {}
            }
            let frames = lead.saturating_sub(dev.client.GetCurrentPadding()?);
            if frames == 0 { continue; }
            let data = dev.render.GetBuffer(frames)?;
            if action == BufferAction::Drain {
                dev.render.ReleaseBuffer(frames, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)?;
            } else {
                mixer.mix(std::slice::from_raw_parts_mut(data as *mut f32, frames as usize * dev.channels), dev.channels, dev.rate);
                dev.render.ReleaseBuffer(frames, 0)?;
                // Prime WASAPI with actual samples before Start, including after Reset.
                if action == BufferAction::Prime {
                    let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
                    dev.client.Start()?;
                    dev.streaming = true;
                }
                last_sound = Instant::now();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silent_preparation_and_idle_resume_never_start_an_empty_stream() {
        let gap = Duration::from_millis(IDLE_MS);
        let zero = Duration::ZERO;
        assert_eq!(buffer_action(false, true, zero, gap), BufferAction::Wait);
        assert_eq!(buffer_action(false, false, gap, gap), BufferAction::Prime);
        assert_eq!(buffer_action(true, false, zero, gap), BufferAction::Render);
        assert_eq!(buffer_action(true, true, zero, gap), BufferAction::Drain);
        assert_eq!(buffer_action(true, true, gap, gap), BufferAction::Park);
        assert_eq!(buffer_action(false, true, gap, gap), BufferAction::Wait);
        assert_eq!(buffer_action(true, false, gap, gap), BufferAction::Render);
    }

    #[test]
    fn only_a_cue_or_device_change_resumes_the_parked_worker() {
        let mut s = Shared { pending: vec![], running: true,
            failed: None, moved: false, keep_ready: true };
        assert!(s.can_park());
        s.pending.push(Play {
            src: crate::mixer::Src::Buf(vec![0.1; 48].into()),
            gain: 1., pitch: 1., kind: crate::mixer::Kind::Ui, at: Instant::now(),
        });
        assert!(!s.can_park());
        s.pending.clear();
        assert!(s.can_park());
        s.moved = true;
        assert!(!s.can_park());
        s.moved = false;
        s.keep_ready = false;
        assert!(!s.can_park());
    }
}
