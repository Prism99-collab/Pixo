//! The embedded sounds: 16-bit PCM WAV, read in place (no copy, nothing decoded ahead).

/// A WAV's samples where they lie: little-endian 16-bit, `channels` to a frame.
#[derive(Clone, Copy)]
pub struct Pcm<'a> {
    pub rate: u32,
    pub channels: usize,
    pub data: &'a [u8],
}

/// Finds the format and the samples. `None` for anything that isn't 16-bit PCM, mono or stereo.
pub fn parse(b: &[u8]) -> Option<Pcm<'_>> {
    if b.len() < 12 || &b[..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return None;
    }
    let (mut i, mut fmt) = (12usize, None);
    while i + 8 <= b.len() {
        let len = u32::from_le_bytes([b[i + 4], b[i + 5], b[i + 6], b[i + 7]]) as usize;
        let body = &b[i + 8..(i + 8).saturating_add(len).min(b.len())]; // a data chunk cut short: what's there
        match &b[i..i + 4] {
            b"fmt " if body.len() >= 16 => {
                let u16_at = |o: usize| u16::from_le_bytes([body[o], body[o + 1]]);
                let rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
                let channels = u16_at(2) as usize;
                if u16_at(0) != 1 || u16_at(14) != 16 || !(1..=2).contains(&channels) || !(4000..=192_000).contains(&rate) {
                    return None;
                }
                fmt = Some((rate, channels));
            }
            b"data" => {
                let (rate, channels) = fmt?;
                let whole = body.len() / (2 * channels) * (2 * channels);
                return Some(Pcm { rate, channels, data: &body[..whole] });
            }
            _ => {}
        }
        i = i.saturating_add(8).saturating_add(len).saturating_add(len & 1);
    }
    None
}

impl Pcm<'_> {
    pub fn frames(&self) -> usize {
        self.data.len() / (2 * self.channels)
    }

    /// One frame as a sample (a stereo file's two sides together); silence outside the sound.
    #[inline]
    pub fn at(&self, frame: isize) -> f32 {
        if frame < 0 || frame as usize >= self.frames() {
            return 0.0;
        }
        let o = frame as usize * 2 * self.channels;
        let d = self.data;
        let left = i16::from_le_bytes([d[o], d[o + 1]]) as f32;
        if self.channels == 1 {
            left / 32768.0
        } else {
            (left + i16::from_le_bytes([d[o + 2], d[o + 3]]) as f32) / 65536.0
        }
    }

    pub fn to_f32(self) -> Vec<f32> {
        (0..self.frames() as isize).map(|i| self.at(i)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(channels: u16, samples: &[i16], junk: &[u8]) -> Vec<u8> {
        let mut o = b"RIFF\0\0\0\0WAVE".to_vec();
        if !junk.is_empty() {
            o.extend_from_slice(b"LIST");
            o.extend_from_slice(&(junk.len() as u32).to_le_bytes());
            o.extend_from_slice(junk);
            if junk.len() % 2 == 1 {
                o.push(0);
            }
        }
        o.extend_from_slice(b"fmt ");
        o.extend_from_slice(&16u32.to_le_bytes());
        o.extend_from_slice(&1u16.to_le_bytes());
        o.extend_from_slice(&channels.to_le_bytes());
        o.extend_from_slice(&24000u32.to_le_bytes());
        o.extend_from_slice(&(24000 * 2 * channels as u32).to_le_bytes());
        o.extend_from_slice(&(2 * channels).to_le_bytes());
        o.extend_from_slice(&16u16.to_le_bytes());
        o.extend_from_slice(b"data");
        o.extend_from_slice(&(samples.len() as u32 * 2).to_le_bytes());
        for s in samples {
            o.extend_from_slice(&s.to_le_bytes());
        }
        o
    }

    #[test]
    fn reads_mono_past_an_odd_chunk() {
        let b = wav(1, &[0, 16384, -32768], b"abc");
        let p = parse(&b).unwrap();
        assert_eq!((p.rate, p.channels, p.frames()), (24000, 1, 3));
        assert_eq!(p.to_f32(), vec![0.0, 0.5, -1.0]);
        assert_eq!((p.at(-1), p.at(3)), (0.0, 0.0));
    }

    #[test]
    fn stereo_is_heard_as_one() {
        let b = wav(2, &[16384, 0, -16384, -16384, 7], b""); // (a half frame at the end is left out)
        let p = parse(&b).unwrap();
        assert_eq!(p.frames(), 2);
        assert_eq!(p.to_f32(), vec![0.25, -0.5]);
    }

    #[test]
    fn a_cut_or_wrong_file_never_panics() {
        let b = wav(1, &[1, 2, 3, 4], b"");
        for n in 0..b.len() {
            let _ = parse(&b[..n]).map(|p| p.to_f32());
        }
        assert_eq!(parse(&b[..b.len() - 3]).unwrap().frames(), 2);
        assert!(parse(b"RIFF....WAVEdata\x04\0\0\0abcd").is_none()); // samples before any format
        let mut float = b.clone();
        float[20] = 3; // IEEE float
        assert!(parse(&float).is_none());
        let mut huge = b.clone();
        huge[16..20].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(parse(&huge).is_none());
    }
}
