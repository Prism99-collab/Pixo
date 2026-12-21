//! The mixer: the sounds that are playing, added together into the device's own format (its rate, its channels,
//! float). Nothing here touches Windows: the audio thread calls [`Mixer::mix`] for each buffer, the tests and the
//! probe call it with no device at all.

use crate::synth::RATE;
use crate::wav::Pcm;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Where a voice's samples are: an embedded WAV read in place, or a sound made in code (mono, 48 kHz).
pub enum Src {
    Pcm(Pcm<'static>),
    Buf(Arc<[f32]>),
}

impl Src {
    fn rate(&self) -> u32 {
        match self {
            Src::Pcm(p) => p.rate,
            Src::Buf(_) => RATE,
        }
    }

    fn frames(&self) -> usize {
        match self {
            Src::Pcm(p) => p.frames(),
            Src::Buf(b) => b.len(),
        }
    }

    #[inline]
    fn at(&self, i: isize) -> f32 {
        match self {
            Src::Pcm(p) => p.at(i),
            Src::Buf(b) => {
                if i < 0 {
                    0.0
                } else {
                    b.get(i as usize).copied().unwrap_or(0.0)
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// A click, a tick, a key, the face: worth nothing after the action (the device was slow to wake), let go then.
    Ui,
    /// The timer's alarm: always played, however late.
    Alarm,
    /// A notification's sound: always played, but not over another alert still sounding (two in a row say nothing more).
    Alert,
    /// An alert picked in the preferences: heard at once, the one still sounding fades out under it.
    AlertPreview,
    /// An explicit cue audition, isolated from notification and alarm playback.
    Preview,
}

/// A sound to start.
pub struct Play {
    pub src: Src,
    pub gain: f32,
    /// Speed (1 = as recorded): higher is faster and higher-pitched.
    pub pitch: f32,
    pub kind: Kind,
    pub at: Instant,
}

struct Voice {
    src: Src,
    kind: Kind,
    gain: f32,
    pitch: f32,
    /// Where it is, in its own frames.
    pos: f64,
    /// Frames of it heard so far (the device's).
    played: u32,
    /// 1 while it plays; falling to 0 over 5 ms once it's let go early.
    life: f32,
    dying: bool,
}

/// Voices at once. One more than this and the oldest fades out (5 ms) to make room: never a cut.
const MAX_VOICES: usize = 16;
/// A UI sound older than this when the device is finally ready is let go.
const LATE: Duration = Duration::from_millis(90);
/// The soft ceiling's knee: below it nothing is touched (an alert alone plays exactly as recorded).
const KNEE: f32 = 0.9;

#[derive(Default)]
pub struct Mixer {
    voices: Vec<Voice>,
    latest_preview: Option<Instant>,
}

impl Mixer {
    // A partial click must never resume seconds later on another device.
    pub fn output_lost(&mut self) {
        self.voices.retain(|v| matches!(v.kind, Kind::Alert | Kind::Alarm));
    }

    pub fn is_empty(&self) -> bool {
        self.voices.is_empty()
    }

    /// Takes a sound in. `false`: it was let go (too late, or an alert while one still sounds).
    pub fn admit(&mut self, p: Play) -> bool {
        let alert = |v: &Voice| matches!(v.kind, Kind::Alert | Kind::AlertPreview) && !v.dying;
        match p.kind {
            Kind::Ui if p.at.elapsed() > LATE => return false,
            Kind::Preview if p.at.elapsed() > Duration::from_millis(450) => return false,
            Kind::Preview | Kind::AlertPreview => {
                // An older synth job can finish after a newer recorded preview.
                if self.latest_preview.is_some_and(|last| last > p.at) {
                    return false;
                }
                self.latest_preview = Some(p.at);
                for voice in &mut self.voices {
                    if matches!(voice.kind, Kind::Preview | Kind::AlertPreview)
                        || (p.kind == Kind::AlertPreview && voice.kind == Kind::Alert)
                    {
                        voice.dying = true;
                    }
                }
            }
            Kind::Alert if self.voices.iter().any(alert) => return false,
            _ => {}
        }
        if p.src.frames() == 0 || p.gain.is_nan() || p.gain <= 0.0 || p.pitch.is_nan() || p.pitch <= 0.0 {
            return false;
        }
        if self.voices.iter().filter(|v| !v.dying).count() >= MAX_VOICES {
            // the oldest still playing makes room (an alarm or an alert only when nothing else can)
            let oldest = |skip_loud: bool| self.voices.iter().position(|v| !(v.dying || skip_loud && v.kind != Kind::Ui));
            if let Some(i) = oldest(true).or_else(|| oldest(false)) {
                self.voices[i].dying = true;
            }
        }
        self.voices.push(Voice { src: p.src, kind: p.kind, gain: p.gain, pitch: p.pitch, pos: 0.0, played: 0, life: 1.0, dying: false });
        true
    }

    /// The next `out.len() / channels` frames, at `rate`: every voice resampled (4-point Hermite) and added to the
    /// first two channels, 2 ms soft edges at each sound's start and end, a soft ceiling over the sum.
    pub fn mix(&mut self, out: &mut [f32], channels: usize, rate: u32) {
        out.fill(0.0);
        if channels == 0 || rate == 0 {
            return;
        }
        let frames = out.len() / channels;
        let fall = 1.0 / (rate as f32 / 200.0).max(1.0); // 5 ms
        self.voices.retain_mut(|v| {
            let step = v.src.rate() as f64 * v.pitch as f64 / rate as f64;
            let len = v.src.frames() as f64;
            let edge = (rate as f64 / 500.0).min(len / step / 4.0).max(1.0); // 2 ms, or a quarter of a very short sound
            for f in 0..frames {
                if v.pos >= len || v.life <= 0.0 {
                    return false;
                }
                let whole = v.pos.floor();
                let (i, t) = (whole as isize, (v.pos - whole) as f32);
                let s = if t == 0.0 { v.src.at(i) } else { hermite(v.src.at(i - 1), v.src.at(i), v.src.at(i + 1), v.src.at(i + 2), t) };
                let left = (len - v.pos) / step;
                let g = v.gain * v.life * (v.played as f64 / edge).min(1.0) as f32 * (left / edge).min(1.0) as f32;
                out[f * channels] += s * g;
                if channels > 1 {
                    out[f * channels + 1] += s * g;
                }
                v.pos += step;
                v.played += 1;
                if v.dying {
                    v.life -= fall;
                }
            }
            v.pos < len && v.life > 0.0
        });
        for x in out.iter_mut() {
            *x = ceiling(*x);
        }
    }
}

/// 4-point, 3rd-order Hermite: `b` at t = 0, `c` at t = 1.
#[inline]
fn hermite(a: f32, b: f32, c: f32, d: f32, t: f32) -> f32 {
    let c1 = 0.5 * (c - a);
    let c2 = a - 2.5 * b + 2.0 * c - 0.5 * d;
    let c3 = 0.5 * (d - a) + 1.5 * (b - c);
    ((c3 * t + c2) * t + c1) * t + b
}

/// Several sounds at once never clip: untouched up to the knee, then bent smoothly towards ±1 (never past it).
/// (The C# switched to tanh above 0.6, a jump from 0.6 down to 0.54 at that point: a crackle on loud moments.)
#[inline]
fn ceiling(x: f32) -> f32 {
    let a = x.abs();
    if a <= KNEE {
        x
    } else if a.is_finite() {
        (KNEE + (1.0 - KNEE) * ((a - KNEE) / (1.0 - KNEE)).tanh()).copysign(x)
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(buf: Vec<f32>, kind: Kind) -> Play {
        Play { src: Src::Buf(buf.into()), gain: 1.0, pitch: 1.0, kind, at: Instant::now() }
    }

    fn render(m: &mut Mixer, channels: usize, rate: u32) -> Vec<f32> {
        let mut all = Vec::new();
        let mut block = vec![0.0f32; 480 * channels];
        while !m.is_empty() {
            m.mix(&mut block, channels, rate);
            all.extend_from_slice(&block);
        }
        all
    }

    fn wav(rate: u32, samples: &[i16]) -> &'static [u8] {
        let mut o = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
        o.extend_from_slice(&rate.to_le_bytes());
        o.extend_from_slice(&(rate * 2).to_le_bytes());
        o.extend_from_slice(b"\x02\0\x10\0data");
        o.extend_from_slice(&(samples.len() as u32 * 2).to_le_bytes());
        samples.iter().for_each(|s| o.extend_from_slice(&s.to_le_bytes()));
        o.leak()
    }

    #[test]
    fn the_same_rate_is_a_copy_with_soft_edges() {
        let src: Vec<f32> = (0..4800).map(|i| 0.5 * (i as f32 * 0.02).sin() + 0.25).collect();
        let mut m = Mixer::default();
        assert!(m.admit(play(src.clone(), Kind::Ui)));
        let out = render(&mut m, 2, 48_000);
        assert_eq!(out[0], 0.0); // (it starts on 0.25: without the edge, a click)
        assert!(out[2 * 4799].abs() < 0.01);
        for i in 96..4800 - 96 {
            assert_eq!((out[2 * i], out[2 * i + 1]), (src[i], src[i]), "frame {i}");
        }
        assert!(out[2 * 4800..].iter().all(|v| *v == 0.0));
    }

    #[test]
    fn a_lower_rate_file_comes_out_at_the_devices_rate() {
        // 1 kHz at 24 kHz, heard on a 48 kHz and on a 44.1 kHz device
        let src: Vec<i16> = (0..2400).map(|i| ((i as f64 * 2.0 * std::f64::consts::PI * 1000.0 / 24_000.0).sin() * 16384.0) as i16).collect();
        for rate in [48_000u32, 44_100] {
            let mut m = Mixer::default();
            m.admit(Play { src: Src::Pcm(crate::wav::parse(wav(24_000, &src)).unwrap()), gain: 1.0, pitch: 1.0, kind: Kind::Ui, at: Instant::now() });
            let out = render(&mut m, 1, rate);
            let n = rate as usize / 10;
            assert!((out.iter().rposition(|v| *v != 0.0).unwrap() as isize - n as isize).abs() <= 2);
            let worst = (200..n - 200).map(|i| (out[i] - 0.5 * (i as f64 * 2.0 * std::f64::consts::PI * 1000.0 / rate as f64).sin() as f32).abs()).fold(0.0f32, f32::max);
            assert!(worst < 0.003, "{rate} Hz: off by {worst}");
        }
    }

    #[test]
    fn newest_preview_wins_without_cutting_into_the_alarm() {
        let mut m = Mixer::default();
        assert!(m.admit(play(vec![0.1; 4800], Kind::Alarm)));
        let mut delayed = play(vec![0.1; 4800], Kind::Preview);
        delayed.at -= std::time::Duration::from_millis(20);
        for _ in 0..2 {
            assert!(m.admit(play(vec![0.1; 4800], Kind::Preview)));
        }
        assert!(!m.admit(delayed));
        assert!(!m.voices[0].dying);
        assert!(m.voices[1].dying);
        assert!(!m.voices[2].dying);
    }

    #[test]
    fn pitch_is_speed() {
        let mut m = Mixer::default();
        m.admit(Play { pitch: 2.0, ..play(vec![0.1; 4800], Kind::Ui) });
        let out = render(&mut m, 1, 48_000);
        assert_eq!(out.iter().rposition(|v| *v != 0.0).unwrap(), 2399); // twice as fast: half as long
    }

    #[test]
    fn many_at_once_stay_under_the_ceiling() {
        let mut m = Mixer::default();
        for _ in 0..40 {
            m.admit(play(vec![0.9; 2000], Kind::Ui));
        }
        assert_eq!(m.voices.iter().filter(|v| !v.dying).count(), MAX_VOICES);
        let out = render(&mut m, 6, 48_000);
        assert!(out.iter().all(|v| v.is_finite() && v.abs() <= 1.0));
        assert!(out.chunks(6).all(|f| f[2..].iter().all(|v| *v == 0.0))); // only the front pair
        // the ceiling: nothing changes below the knee, no jump at it, never past 1
        assert_eq!(ceiling(0.5), 0.5);
        assert!((ceiling(KNEE + 1e-4) - KNEE).abs() < 2e-4);
        assert!(ceiling(50.0) <= 1.0 && ceiling(-50.0) >= -1.0);
        assert_eq!(ceiling(f32::NAN), 0.0);
    }

    #[test]
    fn output_change_discards_partial_ui_sounds_but_keeps_alerts() {
        let mut m = Mixer::default();
        let late = Instant::now() - Duration::from_millis(150);
        assert!(!m.admit(Play { at: late, ..play(vec![0.1; 4800], Kind::Ui) }));
        for kind in [Kind::Ui, Kind::Alarm, Kind::Alert] {
            assert!(m.admit(play(vec![0.1; 4800], kind)));
        }
        m.mix(&mut [0.; 480], 1, 48_000);
        m.output_lost();
        assert_eq!(m.voices.iter().map(|v| v.kind).collect::<Vec<_>>(), [Kind::Alarm, Kind::Alert]);
    }

    #[test]
    fn late_clicks_go_alerts_and_alarms_stay() {
        let old = Instant::now() - Duration::from_secs(2);
        let mut m = Mixer::default();
        assert!(!m.admit(Play { at: old, ..play(vec![0.1; 100], Kind::Ui) }));
        assert!(m.admit(Play { at: old, ..play(vec![0.1; 100], Kind::Alarm) }));
        assert!(m.admit(Play { at: old, ..play(vec![0.1; 9600], Kind::Alert) }));
        assert!(!m.admit(play(vec![0.1; 9600], Kind::Alert))); // one still sounding
        assert!(m.admit(play(vec![0.1; 9600], Kind::AlertPreview))); // picked in the preferences: the first fades out
        let mut block = vec![0.0f32; 480];
        m.mix(&mut block, 1, 48_000);
        assert_eq!(m.voices.iter().filter(|v| v.kind == Kind::Alert).count(), 0);
        assert!(!m.admit(play(Vec::new(), Kind::Alarm)));
        assert!(!m.admit(Play { gain: f32::NAN, ..play(vec![0.1; 10], Kind::Alarm) }));
    }

    #[test]
    fn a_stolen_voice_fades_and_never_jumps() {
        let mut m = Mixer::default();
        m.admit(play(vec![0.5; 48_000], Kind::Ui));
        let mut block = vec![0.0f32; 480];
        m.mix(&mut block, 1, 48_000);
        m.voices[0].dying = true;
        let out = render(&mut m, 1, 48_000);
        let gone = out.iter().position(|v| *v == 0.0).unwrap();
        assert!((230..=250).contains(&gone), "faded over {gone} frames"); // 5 ms
        assert!(out.windows(2).all(|w| (w[0] - w[1]).abs() < 0.01));
    }
}
