//! Pictures the AI makes: the size to ask for, the picture the user attached to restyle, and saving the result
//! under a safe, free file name.

use crate::util::{cut, rx};
use pixo_core::store;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Encode a decoded and re-encoded PNG for the provider's multimodal input.
pub fn png_url(png: &[u8]) -> String {
    format!("data:image/png;base64,{}", crate::util::base64(png))
}

pub const MAX_BYTES: usize = 32 * 1024 * 1024;

/// The size to generate: the shape the model named ("wide", "tall", "portrait", "landscape", "square"), else what
/// the prompt's own words suggest. Instant.
pub fn size(shape: &str, prompt: &str) -> (u32, u32) {
    let says = |words: &'static crate::rx::Rx| words.is_match(prompt);
    match shape.to_lowercase().as_str() {
        "wide" => (1536, 864),
        "tall" => (864, 1536),
        "portrait" => (960, 1280),
        "landscape" => (1280, 960),
        "square" => (1024, 1024),
        _ if says(rx!(r"9\s*:\s*16|phone wallpaper|mobile wallpaper|vertical|story\b")) => (864, 1536),
        _ if says(rx!(r"16\s*:\s*9|wide\b|banner|cinematic|desktop")) => (1536, 864),
        _ if says(rx!(r"square|1\s*:\s*1\b")) => (1024, 1024),
        _ if says(rx!(r"portrait|phone|poster|affiche|3\s*:\s*4")) => (960, 1280),
        _ if says(rx!(r"4\s*:\s*3")) => (1280, 960),
        _ if says(rx!(r"landscape|wallpaper|fond d.[ée]cran|paysage")) => (1536, 864),
        _ => (1024, 1024),
    }
}

/// The newest picture the user attached in this conversation, as its `data:` link (its own type kept). Only
/// pictures the user supplied are ever used. Instant.
pub fn attachment(messages: &[Value]) -> Option<String> {
    for message in messages.iter().rev() {
        if message.get("role").and_then(Value::as_str) != Some("user") {
            continue;
        }
        for part in message.get("content").and_then(Value::as_array).into_iter().flatten() {
            let url = part.get("image_url").and_then(|u| u.get("url")).and_then(Value::as_str);
            if let (Some("image_url"), Some(url)) = (part.get("type").and_then(Value::as_str), url) {
                if rx!(r"^data:image/(?:png|jpeg|jpg|webp|gif);base64,.+").is_match(cut(url, 64)) {
                    return Some(url.to_string());
                }
            }
        }
    }
    None
}

/// What kind of picture these bytes are (its usual extension) and its size, read from the file's header.
fn sniff(b: &[u8]) -> Option<(&'static str, u32, u32)> {
    let be16 = |i: usize| b.get(i..i + 2).map(|s| u16::from_be_bytes([s[0], s[1]]) as u32);
    let le16 = |i: usize| b.get(i..i + 2).map(|s| u16::from_le_bytes([s[0], s[1]]) as u32);
    let be32 = |i: usize| b.get(i..i + 4).map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]]));
    let le32 = |i: usize| b.get(i..i + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]));
    if b.starts_with(b"\x89PNG\r\n\x1a\n") && b.get(12..16) == Some(b"IHDR") {
        return Some((".png", be32(16)?, be32(20)?));
    }
    if b.starts_with(b"\xFF\xD8") {
        let mut i = 2;
        while i + 4 <= b.len() {
            if b[i] != 0xFF {
                i += 1;
                continue;
            }
            let marker = b[i + 1];
            if matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
                return Some((".jpg", be16(i + 7)?, be16(i + 5)?));
            }
            if matches!(marker, 0xFF | 0x00 | 0x01 | 0xD0..=0xD9) {
                i += if marker == 0xFF { 1 } else { 2 };
                continue;
            }
            i += 2 + be16(i + 2)? as usize;
        }
        return None;
    }
    if b.starts_with(b"GIF8") {
        return Some((".gif", le16(6)?, le16(8)?));
    }
    if b.starts_with(b"BM") {
        return Some((".bmp", le32(18)?, le32(22)?));
    }
    if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
        return match b.get(12..16)? {
            b"VP8 " => Some((".webp", le16(26)? & 0x3FFF, le16(28)? & 0x3FFF)),
            b"VP8L" => {
                let v = le32(21)?;
                Some((".webp", (v & 0x3FFF) + 1, ((v >> 14) & 0x3FFF) + 1))
            }
            b"VP8X" => Some((".webp", (le32(24)? & 0xFF_FFFF) + 1, (le32(27)? & 0xFF_FFFF) + 1)),
            _ => None,
        };
    }
    None
}

/// Saves a generated picture in `folder` under `filename` (made safe; " (2)", " (3)"… when taken) and gives its
/// path and size. Blocks while the file is written. `Err`: a readable reason; nothing was written.
///
/// shortcut: the bytes are kept in the format the model sent them (Pixo 2 re-encoded to the asked .png/.jpg
/// through WPF and decoded every row first), so the extension follows the real format; re-encode through WIC if a
/// model starts sending formats Windows' photo apps can't open.
pub fn save(folder: &Path, filename: &str, bytes: &[u8], cancel: &AtomicBool) -> Result<(PathBuf, u32, u32), String> {
    let cancelled = || cancel.load(Ordering::Relaxed).then(|| "Cancelled".to_string()).map_or(Ok(()), Err);
    cancelled()?;
    if bytes.is_empty() || bytes.len() > MAX_BYTES {
        return Err("Invalid picture size.".into());
    }
    let (ext, w, h) = sniff(bytes).ok_or("Invalid picture.")?;
    if w < 1 || h < 1 || w as u64 * h as u64 > 40_000_000 {
        return Err("Invalid picture dimensions.".into());
    }
    let name = filename.rsplit(['\\', '/']).next().unwrap_or("").trim().trim_matches('.');
    let stem = name.rfind('.').map_or(name, |i| &name[..i]);
    let stem: String = stem.chars().map(|c| if (c as u32) < 32 || "\"<>|:*?\\/".contains(c) { '_' } else { c }).collect();
    let mut stem = cut(&stem, 96).trim_end_matches([' ', '.']).to_string();
    if stem.is_empty() {
        let t = pixo_core::time::local_now();
        stem = format!("AI {:04}-{:02}-{:02} {:02}.{:02}.{:02}", t.year, t.month, t.day, t.hour, t.minute, t.second);
    }
    if rx!(r"^(?:con|prn|nul|aux|com\d|lpt\d)\s*(?:\.|$)").is_match(&stem) {
        stem.insert(0, '_');
    }
    for n in 1..10_000 {
        cancelled()?;
        let path = folder.join(if n == 1 { format!("{stem}{ext}") } else { format!("{stem} ({n}){ext}") });
        if path.exists() {
            continue;
        }
        return if store::write_bytes(&path, bytes, false) { Ok((path, w, h)) } else { Err("The picture couldn't be saved.".into()) };
    }
    Err("The picture couldn't be saved.".into())
}

#[cfg(test)]
pub(crate) fn tiny_png(w: u32, h: u32) -> Vec<u8> {
    let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
    b.extend(w.to_be_bytes());
    b.extend(h.to_be_bytes());
    b.extend([8, 6, 0, 0, 0]);
    b
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sizes() {
        assert_eq!(size("Wide", ""), (1536, 864));
        assert_eq!(size("", "a phone wallpaper of the sea"), (864, 1536));
        assert_eq!(size("", "cinematic city"), (1536, 864));
        assert_eq!(size("", "a poster for a concert"), (960, 1280));
        assert_eq!(size("", "ratio 4 : 3"), (1280, 960));
        assert_eq!(size("", "un fond d'écran"), (1536, 864));
        assert_eq!(size("odd", "a cat"), (1024, 1024));
    }

    #[test]
    fn newest_user_picture() {
        let messages = vec![
            json!({"role": "user", "content": [{"type": "image_url", "image_url": {"url": "data:image/png;base64,OLD"}}]}),
            json!({"role": "assistant", "content": [{"type": "image_url", "image_url": {"url": "data:image/png;base64,NOTMINE"}}]}),
            json!({"role": "user", "content": [{"type": "text", "text": "x"}, {"type": "image_url", "image_url": {"url": "https://a/b.png"}}, {"type": "image_url", "image_url": {"url": "data:image/JPEG;base64,NEW"}}]}),
            json!({"role": "user", "content": "plain"}),
        ];
        assert_eq!(attachment(&messages).as_deref(), Some("data:image/JPEG;base64,NEW"));
        assert_eq!(attachment(&messages[3..]), None);
    }

    #[test]
    fn headers() {
        assert_eq!(sniff(&tiny_png(640, 480)), Some((".png", 640, 480)));
        let jpeg = b"\xFF\xD8\xFF\xE0\x00\x04ab\xFF\xC0\x00\x11\x08\x01\x00\x02\x00\x03";
        assert_eq!(sniff(jpeg), Some((".jpg", 512, 256)));
        assert_eq!(sniff(b"GIF89a\x10\x00\x20\x00"), Some((".gif", 16, 32)));
        assert_eq!(sniff(b"hello"), None);
        assert_eq!(sniff(b"\xFF\xD8\xFF"), None);
    }

    #[test]
    fn saves_under_a_safe_free_name() {
        let (_guard, dir) = crate::util::testing::data();
        let folder = dir.join("pictures");
        let _ = std::fs::create_dir_all(&folder);
        let stop = AtomicBool::new(false);
        let png = tiny_png(4, 2);
        let (first, w, h) = save(&folder, r"..\..\evil<name>.jpg", &png, &stop).expect("saved");
        assert_eq!((first.file_name().and_then(|n| n.to_str()), w, h), (Some("evil_name_.png"), 4, 2));
        let (second, ..) = save(&folder, "evil<name>.png", &png, &stop).expect("saved");
        assert_eq!(second.file_name().and_then(|n| n.to_str()), Some("evil_name_ (2).png"));
        let (reserved, ..) = save(&folder, "con.png", &png, &stop).expect("saved");
        assert_eq!(reserved.file_name().and_then(|n| n.to_str()), Some("_con.png"));
        assert_eq!(save(&folder, "x.png", b"", &stop), Err("Invalid picture size.".into()));
        assert_eq!(save(&folder, "x.png", b"not a picture", &stop), Err("Invalid picture.".into()));
        assert_eq!(save(&folder, "x.png", &tiny_png(100_000, 100_000), &stop), Err("Invalid picture dimensions.".into()));
        stop.store(true, Ordering::Relaxed);
        assert_eq!(save(&folder, "x.png", &png, &stop), Err("Cancelled".into()));
    }
}
