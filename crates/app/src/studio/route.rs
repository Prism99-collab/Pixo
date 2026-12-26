// Adapted from https://github.com/theonlyasdk/wublet @ 482bf35a3bf28c57f64f6984e349e4d1d667a3a9
// Copyright (c) 2026 ASDK. MIT license in THIRD-PARTY-NOTICES.md.
use super::dsp::Rack;
use super::engine::Frame;
use pixo_core::settings::AudioFx;
use std::{
    collections::VecDeque,
    os::windows::ffi::OsStrExt,
    path::PathBuf,
    ptr,
    sync::{
        atomic::{AtomicU8, Ordering},
        Arc, Mutex,
    },
    thread,
};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{CloseHandle, HANDLE, WAIT_FAILED},
        Media::Audio::*,
        System::{
            Com::{
                CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
            },
            Threading::{
                AvRevertMmThreadCharacteristics, AvSetMmThreadCharacteristicsW, CreateEventW,
                WaitForSingleObject,
            },
        },
    },
};
pub const START: u8 = 1;
pub const READY: u8 = 2;
pub const LIVE: u8 = 3;
pub const FAILED: u8 = 4;
struct Com;
impl Com {
    fn init() -> windows::core::Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
        Ok(Self)
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

fn enumerator() -> windows::core::Result<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
}

struct Event(HANDLE);
impl Event {
    fn new() -> windows::core::Result<Self> {
        unsafe { Ok(Self(CreateEventW(None, false, false, None)?)) }
    }
}
impl Drop for Event {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

struct AudioPriority(HANDLE);

impl AudioPriority {
    fn register() -> Option<Self> {
        let mut task_index = 0;
        unsafe {
            AvSetMmThreadCharacteristicsW(windows::core::w!("Pro Audio"), &mut task_index)
                .ok()
                .map(Self)
        }
    }
}

impl Drop for AudioPriority {
    fn drop(&mut self) {
        unsafe {
            let _ = AvRevertMmThreadCharacteristics(self.0);
        }
    }
}

mod bridge;

struct Stream {
    client: IAudioClient,
    event: Event,
    capacity: u32,
}
impl Stream {
    fn open(api: &IMMDeviceEnumerator, id: &str) -> windows::core::Result<Self> {
        Self::endpoint(api, id, false)
    }
    fn endpoint(api: &IMMDeviceEnumerator, id: &str, loopback: bool) -> Win<Self> {
        let id: Vec<_> = id.encode_utf16().chain([0]).collect();
        let format = WAVEFORMATEX {
            wFormatTag: 3,
            nChannels: 2,
            nSamplesPerSec: 48_000,
            nAvgBytesPerSec: 384_000,
            nBlockAlign: 8,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        let event = Event::new()?;
        let flags = (if loopback {
            AUDCLNT_STREAMFLAGS_LOOPBACK
        } else {
            AUDCLNT_STREAMFLAGS_EVENTCALLBACK
        }) | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        unsafe {
            let endpoint = api.GetDevice(PCWSTR(id.as_ptr()))?;
            let client: IAudioClient = endpoint.Activate(CLSCTX_ALL, None)?;
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 200_000, 0, &format, None)?;
            if !loopback {
                client.SetEventHandle(event.0)?;
            }
            let capacity = client.GetBufferSize()?;
            Ok(Self {
                client,
                event,
                capacity,
            })
        }
    }
}
impl Drop for Stream {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

use std::sync::atomic::AtomicU64;
use windows::core::{Error, Interface, Result as Win};
use windows::Win32::Media::MediaFoundation::*;

pub const DONE: u8 = 5;
pub struct Session {
    state: Arc<AtomicU8>,
    controls: Arc<Mutex<AudioFx>>,
    frames: Arc<AtomicU64>,
    pub name: String,
    pub live_source: Option<String>,
    levels: Arc<AtomicU64>,
    switch: std::sync::mpsc::Sender<String>,
}
impl Session {
    pub fn new(path: PathBuf, output: String, f: AudioFx) -> Self {
        Self::start(Some(path), None, output, f)
    }
    pub fn preview(output: String, f: AudioFx) -> Self {
        Self::start(None, None, output, f)
    }
    pub fn bridge(source: String, output: String, f: AudioFx) -> Self {
        Self::start(None, Some(source), output, f)
    }
    pub fn levels(&self) -> [f32; 2] {
        let v = self.levels.load(Ordering::Relaxed);
        [f32::from_bits(v as u32), f32::from_bits((v >> 32) as u32)]
    }
    fn start(path: Option<PathBuf>, source: Option<String>, output: String, f: AudioFx) -> Self {
        let state = Arc::new(AtomicU8::new(START));
        let controls = Arc::new(Mutex::new(f));
        let frames = Arc::new(AtomicU64::new(0));
        let levels = Arc::new(AtomicU64::new(0));
        let (switch, changes) = std::sync::mpsc::channel();
        let session = Self {
            switch,
            levels: levels.clone(),
            live_source: source.clone(),
            state: state.clone(),
            controls: controls.clone(),
            frames: frames.clone(),
            name: path.as_ref().and_then(|p| p.file_name()).map_or_else(
                || {
                    if source.is_some() {
                        "Live audio".into()
                    } else {
                        "Sound check".into()
                    }
                },
                |n| n.to_string_lossy().into_owned(),
            ),
        };
        if output.is_empty()
            || source
                .as_ref()
                .is_some_and(|id| id.is_empty() || id.eq_ignore_ascii_case(&output))
            || thread::Builder::new()
                .name("pixo-local-audio".into())
                .spawn(move || {
                    let result = if let Some(input) = source {
                        bridge::run(&input, &output, &state, &controls, &frames, &levels, f)
                    } else {
                        play(
                            path.as_deref(),
                            &output,
                            &state,
                            &controls,
                            &frames,
                            f,
                            changes,
                        )
                    };
                    state.store(
                        if result.is_ok() { DONE } else { FAILED },
                        Ordering::Release,
                    );
                })
                .is_err()
        {
            session.state.store(FAILED, Ordering::Release);
        }
        session
    }
    pub fn switch_output(&self, id: &str) {
        let _ = self.switch.send(id.to_owned());
    }
    pub fn seconds(&self) -> u64 {
        self.frames.load(Ordering::Relaxed) / 48000
    }
    pub fn status(&self) -> u8 {
        self.state.load(Ordering::Acquire)
    }
    pub fn pause(&self) {
        let _ = self
            .state
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |v| match v {
                LIVE => Some(READY),
                READY => Some(LIVE),
                _ => None,
            });
    }
    pub fn update(&self, f: AudioFx) {
        if let Ok(mut p) = self.controls.lock() {
            *p = f;
        }
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        self.state.store(0, Ordering::Release);
    }
}

// Load only from System32 on demand. Pixo must still launch on Windows N
// without the Media Feature Pack. Keep modules loaded for the COM lifetime.
struct Mf {
    open: unsafe extern "system" fn(
        PCWSTR,
        *mut std::ffi::c_void,
        *mut *mut std::ffi::c_void,
    ) -> windows::core::HRESULT,
    format: unsafe extern "system" fn(*mut *mut std::ffi::c_void) -> windows::core::HRESULT,
    shutdown: unsafe extern "system" fn() -> windows::core::HRESULT,
}
impl Mf {
    fn load() -> Win<Self> {
        use windows::core::{s, w};
        use windows::Win32::System::LibraryLoader::*;
        unsafe {
            static DLL: std::sync::OnceLock<Option<(usize, usize)>> = std::sync::OnceLock::new();
            let &(a, b) = DLL
                .get_or_init(|| {
                    let a = LoadLibraryExW(w!("mfplat.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
                        .ok()?;
                    let b =
                        LoadLibraryExW(w!("mfreadwrite.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
                            .ok()?;
                    Some((a.0 as usize, b.0 as usize))
                })
                .as_ref()
                .ok_or_else(Error::empty)?;
            let platform = windows::Win32::Foundation::HMODULE(a as _);
            let read = windows::Win32::Foundation::HMODULE(b as _);
            let startup: unsafe extern "system" fn(u32, u32) -> windows::core::HRESULT =
                std::mem::transmute(
                    GetProcAddress(platform, s!("MFStartup")).ok_or_else(Error::empty)?,
                );
            let format = std::mem::transmute(
                GetProcAddress(platform, s!("MFCreateMediaType")).ok_or_else(Error::empty)?,
            );
            let open = std::mem::transmute(
                GetProcAddress(read, s!("MFCreateSourceReaderFromURL")).ok_or_else(Error::empty)?,
            );
            let shutdown = std::mem::transmute(
                GetProcAddress(platform, s!("MFShutdown")).ok_or_else(Error::empty)?,
            );
            startup(MF_VERSION, 0).ok()?;
            Ok(Self {
                open,
                format,
                shutdown,
            })
        }
    }
    fn reader(&self, path: &std::path::Path) -> Win<IMFSourceReader> {
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !matches!(
            ext.as_str(),
            "wav"
                | "mp3"
                | "m4a"
                | "aac"
                | "wma"
                | "flac"
                | "ogg"
                | "opus"
                | "aif"
                | "aiff"
                | "mp4"
                | "webm"
                | "m4b"
        ) || !path.is_absolute()
            || !path.is_file()
        {
            return Err(Error::empty());
        }
        let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
        unsafe {
            let mut raw = ptr::null_mut();
            (self.open)(PCWSTR(wide.as_ptr()), ptr::null_mut(), &mut raw).ok()?;
            let reader = IMFSourceReader::from_raw(raw);
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            reader.SetStreamSelection(AUDIO, true)?;
            let mut raw = ptr::null_mut();
            (self.format)(&mut raw).ok()?;
            let format = IMFMediaType::from_raw(raw);
            format.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            format.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float)?;
            for (key, val) in [
                (MF_MT_AUDIO_NUM_CHANNELS, 2),
                (MF_MT_AUDIO_SAMPLES_PER_SECOND, 48000),
                (MF_MT_AUDIO_BITS_PER_SAMPLE, 32),
                (MF_MT_AUDIO_BLOCK_ALIGNMENT, 8),
                (MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 384000),
            ] {
                format.SetUINT32(&key, val)?;
            }
            reader.SetCurrentMediaType(AUDIO, None, &format)?;
            check_format(&reader)?;
            Ok(reader)
        }
    }
}
impl Drop for Mf {
    fn drop(&mut self) {
        unsafe {
            let _ = (self.shutdown)();
        }
    }
}
const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;
fn check_format(r: &IMFSourceReader) -> Win<()> {
    unsafe {
        let m = r.GetCurrentMediaType(AUDIO)?;
        if m.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)? != 2
            || m.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)? != 48000
            || m.GetGUID(&MF_MT_SUBTYPE)? != MFAudioFormat_Float
            || m.GetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT)? != 8
        {
            return Err(Error::empty());
        }
    }
    Ok(())
}
fn decode(reader: &IMFSourceReader, q: &mut VecDeque<Frame>) -> Win<bool> {
    unsafe {
        let mut sample = None;
        let mut flags = 0;
        reader.ReadSample(AUDIO, 0, None, Some(&mut flags), None, Some(&mut sample))?;
        if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
            return Err(Error::empty());
        }
        if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
            check_format(reader)?;
        }
        if let Some(s) = sample {
            let b = s.ConvertToContiguousBuffer()?;
            let mut data = ptr::null_mut();
            let mut len = 0;
            b.Lock(&mut data, None, Some(&mut len))?;
            let valid = !data.is_null() && len % 8 == 0 && len <= 8 * 48000;
            if valid {
                for i in 0..len as usize / 8 {
                    q.push_back(ptr::read_unaligned(data.cast::<Frame>().add(i)));
                }
            }
            b.Unlock()?;
            if !valid {
                return Err(Error::empty());
            }
        }
        Ok(flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0)
    }
}
// A short, quiet stereo calibration signal. No asset or network fetch.
#[derive(Default)]
struct Check {
    index: u32,
    noise: u32,
}
impl Check {
    fn fill(&mut self, q: &mut VecDeque<Frame>) -> bool {
        const END: u32 = 30 * 48000;
        let stop = (self.index + 1024).min(END);
        while self.index < stop {
            let t = self.index as f32 / 48000.;
            let fade = ((30. - t).min(t) * 10.).clamp(0., 1.);
            let low = (std::f32::consts::TAU * 72. * t).sin() * 0.055;
            let mid = (std::f32::consts::TAU * 700. * t).sin() * 0.012;
            let env = 0.55 + 0.45 * (t * 4.).cos();
            q.push_back(std::array::from_fn(|_| {
                self.noise = self.noise.wrapping_mul(1664525).wrapping_add(1013904223);
                let air = self.noise as i32 as f32 / i32::MAX as f32 * 0.025;
                fade * (env * (low + mid) + air)
            }));
            self.index += 1;
        }
        self.index == END
    }
}

fn play(
    path: Option<&std::path::Path>,
    output: &str,
    state: &AtomicU8,
    controls: &Mutex<AudioFx>,
    frames: &AtomicU64,
    mut f: AudioFx,
    changes: std::sync::mpsc::Receiver<String>,
) -> Win<()> {
    #[cfg(test)]
    let start = std::time::Instant::now();
    let _com = Com::init()?;
    let mf = path.map(|_| Mf::load()).transpose()?;
    let reader = mf
        .as_ref()
        .zip(path)
        .map(|(m, p)| m.reader(p))
        .transpose()?;
    let mut check = Check::default();
    #[cfg(test)]
    eprintln!("decoder ready {:?}", start.elapsed());
    let devices = enumerator()?;
    let mut output = Stream::open(&devices, output)?;
    #[cfg(test)]
    eprintln!("output ready {:?}", start.elapsed());
    let mut engine = Rack::new(48000, f);
    let mut q = VecDeque::with_capacity(16384);
    let mut end = false;
    let mut playing = false;
    if state
        .compare_exchange(START, LIVE, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Ok(());
    }
    let _priority = AudioPriority::register();
    unsafe {
        let mut render: IAudioRenderClient = output.client.GetService()?;
        loop {
            if let Some(next) = changes.try_iter().last() {
                let replacement = Stream::open(&devices, &next)?;
                render = replacement.client.GetService()?;
                output = replacement;
                playing = false;
            }
            match state.load(Ordering::Acquire) {
                0 => return Ok(()),
                READY => {
                    if playing {
                        output.client.Stop()?;
                        playing = false;
                    }
                    thread::sleep(std::time::Duration::from_millis(20));
                    continue;
                }
                _ => {}
            }
            while !end
                && q.len() < output.capacity as usize
                && state.load(Ordering::Acquire) == LIVE
            {
                end = match &reader {
                    Some(reader) => decode(reader, &mut q)?,
                    None => check.fill(&mut q),
                };
                if end {
                    q.extend(std::iter::repeat_n(
                        [0.; 2],
                        super::engine::LOOKAHEAD + 2400,
                    ));
                }
            }
            if state.load(Ordering::Acquire) != LIVE {
                continue;
            }
            let padding = output.client.GetCurrentPadding()?;
            if end && q.is_empty() && padding == 0 {
                return Ok(());
            }
            let available = output.capacity.saturating_sub(padding).min(q.len() as u32);
            if available > 0 {
                let next = controls.try_lock().ok().map(|g| *g);
                if let Some(next) = next.filter(|n| *n != f) {
                    engine.set(next);
                    f = next;
                }
                let buffer = render.GetBuffer(available)?.cast::<Frame>();
                for i in 0..available as usize {
                    ptr::write_unaligned(
                        buffer.add(i),
                        engine.process(q.pop_front().unwrap_or_default()),
                    );
                }
                render.ReleaseBuffer(available, 0)?;
                frames.fetch_add(available as u64, Ordering::Relaxed);
            }
            if !playing {
                output.client.Start()?;
                playing = true;
            }
            if WaitForSingleObject(output.event.0, 100) == WAIT_FAILED {
                return Err(Error::from_win32());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fixture(PathBuf);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    fn wave(rate: u32, ch: u16, silent: bool) -> Fixture {
        let n = rate / 5;
        let size = n * 2 * ch as u32;
        let mut bytes = b"RIFF".to_vec();
        bytes.extend((size + 36).to_le_bytes());
        bytes.extend(b"WAVEfmt ");
        bytes.extend(16u32.to_le_bytes());
        bytes.extend(1u16.to_le_bytes());
        bytes.extend(ch.to_le_bytes());
        bytes.extend(rate.to_le_bytes());
        bytes.extend((rate * 2 * ch as u32).to_le_bytes());
        bytes.extend((ch * 2).to_le_bytes());
        bytes.extend(16u16.to_le_bytes());
        bytes.extend(b"data");
        bytes.extend(size.to_le_bytes());
        for i in 0..n {
            let v = if silent {
                0
            } else {
                (2000. * (std::f32::consts::TAU * 400. * i as f32 / rate as f32).sin()) as i16
            };
            for _ in 0..ch {
                bytes.extend(v.to_le_bytes());
            }
        }
        let path = std::env::temp_dir().join(format!(
            "pixo-eq-{}-{rate}-{ch}-{silent}.wav",
            std::process::id()
        ));
        use std::io::Write;
        std::fs::File::create_new(&path)
            .unwrap()
            .write_all(&bytes)
            .unwrap();
        Fixture(path)
    }
    #[test]
    fn live_controls_change_the_sound_check() {
        let mut check = Check::default();
        let mut rack = Rack::new(48000, AudioFx::default());
        let mut q = VecDeque::new();
        let mut energy = [0f64; 3];
        for (i, value) in energy.iter_mut().enumerate() {
            let mut f = AudioFx::default();
            if i == 1 {
                f.bands[1] = -12;
                f.bands[2] = -12;
            }
            if i == 2 {
                f.bypass = true;
            }
            rack.set(f);
            check = Check::default();
            for n in 0..36 {
                assert!(!check.fill(&mut q));
                for frame in q.drain(..) {
                    let out = rack.process(frame);
                    if n > 8 {
                        *value += (out[0] as f64).powi(2);
                    }
                }
            }
        }
        assert!(energy[1] < energy[0] * 0.65, "{energy:?}");
        assert!((energy[2] / energy[0] - 1.).abs() < 0.05);
        while !check.fill(&mut q) {
            q.clear();
        }
        assert!(q.back().unwrap()[0].abs() < 0.001);
    }

    #[test]
    fn windows_decodes_local_pcm() {
        let _com = Com::init().unwrap();
        let mf = Mf::load().unwrap();
        for (rate, ch) in [(48000, 2), (44100, 2), (44100, 1)] {
            let file = wave(rate, ch, false);
            let r = mf
                .reader(&file.0)
                .unwrap_or_else(|e| panic!("{rate} {ch}: {e:?}"));
            let mut q = VecDeque::new();
            while !decode(&r, &mut q).unwrap() {}
            assert!((9200..=10000).contains(&q.len()), "{} frames", q.len());
            assert!(q.iter().any(|v| v[0] > 0.02 && v[1] > 0.02));
        }
    }
    #[test]
    #[ignore = "requires a Windows playback endpoint, sends digital silence"]
    fn windows_silent_playback() {
        let _com = Com::init().unwrap();
        let dev = unsafe {
            enumerator()
                .unwrap()
                .GetDefaultAudioEndpoint(eRender, eMultimedia)
                .unwrap()
        };
        let name = unsafe {
            let p = dev.GetId().unwrap();
            let s = p.to_string().unwrap();
            windows::Win32::System::Com::CoTaskMemFree(Some(p.0.cast()));
            s
        };
        let file = wave(44100, 2, true);
        let session = Session::new(file.0.clone(), name, AudioFx::default());
        for _ in 0..800 {
            if session.status() == LIVE {
                break;
            }
            thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(session.status(), LIVE);
        session.pause();
        assert_eq!(session.status(), READY);
        thread::sleep(std::time::Duration::from_millis(45));
        session.pause();
        for _ in 0..800 {
            if session.status() == DONE {
                break;
            }
            thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(session.status(), DONE);
        assert!(session.frames.load(Ordering::Relaxed) >= 9200);
    }
}
