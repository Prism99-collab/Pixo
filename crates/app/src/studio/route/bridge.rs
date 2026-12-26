//! Monitor a user-selected render endpoint through a different render endpoint.
//! There is no file, microphone, network, or default-device fallback here.
use super::*;

const PRIME: usize = 960;
const MAX: usize = 4800;

struct Queue {
    data: VecDeque<Frame>,
    ready: bool,
    phase: f32,
}
impl Queue {
    fn new() -> Self {
        Self {
            data: VecDeque::with_capacity(MAX),
            ready: false,
            phase: 0.,
        }
    }
    fn reset(&mut self) {
        self.data.clear();
        self.ready = false;
        self.phase = 0.;
    }
    fn push(&mut self, frame: Frame) {
        if self.data.len() == MAX {
            self.data.drain(..MAX - PRIME);
            self.phase = 0.;
        }
        self.data.push_back(frame);
    }
    fn rate(&mut self) -> f32 {
        if !self.ready && self.data.len() >= PRIME {
            self.ready = true;
        }
        // Independent hardware clocks drift. Nudge interpolation instead of
        // dropping a whole packet when one clock is a few ppm faster.
        let error = self.data.len() as f32 - 1440.;
        1. + (error / 1_000_000.).clamp(-0.001, 0.001)
    }
    fn next(&mut self, rate: f32) -> Frame {
        if !self.ready {
            return [0.; 2];
        }
        if self.data.len() < 2 {
            self.reset();
            return [0.; 2];
        }
        let [a, b] = [self.data[0], self.data[1]];
        let out = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * self.phase);
        self.phase += rate;
        while self.phase >= 1. {
            self.data.pop_front();
            self.phase -= 1.;
        }
        out
    }
    fn drain_capture(&mut self, capture: &IAudioCaptureClient) -> Win<()> {
        for _ in 0..16 {
            if unsafe { capture.GetNextPacketSize()? } == 0 {
                break;
            }
            let (mut data, mut count, mut flags) = (ptr::null_mut(), 0, 0);
            unsafe {
                capture.GetBuffer(&mut data, &mut count, &mut flags, None, None)?;
            }
            if count == 0 {
                break;
            }
            let silent = data.is_null() || flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
            for i in 0..count as usize {
                let frame = if silent {
                    [0.; 2]
                } else {
                    // Successful Initialize negotiated interleaved float stereo.
                    unsafe { ptr::read_unaligned(data.cast::<Frame>().add(i)) }
                };
                self.push(frame);
            }
            unsafe {
                capture.ReleaseBuffer(count)?;
            }
        }
        Ok(())
    }
}
fn peak(frame: Frame) -> f32 {
    frame[0].abs().max(frame[1].abs()).min(1.)
}
pub(super) fn run(
    input: &str,
    output: &str,
    state: &AtomicU8,
    controls: &Mutex<AudioFx>,
    frames: &AtomicU64,
    levels: &AtomicU64,
    mut fx: AudioFx,
) -> Win<()> {
    let _com = Com::init()?;
    let api = enumerator()?;
    let src = Stream::endpoint(&api, input, true)?;
    let dst = Stream::open(&api, output)?;
    let capture: IAudioCaptureClient = unsafe { src.client.GetService()? };
    let render: IAudioRenderClient = unsafe { dst.client.GetService()? };
    let mut rack = Rack::new(48000, fx);
    let mut queue = Queue::new();
    let mut meter = [0f32; 2];
    let mut playing = false;
    let mut tail = 0usize;
    let mut stalled = 0u32;
    if state
        .compare_exchange(START, LIVE, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return Ok(());
    }
    let _priority = AudioPriority::register();
    loop {
        match state.load(Ordering::Acquire) {
            0 => return Ok(()),
            READY => {
                if playing {
                    unsafe {
                        dst.client.Stop()?;
                        src.client.Stop()?;
                        dst.client.Reset()?;
                        src.client.Reset()?;
                    }
                    queue.reset();
                    levels.store(0, Ordering::Relaxed);
                    meter = [0.; 2];
                    rack = Rack::new(48000, fx);
                    playing = false;
                }
                thread::sleep(std::time::Duration::from_millis(20));
                continue;
            }
            _ => {}
        }
        if !playing {
            unsafe {
                src.client.Start()?;
            }
        }
        let before = queue.data.len();
        queue.drain_capture(&capture)?;
        // Windows stops producing packets when the last app goes idle.
        // Drain a short final packet instead of replaying it after a long pause.
        if before > 0 && before == queue.data.len() && !queue.ready {
            stalled += 1;
            if stalled >= 3 {
                queue.ready = true;
            }
        } else {
            stalled = 0;
        }
        if let Some(next) = controls.try_lock().ok().map(|g| *g).filter(|n| *n != fx) {
            rack.set(next);
            fx = next;
        }
        let n = dst
            .capacity
            .saturating_sub(unsafe { dst.client.GetCurrentPadding()? });
        if n > 0 {
            let rate = queue.rate();
            let to = unsafe { render.GetBuffer(n)? }.cast::<Frame>();
            meter = meter.map(|x| x * 0.91);
            for i in 0..n as usize {
                let dry = queue.next(rate);
                // Allow pitch delay, filters and the limiter to settle. Once silent,
                // skip all filters until the source sends nonzero samples again.
                if dry != [0.; 2] {
                    tail = 24000;
                }
                let wet = if tail > 0 {
                    tail -= 1;
                    rack.process(dry)
                } else {
                    [0.; 2]
                };
                meter[0] = meter[0].max(peak(dry));
                meter[1] = meter[1].max(peak(wet));
                unsafe {
                    ptr::write_unaligned(to.add(i), wet);
                }
            }
            unsafe {
                // Integration tests must never replay an existing system mix.
                let flags = if cfg!(test) {
                    AUDCLNT_BUFFERFLAGS_SILENT.0 as u32
                } else {
                    0
                };
                render.ReleaseBuffer(n, flags)?;
            }
            levels.store(
                u64::from(meter[0].to_bits()) | (u64::from(meter[1].to_bits()) << 32),
                Ordering::Relaxed,
            );
            frames.fetch_add(n as u64, Ordering::Relaxed);
        }
        if !playing {
            unsafe {
                dst.client.Start()?;
            }
            playing = true;
        }
        match unsafe { WaitForSingleObject(dst.event.0, 2000) } {
            WAIT_FAILED => return Err(Error::from_win32()),
            windows::Win32::Foundation::WAIT_OBJECT_0 => (),
            _ => return Err(Error::empty()),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_and_restarts_in_silence() {
        let mut q = Queue::new();
        for _ in 0..MAX * 3 {
            q.push([0.25, -0.5]);
        }
        assert!(q.data.len() <= MAX);
        let rate = q.rate();
        assert_eq!(q.next(rate), [0.25, -0.5]);
        for _ in 0..MAX + 50 {
            q.next(rate);
        }
        assert_eq!(q.next(rate), [0.; 2]);
        assert!(!q.ready);
    }
    #[test]
    fn same_output_cannot_loop() {
        let s = Session::bridge("id".into(), "ID".into(), AudioFx::default());
        assert_eq!(s.status(), FAILED);
    }
    #[test]
    #[ignore = "Check Windows endpoint negotiation without starting capture"]
    fn endpoints() {
        let _com = Com::init().unwrap();
        let api = enumerator().unwrap();
        unsafe {
            let list = api
                .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
                .unwrap();
            let count = list.GetCount().unwrap();
            let mut usable = 0;
            for i in 0..count {
                let raw = list.Item(i).unwrap().GetId().unwrap();
                let id = raw.to_string().unwrap();
                windows::Win32::System::Com::CoTaskMemFree(Some(raw.0.cast()));
                match Stream::endpoint(&api, &id, true) {
                    Ok(src) => {
                        let _: IAudioCaptureClient = src.client.GetService().unwrap();
                        usable += 1;
                    }
                    Err(e) => eprintln!("endpoint {i} {:?}", e.code()),
                }
            }
            eprintln!("{usable} / {count} loopback formats negotiated");
            assert!(usable >= 1);
        }
    }

    #[test]
    #[ignore = "requires two Windows outputs; test renderer always submits silence"]
    fn windows_live_route() {
        let _com = Com::init().unwrap();
        let api = enumerator().unwrap();
        let get_id = |d: IMMDevice| unsafe {
            let raw = d.GetId().unwrap();
            let result = raw.to_string().unwrap();
            windows::Win32::System::Com::CoTaskMemFree(Some(raw.0.cast()));
            result
        };
        let dst = get_id(unsafe { api.GetDefaultAudioEndpoint(eRender, eMultimedia).unwrap() });
        let list = unsafe {
            api.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
                .unwrap()
        };
        let src = (0..unsafe { list.GetCount().unwrap() })
            .map(|i| get_id(unsafe { list.Item(i).unwrap() }))
            .find(|id| *id != dst)
            .unwrap();
        let session = Session::bridge(src, dst, AudioFx::default());
        for _ in 0..500 {
            if session.frames.load(Ordering::Relaxed) >= 4800 || session.status() == FAILED {
                break;
            }
            thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(session.status(), LIVE);
        assert!(session.frames.load(Ordering::Relaxed) >= 4800);
        session.update(AudioFx {
            bass: 4,
            ..Default::default()
        });
        let state = session.state.clone();
        drop(session);
        for _ in 0..100 {
            if state.load(Ordering::Acquire) == DONE {
                break;
            }
            thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(state.load(Ordering::Acquire), DONE);
    }
}
