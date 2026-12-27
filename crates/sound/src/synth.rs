//! The interface sounds made in code: felt mallets on wood, music-box bells and breaths of air (the "warm" set),
//! and a soft 80s synth (the "synth" set, Dusk's own). All mono at 48 kHz, made once when first asked for.

use std::f64::consts::PI;

pub const RATE: u32 = 48_000;
const R: f64 = RATE as f64;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cue {
    Tap,
    Pick,
    On,
    Off,
    Copy,
    Pin,
    Unpin,
    Eat,
    Clear,
    Done,
    Oops,
    Nothing,
    Snap,
    Timer,
    Love,
    Spin,
    Hush,
    Open,
    Start,
    Pause,
    Reset,
    Press,
    Scan,
    Page,
    Tab,
    Undo,
}

impl Cue {
    pub const ALL: [Cue; 26] = [
        Cue::Tap,
        Cue::Pick,
        Cue::On,
        Cue::Off,
        Cue::Copy,
        Cue::Pin,
        Cue::Unpin,
        Cue::Eat,
        Cue::Clear,
        Cue::Done,
        Cue::Oops,
        Cue::Nothing,
        Cue::Snap,
        Cue::Timer,
        Cue::Love,
        Cue::Spin,
        Cue::Hush,
        Cue::Open,
        Cue::Start,
        Cue::Pause,
        Cue::Reset,
        Cue::Press,
        Cue::Scan,
        Cue::Page,
        Cue::Tab,
        Cue::Undo,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Cue::Tap => "Tap",
            Cue::Pick => "Pick",
            Cue::On => "On",
            Cue::Off => "Off",
            Cue::Copy => "Copy",
            Cue::Pin => "Pin",
            Cue::Unpin => "Unpin",
            Cue::Eat => "Eat",
            Cue::Clear => "Clear",
            Cue::Done => "Done",
            Cue::Oops => "Oops",
            Cue::Nothing => "Nothing",
            Cue::Snap => "Snap",
            Cue::Timer => "Timer",
            Cue::Love => "Love",
            Cue::Spin => "Spin",
            Cue::Hush => "Hush",
            Cue::Open => "Open",
            Cue::Start => "Start",
            Cue::Pause => "Pause",
            Cue::Reset => "Reset",
            Cue::Press => "Press",
            Cue::Scan => "Scan",
            Cue::Page => "Page",
            Cue::Tab => "Tab",
            Cue::Undo => "Undo",
        }
    }

    pub fn from_name(name: &str) -> Option<Cue> {
        Cue::ALL.into_iter().find(|c| c.name() == name)
    }
}

/// A key typed in one of Pixo's boxes (and Caps Lock turning on or off).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Letter,
    Space,
    Back,
    Enter,
    CapsOn,
    CapsOff,
}

/// Small, fast noise (the same every run: a sound is the same each time it's made).
pub struct Rng(pub u32);

impl Rng {
    /// 0..1
    pub fn next(&mut self) -> f64 {
        let mut x = self.0.max(1);
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        (x >> 8) as f64 / (1u32 << 24) as f64
    }
}

// notes (Hz): the warm middle of the keyboard
const F4: f64 = 349.2;
const G4: f64 = 392.0;
const A4: f64 = 440.0;
const C5: f64 = 523.3;
const D5: f64 = 587.3;
const E5: f64 = 659.3;
const G5: f64 = 784.0;
const A5: f64 = 880.0;
const B5: f64 = 987.8;
const C6: f64 = 1046.5;
const E6: f64 = 1318.5;
const G6: f64 = 1568.0;

/// The warm set's sound for a cue.
pub fn warm(c: Cue) -> Vec<f32> {
    let mut b = Buf::new();
    match c {
        Cue::Tap => b.mallet(0.0, A5, 0.05, 0.5, 0.35),
        Cue::Press => {
            b.mallet(0.0, E5, 0.07, 0.6, 0.45);
            b.mallet(0.012, E5 * 2.0, 0.03, 0.12, 0.25);
        }
        Cue::Pick => {
            b.mallet(0.0, E5, 0.11, 0.65, 0.25);
            b.mallet(0.06, B5, 0.2, 0.7, 0.25);
        }
        Cue::On => {
            b.swell(0.0, C5, G5, 0.11, 0.6, false);
            b.mallet(0.07, C6, 0.16, 0.3, 0.25);
        }
        Cue::Off => b.swell(0.0, G5, C5, 0.12, 0.55, false),
        Cue::Copy => {
            b.mallet(0.0, G5, 0.05, 0.5, 0.4);
            b.mallet(0.055, C6, 0.06, 0.45, 0.4);
        }
        Cue::Pin => {
            b.bell(0.0, C6, 0.35, 0.4);
            b.bell(0.06, E6, 0.35, 0.35);
            b.bell(0.12, G6, 0.5, 0.32);
        }
        Cue::Unpin => {
            b.bell(0.0, G5, 0.25, 0.4);
            b.bell(0.07, D5, 0.3, 0.35);
        }
        // nom-nom
        Cue::Eat => {
            b.swell(0.0, A5, D5, 0.08, 0.7, true);
            b.swell(0.11, G5, C5, 0.08, 0.65, true);
        }
        Cue::Clear => {
            b.air(0.0, 700.0, 2600.0, 0.26, 0.45);
            b.bell(0.22, G5, 0.7, 0.45);
            b.bell(0.22, C6, 0.6, 0.2);
        }
        // a warm major chord, rolled
        Cue::Done => {
            b.bell(0.0, G5, 0.8, 0.55);
            b.bell(0.08, C6, 1.0, 0.6);
            b.bell(0.16, E6, 1.0, 0.35);
        }
        // a gentle minor fall
        Cue::Oops => {
            b.mallet(0.0, A4 * 1.5, 0.14, 0.55, 0.25);
            b.mallet(0.13, F4 * 1.5, 0.26, 0.5, 0.25);
        }
        Cue::Nothing => b.swell(0.0, D5, G5, 0.17, 0.5, true), // "hm?"
        Cue::Snap => {
            b.air(0.0, 1800.0, 2600.0, 0.035, 0.8);
            b.air(0.065, 1500.0, 2300.0, 0.045, 0.6);
        }
        // a little music box: up the chord and home again, softer the second time
        Cue::Timer => {
            for (t, f, v) in [(0.0, C5, 0.6), (0.16, E5, 0.6), (0.32, G5, 0.6), (0.48, C6, 0.7), (0.9, G5, 0.4), (1.06, C6, 0.45)] {
                b.bell(t, f, 1.1, v);
            }
        }
        Cue::Love => {
            b.bell(0.0, E5, 0.55, 0.45);
            b.bell(0.12, A5, 0.7, 0.5);
            b.bell(0.24, C6 * 1.06, 0.7, 0.25);
        }
        Cue::Spin => {
            b.swell(0.0, G4, G6, 0.34, 0.4, true);
            b.bell(0.3, C6, 0.5, 0.35);
        }
        Cue::Hush => b.air(0.0, 2200.0, 1200.0, 0.24, 0.35), // "shhh"
        Cue::Open => b.air(0.0, 600.0, 1700.0, 0.16, 0.3),
        // off it goes
        Cue::Start => {
            b.mallet(0.0, C5, 0.12, 0.55, 0.25);
            b.mallet(0.07, G5, 0.2, 0.6, 0.25);
            b.bell(0.13, C6, 0.4, 0.2);
        }
        Cue::Pause => {
            b.mallet(0.0, G5, 0.1, 0.5, 0.25);
            b.mallet(0.07, D5, 0.18, 0.5, 0.25);
        }
        Cue::Reset => {
            b.air(0.0, 1500.0, 600.0, 0.12, 0.35);
            b.mallet(0.09, C5, 0.16, 0.5, 0.25);
        }
        // a soft look around
        Cue::Page => b.air(0., 540., 1450., 0.096, 0.5),
        Cue::Tab => b.mallet(0., 840., 0.035, 0.6, 0.14),
        Cue::Undo => b.swell(0., 380., 660., 0.068, 0.55, true),
        Cue::Scan => {
            b.air(0.0, 500.0, 1400.0, 0.3, 0.22);
            b.bell(0.18, E6, 0.4, 0.12);
        }
    }
    let peak = match c {
        Cue::Tap | Cue::Copy | Cue::Press => 0.085,
        Cue::Timer | Cue::Done => 0.16,
        Cue::Scan | Cue::Open => 0.07,
        _ => 0.12,
    };
    finish(&b.s, peak)
}

/// The synth set: a soft, chorused pluck, a warm pad that swells, and a gold sting of rising notes for things done.
/// Only the cues that carry it (`None`: that cue keeps its usual sound).
pub fn synth(c: Cue) -> Option<Vec<f32>> {
    let n = |semis: i32| 440.0 * 2f64.powf(semis as f64 / 12.0); // semitones from A4
    let mut b = Buf::new();
    match c {
        Cue::Tap | Cue::Press => b.pluck(0.0, n(7), 0.16, 0.5), // E5
        // C5 → G5
        Cue::Pick => {
            b.pluck(0.0, n(3), 0.14, 0.42);
            b.pluck(0.06, n(10), 0.18, 0.45);
        }
        // up a fifth
        Cue::On => {
            b.pluck(0.0, n(0), 0.14, 0.4);
            b.pluck(0.07, n(7), 0.2, 0.45);
        }
        // down
        Cue::Off => {
            b.pluck(0.0, n(7), 0.14, 0.4);
            b.pluck(0.07, n(0), 0.2, 0.4);
        }
        Cue::Copy => {
            b.pluck(0.0, n(12), 0.1, 0.32);
            b.pluck(0.07, n(12), 0.14, 0.36);
        }
        Cue::Pin => {
            b.pluck(0.0, n(12), 0.12, 0.3);
            b.pluck(0.06, n(16), 0.12, 0.3);
            b.pluck(0.12, n(19), 0.22, 0.34);
        }
        Cue::Open => {
            b.pad(0.0, &[n(-12), n(-5), n(0), n(4)], 0.55, 0.3, 0.16);
            b.pluck(0.05, n(16), 0.3, 0.18);
        }
        // the sting: a pad under four rising notes, the last one held, a sparkle on top
        Cue::Done => {
            b.pad(0.0, &[n(-9), n(-5), n(-2)], 0.9, 0.26, 0.05);
            b.pluck(0.0, n(3), 0.2, 0.45);
            b.pluck(0.09, n(7), 0.2, 0.45);
            b.pluck(0.18, n(10), 0.2, 0.45);
            b.pluck(0.27, n(15), 0.55, 0.5);
            b.pluck(0.36, n(22), 0.4, 0.16);
        }
        // a minor drop
        Cue::Oops => {
            b.pluck(0.0, n(3), 0.16, 0.4);
            b.pluck(0.09, n(-1), 0.26, 0.4);
        }
        _ => return None,
    }
    Some(finish(&b.s, if c == Cue::Done { 0.16 } else if c == Cue::Open { 0.07 } else { 0.09 }))
}

/// A key's click: the recorded tick a little higher or lower, its top softened (a phone's key is a soft, round
/// tick). Letters come in three slightly different ones, so fast typing never sounds like a machine.
pub fn key(click: &[f32], k: Key, variant: u8) -> Vec<f32> {
    let (rate, vol) = match k {
        Key::Letter => ([1.0, 1.045, 0.965][variant as usize % 3], 0.42),
        Key::Space => (0.86, 0.48),
        Key::Back => (0.8, 0.4),
        Key::Enter => (0.74, 0.5),
        Key::CapsOn => (1.18, 0.34),
        Key::CapsOff => (0.92, 0.34),
    };
    let mut s = pitch(click, rate);
    let (mut lp, k) = (0.0f64, 1.0 - (-2.0 * PI * 3600.0 / R).exp());
    for x in &mut s {
        lp += (*x as f64 - lp) * k;
        *x = (lp * vol) as f32;
    }
    s
}

/// The same sound, faster or slower (higher or lower).
pub fn pitch(x: &[f32], rate: f64) -> Vec<f32> {
    let n = (x.len() as f64 / rate) as usize;
    (0..n)
        .map(|i| {
            let t = i as f64 * rate;
            let k = t as usize;
            let f = (t - k as f64) as f32;
            match (x.get(k), x.get(k + 1)) {
                (Some(a), Some(b)) => a * (1.0 - f) + b * f,
                (Some(a), None) => *a,
                _ => 0.0,
            }
        })
        .collect()
}

/// Finishing touches: no rumble (high-pass ~180 Hz), the harsh top softened (~5.5 kHz), a small warm room,
/// levelled to a quiet peak, never a hard edge.
pub fn finish(s: &[f32], peak: f64) -> Vec<f32> {
    if s.is_empty() {
        return Vec::new();
    }
    let rate = RATE as usize;
    let mut buf: Vec<f64> = s.iter().map(|v| *v as f64).collect();
    buf.resize(s.len() + rate * 22 / 100, 0.0);
    for _ in 0..2 {
        let (a, mut px, mut py) = ((-2.0 * PI * 180.0 / R).exp(), 0.0, 0.0);
        for v in &mut buf {
            let y = a * (py + *v - px);
            px = *v;
            py = y;
            *v = y;
        }
    }
    for _ in 0..2 {
        let (mut lp, k) = (0.0, 1.0 - (-2.0 * PI * 5500.0 / R).exp());
        for v in &mut buf {
            lp += (*v - lp) * k;
            *v = lp;
        }
    }
    // a small warm room: early reflections, each one darker than the last
    let dry = buf.clone();
    for (t, (ms, gain)) in [(17, 0.16), (29, 0.12), (43, 0.09), (61, 0.065), (89, 0.045), (127, 0.03)].into_iter().enumerate() {
        let tap = rate * ms / 1000;
        let (mut lp, k) = (0.0, 1.0 - (-2.0 * PI * (3200.0 - t as f64 * 400.0) / R).exp());
        for i in tap..buf.len() {
            lp += (dry[i - tap] - lp) * k;
            buf[i] += gain * lp;
        }
    }
    let max = buf.iter().fold(0.0f64, |m, v| m.max(v.abs()));
    let vol = peak / max.max(1e-6);
    let (n, fade) = (buf.len(), rate / 25);
    buf.iter()
        .enumerate()
        .map(|(i, v)| {
            let x = (v * vol * 1.15).tanh() / 1.15;
            (if i + fade > n { x * (n - i) as f64 / fade as f64 } else { x }) as f32
        })
        .collect()
}

/// A sound being made: notes are added at their time, then it's finished in [`finish`].
struct Buf {
    s: Vec<f32>,
    rng: Rng,
}

/// A rounded start: no click.
fn attack(i: usize, ms: f64) -> f64 {
    let n = R * ms / 1000.0;
    if i as f64 >= n {
        1.0
    } else {
        (PI / 2.0 * i as f64 / n).sin()
    }
}

/// A note's very end let go over 8 ms. (The C# cut each note where its decay still stood at up to 1 % of its
/// level, a bell's most of all: a faint tick after every note.)
fn release(i: usize, n: usize) -> f64 {
    ((n - i) as f64 / (R * 0.008)).min(1.0)
}

impl Buf {
    fn new() -> Self {
        Buf { s: Vec::with_capacity(RATE as usize), rng: Rng(7) }
    }

    fn add(&mut self, i: usize, v: f64) {
        if i >= self.s.len() {
            self.s.resize(i + 1, 0.0);
        }
        self.s[i] += v as f32;
    }

    /// A felt mallet on wood: a round tone, a touch of its octave, and a soft knock that's gone at once.
    fn mallet(&mut self, at: f64, f: f64, secs: f64, vol: f64, knock: f64) {
        let (start, n, tau) = ((at * R) as usize, (secs * R * 2.5) as usize, secs / 2.6);
        for i in 0..n {
            let t = i as f64 / R;
            let v = (2.0 * PI * f * t).sin() + 0.22 * (4.0 * PI * f * t).sin() * (-t / (tau * 0.6)).exp() + knock * (2.0 * PI * f * 3.98 * t).sin() * (-t / 0.006).exp();
            self.add(start + i, vol * 0.55 * v * (-t / tau).exp() * attack(i, 3.5) * release(i, n));
        }
    }

    /// A music-box / glass bell, warm: few partials, the high ones gone quickly, a slow gentle shimmer.
    fn bell(&mut self, at: f64, f: f64, secs: f64, vol: f64) {
        let (start, n) = ((at * R) as usize, (secs * R * 1.5) as usize);
        for (ratio, amp, decay) in [(1.0, 1.0, 1.0), (2.0, 0.2, 0.45), (3.0, 0.06, 0.25)] {
            let tau = secs * decay / 3.0;
            for detune in [0.9995, 1.0005] {
                // two voices a hair apart: a living shimmer
                let fd = f * ratio * detune;
                for i in 0..n {
                    let t = i as f64 / R;
                    self.add(start + i, vol * 0.5 * amp * (2.0 * PI * fd * t).sin() * (-t / tau).exp() * attack(i, 6.0) * release(i, n));
                }
            }
        }
    }

    /// A rounded tone that slides (a swell up for "on", down for "off", a "nom"): soft at both ends.
    fn swell(&mut self, at: f64, from: f64, to: f64, secs: f64, vol: f64, round: bool) {
        let (start, n, tail) = ((at * R) as usize, (secs * R) as usize, (0.05 * R) as usize);
        let mut ph = 0.0f64;
        for i in 0..n + tail {
            let t = (i as f64 / n as f64).min(1.0);
            let f = from * (to / from).powf(1.0 - (1.0 - t).powi(2));
            ph += 2.0 * PI * f / R;
            let env = attack(i, 8.0) * if i < n { 1.0 - 0.3 * t } else { 0.7 * (1.0 - (i - n) as f64 / tail as f64).powi(2) };
            let v = ph.sin() + if round { 0.14 } else { 0.22 } * (2.0 * ph).sin();
            self.add(start + i, vol * 0.5 * v * env);
        }
    }

    /// Air: soft noise through a sweeping band (a whoosh, a "shh", a shutter).
    fn air(&mut self, at: f64, from: f64, to: f64, secs: f64, vol: f64) {
        let (start, n) = ((at * R) as usize, (secs * R) as usize);
        let (mut y1, mut y2) = (0.0f64, 0.0f64);
        for i in 0..n {
            let t = i as f64 / n as f64;
            let w = 2.0 * PI * from * (to / from).powf(t) / R;
            let r = (-w / (2.0 * 1.8)).exp();
            let x = self.rng.next() * 2.0 - 1.0;
            let y = (1.0 - r) * x + 2.0 * r * w.cos() * y1 - r * r * y2;
            y2 = y1;
            y1 = y;
            let env = (PI * (t * 1.1).min(1.0)).sin() * attack(i, 6.0);
            self.add(start + i, vol * 1.6 * y * env.max(0.0));
        }
    }

    /// An analog-style pluck: a few odd and even harmonics rolled off, two voices detuned for chorus, a quick fall.
    fn pluck(&mut self, at: f64, f: f64, secs: f64, vol: f64) {
        let (start, n, tau) = ((at * R) as usize, (secs * R * 2.2) as usize, secs / 2.4);
        for detune in [0.9965, 1.0035] {
            let fd = f * detune;
            for i in 0..n {
                let t = i as f64 / R;
                let bright = (-t / (tau * 0.45)).exp(); // the filter closing: bright at first, round after
                let p = 2.0 * PI * fd * t;
                let s = p.sin() + bright * (0.34 * (2.0 * p).sin() + 0.16 * (3.0 * p).sin() + 0.07 * (4.0 * p).sin());
                self.add(start + i, vol * 0.32 * s * (-t / tau).exp() * attack(i, 2.5) * release(i, n));
            }
        }
    }

    /// A warm pad: a soft chord swelling in, slow chorus, fading away.
    fn pad(&mut self, at: f64, notes: &[f64], secs: f64, vol: f64, attack: f64) {
        let (start, n) = ((at * R) as usize, (secs * R) as usize);
        for f in notes {
            for detune in [0.997, 1.003] {
                let fd = f * detune;
                for i in 0..n {
                    let t = i as f64 / R;
                    let env = (t / attack).min(1.0) * (1.0 - t / secs).max(0.0).powf(1.6);
                    let p = 2.0 * PI * fd * t;
                    self.add(start + i, vol * 0.16 * (p.sin() + 0.25 * (2.0 * p).sin()) * env);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sane(name: &str, s: &[f32], peak: f32) {
        assert!(!s.is_empty(), "{name}: empty");
        assert!(s.iter().all(|v| v.is_finite()), "{name}: not finite");
        let max = s.iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(max > peak * 0.5 && max <= peak * 1.001, "{name}: peak {max}, wanted about {peak}");
        assert!(s[0].abs() < 0.01 && s[s.len() - 1].abs() < 0.001, "{name}: starts or ends on a jump");
    }

    #[test]
    fn every_cue_is_made_and_quiet() {
        for c in Cue::ALL {
            let peak = match c {
                Cue::Tap | Cue::Copy | Cue::Press => 0.085,
                Cue::Timer | Cue::Done => 0.16,
                Cue::Scan | Cue::Open => 0.07,
                _ => 0.12,
            };
            sane(c.name(), &warm(c), peak);
            if let Some(s) = synth(c) {
                sane(c.name(), &s, if c == Cue::Done { 0.16 } else if c == Cue::Open { 0.07 } else { 0.09 });
            }
        }
        assert_eq!(Cue::ALL.into_iter().filter(|c| synth(*c).is_some()).count(), 10);
        assert!(Cue::ALL.into_iter().all(|c| Cue::from_name(c.name()) == Some(c)));
    }

    #[test]
    fn pitch_changes_the_length_and_keeps_the_level() {
        let x: Vec<f32> = (0..1000).map(|i| (i as f32 * 0.05).sin()).collect();
        assert_eq!(pitch(&x, 1.0), x);
        assert_eq!(pitch(&x, 2.0).len(), 500);
        assert_eq!(pitch(&x, 0.5).len(), 2000);
        assert!(pitch(&x, 0.74).iter().all(|v| v.abs() <= 1.0));
        assert!(pitch(&[], 1.3).is_empty());
    }

    #[test]
    fn keys_are_soft_clicks() {
        let click: Vec<f32> = (0..962).map(|i| (i as f32 * 0.4).sin() * (-(i as f32) / 200.0).exp() * 0.12).collect();
        for k in [Key::Letter, Key::Space, Key::Back, Key::Enter, Key::CapsOn, Key::CapsOff] {
            for v in 0..3 {
                let s = key(&click, k, v);
                assert!(!s.is_empty() && s.iter().all(|x| x.is_finite() && x.abs() < 0.12));
            }
        }
        assert_ne!(key(&click, Key::Letter, 0).len(), key(&click, Key::Letter, 1).len());
    }

    #[test]
    fn noise_stays_in_range() {
        let mut r = Rng(0);
        assert!((0..10_000).map(|_| r.next()).all(|v| (0.0..1.0).contains(&v)));
    }
}
