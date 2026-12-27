//! The face's little voice. Every feeling it shows has its own sound, said in tiny syllables with real vowel colour
//! (a voice-like tone shaped by two formants, the way a mouth shapes "a", "i", "o"):
//!  hello "hi-ii!", happy "he-he-he", love a warm "awww", surprised "oh!", proud / done "ta-daa", annoyed "hmph",
//!  tired a breathy sigh, wink "tsk", dizzy a wobbly "wooo", a yawn, a poke ("eep!", "oof", "bip"), thinking "hmm".
//! Three variants of each (pitch and pace a hair different), so it never sounds like a recording. The robot voice
//! (Neon's) says the same things with a synth tint and a light digital grain. Made in code, mono at 48 kHz.

use crate::synth::{finish, Rng, RATE};
use std::f64::consts::PI;

const R: f64 = RATE as f64;
pub const VARIANTS: u8 = 3;

/// The feelings it has a sound for, in the order the preferences list them.
pub const FEELINGS: [&str; 21] = [
    "hello", "happy", "love", "surprised", "proud", "done", "annoyed", "tired", "wink", "dizzy", "yawn", "poke", "think", "sleep", "sad", "alert", "excited", "gulp", "overload", "curious", "listen",
];

/// One syllable: a vowel (`v`, gliding to `v2` when set), its pitch from `f0` to `f1` Hz (through `mid` when set)
/// over `ms`, vibrato (depth, Hz), breath, the gap after it (ms), its level.
#[derive(Clone, Copy)]
struct Syl {
    v: u8,
    f0: f64,
    f1: f64,
    ms: f64,
    mid: f64,
    vib: f64,
    vib_hz: f64,
    breath: f64,
    gap: f64,
    vol: f64,
    v2: u8,
}

const fn syl(v: u8, f0: f64, f1: f64, ms: f64) -> Syl {
    Syl { v, f0, f1, ms, mid: 0.0, vib: 0.0, vib_hz: 6.0, breath: 0.0, gap: 0.0, vol: 1.0, v2: 0 }
}

fn words(what: &str, variant: u8) -> Vec<Syl> {
    match what {
        "curious" => vec![Syl { mid: 375., v2: b'o', ..syl(b'm', 450., 825., 175.) }],
        "listen" => vec![Syl { gap: 16., ..syl(b'u', 390., 490., 58.) }, syl(b'i', 570., 730., 82.)],
        "hello" => vec![Syl { gap: 26.0, ..syl(b'i', 560.0, 760.0, 85.0) }, Syl { mid: 1040.0, vib: 0.02, vib_hz: 7.0, ..syl(b'i', 760.0, 900.0, 175.0) }],
        "happy" => vec![Syl { gap: 22.0, ..syl(b'e', 720.0, 740.0, 48.0) }, Syl { gap: 22.0, ..syl(b'e', 800.0, 820.0, 48.0) }, syl(b'e', 880.0, 980.0, 72.0)],
        "love" => vec![Syl { mid: 780.0, vib: 0.035, v2: b'o', ..syl(b'a', 560.0, 520.0, 430.0) }],
        "surprised" => vec![syl(b'o', 420.0, 920.0, 135.0)],
        "proud" => vec![Syl { gap: 32.0, ..syl(b'a', 520.0, 540.0, 80.0) }, Syl { mid: 880.0, vib: 0.02, v2: b'i', ..syl(b'a', 700.0, 820.0, 230.0) }],
        "done" => vec![Syl { gap: 26.0, ..syl(b'a', 640.0, 660.0, 70.0) }, Syl { vib: 0.015, ..syl(b'i', 960.0, 1120.0, 170.0) }],
        "annoyed" => vec![Syl { breath: 0.18, gap: 10.0, ..syl(b'u', 300.0, 210.0, 150.0) }, Syl { vol: 0.7, ..syl(b'm', 210.0, 190.0, 70.0) }],
        "tired" => vec![Syl { breath: 0.4, ..syl(b'a', 400.0, 240.0, 380.0) }],
        "wink" => vec![syl(b'i', 1000.0, 1320.0, 62.0)],
        "dizzy" => vec![Syl { vib: 0.09, vib_hz: 8.0, ..syl(b'o', 640.0, 300.0, 640.0) }],
        "yawn" => vec![Syl { mid: 560.0, breath: 0.28, v2: b'o', ..syl(b'a', 330.0, 260.0, 780.0) }],
        "poke" => match variant % 3 {
            0 => vec![syl(b'i', 900.0, 1220.0, 70.0)],                         // eep!
            1 => vec![Syl { breath: 0.1, ..syl(b'o', 430.0, 320.0, 95.0) }], // oof
            _ => vec![syl(b'e', 760.0, 920.0, 58.0)],                          // bip
        },
        "sad" => vec![Syl { vib: 0.03, vib_hz: 5.0, ..syl(b'o', 440.0, 300.0, 360.0) }], // "aww…"
        "alert" => vec![syl(b'a', 620.0, 940.0, 95.0)],                                  // "ah!"
        "excited" => vec![Syl { gap: 26.0, ..syl(b'i', 760.0, 780.0, 55.0) }, Syl { gap: 26.0, ..syl(b'i', 900.0, 920.0, 55.0) }, syl(b'i', 1060.0, 1180.0, 90.0)], // "wee-ee-ee"
        "gulp" => vec![Syl { gap: 45.0, ..syl(b'u', 300.0, 220.0, 70.0) }, Syl { vol: 0.7, ..syl(b'm', 280.0, 300.0, 110.0) }], // "gulp. mm"
        "overload" => vec![Syl { vib: 0.11, vib_hz: 9.0, breath: 0.15, ..syl(b'o', 700.0, 260.0, 680.0) }], // a sparking wobble
        "think" => vec![Syl { mid: 300.0, vol: 0.6, ..syl(b'm', 260.0, 270.0, 320.0) }],
        "sleep" => vec![Syl { breath: 0.3, vol: 0.45, ..syl(b'm', 200.0, 170.0, 420.0) }],
        _ => Vec::new(),
    }
}

/// The vowels as two resonances of the mouth (formants, in Hz), a small creature's: a little higher than a person's.
fn formants(v: u8) -> (f64, f64) {
    match v {
        b'a' => (980.0, 1500.0),
        b'e' => (640.0, 2250.0),
        b'i' => (420.0, 2700.0),
        b'o' => (620.0, 1050.0),
        b'u' => (430.0, 900.0),
        _ => (330.0, 1400.0), // 'm': a hum
    }
}

/// A feeling said (empty for one it has no sound for).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Voice { Warm, Robot, Pip, Velvet }

pub fn say(what: &str, voice: Voice, variant: u8) -> Vec<f32> {
    let robot = voice == Voice::Robot;
    let syls = words(what, variant);
    if syls.is_empty() {
        return Vec::new();
    }
    // close to its natural pitch (warm, not chipmunk), each variant a hair different in pitch and pace
    let (pitch, pace) = match variant % VARIANTS {
        0 => (1.0, 1.0),
        1 => (1.06, 0.95),
        _ => (0.95, 1.06),
    };
    // Pip has a short, bell-like onset. Velvet rounds the vowels and
    // softens upper harmonics without slowing feedback down appreciably.
    let (pitch, pace, slope) = match voice {
        Voice::Pip => (pitch * 1.16, pace * 0.79, 1.65),
        Voice::Velvet => (pitch * 0.77, pace * 1.04, 2.05),
        _ => (pitch, pace, 1.15),
    };
    let rolloff: [f64; 13] = std::array::from_fn(|k| if k == 0 { 0.0 } else { 1.0 / (k as f64).powf(slope) });
    let mut buf: Vec<f32> = Vec::new();
    let mut noise = Rng(variant as u32 * 31 + 7);
    let (mut ph, mut drift, mut last_f) = (0.0f64, 0.0f64, 0.0f64);
    for s in syls {
        let n = (s.ms * pace / 1000.0 * R) as usize;
        let (a1, a2) = formants(s.v);
        let (b1, b2) = formants(if s.v2 == 0 { s.v } else { s.v2 });
        let (mut prev_noise, mut lp) = (0.0f64, 0.0f64);
        for i in 0..n {
            let t = i as f64 / n as f64;
            let mut f = if s.mid > 0.0 {
                if t < 0.5 {
                    s.f0 * (s.mid / s.f0).powf(t / 0.5)
                } else {
                    s.mid * (s.f1 / s.mid).powf((t - 0.5) / 0.5)
                }
            } else {
                s.f0 * (s.f1 / s.f0).powf(t)
            };
            // legato: the first few ms glide from where the last syllable ended
            if last_f > 0.0 && (i as f64) < R * 0.018 {
                f = last_f + (f - last_f) * (i as f64 / (R * 0.018));
            }
            // a living voice: a slow tiny drift, and vibrato that blooms only in the second half
            drift += (noise.next() - 0.5) * 0.0004;
            drift *= 0.999;
            let vib = s.vib * ((t - 0.35) / 0.4).clamp(0.0, 1.0);
            f *= pitch * (1.0 + drift + vib * (2.0 * PI * s.vib_hz * i as f64 / R).sin());
            ph += 2.0 * PI * f / R;
            let mut v = 0.0;
            // the robot: the same warm voice with a touch of synth under it (a soft square, odd harmonics) and a
            // light grain at the end; a small robot, never a harsh one
            if robot {
                for k in [1.0, 3.0, 5.0, 7.0] {
                    if k * f < 6000.0 {
                        v += 0.3 * (k * ph).sin() / (k * 1.5);
                    }
                }
            }
            // a round source (harmonics falling gently) shaped by the mouth's two resonances
            let (f1, f2) = (a1 + (b1 - a1) * t, a2 + (b2 - a2) * t);
            for (k, roll) in rolloff.iter().enumerate().skip(1) {
                let fk = k as f64 * f;
                if fk > 6000.0 {
                    break;
                }
                let g = roll * (0.25 + 1.0 / (1.0 + ((fk - f1) / 150.0).powi(2)) + 0.6 / (1.0 + ((fk - f2) / 260.0).powi(2)));
                v += g * (k as f64 * ph).sin();
            }
            if voice == Voice::Pip {
                v += (2.03 * ph).sin() * 0.22 * (1. - t).powi(3);
            } else if voice == Voice::Velvet {
                v += 0.32 * ph.sin() + 0.08 * (ph * 2.).sin();
            }
            v *= 0.7;
            // breath: soft, low-passed air (warm, never a hiss), a little in every sound and more where it sighs
            let x = noise.next() * 2.0 - 1.0;
            lp += (x - lp) * 0.18;
            v += (s.breath * 0.9 + 0.04) * (lp - prev_noise * 0.6);
            prev_noise = lp;
            // a soft start, a gentle fade
            let env = (i as f64 / (R * 0.014)).min(1.0).powf(1.3) * if t < 0.62 { 1.0 } else { ((1.0 - t) / 0.38).powf(1.5) };
            buf.push((v * env * s.vol) as f32);
            last_f = f / pitch;
        }
        // a short breath between syllables (they flow into each other)
        buf.resize(buf.len() + (s.gap * 0.7 * pace / 1000.0 * R) as usize, 0.0);
    }
    if robot {
        // its fine grain, blended in
        for v in &mut buf {
            *v = *v * 0.6 + (*v * 64.0).round() / 64.0 * 0.4;
        }
    }
    finish(&buf, if robot { 0.12 } else { 0.14 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_feeling_has_a_voice() {
        for w in FEELINGS {
            for voice in [Voice::Warm, Voice::Robot, Voice::Pip, Voice::Velvet] {
                let variants = if w == "poke" { VARIANTS } else { 1 }; // (the others differ only in pitch and pace)
                for v in 0..variants {
                    let s = say(w, voice, v);
                    let peak = s.iter().fold(0.0f32, |m, x| m.max(x.abs()));
                    assert!(s.len() > RATE as usize / 5, "{w}: too short");
                    assert!(s.iter().all(|x| x.is_finite()), "{w}: not finite");
                    assert!(peak > 0.05 && peak <= 0.1401, "{w} voice={voice:?} v={v}: peak {peak}");
                }
            }
        }
        assert!(say("no such feeling", Voice::Warm, 0).is_empty());
        assert_ne!(say("hello", Voice::Warm, 1).len(), say("hello", Voice::Warm, 2).len());
    }
}
