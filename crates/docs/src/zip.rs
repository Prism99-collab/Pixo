//! A small ZIP reader and writer for the Office formats: stored and deflated entries, CRC-32, UTF-8 names.
//! Zip64, encryption and split archives are refused with a clear message. Reading is bounded: an entry is never
//! inflated past the size asked for, nor an archive past `TOTAL_MAX` in all (a zip bomb costs nothing).

use std::cell::Cell;
use std::path::Path;

/// The most one archive may inflate to, all entries together.
const TOTAL_MAX: u64 = 512 * 1024 * 1024;
/// The largest archive file opened.
const FILE_MAX: u64 = 512 * 1024 * 1024;

const fn crc_table() -> [u32; 256] {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            k += 1;
        }
        t[i] = c;
        i += 1;
    }
    t
}

static CRC: [u32; 256] = crc_table();

pub fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |c, &b| CRC[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8))
}

fn u16_at(d: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(d.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?))
}

#[derive(Clone, Debug, Default)]
pub struct Entry {
    pub name: String,
    /// Its size once inflated, as the archive says.
    pub size: u64,
    compressed: u64,
    method: u16,
    crc: u32,
    offset: u64,
    encrypted: bool,
}

/// An archive held in memory.
#[derive(Debug, Default)]
pub struct Archive {
    data: Vec<u8>,
    pub entries: Vec<Entry>,
    spent: Cell<u64>,
}

impl Archive {
    /// Reads the file (blocks) and its list of entries.
    pub fn open(path: &Path) -> Result<Archive, String> {
        let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
        if size > FILE_MAX {
            return Err("the file is too large to open".into());
        }
        Archive::from_bytes(std::fs::read(path).map_err(|e| e.to_string())?)
    }

    pub fn from_bytes(data: Vec<u8>) -> Result<Archive, String> {
        let bad = || "not a zip archive (or a damaged one)".to_string();
        let zip64 = || "this archive is too large (Zip64 isn't supported)".to_string();
        if data.len() < 22 {
            return Err(bad());
        }
        // the end record: in the last 64 KB (a comment may follow it)
        let lowest = data.len().saturating_sub(22 + 65535);
        let end = (lowest..=data.len() - 22).rev().find(|&i| data[i..i + 4] == [0x50, 0x4B, 5, 6]).ok_or_else(bad)?;
        let count = u16_at(&data, end + 10).ok_or_else(bad)? as usize;
        let dir_size = u32_at(&data, end + 12).ok_or_else(bad)?;
        let dir_offset = u32_at(&data, end + 16).ok_or_else(bad)?;
        if u16_at(&data, end + 4) != Some(0) || u16_at(&data, end + 6) != Some(0) {
            return Err("an archive split over several files isn't supported".into());
        }
        if count == 0xFFFF || dir_size == u32::MAX || dir_offset == u32::MAX {
            return Err(zip64());
        }
        // (bytes before the archive, as in a self-extracting file, shift every offset)
        let base = end.checked_sub(dir_size as usize + dir_offset as usize).ok_or_else(bad)?;
        let mut at = base + dir_offset as usize;
        let mut entries = Vec::with_capacity(count.min(4096));
        for _ in 0..count {
            if u32_at(&data, at) != Some(0x0201_4B50) {
                return Err(bad());
            }
            let field16 = |o| u16_at(&data, at + o).ok_or_else(bad);
            let field32 = |o| u32_at(&data, at + o).ok_or_else(bad);
            let (flags, method, crc) = (field16(8)?, field16(10)?, field32(16)?);
            let (compressed, size, offset) = (field32(20)?, field32(24)?, field32(42)?);
            let (name_len, extra_len, comment_len) = (field16(28)? as usize, field16(30)? as usize, field16(32)? as usize);
            if compressed == u32::MAX || size == u32::MAX || offset == u32::MAX {
                return Err(zip64());
            }
            let raw = data.get(at + 46..at + 46 + name_len).ok_or_else(bad)?;
            // (names not marked UTF-8 are almost always ASCII; anything else is read as Windows text)
            let name = String::from_utf8(raw.to_vec()).unwrap_or_else(|_| crate::text::from_cp1252(raw));
            entries.push(Entry { name, size: size as u64, compressed: compressed as u64, method, crc, offset: base as u64 + offset as u64, encrypted: flags & 1 != 0 });
            at += 46 + name_len + extra_len + comment_len;
        }
        Ok(Archive { data, entries, spent: Cell::new(0) })
    }

    pub fn find(&self, name: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.name == name)
    }

    /// An entry's bytes, checked against its CRC. An error when it's missing, damaged, or larger than `max`.
    pub fn read(&self, name: &str, max: usize) -> Result<Vec<u8>, String> {
        let e = self.find(name).ok_or_else(|| format!("{name} isn't in the archive"))?;
        self.read_entry(e, max)
    }

    pub fn read_entry(&self, e: &Entry, max: usize) -> Result<Vec<u8>, String> {
        let bad = || format!("{} is damaged", e.name);
        if e.encrypted {
            return Err("the archive is protected by a password".into());
        }
        if e.size > max as u64 || self.spent.get() + e.size > TOTAL_MAX {
            return Err(format!("{} is too large to read", e.name));
        }
        let at = e.offset as usize;
        if u32_at(&self.data, at) != Some(0x0403_4B50) {
            return Err(bad());
        }
        let start = at + 30 + u16_at(&self.data, at + 26).ok_or_else(bad)? as usize + u16_at(&self.data, at + 28).ok_or_else(bad)? as usize;
        let packed = self.data.get(start..start.checked_add(e.compressed as usize).ok_or_else(bad)?).ok_or_else(bad)?;
        let out = match e.method {
            0 => packed.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(packed, e.size as usize).map_err(|_| bad())?,
            m => return Err(format!("{} is packed in a way that isn't supported ({m})", e.name)),
        };
        if out.len() as u64 != e.size || crc32(&out) != e.crc {
            return Err(bad());
        }
        self.spent.set(self.spent.get() + e.size);
        Ok(out)
    }

    /// An entry as text: UTF-8 (its mark dropped), or UTF-16 when it starts with that mark.
    pub fn read_text(&self, name: &str, max: usize) -> Result<String, String> {
        let bytes = self.read(name, max)?;
        Ok(match bytes[..] {
            [0xFF, 0xFE, ..] => String::from_utf16_lossy(&bytes[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()),
            [0xFE, 0xFF, ..] => String::from_utf16_lossy(&bytes[2..].chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect::<Vec<_>>()),
            [0xEF, 0xBB, 0xBF, ..] => String::from_utf8_lossy(&bytes[3..]).into_owned(),
            _ => String::from_utf8_lossy(&bytes).into_owned(),
        })
    }
}

/// Builds an archive in memory.
#[derive(Default)]
pub struct Writer {
    out: Vec<u8>,
    dir: Vec<u8>,
    count: usize,
}

impl Writer {
    pub fn new() -> Writer {
        Writer::default()
    }

    /// Adds an entry (deflated when that's smaller). An error past what a plain ZIP can hold.
    pub fn add(&mut self, name: &str, data: &[u8]) -> Result<(), String> {
        let too_big = || "too large for a zip archive (Zip64 isn't supported)".to_string();
        if self.count >= 0xFFFE || name.len() > 0xFFFF || data.len() >= u32::MAX as usize {
            return Err(too_big());
        }
        let deflated = miniz_oxide::deflate::compress_to_vec(data, 8);
        let (method, body): (u16, &[u8]) = if deflated.len() < data.len() { (8, &deflated) } else { (0, data) };
        let offset = u32::try_from(self.out.len()).map_err(|_| too_big())?;
        if self.out.len() + body.len() + self.dir.len() + name.len() + 200 >= u32::MAX as usize {
            return Err(too_big());
        }
        let t = pixo_core::time::local_now();
        let time = (t.hour << 11 | t.minute << 5 | t.second / 2) as u16;
        let date = ((t.year.clamp(1980, 2107) as u32 - 1980) << 9 | t.month << 5 | t.day) as u16;
        let flags: u16 = if name.is_ascii() { 0 } else { 0x800 }; // (the name is UTF-8)
        let mut head = Vec::with_capacity(26);
        for v in [20u16, flags, method, time, date] {
            head.extend_from_slice(&v.to_le_bytes());
        }
        for v in [crc32(data), body.len() as u32, data.len() as u32] {
            head.extend_from_slice(&v.to_le_bytes());
        }
        head.extend_from_slice(&(name.len() as u16).to_le_bytes());
        head.extend_from_slice(&0u16.to_le_bytes());

        self.out.extend_from_slice(&0x0403_4B50u32.to_le_bytes());
        self.out.extend_from_slice(&head);
        self.out.extend_from_slice(name.as_bytes());
        self.out.extend_from_slice(body);

        self.dir.extend_from_slice(&0x0201_4B50u32.to_le_bytes());
        self.dir.extend_from_slice(&20u16.to_le_bytes()); // made by
        self.dir.extend_from_slice(&head);
        self.dir.extend_from_slice(&[0; 10]); // comment length, disk, attributes
        self.dir.extend_from_slice(&offset.to_le_bytes());
        self.dir.extend_from_slice(name.as_bytes());
        self.count += 1;
        Ok(())
    }

    pub fn finish(mut self) -> Vec<u8> {
        let (dir_offset, dir_size) = (self.out.len() as u32, self.dir.len() as u32);
        self.out.append(&mut self.dir);
        self.out.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
        self.out.extend_from_slice(&[0; 4]);
        self.out.extend_from_slice(&(self.count as u16).to_le_bytes());
        self.out.extend_from_slice(&(self.count as u16).to_le_bytes());
        self.out.extend_from_slice(&dir_size.to_le_bytes());
        self.out.extend_from_slice(&dir_offset.to_le_bytes());
        self.out.extend_from_slice(&[0; 2]);
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<u8> {
        let mut w = Writer::new();
        w.add("[Content_Types].xml", b"<Types/>").unwrap();
        w.add("word/document.xml", "<w:t>héllo</w:t>".repeat(500).as_bytes()).unwrap();
        w.add("dossier/été ☀.txt", "ça marche".as_bytes()).unwrap();
        w.add("empty.bin", b"").unwrap();
        w.finish()
    }

    #[test]
    fn round_trip() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        let bytes = sample();
        assert!(bytes.len() < 1500, "the repeated text is deflated");
        let z = Archive::from_bytes(bytes).unwrap();
        assert_eq!(z.entries.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["[Content_Types].xml", "word/document.xml", "dossier/été ☀.txt", "empty.bin"]);
        assert_eq!(z.read("[Content_Types].xml", 100).unwrap(), b"<Types/>");
        assert_eq!(z.read_text("word/document.xml", 1 << 20).unwrap(), "<w:t>héllo</w:t>".repeat(500));
        assert_eq!(z.read_text("dossier/été ☀.txt", 100).unwrap(), "ça marche");
        assert_eq!(z.read("empty.bin", 0).unwrap(), b"");
        assert!(z.read("nope", 100).is_err());
        assert!(z.read("word/document.xml", 100).is_err_and(|e| e.contains("too large")));
    }

    /// Windows' own unzipper agrees with what was written.
    #[test]
    fn windows_opens_it() {
        let dir = crate::test_dir("zip-expand");
        let file = dir.join("sample.zip");
        std::fs::write(&file, sample()).unwrap();
        let out = dir.join("out");
        let script = format!("Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force", file.display(), out.display());
        let done = std::process::Command::new(std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32\\WindowsPowerShell\\v1.0\\powershell.exe")).args(["-NoProfile", "-NonInteractive", "-Command", &script]).output().unwrap();
        assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
        assert_eq!(std::fs::read(out.join("[Content_Types].xml")).unwrap(), b"<Types/>");
        assert_eq!(std::fs::read_to_string(out.join("word").join("document.xml")).unwrap(), "<w:t>héllo</w:t>".repeat(500));
        assert_eq!(std::fs::read_to_string(out.join("dossier").join("été ☀.txt")).unwrap(), "ça marche");
        assert_eq!(std::fs::metadata(out.join("empty.bin")).unwrap().len(), 0);
    }

    #[test]
    fn damaged_archives_are_errors_not_panics() {
        let good = sample();
        assert!(Archive::from_bytes(Vec::new()).is_err() && Archive::from_bytes(b"PK\x03\x04 not really".to_vec()).is_err());
        // cut anywhere, or with any one byte changed: an error or a clean read, never a panic
        for cut in (0..good.len()).step_by(7) {
            if let Ok(z) = Archive::from_bytes(good[..cut].to_vec()) {
                for e in &z.entries {
                    let _ = z.read_entry(e, 1 << 20);
                }
            }
            let mut flipped = good.clone();
            flipped[cut] ^= 0xFF;
            if let Ok(z) = Archive::from_bytes(flipped) {
                for e in &z.entries {
                    let _ = z.read_entry(e, 1 << 20);
                }
            }
        }
        // a changed byte inside the data is caught by the CRC
        let mut wrong = good.clone();
        let at = wrong.windows(8).position(|w| w == b"<Types/>").unwrap();
        wrong[at + 1] = b'X';
        assert!(Archive::from_bytes(wrong).unwrap().read("[Content_Types].xml", 100).is_err());
    }

    #[test]
    fn zip64_and_bombs_are_refused() {
        let mut z64 = sample();
        let end = z64.len() - 22;
        z64[end + 10..end + 12].copy_from_slice(&[0xFF, 0xFF]);
        assert!(Archive::from_bytes(z64).is_err_and(|e| e.contains("Zip64")));
        // an entry that claims to be small but inflates to much more stops at its claim
        let mut w = Writer::new();
        w.add("big", &vec![0u8; 4_000_000]).unwrap();
        let mut bomb = w.finish();
        let dir = bomb.windows(4).rposition(|w| w == [0x50, 0x4B, 1, 2]).unwrap();
        bomb[dir + 24..dir + 28].copy_from_slice(&1000u32.to_le_bytes());
        assert!(Archive::from_bytes(bomb).unwrap().read("big", 1 << 30).is_err());
    }
}
