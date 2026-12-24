//! In-memory, mono 16 kHz speech input. No microphone is opened until the user starts dictation.
use super::*;
fn sample(bytes: &[u8], float: bool) -> f32 {
    match bytes {
        [a, b, c, d] if float => f32::from_le_bytes([*a, *b, *c, *d]),
        [a, b, c, d] => i32::from_le_bytes([*a, *b, *c, *d]) as f32 / 2147483648.,
        [a, b, c] => i32::from_le_bytes([0, *a, *b, *c]) as f32 / 2147483648.,
        [a, b] => i16::from_le_bytes([*a, *b]) as f32 / 32768.,
        _ => 0.,
    }
}
#[derive(Default)]
struct Encoder {
    phase: u32,
    sum: f32,
    count: u32,
    samples: Vec<i16>,
}
impl Encoder {
    fn push(&mut self, f: Format, bytes: &[u8]) {
        let n = (f.bits / 8) as usize;
        for frame in bytes.chunks_exact(f.block) {
            let value = frame
                .chunks_exact(n)
                .map(|b| sample(b, f.float))
                .sum::<f32>()
                / (f.block / n) as f32;
            self.sum += value;
            self.count += 1;
            self.phase += 16000;
            while self.phase >= f.rate {
                let avg = if self.count == 0 {
                    value
                } else {
                    self.sum / self.count as f32
                };
                self.samples.push((avg.clamp(-1., 1.) * 32767.) as i16);
                self.phase -= f.rate;
                self.sum = 0.;
                self.count = 0;
            }
        }
    }
    fn wav(self) -> Vec<u8> {
        let size = (self.samples.len() * 2) as u32;
        let mut out = Vec::with_capacity(size as usize + 44);
        out.extend(b"RIFF");
        out.extend((size + 36).to_le_bytes());
        out.extend(b"WAVEfmt ");
        out.extend(16u32.to_le_bytes());
        out.extend(1u16.to_le_bytes());
        out.extend(1u16.to_le_bytes());
        out.extend(16000u32.to_le_bytes());
        out.extend(32000u32.to_le_bytes());
        out.extend(2u16.to_le_bytes());
        out.extend(16u16.to_le_bytes());
        out.extend(b"data");
        out.extend(size.to_le_bytes());
        for v in self.samples {
            out.extend(v.to_le_bytes());
        }
        out
    }
}
/// Call only from a worker thread. Finish returns captured sound, cancel discards it.
pub fn dictate(finish: &AtomicBool, cancel: &AtomicBool) -> Result<Vec<u8>, String> {
    dictate_metered(finish, cancel, |_| {})
}

/// Share the peak already computed for speech detection without opening a second stream.
pub fn dictate_metered(finish: &AtomicBool, cancel: &AtomicBool, mut meter: impl FnMut(f32)) -> Result<Vec<u8>, String> {
    let _com = Com::init();
    if cancel.load(Ordering::Acquire) {
        return Err("Cancelled".into());
    }
    let mic = enumerator()
        .and_then(|en| Capture::open(&en))
        .map_err(|_| "Check your microphone and Windows microphone access.")?;
    let f = mic.format;
    if !matches!(f.bits, 16 | 24 | 32)
        || f.rate < 8000
        || f.block % (f.bits / 8) as usize != 0
        || f.float && f.bits != 32
    {
        return Err("Unsupported microphone format".into());
    }
    let mut encoder = Encoder::default();
    unsafe {
        mic.client
            .Start()
            .map_err(|_| "Could not start the microphone")?;
    }
    let start = Instant::now();
    let mut voiced = 0u32;
    let mut last = Instant::now();
    while start.elapsed() < Duration::from_secs(60)
        && !finish.load(Ordering::Acquire)
        && !cancel.load(Ordering::Acquire)
    {
        mic.read(|bytes, frames| {
            let amplitude = peak(bytes, &f);
            meter(amplitude);
            if amplitude > 0.012 {
                voiced += frames;
                last = Instant::now();
            }
            encoder.push(f, bytes);
            Ok(())
        })
        .map_err(|_| "Microphone disconnected")?;
        if voiced > f.frames(100) && last.elapsed() > Duration::from_millis(1300) {
            break;
        }
        if voiced == 0 && start.elapsed() > Duration::from_secs(8) {
            break;
        }
    }
    if cancel.load(Ordering::Acquire) {
        return Err("Cancelled".into());
    }
    if voiced < f.frames(80) {
        return Err("No speech detected".into());
    }
    Ok(encoder.wav())
}
#[test]
fn stereo_to_speech_handles_packet_boundaries() {
    for rate in [44100, 48000, 16000] {
        let mut e = Encoder::default();
        let f = Format {
            rate,
            block: 8,
            float: true,
            bits: 32,
        };
        let packet = [0.25f32.to_le_bytes(), 0.75f32.to_le_bytes()]
            .concat()
            .repeat((rate / 100) as usize);
        for _ in 0..100 {
            e.push(f, &packet);
        }
        let wav = e.wav();
        assert_eq!(wav.len(), 32044);
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(i16::from_le_bytes([wav[44], wav[45]]), 16383);
    }
}
