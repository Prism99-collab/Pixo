//! QR codes (ISO/IEC 18004), byte mode, any of the 40 sizes and 4 error-correction levels: the phone link's address
//! to scan, and the Toolbox's "QR code". Plain data out: a square of dark/light modules, or a PNG.
//! Everything here is instant (a code is a few thousand modules).

use crate::hash::crc32;

/// How much of the code may be damaged and still read: about 7, 15, 25 and 30 %.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Ecc {
    Low,
    #[default]
    Medium,
    Quartile,
    High,
}

/// A code: `size` × `size` modules, row by row, `true` = dark. No quiet zone around it (draw 4 light modules).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Qr {
    pub size: usize,
    pub version: u8,
    pub mask: u8,
    pub modules: Vec<bool>,
}

impl Qr {
    pub fn dark(&self, x: usize, y: usize) -> bool {
        x < self.size && y < self.size && self.modules[y * self.size + x]
    }

    /// A black-on-white PNG, `scale` pixels a module, with the 4-module quiet zone a reader needs.
    pub fn to_png(&self, scale: usize) -> Vec<u8> {
        let scale = scale.clamp(1, 64);
        let side = (self.size + 8) * scale;
        // one bit a pixel, each row after a 0 ("no filter")
        let row_bytes = side.div_ceil(8);
        let mut raw = Vec::with_capacity((row_bytes + 1) * side);
        for py in 0..side {
            raw.push(0);
            let mut row = vec![0xFFu8; row_bytes];
            let my = (py / scale).wrapping_sub(4);
            for px in 0..side {
                if self.dark((px / scale).wrapping_sub(4), my) {
                    row[px / 8] &= !(0x80 >> (px % 8));
                }
            }
            // (bits past the right edge stay 0, as a tidy encoder leaves them)
            if side % 8 != 0 {
                row[row_bytes - 1] &= 0xFFu8 << (8 - side % 8);
            }
            raw.extend_from_slice(&row);
        }
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        let mut head = Vec::with_capacity(13);
        head.extend_from_slice(&(side as u32).to_be_bytes());
        head.extend_from_slice(&(side as u32).to_be_bytes());
        head.extend_from_slice(&[1, 0, 0, 0, 0]); // 1 bit, greyscale
        chunk(&mut png, b"IHDR", &head);
        chunk(&mut png, b"IDAT", &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 9));
        chunk(&mut png, b"IEND", &[]);
        png
    }
}

fn chunk(png: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    png.extend_from_slice(&(data.len() as u32).to_be_bytes());
    png.extend_from_slice(kind);
    png.extend_from_slice(data);
    png.extend_from_slice(&crc32(crc32(0, kind), data).to_be_bytes());
}

const ECC_PER_BLOCK: [[u8; 41]; 4] = [
    [0, 7, 10, 15, 20, 26, 18, 20, 24, 30, 18, 20, 24, 26, 30, 22, 24, 28, 30, 28, 28, 28, 28, 30, 30, 26, 28, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30],
    [0, 10, 16, 26, 18, 24, 16, 18, 22, 22, 26, 30, 22, 22, 24, 24, 28, 28, 26, 26, 26, 26, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28, 28],
    [0, 13, 22, 18, 26, 18, 24, 18, 22, 20, 24, 28, 26, 24, 20, 30, 24, 28, 28, 26, 30, 28, 30, 30, 30, 30, 28, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30],
    [0, 17, 28, 22, 16, 22, 28, 26, 26, 24, 28, 24, 28, 22, 24, 24, 30, 28, 28, 26, 28, 30, 24, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30, 30],
];

const BLOCKS: [[u8; 41]; 4] = [
    [0, 1, 1, 1, 1, 1, 2, 2, 2, 2, 4, 4, 4, 4, 4, 6, 6, 6, 6, 7, 8, 8, 9, 9, 10, 12, 12, 12, 13, 14, 15, 16, 17, 18, 19, 19, 20, 21, 22, 24, 25],
    [0, 1, 1, 1, 2, 2, 4, 4, 4, 5, 5, 5, 8, 9, 9, 10, 10, 11, 13, 14, 16, 17, 17, 18, 20, 21, 23, 25, 26, 28, 29, 31, 33, 35, 37, 38, 40, 43, 45, 47, 49],
    [0, 1, 1, 2, 2, 4, 4, 6, 6, 8, 8, 8, 10, 12, 16, 12, 17, 16, 18, 21, 20, 23, 23, 25, 27, 29, 34, 34, 35, 38, 40, 43, 45, 48, 51, 53, 56, 59, 62, 65, 68],
    [0, 1, 1, 2, 4, 4, 4, 5, 6, 8, 8, 11, 11, 16, 16, 18, 16, 19, 21, 25, 25, 25, 34, 30, 32, 35, 37, 40, 42, 45, 48, 51, 54, 57, 60, 63, 66, 70, 74, 77, 81],
];

/// Modules left for data and error correction once the fixed patterns are drawn.
fn raw_modules(version: usize) -> usize {
    let mut n = (16 * version + 128) * version + 64;
    if version >= 2 {
        let align = version / 7 + 2;
        n -= (25 * align - 10) * align - 55;
        if version >= 7 {
            n -= 36;
        }
    }
    n
}

fn data_codewords(version: usize, ecc: Ecc) -> usize {
    raw_modules(version) / 8 - usize::from(ECC_PER_BLOCK[ecc as usize][version]) * usize::from(BLOCKS[ecc as usize][version])
}

/// How many bytes of text a code of this size holds. Instant.
pub fn capacity(version: u8, ecc: Ecc) -> usize {
    let v = usize::from(version.clamp(1, 40));
    (data_codewords(v, ecc) * 8 - 4 - if v < 10 { 8 } else { 16 }) / 8
}

/// The smallest code that holds `data` as bytes (a text's UTF-8). `None`: more than the biggest code holds
/// (2,331 bytes at `Ecc::Medium`). Instant.
pub fn encode(data: &[u8], ecc: Ecc) -> Option<Qr> {
    encode_with(data, ecc, None)
}

/// `encode` with the mask pattern (0 to 7) chosen by the caller instead of by the standard's scoring.
pub fn encode_with(data: &[u8], ecc: Ecc, mask: Option<u8>) -> Option<Qr> {
    let version = (1..=40u8).find(|&v| capacity(v, ecc) >= data.len())?;
    let v = usize::from(version);

    // the message: "bytes", how many, the bytes, then filler up to the code's capacity
    let total = data_codewords(v, ecc);
    let mut bits = Bits::default();
    bits.push(0b0100, 4);
    bits.push(data.len() as u32, if v < 10 { 8 } else { 16 });
    for &b in data {
        bits.push(u32::from(b), 8);
    }
    bits.push(0, (total * 8 - bits.len).min(4));
    bits.push(0, (8 - bits.len % 8) % 8);
    let mut words = bits.bytes;
    for pad in [0xEC, 0x11].iter().cycle() {
        if words.len() >= total {
            break;
        }
        words.push(*pad);
    }

    let mut qr = Grid::new(version);
    qr.draw_fixed();
    qr.draw_codewords(&add_ecc(&words, v, ecc));
    let mask = match mask {
        Some(m) => m.min(7),
        None => (0..8u8)
            .min_by_key(|&m| {
                qr.apply_mask(m);
                qr.draw_format(ecc, m);
                let score = qr.penalty();
                qr.apply_mask(m); // (masking twice undoes it)
                score
            })
            .unwrap_or(0),
    };
    qr.apply_mask(mask);
    qr.draw_format(ecc, mask);
    Some(Qr { size: qr.size, version, mask, modules: qr.modules })
}

#[derive(Default)]
struct Bits {
    bytes: Vec<u8>,
    len: usize,
}

impl Bits {
    fn push(&mut self, value: u32, count: usize) {
        for i in (0..count).rev() {
            if self.len % 8 == 0 {
                self.bytes.push(0);
            }
            if value >> i & 1 != 0 {
                self.bytes[self.len / 8] |= 0x80 >> (self.len % 8);
            }
            self.len += 1;
        }
    }
}

/// Multiplies in GF(2^8) modulo x^8 + x^4 + x^3 + x^2 + 1.
fn gf_mul(x: u8, y: u8) -> u8 {
    let mut z = 0u8;
    for i in (0..8).rev() {
        z = (z << 1) ^ ((z >> 7) * 0x1D);
        z ^= ((y >> i) & 1) * x;
    }
    z
}

/// The Reed-Solomon generator polynomial of this degree (highest power first, the leading 1 left out).
fn rs_divisor(degree: usize) -> Vec<u8> {
    let mut result = vec![0u8; degree];
    result[degree - 1] = 1;
    let mut root = 1u8;
    for _ in 0..degree {
        for j in 0..degree {
            result[j] = gf_mul(result[j], root);
            if j + 1 < degree {
                result[j] ^= result[j + 1];
            }
        }
        root = gf_mul(root, 2);
    }
    result
}

fn rs_remainder(data: &[u8], divisor: &[u8]) -> Vec<u8> {
    let mut result = vec![0u8; divisor.len()];
    for &b in data {
        let factor = b ^ result.remove(0);
        result.push(0);
        for (r, &d) in result.iter_mut().zip(divisor) {
            *r ^= gf_mul(d, factor);
        }
    }
    result
}

/// The data cut into blocks, each given its error-correction bytes, then dealt out one byte from each in turn.
fn add_ecc(data: &[u8], version: usize, ecc: Ecc) -> Vec<u8> {
    let blocks = usize::from(BLOCKS[ecc as usize][version]);
    let ecc_len = usize::from(ECC_PER_BLOCK[ecc as usize][version]);
    let raw = raw_modules(version) / 8;
    let short_blocks = blocks - raw % blocks;
    let short_len = raw / blocks;
    let divisor = rs_divisor(ecc_len);
    let mut parts: Vec<Vec<u8>> = Vec::with_capacity(blocks);
    let mut at = 0;
    for i in 0..blocks {
        let data_len = short_len - ecc_len + usize::from(i >= short_blocks);
        let mut block = data[at..at + data_len].to_vec();
        at += data_len;
        let rem = rs_remainder(&block, &divisor);
        if i < short_blocks {
            block.push(0); // (a place-holder so every block is as long; skipped below)
        }
        block.extend_from_slice(&rem);
        parts.push(block);
    }
    let mut out = Vec::with_capacity(raw);
    for i in 0..=short_len {
        for (j, block) in parts.iter().enumerate() {
            if i != short_len - ecc_len || j >= short_blocks {
                out.push(block[i]);
            }
        }
    }
    out
}

struct Grid {
    version: usize,
    size: usize,
    modules: Vec<bool>,
    /// The fixed patterns: never data, never masked.
    fixed: Vec<bool>,
}

impl Grid {
    fn new(version: u8) -> Grid {
        let size = usize::from(version) * 4 + 17;
        Grid { version: usize::from(version), size, modules: vec![false; size * size], fixed: vec![false; size * size] }
    }

    fn set_fixed(&mut self, x: usize, y: usize, dark: bool) {
        self.modules[y * self.size + x] = dark;
        self.fixed[y * self.size + x] = true;
    }

    fn alignment_positions(&self) -> Vec<usize> {
        if self.version == 1 {
            return Vec::new();
        }
        let count = self.version / 7 + 2;
        let step = if self.version == 32 { 26 } else { (self.version * 4 + count * 2 + 1) / (count * 2 - 2) * 2 };
        let mut result = vec![6];
        result.extend((0..count - 1).map(|i| self.size - 7 - i * step).rev());
        result
    }

    fn draw_fixed(&mut self) {
        let size = self.size;
        for i in 0..size {
            self.set_fixed(6, i, i % 2 == 0);
            self.set_fixed(i, 6, i % 2 == 0);
        }
        // the three corner squares, with their light border
        for (cx, cy) in [(3i32, 3i32), (size as i32 - 4, 3), (3, size as i32 - 4)] {
            for dy in -4i32..=4 {
                for dx in -4i32..=4 {
                    let (x, y) = (cx + dx, cy + dy);
                    if x >= 0 && y >= 0 && (x as usize) < size && (y as usize) < size {
                        let ring = dx.abs().max(dy.abs());
                        self.set_fixed(x as usize, y as usize, ring != 2 && ring != 4);
                    }
                }
            }
        }
        let align = self.alignment_positions();
        let last = align.len().saturating_sub(1);
        for (i, &ax) in align.iter().enumerate() {
            for (j, &ay) in align.iter().enumerate() {
                // (not where the corner squares are)
                if (i == 0 && j == 0) || (i == 0 && j == last) || (i == last && j == 0) {
                    continue;
                }
                for dy in -2i32..=2 {
                    for dx in -2i32..=2 {
                        self.set_fixed((ax as i32 + dx) as usize, (ay as i32 + dy) as usize, dx.abs().max(dy.abs()) != 1);
                    }
                }
            }
        }
        self.draw_format(Ecc::Low, 0); // (keeps the places; the real bits come once the mask is chosen)
        if self.version >= 7 {
            let mut rem = self.version as u32;
            for _ in 0..12 {
                rem = (rem << 1) ^ ((rem >> 11) * 0x1F25);
            }
            let bits = (self.version as u32) << 12 | rem;
            for i in 0..18 {
                let dark = bits >> i & 1 != 0;
                let (a, b) = (size - 11 + i % 3, i / 3);
                self.set_fixed(a, b, dark);
                self.set_fixed(b, a, dark);
            }
        }
    }

    fn draw_format(&mut self, ecc: Ecc, mask: u8) {
        let level = match ecc {
            Ecc::Low => 1u32,
            Ecc::Medium => 0,
            Ecc::Quartile => 3,
            Ecc::High => 2,
        };
        let data = level << 3 | u32::from(mask);
        let mut rem = data;
        for _ in 0..10 {
            rem = (rem << 1) ^ ((rem >> 9) * 0x537);
        }
        let bits = (data << 10 | rem) ^ 0x5412;
        let bit = |i: usize| bits >> i & 1 != 0;
        let size = self.size;
        for i in 0..6 {
            self.set_fixed(8, i, bit(i));
        }
        self.set_fixed(8, 7, bit(6));
        self.set_fixed(8, 8, bit(7));
        self.set_fixed(7, 8, bit(8));
        for i in 9..15 {
            self.set_fixed(14 - i, 8, bit(i));
        }
        for i in 0..8 {
            self.set_fixed(size - 1 - i, 8, bit(i));
        }
        for i in 8..15 {
            self.set_fixed(8, size - 15 + i, bit(i));
        }
        self.set_fixed(8, size - 8, true);
    }

    /// The bytes laid in the standard's zigzag, two columns at a time from the right, around the fixed patterns.
    fn draw_codewords(&mut self, data: &[u8]) {
        let size = self.size;
        let mut i = 0;
        let mut right = size as i32 - 1;
        while right >= 1 {
            if right == 6 {
                right = 5;
            }
            for vert in 0..size {
                for j in 0..2 {
                    let x = (right - j) as usize;
                    let upward = (right + 1) & 2 == 0;
                    let y = if upward { size - 1 - vert } else { vert };
                    if !self.fixed[y * size + x] && i < data.len() * 8 {
                        self.modules[y * size + x] = data[i >> 3] >> (7 - (i & 7)) & 1 != 0;
                        i += 1;
                    }
                }
            }
            right -= 2;
        }
    }

    fn apply_mask(&mut self, mask: u8) {
        let size = self.size;
        for y in 0..size {
            for x in 0..size {
                let invert = match mask {
                    0 => (x + y) % 2 == 0,
                    1 => y % 2 == 0,
                    2 => x % 3 == 0,
                    3 => (x + y) % 3 == 0,
                    4 => (x / 3 + y / 2) % 2 == 0,
                    5 => x * y % 2 + x * y % 3 == 0,
                    6 => (x * y % 2 + x * y % 3) % 2 == 0,
                    _ => ((x + y) % 2 + x * y % 3) % 2 == 0,
                };
                if invert && !self.fixed[y * size + x] {
                    self.modules[y * size + x] ^= true;
                }
            }
        }
    }

    /// The standard's score for how hard this masked code is to read (lower is better).
    fn penalty(&self) -> u32 {
        let size = self.size;
        let at = |x: usize, y: usize| self.modules[y * size + x];
        let mut result = 0u32;
        // runs of one colour, and patterns that look like a corner square, along rows then columns
        for swap in [false, true] {
            for a in 0..size {
                let mut run_color = false;
                let mut run = 0usize;
                let mut history = [0usize; 7];
                for b in 0..size {
                    let dark = if swap { at(a, b) } else { at(b, a) };
                    if dark == run_color {
                        run += 1;
                        if run == 5 {
                            result += 3;
                        } else if run > 5 {
                            result += 1;
                        }
                    } else {
                        self.add_history(run, &mut history);
                        if !run_color {
                            result += self.count_patterns(&history) * 40;
                        }
                        run_color = dark;
                        run = 1;
                    }
                }
                if run_color {
                    self.add_history(run, &mut history);
                    run = 0;
                }
                self.add_history(run + size, &mut history);
                result += self.count_patterns(&history) * 40;
            }
        }
        // 2×2 blocks of one colour
        for y in 0..size - 1 {
            for x in 0..size - 1 {
                let c = at(x, y);
                if c == at(x + 1, y) && c == at(x, y + 1) && c == at(x + 1, y + 1) {
                    result += 3;
                }
            }
        }
        // dark and light out of balance
        let dark = self.modules.iter().filter(|&&m| m).count();
        let total = size * size;
        let k = ((dark * 20).abs_diff(total * 10) + total - 1) / total - 1;
        result + k as u32 * 10
    }

    fn add_history(&self, mut run: usize, history: &mut [usize; 7]) {
        if history[0] == 0 {
            run += self.size; // (the light border around the code counts)
        }
        history.copy_within(0..6, 1);
        history[0] = run;
    }

    fn count_patterns(&self, h: &[usize; 7]) -> u32 {
        let n = h[1];
        let core = n > 0 && h[2] == n && h[3] == n * 3 && h[4] == n && h[5] == n;
        u32::from(core && h[0] >= n * 4 && h[6] >= n) + u32::from(core && h[6] >= n * 4 && h[0] >= n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capacities_match_the_standard() {
        // (version, L, M, Q, H) bytes, from the standard's table
        for (v, l, m, q, h) in [
            (1u8, 17, 14, 11, 7),
            (2, 32, 26, 20, 14),
            (3, 53, 42, 32, 24),
            (4, 78, 62, 46, 34),
            (5, 106, 84, 60, 44),
            (6, 134, 106, 74, 58),
            (7, 154, 122, 86, 64),
            (8, 192, 152, 108, 84),
            (9, 230, 180, 130, 98),
            (10, 271, 213, 151, 119),
            (11, 321, 251, 177, 137),
            (15, 520, 412, 292, 220),
            (20, 858, 666, 482, 382),
            (25, 1273, 997, 715, 535),
            (27, 1465, 1125, 805, 625),
            (30, 1732, 1370, 982, 742),
            (35, 2303, 1809, 1283, 983),
            (40, 2953, 2331, 1663, 1273),
        ] {
            assert_eq!((capacity(v, Ecc::Low), capacity(v, Ecc::Medium), capacity(v, Ecc::Quartile), capacity(v, Ecc::High)), (l, m, q, h), "version {v}");
        }
    }

    #[test]
    fn reed_solomon_known_vector() {
        // the standard's worked example (version 1-M, "01234567"): 16 data bytes, 10 error-correction bytes
        let data = [0x10, 0x20, 0x0C, 0x56, 0x61, 0x80, 0xEC, 0x11, 0xEC, 0x11, 0xEC, 0x11, 0xEC, 0x11, 0xEC, 0x11];
        assert_eq!(rs_remainder(&data, &rs_divisor(10)), [0xA5, 0x24, 0xD4, 0xC1, 0xED, 0x36, 0xC7, 0x87, 0x2C, 0x55]);
        assert_eq!(rs_divisor(7), [0x7F, 0x7A, 0x9A, 0xA4, 0x0B, 0x44, 0x75]);
    }

    #[test]
    fn picks_the_smallest_size_that_fits() {
        assert_eq!(encode(b"", Ecc::Medium).map(|q| (q.version, q.size)), Some((1, 21)));
        assert_eq!(encode(&[b'a'; 14], Ecc::Medium).map(|q| q.version), Some(1));
        assert_eq!(encode(&[b'a'; 15], Ecc::Medium).map(|q| q.version), Some(2));
        assert_eq!(encode(&[b'a'; 213], Ecc::Medium).map(|q| q.version), Some(10));
        assert_eq!(encode(&[b'a'; 214], Ecc::Medium).map(|q| q.version), Some(11));
        assert_eq!(encode(&[b'a'; 1200], Ecc::Medium).map(|q| q.version), Some(29));
        assert_eq!(encode(&[b'a'; 2331], Ecc::Medium).map(|q| (q.version, q.size)), Some((40, 177)));
        assert_eq!(encode(&[b'a'; 2332], Ecc::Medium), None);
    }

    fn rows(q: &Qr) -> Vec<String> {
        (0..q.size).map(|y| (0..q.size).map(|x| if q.dark(x, y) { '#' } else { '.' }).collect()).collect()
    }

    #[test]
    fn fixed_patterns_are_where_the_standard_puts_them() {
        for len in [3usize, 40, 300, 1200] {
            let q = encode(&vec![b'x'; len], Ecc::Medium).unwrap();
            let r = rows(&q);
            let n = q.size;
            for (x, y) in [(0, 0), (n - 7, 0), (0, n - 7)] {
                for (i, want) in ["#######", "#.....#", "#.###.#", "#.###.#", "#.###.#", "#.....#", "#######"].iter().enumerate() {
                    assert_eq!(&r[y + i][x..x + 7], *want, "corner square at {x},{y} (version {})", q.version);
                }
            }
            for i in 8..n - 8 {
                assert_eq!((q.dark(i, 6), q.dark(6, i)), (i % 2 == 0, i % 2 == 0), "timing at {i}");
            }
            assert!(q.dark(8, n - 8), "the dark module");
            // the format bits, read back from both copies, say "M" and the mask (and pass their own check)
            let first: Vec<(usize, usize)> = (0..6).map(|i| (8, i)).chain([(8, 7), (8, 8), (7, 8)]).chain((9..15).map(|i| (14 - i, 8))).collect();
            let second: Vec<(usize, usize)> = (0..8).map(|i| (n - 1 - i, 8)).chain((8..15).map(|i| (8, n - 15 + i))).collect();
            for copy in [first, second] {
                let bits = copy.iter().enumerate().fold(0u32, |acc, (i, &(x, y))| acc | u32::from(q.dark(x, y)) << i) ^ 0x5412;
                assert_eq!(bits >> 10, u32::from(q.mask), "level M is 00, then the mask");
                let mut rem = bits >> 10;
                for _ in 0..10 {
                    rem = (rem << 1) ^ ((rem >> 9) * 0x537);
                }
                assert_eq!(rem, bits & 0x3FF);
            }
        }
    }

    /// What QRCoder 1.6 (the library Pixo 2 used) makes for the same text at level M.
    const REFERENCE_A: &str = "\
#######...##...##..#..#######
#.....#....##....#....#.....#
#.###.#.###.#.#.#.#...#.###.#
#.###.#.#.#......####.#.###.#
#.###.#.##..####...#..#.###.#
#.....#.#.##.####.....#.....#
#######.#.#.#.#.#.#.#.#######
........#....#......#........
#.#####..##...##.##.#.#####..
###....######...#..#..#.#...#
...#..#..#..#..##......##....
...#...###..#.##..##.##.#..#.
..#.#.####.....#######.#.##..
####...##.#.###..###..#.#.#.#
####..##...#.#####...##...#..
.#..#...#.####.#.....#.#...#.
##.####.#..#..##.##.##....#..
###....##.##....##.#.##.###.#
#...####....#..###....#..##..
#..#....#.###.##...#.##.#..#.
#.#...###...#...##..#####.###
........##.#.##..####...#####
#######..#.#.###.####.#.###..
#.....#.#..#.#..#...#...#...#
#.###.#.#...#.##.##.########.
#.###.#.#.#..#..##..##.#...##
#.###.#.####..###..##.#.##.#.
#.....#...#.#.......##.##..#.
#######.###.##.####......##..";

    #[test]
    fn matches_the_reference_encoder_module_for_module() {
        // version 3 (one block, an alignment square)
        let text = b"http://192.168.1.20:48654/?k=3f9a1c";
        let want: Vec<&str> = REFERENCE_A.lines().collect();
        let same_mask = (0..8).find(|&m| rows(&encode_with(text, Ecc::Medium, Some(m)).unwrap()) == want);
        assert!(same_mask.is_some(), "the data, error correction and format bits all agree under one of the masks");
        let auto = encode(text, Ecc::Medium).unwrap();
        assert_eq!((auto.version, auto.size, Some(auto.mask)), (3, 29, same_mask), "and the standard's scoring picks that mask");

        // version 10 (five interleaved blocks, version bits, six alignment squares): the whole square by its SHA-256
        let long = "pixo phone link test vector, lowercase only so it stays in byte mode; ".repeat(3);
        let digest = |q: &Qr| crate::hash::hex(&crate::hash::sha256(rows(q).join("\n").as_bytes()));
        let auto = encode(long.as_bytes(), Ecc::Medium).unwrap();
        assert_eq!((auto.version, auto.size), (10, 57));
        let same_mask = (0..8).find(|&m| digest(&encode_with(long.as_bytes(), Ecc::Medium, Some(m)).unwrap()) == "4f836e4456726fa51a9c221702a1b97ce534fcba84d6d5aaf8292cdc39d12092");
        assert_eq!(same_mask, Some(auto.mask));
    }

    #[test]
    fn png_is_well_formed() {
        let q = encode(b"http://192.168.1.20:48654/#k=abcdef", Ecc::Medium).unwrap();
        let png = q.to_png(3);
        assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        let side = (q.size + 8) * 3;
        assert_eq!(&png[16..24], &[(side as u32).to_be_bytes(), (side as u32).to_be_bytes()].concat()[..]);
        // every chunk's checksum holds, and the pixels unpack to the right amount
        let (mut at, mut idat) = (8, Vec::new());
        while at < png.len() {
            let len = u32::from_be_bytes([png[at], png[at + 1], png[at + 2], png[at + 3]]) as usize;
            let body = &png[at + 4..at + 8 + len];
            assert_eq!(crc32(0, body).to_be_bytes(), png[at + 8 + len..at + 12 + len]);
            if &body[..4] == b"IDAT" {
                idat.extend_from_slice(&body[4..]);
            }
            at += 12 + len;
        }
        let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&idat).unwrap();
        assert_eq!(raw.len(), (side.div_ceil(8) + 1) * side);
        // a dark module of the top-left corner square is black, the quiet zone white
        let pixel = |x: usize, y: usize| raw[y * (side.div_ceil(8) + 1) + 1 + x / 8] >> (7 - x % 8) & 1;
        assert_eq!((pixel(0, 0), pixel(11, 11), pixel(12, 12), pixel(14, 14), pixel(15, 15)), (1, 1, 0, 0, 1));
    }
}
