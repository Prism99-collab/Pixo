//! One-off: makes `assets/sounds` from the C# app's WAVs, as the smallest 16-bit PCM that plays back the same.
//!
//!   cargo run -p pixo-sound --example transcode -- <ref Assets dir> <out dir> [--write]
//!
//! For every file: a stereo file whose two sides are the same becomes mono, the silent tail is cut, and the lowest
//! sample rate is kept whose playback (through the mixer's own 4-point interpolation, back at 48 kHz) stays within
//! `MIN_SNR` dB of the original. Without `--write` it only prints what it would do.

use std::path::Path;

const MIN_SNR: f64 = 48.0;
const RATES: [u32; 4] = [16000, 22050, 24000, 32000]; // (44.1 kHz saves 8 % and costs an interpolation on every 48 kHz device)

struct Wav {
    rate: u32,
    ch: usize,
    s: Vec<f64>, // interleaved, -1..1
}

fn read(path: &Path) -> Option<Wav> {
    let b = std::fs::read(path).ok()?;
    if b.len() < 12 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return None;
    }
    let (mut i, mut rate, mut ch) = (12, 0u32, 0usize);
    while i + 8 <= b.len() {
        let len = u32::from_le_bytes(b[i + 4..i + 8].try_into().ok()?) as usize;
        let body = &b[i + 8..(i + 8 + len).min(b.len())];
        if &b[i..i + 4] == b"fmt " && body.len() >= 16 {
            if u16::from_le_bytes([body[0], body[1]]) != 1 || u16::from_le_bytes([body[14], body[15]]) != 16 {
                return None;
            }
            ch = u16::from_le_bytes([body[2], body[3]]) as usize;
            rate = u32::from_le_bytes(body[4..8].try_into().ok()?);
        } else if &b[i..i + 4] == b"data" {
            let s = body.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f64 / 32768.0).collect();
            return (ch == 1 || ch == 2).then_some(Wav { rate, ch, s });
        }
        i += 8 + len + (len & 1);
    }
    None
}

fn write(path: &Path, rate: u32, ch: usize, s: &[f64]) {
    let data: Vec<u8> = s.iter().flat_map(|v| ((v * 32768.0).round().clamp(-32768.0, 32767.0) as i16).to_le_bytes()).collect();
    let mut o = Vec::with_capacity(44 + data.len());
    o.extend_from_slice(b"RIFF");
    o.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    o.extend_from_slice(b"WAVEfmt ");
    o.extend_from_slice(&16u32.to_le_bytes());
    o.extend_from_slice(&1u16.to_le_bytes());
    o.extend_from_slice(&(ch as u16).to_le_bytes());
    o.extend_from_slice(&rate.to_le_bytes());
    o.extend_from_slice(&(rate * ch as u32 * 2).to_le_bytes());
    o.extend_from_slice(&(ch as u16 * 2).to_le_bytes());
    o.extend_from_slice(&16u16.to_le_bytes());
    o.extend_from_slice(b"data");
    o.extend_from_slice(&(data.len() as u32).to_le_bytes());
    o.extend_from_slice(&data);
    std::fs::write(path, o).expect("write");
}

/// Windowed-sinc resampling of one channel (zero phase, Blackman-Harris, 32 zero crossings a side).
fn sinc(x: &[f64], from: u32, to: u32) -> Vec<f64> {
    let ratio = to as f64 / from as f64;
    let fc = ratio.min(1.0) * 0.94;
    let half = (32.0 / fc).ceil();
    let m = (x.len() as f64 * ratio).ceil() as usize;
    (0..m)
        .map(|n| {
            let t = n as f64 / ratio;
            let (lo, hi) = ((t - half).ceil() as isize, (t + half).floor() as isize);
            let mut acc = 0.0;
            for k in lo.max(0)..=hi.min(x.len() as isize - 1) {
                let d = t - k as f64;
                let w = {
                    let p = std::f64::consts::PI * (d / half + 1.0); // 0..2π across the window
                    0.35875 - 0.48829 * p.cos() + 0.14128 * (2.0 * p).cos() - 0.01168 * (3.0 * p).cos()
                };
                let a = std::f64::consts::PI * fc * d;
                acc += x[k as usize] * w * fc * if a.abs() < 1e-9 { 1.0 } else { a.sin() / a };
            }
            acc
        })
        .collect()
}

/// The mixer's interpolation (4-point, 3rd-order Hermite): how a lower-rate file is heard at 48 kHz.
fn played(x: &[f64], from: u32, to: u32, n: usize) -> Vec<f64> {
    let at = |i: isize| if i < 0 || i as usize >= x.len() { 0.0 } else { x[i as usize] };
    (0..n)
        .map(|j| {
            let t = j as f64 * from as f64 / to as f64;
            let (i, f) = (t.floor() as isize, t - t.floor());
            let (a, b, c, d) = (at(i - 1), at(i), at(i + 1), at(i + 2));
            let c1 = 0.5 * (c - a);
            let c2 = a - 2.5 * b + 2.0 * c - 0.5 * d;
            let c3 = 0.5 * (d - a) + 1.5 * (b - c);
            ((c3 * f + c2) * f + c1) * f + b
        })
        .collect()
}

fn snr(a: &[f64], b: &[f64]) -> f64 {
    let sig: f64 = a.iter().map(|v| v * v).sum();
    let err: f64 = a.iter().zip(b).map(|(x, y)| (x - y) * (x - y)).sum();
    10.0 * (sig / err.max(1e-30)).log10()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 2 {
        eprintln!("usage: transcode <ref Assets dir> <out dir> [--write]");
        return;
    }
    let (src, out, go) = (Path::new(&args[0]), Path::new(&args[1]), args.iter().any(|a| a == "--write"));
    let (mut before, mut after) = (0u64, 0u64);
    let mut seen: Vec<(Vec<u8>, String)> = Vec::new();
    for (sub, dest) in [("Sounds", ""), ("Alerts", "alerts")] {
        let mut files: Vec<_> = std::fs::read_dir(src.join(sub)).expect("ref dir").flatten().map(|e| e.path()).collect();
        files.sort();
        if go {
            std::fs::create_dir_all(out.join(dest)).expect("out dir");
        }
        for p in files {
            let name = p.file_name().unwrap().to_string_lossy().to_string();
            if !name.to_lowercase().ends_with(".wav") {
                if go && name.starts_with("LICENSE") {
                    std::fs::copy(&p, out.join(dest).join(&name)).expect("copy");
                }
                continue;
            }
            let raw = std::fs::read(&p).unwrap();
            before += raw.len() as u64;
            if let Some((_, same)) = seen.iter().find(|(b, _)| *b == raw) {
                println!("{name:<12} {:>7} -> same bytes as {same}: not copied", raw.len());
                continue;
            }
            seen.push((raw.clone(), name.clone()));
            let Some(w) = read(&p) else {
                println!("{name:<12} not 16-bit PCM: copied as is");
                after += raw.len() as u64;
                if go {
                    std::fs::write(out.join(dest).join(&name), &raw).unwrap();
                }
                continue;
            };
            // the two sides, when there are two: how far apart (the side signal against the middle one)
            let frames = w.s.len() / w.ch;
            let mut chans: Vec<Vec<f64>> = (0..w.ch).map(|c| (0..frames).map(|i| w.s[i * w.ch + c]).collect()).collect();
            let mut side_db = f64::NEG_INFINITY;
            if w.ch == 2 {
                let mid: Vec<f64> = (0..frames).map(|i| (chans[0][i] + chans[1][i]) / 2.0).collect();
                let side: f64 = (0..frames).map(|i| ((chans[0][i] - chans[1][i]) / 2.0).powi(2)).sum();
                side_db = 10.0 * (side.max(1e-30) / mid.iter().map(|v| v * v).sum::<f64>().max(1e-30)).log10();
                if side_db < -60.0 {
                    chans = vec![mid];
                }
            }
            // the tail: cut 20 ms after the last sample within 66 dB of the peak
            let peak = chans.iter().flatten().fold(0.0f64, |m, v| m.max(v.abs()));
            let floor = peak * 10f64.powf(-66.0 / 20.0);
            let last = (0..frames).rev().find(|&i| chans.iter().any(|c| c[i].abs() > floor)).unwrap_or(0);
            let keep = (last + 1 + w.rate as usize / 50).min(frames);
            let fade = (w.rate as usize / 200).min(keep);
            for c in &mut chans {
                c.truncate(keep);
                for i in 0..fade {
                    c[keep - 1 - i] *= i as f64 / fade as f64;
                }
            }
            // the lowest rate that still plays back the same
            let mut pick = (w.rate, chans.clone(), f64::INFINITY);
            let mut tried = String::new();
            for r in RATES {
                if r >= w.rate {
                    continue;
                }
                let low: Vec<Vec<f64>> = chans.iter().map(|c| sinc(c, w.rate, r)).collect();
                let q = chans.iter().zip(&low).map(|(c, l)| snr(c, &played(l, r, w.rate, c.len()))).fold(f64::INFINITY, f64::min);
                tried += &format!(" {}k:{q:.0}", r / 1000);
                if q >= MIN_SNR && pick.0 == w.rate {
                    pick = (r, low, q);
                }
            }
            let ch = chans.len();
            let n = pick.1[0].len();
            let inter: Vec<f64> = (0..n).flat_map(|i| pick.1.iter().map(move |c| c[i])).collect();
            let size = 44 + inter.len() as u64 * 2;
            after += size;
            println!(
                "{name:<12} {:>7} -> {size:>7}  {}ch {:>5} Hz {:.2}s (was {}ch {:.2}s, side {side_db:.0} dB) |{tried}",
                raw.len(),
                ch,
                pick.0,
                n as f64 / pick.0 as f64,
                w.ch,
                frames as f64 / w.rate as f64
            );
            if go {
                write(&out.join(dest).join(&name), pick.0, ch, &inter);
            }
        }
    }
    println!("total {before} -> {after} bytes ({:.0} %)", after as f64 * 100.0 / before as f64);
}
