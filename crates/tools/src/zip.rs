//! Zip files, read and written piece by piece (never a whole file in memory): the Toolbox's Zip and Unzip, and the
//! ffmpeg build that's fetched on demand. Deflate and stored entries, Zip64 for the big ones, UTF-8 names.
//! Everything here blocks (disk work): call it from a worker thread.

use crate::hash::crc32;
use miniz_oxide::deflate::core::CompressorOxide;
use miniz_oxide::deflate::stream::deflate;
use miniz_oxide::inflate::stream::{inflate, InflateState};
use miniz_oxide::{DataFormat, MZError, MZFlush, MZStatus};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ZipError {
    /// Not a zip, cut short, or a checksum that doesn't match.
    Damaged,
    /// Password-protected.
    Locked,
    /// An entry that would land outside the folder it's unpacked into.
    Outside,
    Cancelled,
    Io(String),
}

fn io(e: std::io::Error) -> ZipError {
    ZipError::Io(e.to_string())
}

/// One file or folder inside a zip.
#[derive(Clone, Debug, Default)]
pub struct Entry {
    /// As written in the zip (`/` between folders).
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    packed: u64,
    method: u16,
    flags: u16,
    crc: u32,
    offset: u64,
}

pub struct ZipReader {
    file: File,
    pub entries: Vec<Entry>,
}

fn u16_at(b: &[u8], at: usize) -> u64 {
    b.get(at..at + 2).map_or(0, |s| u64::from(u16::from_le_bytes([s[0], s[1]])))
}

fn u32_at(b: &[u8], at: usize) -> u64 {
    b.get(at..at + 4).map_or(0, |s| u64::from(u32::from_le_bytes([s[0], s[1], s[2], s[3]])))
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    b.get(at..at + 8).map_or(0, |s| u64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]))
}

/// The most a zip's list of entries may weigh (a damaged or hostile file can't make Pixo take gigabytes).
const MAX_DIRECTORY: u64 = 256 * 1024 * 1024;

impl ZipReader {
    /// Reads the list of entries.
    pub fn open(path: &Path) -> Result<ZipReader, ZipError> {
        let mut file = File::open(path).map_err(io)?;
        let len = file.metadata().map_err(io)?.len();
        // the end record: in the last 64 KB (a comment may follow it)
        let tail_len = len.min(65_557);
        let mut tail = vec![0u8; tail_len as usize];
        file.seek(SeekFrom::Start(len - tail_len)).map_err(io)?;
        file.read_exact(&mut tail).map_err(io)?;
        let end = (0..tail.len().saturating_sub(21)).rev().find(|&i| tail[i..i + 4] == [0x50, 0x4B, 0x05, 0x06] && i + 22 + u16_at(&tail, i + 20) as usize <= tail.len()).ok_or(ZipError::Damaged)?;
        let (mut count, mut dir_size, mut dir_offset) = (u16_at(&tail, end + 10), u32_at(&tail, end + 12), u32_at(&tail, end + 16));
        if count == 0xFFFF || dir_size == 0xFFFF_FFFF || dir_offset == 0xFFFF_FFFF {
            // Zip64: a locator just before the end record says where the real numbers are
            let locator = end.checked_sub(20).filter(|&l| tail[l..l + 4] == [0x50, 0x4B, 0x06, 0x07]).ok_or(ZipError::Damaged)?;
            let mut end64 = [0u8; 56];
            file.seek(SeekFrom::Start(u64_at(&tail, locator + 8))).map_err(io)?;
            file.read_exact(&mut end64).map_err(|_| ZipError::Damaged)?;
            if end64[..4] != [0x50, 0x4B, 0x06, 0x06] {
                return Err(ZipError::Damaged);
            }
            (count, dir_size, dir_offset) = (u64_at(&end64, 32), u64_at(&end64, 40), u64_at(&end64, 48));
        }
        if dir_size > MAX_DIRECTORY || dir_offset.checked_add(dir_size).is_none_or(|e| e > len) || count > dir_size / 46 {
            return Err(ZipError::Damaged);
        }
        let mut dir = vec![0u8; dir_size as usize];
        file.seek(SeekFrom::Start(dir_offset)).map_err(io)?;
        file.read_exact(&mut dir).map_err(|_| ZipError::Damaged)?;

        let mut entries = Vec::with_capacity(count as usize);
        let mut at = 0usize;
        for _ in 0..count {
            if at + 46 > dir.len() || dir[at..at + 4] != [0x50, 0x4B, 0x01, 0x02] {
                return Err(ZipError::Damaged);
            }
            let (name_len, extra_len, comment_len) = (u16_at(&dir, at + 28) as usize, u16_at(&dir, at + 30) as usize, u16_at(&dir, at + 32) as usize);
            let next = at + 46 + name_len + extra_len + comment_len;
            if next > dir.len() {
                return Err(ZipError::Damaged);
            }
            // shortcut: names without the UTF-8 mark are read as UTF-8 too (as .NET did), not as the old DOS code page
            let name = String::from_utf8_lossy(&dir[at + 46..at + 46 + name_len]).into_owned();
            let mut e = Entry {
                is_dir: name.ends_with('/') || name.ends_with('\\'),
                name,
                flags: u16_at(&dir, at + 8) as u16,
                method: u16_at(&dir, at + 10) as u16,
                crc: u32_at(&dir, at + 16) as u32,
                packed: u32_at(&dir, at + 20),
                size: u32_at(&dir, at + 24),
                offset: u32_at(&dir, at + 42),
            };
            // the Zip64 extra: the real value of each number that didn't fit, in this order
            let extra = &dir[at + 46 + name_len..at + 46 + name_len + extra_len];
            let mut x = 0;
            while x + 4 <= extra.len() {
                let (id, size) = (u16_at(extra, x), u16_at(extra, x + 2) as usize);
                if id == 1 {
                    let mut field = x + 4;
                    for slot in [&mut e.size, &mut e.packed, &mut e.offset] {
                        if *slot == 0xFFFF_FFFF && field + 8 <= (x + 4 + size).min(extra.len()) {
                            *slot = u64_at(extra, field);
                            field += 8;
                        }
                    }
                }
                x += 4 + size;
            }
            entries.push(e);
            at = next;
        }
        Ok(ZipReader { file, entries })
    }

    /// Unpacks one entry into `out`, checked against its size and checksum. `stop()` true gives up.
    pub fn extract(&mut self, e: &Entry, out: &mut dyn Write, stop: &dyn Fn() -> bool) -> Result<(), ZipError> {
        if e.flags & 1 != 0 {
            return Err(ZipError::Locked);
        }
        let mut head = [0u8; 30];
        self.file.seek(SeekFrom::Start(e.offset)).map_err(io)?;
        self.file.read_exact(&mut head).map_err(|_| ZipError::Damaged)?;
        if head[..4] != [0x50, 0x4B, 0x03, 0x04] {
            return Err(ZipError::Damaged);
        }
        self.file.seek(SeekFrom::Current((u16_at(&head, 26) + u16_at(&head, 28)) as i64)).map_err(io)?;

        let mut inbuf = vec![0u8; 128 * 1024];
        let (mut left, mut made, mut crc) = (e.packed, 0u64, 0u32);
        match e.method {
            0 => {
                while left > 0 {
                    if stop() {
                        return Err(ZipError::Cancelled);
                    }
                    let n = left.min(inbuf.len() as u64) as usize;
                    self.file.read_exact(&mut inbuf[..n]).map_err(|_| ZipError::Damaged)?;
                    crc = crc32(crc, &inbuf[..n]);
                    out.write_all(&inbuf[..n]).map_err(io)?;
                    left -= n as u64;
                    made += n as u64;
                }
            }
            8 => {
                let mut state = InflateState::new_boxed(DataFormat::Raw);
                let mut outbuf = vec![0u8; 256 * 1024];
                let (mut pos, mut filled) = (0usize, 0usize);
                loop {
                    if stop() {
                        return Err(ZipError::Cancelled);
                    }
                    if pos == filled && left > 0 {
                        filled = left.min(inbuf.len() as u64) as usize;
                        self.file.read_exact(&mut inbuf[..filled]).map_err(|_| ZipError::Damaged)?;
                        left -= filled as u64;
                        pos = 0;
                    }
                    let r = inflate(&mut state, &inbuf[pos..filled], &mut outbuf, MZFlush::None);
                    pos += r.bytes_consumed;
                    made += r.bytes_written as u64;
                    if made > e.size {
                        return Err(ZipError::Damaged); // (more than it said: not unpacked without end)
                    }
                    crc = crc32(crc, &outbuf[..r.bytes_written]);
                    out.write_all(&outbuf[..r.bytes_written]).map_err(io)?;
                    match r.status {
                        Ok(MZStatus::StreamEnd) => break,
                        Ok(_) | Err(MZError::Buf) if r.bytes_consumed > 0 || r.bytes_written > 0 || (pos == filled && left > 0) => {}
                        _ => return Err(ZipError::Damaged),
                    }
                }
            }
            _ => return Err(ZipError::Damaged), // shortcut: Deflate64/LZMA/… entries aren't read; add them if users meet such zips
        }
        if made != e.size || crc != e.crc {
            return Err(ZipError::Damaged);
        }
        Ok(())
    }
}

/// Where an entry lands inside the folder it's unpacked into; `None` when its name would leave that folder (`..`,
/// a drive, a rooted path) or isn't a name Windows can hold. Instant.
pub fn safe_relative(name: &str) -> Option<PathBuf> {
    if name.starts_with(['/', '\\']) {
        return None;
    }
    let mut path = PathBuf::new();
    for part in name.split(['/', '\\']) {
        if part.is_empty() || part == "." {
            continue;
        }
        // (Windows drops dots and spaces at the end of a name: ".. " would be "..")
        if part.trim_end_matches(['.', ' ']).is_empty() || part.chars().any(|c| c < ' ' || matches!(c, ':' | '<' | '>' | '"' | '|' | '?' | '*')) {
            return None;
        }
        path.push(part);
    }
    (!path.as_os_str().is_empty()).then_some(path)
}

/// The file's "where it came from" stream (Windows' Mark of the Web).
fn zone_of(path: &Path) -> std::path::PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(":Zone.Identifier");
    s.into()
}

/// Unpacks every entry of `zip` into the folder `dest` (made if missing). Every name is checked before anything is
/// written: one entry pointing outside refuses the whole zip. Returns how many files were written.
pub fn extract_all(zip: &Path, dest: &Path, stop: &dyn Fn() -> bool) -> Result<u64, ZipError> {
    let mut reader = ZipReader::open(zip)?;
    let entries = std::mem::take(&mut reader.entries);
    let mut targets = Vec::with_capacity(entries.len());
    for e in &entries {
        targets.push(dest.join(safe_relative(&e.name).ok_or(ZipError::Outside)?));
        if e.flags & 1 != 0 {
            return Err(ZipError::Locked);
        }
    }
    // a few MB that unpack to more than the disk holds (entries can share their data) is refused up front
    let total = entries.iter().map(|e| e.size).fold(0u64, u64::saturating_add);
    if crate::phone_link::free_space(dest.ancestors().find(|d| d.exists()).unwrap_or(dest)).is_some_and(|free| total > free) {
        return Err(ZipError::Io("not enough free space to unpack it".into()));
    }
    // a zip that came from the internet hands its mark on to what's inside (as Explorer does)
    let mark = fs::read(zone_of(zip)).ok();
    fs::create_dir_all(dest).map_err(io)?;
    let mut files = 0;
    for (e, target) in entries.iter().zip(&targets) {
        if stop() {
            return Err(ZipError::Cancelled);
        }
        if e.is_dir {
            fs::create_dir_all(target).map_err(io)?;
            continue;
        }
        if let Some(dir) = target.parent() {
            fs::create_dir_all(dir).map_err(io)?;
        }
        let mut out = File::create_new(target).map_err(io)?;
        reader.extract(e, &mut out, stop)?;
        if let Some(mark) = &mark {
            let _ = fs::write(zone_of(target), mark);
        }
        files += 1;
    }
    Ok(files)
}

pub struct ZipWriter {
    file: File,
    pos: u64,
    directory: Vec<u8>,
    count: u64,
}

fn dos_time(unix: i64) -> (u16, u16) {
    let t = pixo_core::time::local_from_unix(unix);
    if t.year < 1980 {
        return (0, 0x21); // 1980-01-01, the oldest a zip can say
    }
    let date = (((t.year - 1980).min(127) as u16) << 9) | ((t.month as u16) << 5) | t.day as u16;
    let time = ((t.hour as u16) << 11) | ((t.minute as u16) << 5) | (t.second as u16 / 2);
    (time, date)
}

impl ZipWriter {
    pub fn create(path: &Path) -> Result<ZipWriter, ZipError> {
        Ok(ZipWriter { file: File::create(path).map_err(io)?, pos: 0, directory: Vec::new(), count: 0 })
    }

    fn put(&mut self, bytes: &[u8]) -> Result<(), ZipError> {
        self.file.write_all(bytes).map_err(io)?;
        self.pos += bytes.len() as u64;
        Ok(())
    }

    /// Adds the file `src` under `name` (`/` between folders).
    pub fn add_file(&mut self, src: &Path, name: &str, stop: &dyn Fn() -> bool) -> Result<(), ZipError> {
        let mut file = File::open(src).map_err(io)?;
        let meta = file.metadata().map_err(io)?;
        let modified = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
        self.add(name, &mut file, meta.len(), modified, stop)
    }

    /// Adds what `data` gives under `name`. `size_hint`: about how much is coming (it decides the Zip64 form).
    pub fn add(&mut self, name: &str, data: &mut dyn Read, size_hint: u64, modified_unix: i64, stop: &dyn Fn() -> bool) -> Result<(), ZipError> {
        let name_bytes = name.as_bytes();
        if name_bytes.len() > 0xFFFF {
            return Err(ZipError::Io("name too long".into()));
        }
        let big = size_hint >= 0xFFFF_0000;
        let (time, date) = dos_time(modified_unix);
        let start = self.pos;
        let mut head = Vec::with_capacity(50 + name_bytes.len());
        head.extend_from_slice(&[0x50, 0x4B, 0x03, 0x04]);
        head.extend_from_slice(&(if big { 45u16 } else { 20 }).to_le_bytes());
        head.extend_from_slice(&0x0800u16.to_le_bytes()); // names are UTF-8
        head.extend_from_slice(&8u16.to_le_bytes());
        head.extend_from_slice(&time.to_le_bytes());
        head.extend_from_slice(&date.to_le_bytes());
        head.extend_from_slice(&[0; 12]); // checksum and sizes: filled in once known
        head.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        head.extend_from_slice(&(if big { 20u16 } else { 0 }).to_le_bytes());
        head.extend_from_slice(name_bytes);
        if big {
            head.extend_from_slice(&[1, 0, 16, 0]);
            head.extend_from_slice(&[0; 16]);
        }
        self.put(&head)?;

        let mut comp = Box::<CompressorOxide>::default();
        comp.set_format_and_level(DataFormat::Raw, 6);
        let mut inbuf = vec![0u8; 128 * 1024];
        let mut outbuf = vec![0u8; 128 * 1024];
        let (mut crc, mut size, mut packed) = (0u32, 0u64, 0u64);
        'file: loop {
            if stop() {
                return Err(ZipError::Cancelled);
            }
            let n = loop {
                match data.read(&mut inbuf) {
                    Ok(n) => break n,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(e) => return Err(io(e)),
                }
            };
            crc = crc32(crc, &inbuf[..n]);
            size += n as u64;
            let flush = if n == 0 { MZFlush::Finish } else { MZFlush::None };
            let mut input = &inbuf[..n];
            loop {
                let r = deflate(&mut comp, input, &mut outbuf, flush);
                input = &input[r.bytes_consumed..];
                self.put(&outbuf[..r.bytes_written])?;
                packed += r.bytes_written as u64;
                match r.status {
                    Ok(MZStatus::StreamEnd) => break 'file,
                    Ok(_) | Err(MZError::Buf) if n > 0 && input.is_empty() && r.bytes_written < outbuf.len() => break,
                    Ok(_) => {}
                    Err(_) if r.bytes_written > 0 || r.bytes_consumed > 0 => {}
                    Err(e) => return Err(ZipError::Io(format!("compressing failed ({e:?})"))),
                }
            }
        }
        if !big && (size > 0xFFFF_FFFE || packed > 0xFFFF_FFFE) {
            return Err(ZipError::Io("the file grew while it was being zipped".into()));
        }

        // the numbers, now known, into the header written before the data
        let end = self.pos;
        let mut patch = Vec::with_capacity(12);
        patch.extend_from_slice(&crc.to_le_bytes());
        let (packed32, size32) = if big { (u32::MAX, u32::MAX) } else { (packed as u32, size as u32) };
        patch.extend_from_slice(&packed32.to_le_bytes());
        patch.extend_from_slice(&size32.to_le_bytes());
        self.file.seek(SeekFrom::Start(start + 14)).map_err(io)?;
        self.file.write_all(&patch).map_err(io)?;
        if big {
            self.file.seek(SeekFrom::Start(start + 30 + name_bytes.len() as u64 + 4)).map_err(io)?;
            self.file.write_all(&size.to_le_bytes()).map_err(io)?;
            self.file.write_all(&packed.to_le_bytes()).map_err(io)?;
        }
        self.file.seek(SeekFrom::Start(end)).map_err(io)?;

        let far = start >= 0xFFFF_FFFF;
        let mut extra = Vec::new();
        if big || far {
            if big {
                extra.extend_from_slice(&size.to_le_bytes());
                extra.extend_from_slice(&packed.to_le_bytes());
            }
            if far {
                extra.extend_from_slice(&start.to_le_bytes());
            }
            let mut field = vec![1u8, 0];
            field.extend_from_slice(&(extra.len() as u16).to_le_bytes());
            field.extend_from_slice(&extra);
            extra = field;
        }
        let d = &mut self.directory;
        d.extend_from_slice(&[0x50, 0x4B, 0x01, 0x02]);
        d.extend_from_slice(&45u16.to_le_bytes());
        d.extend_from_slice(&(if big || far { 45u16 } else { 20 }).to_le_bytes());
        d.extend_from_slice(&0x0800u16.to_le_bytes());
        d.extend_from_slice(&8u16.to_le_bytes());
        d.extend_from_slice(&time.to_le_bytes());
        d.extend_from_slice(&date.to_le_bytes());
        d.extend_from_slice(&patch);
        d.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        d.extend_from_slice(&(extra.len() as u16).to_le_bytes());
        d.extend_from_slice(&[0; 10]); // no comment, disk 0, no attributes
        d.extend_from_slice(&(if far { u32::MAX } else { start as u32 }).to_le_bytes());
        d.extend_from_slice(name_bytes);
        d.extend_from_slice(&extra);
        self.count += 1;
        Ok(())
    }

    /// Writes the list of entries and closes the file (pushed to the disk).
    pub fn finish(mut self) -> Result<(), ZipError> {
        let (dir_offset, dir_size, count) = (self.pos, self.directory.len() as u64, self.count);
        let directory = std::mem::take(&mut self.directory);
        self.put(&directory)?;
        if count >= 0xFFFF || dir_offset >= 0xFFFF_FFFF || dir_size >= 0xFFFF_FFFF {
            let end64 = self.pos;
            let mut b = vec![0x50, 0x4B, 0x06, 0x06];
            b.extend_from_slice(&44u64.to_le_bytes());
            b.extend_from_slice(&[45, 0, 45, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            for v in [count, count, dir_size, dir_offset] {
                b.extend_from_slice(&v.to_le_bytes());
            }
            b.extend_from_slice(&[0x50, 0x4B, 0x06, 0x07, 0, 0, 0, 0]);
            b.extend_from_slice(&end64.to_le_bytes());
            b.extend_from_slice(&1u32.to_le_bytes());
            self.put(&b)?;
        }
        let mut b = vec![0x50, 0x4B, 0x05, 0x06, 0, 0, 0, 0];
        let short = count.min(0xFFFF) as u16;
        b.extend_from_slice(&short.to_le_bytes());
        b.extend_from_slice(&short.to_le_bytes());
        b.extend_from_slice(&(dir_size.min(0xFFFF_FFFF) as u32).to_le_bytes());
        b.extend_from_slice(&(dir_offset.min(0xFFFF_FFFF) as u32).to_le_bytes());
        b.extend_from_slice(&[0, 0]);
        self.put(&b)?;
        self.file.sync_all().map_err(io)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GO: &dyn Fn() -> bool = &|| false;

    fn make(path: &Path, entries: &[(&str, &[u8])]) {
        let mut w = ZipWriter::create(path).unwrap();
        for (name, data) in entries {
            w.add(name, &mut &data[..], data.len() as u64, 1_795_369_620, GO).unwrap();
        }
        w.finish().unwrap();
    }

    #[test]
    fn duplicate_entries_never_overwrite_the_first_file() {
        let dir = crate::test_dir("zip-duplicate");
        let zip = dir.join("two.zip");
        make(&zip, &[("notes.txt", b"first"), ("notes.txt", b"second")]);
        let out = dir.join("result");
        assert!(extract_all(&zip, &out, GO).is_err());
        assert_eq!(fs::read(out.join("notes.txt")).unwrap(), b"first");
    }

    #[test]
    fn round_trip() {
        let dir = crate::test_dir("zip-round");
        let big: Vec<u8> = (0..700_000u32).map(|i| (i * 7 % 251) as u8 ^ (i >> 9) as u8).collect();
        let zip = dir.join("ü.zip");
        make(&zip, &[("a.txt", b"hello"), ("sub/dir/b ü.bin", &big), ("empty", b"")]);
        let reader = ZipReader::open(&zip).unwrap();
        assert_eq!(reader.entries.iter().map(|e| (e.name.as_str(), e.size)).collect::<Vec<_>>(), [("a.txt", 5), ("sub/dir/b ü.bin", 700_000), ("empty", 0)]);
        let out = dir.join("out");
        assert_eq!(extract_all(&zip, &out, GO), Ok(3));
        assert_eq!(fs::read(out.join("a.txt")).unwrap(), b"hello");
        assert_eq!(fs::read(out.join("sub").join("dir").join("b ü.bin")).unwrap(), big);
        assert_eq!(fs::read(out.join("empty")).unwrap(), b"");
        assert_eq!(extract_all(&zip, &dir.join("stopped"), &|| true), Err(ZipError::Cancelled));
    }

    #[test]
    fn reads_what_windows_wrote() {
        // made by .NET's ZipFile (what Windows' own tools write): "hi.txt" (108 bytes, deflated) and "sub\é.txt" ("x")
        const NET_ZIP: &str = "504b03041400000008000fb9935d88e5a73b0b0000006c0000000600000068692e747874cb48cdc9c957c8a00b0900504b03041400000808000fb9935d8316dc8c03000000010000000a0000007375625cc3a92e747874ab0000504b010214001400000008000fb9935d88e5a73b0b0000006c00000006000000000000000000000000000000000068692e747874504b010214001400000808000fb9935d8316dc8c03000000010000000a000000000000000000000000002f0000007375625cc3a92e747874504b050600000000020002006c0000005a0000000000";
        let dir = crate::test_dir("zip-foreign");
        let zip = dir.join("f.zip");
        let mut bytes: Vec<u8> = (0..NET_ZIP.len() / 2).map(|i| u8::from_str_radix(&NET_ZIP[i * 2..i * 2 + 2], 16).unwrap()).collect();
        fs::write(&zip, &bytes).unwrap();
        let out = dir.join("out");
        assert_eq!(extract_all(&zip, &out, GO), Ok(2));
        assert_eq!(fs::read(out.join("hi.txt")).unwrap(), "hello hello hello ".repeat(6).as_bytes());
        assert_eq!(fs::read(out.join("sub").join("é.txt")).unwrap(), b"x");
        // a wrong checksum is caught
        let at = bytes.windows(4).position(|w| w == [0x50, 0x4B, 0x01, 0x02]).unwrap();
        bytes[at + 16] ^= 1;
        fs::write(&zip, &bytes).unwrap();
        let mut reader = ZipReader::open(&zip).unwrap();
        let e = reader.entries[0].clone();
        assert_eq!(reader.extract(&e, &mut Vec::new(), GO), Err(ZipError::Damaged));
    }

    #[test]
    fn refuses_entries_that_leave_the_folder() {
        let dir = crate::test_dir("zip-outside");
        for bad in ["../evil.txt", "a/../../evil.txt", "/rooted.txt", "\\rooted.txt", "c:/x.txt", "a\\..\\..\\b", "x/.. /y", "name:stream", "a/.../b"] {
            assert_eq!(safe_relative(bad), None, "{bad}");
            let zip = dir.join("bad.zip");
            make(&zip, &[("fine.txt", b"ok"), (bad, b"x")]);
            let out = dir.join("out");
            assert_eq!(extract_all(&zip, &out, GO), Err(ZipError::Outside), "{bad}");
            assert!(!out.exists(), "nothing written at all: {bad}");
        }
        assert!(!dir.join("evil.txt").exists());
        assert_eq!(safe_relative("a/./b//c.txt"), Some(PathBuf::from("a").join("b").join("c.txt")));
        assert_eq!(safe_relative("dir/"), Some(PathBuf::from("dir")));
        assert_eq!(safe_relative("./"), None);
    }

    #[test]
    fn damaged_and_locked_files_say_so() {
        let dir = crate::test_dir("zip-damaged");
        let zip = dir.join("z.zip");
        fs::write(&zip, b"this is not a zip at all").unwrap();
        assert_eq!(ZipReader::open(&zip).err(), Some(ZipError::Damaged));
        fs::write(&zip, b"").unwrap();
        assert_eq!(ZipReader::open(&zip).err(), Some(ZipError::Damaged));
        make(&zip, &[("a.txt", &[7u8; 5000])]);
        let good = fs::read(&zip).unwrap();
        // cut short
        fs::write(&zip, &good[..good.len() - 9]).unwrap();
        assert_eq!(ZipReader::open(&zip).err(), Some(ZipError::Damaged));
        // a byte of the data flipped
        let mut flipped = good.clone();
        flipped[40] ^= 0x55;
        fs::write(&zip, &flipped).unwrap();
        assert_eq!(extract_all(&zip, &dir.join("o1"), GO), Err(ZipError::Damaged));
        // marked as encrypted (in the list of entries)
        let mut locked = good.clone();
        let at = locked.windows(4).position(|w| w == [0x50, 0x4B, 0x01, 0x02]).unwrap();
        locked[at + 8] |= 1;
        fs::write(&zip, &locked).unwrap();
        assert_eq!(extract_all(&zip, &dir.join("o2"), GO), Err(ZipError::Locked));
        assert!(!dir.join("o2").exists());
    }
}
