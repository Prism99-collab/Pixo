//! The Music page's lyrics, from LRCLIB (lrclib.net, an open community database: no account, no key). Only the
//! song's name, artist, album and length are sent, and only when asked with `online`. Each answer is kept on this PC
//! (`<data>\lyrics`, the same files Pixo 2 wrote), so a song is asked for once, offline after; a song with none found
//! is asked again a day later. Timed lyrics ([mm:ss.xx] lines) are preferred; plain text otherwise. Your sync nudge
//! for a song (earlier / later) is kept with it.

use crate::tidy::{ends_ci, starts_ci, strip_brackets};
use crate::util::{hex, sha1};
use pixo_core::{http, store, time};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;

/// One timed line.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub at: Duration,
    pub text: String,
}

/// A song's words: timed lines when the site has them, else plain text; or just "it has no words".
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lyrics {
    pub synced: Vec<Line>,
    pub plain: String,
    pub instrumental: bool,
}

impl Lyrics {
    pub fn any(&self) -> bool {
        !self.synced.is_empty() || !self.plain.trim().is_empty() || self.instrumental
    }
}

/// A file in `lyrics\`, exactly as Pixo 2 wrote it.
#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "PascalCase", default)]
struct Kept {
    synced: Option<String>,
    plain: Option<String>,
    instrumental: bool,
    none: bool,
    at: String,
    offset_ms: i32,
}

struct Remembered {
    lyrics: Option<Lyrics>,
    /// When the site last answered for it (unix seconds; 0: never asked).
    asked: i64,
}

static MEMORY: Mutex<Option<HashMap<String, Remembered>>> = Mutex::new(None);
const DAY: i64 = 24 * 3600;
const AGENT: &str = "Pixo/3 (+https://github.com/Prism99-collab/Pixo)"; // (LRCLIB asks apps to name themselves)

fn remember(key: &str, lyrics: Option<Lyrics>, asked: i64) {
    let mut m = MEMORY.lock().unwrap_or_else(|e| e.into_inner());
    let map = m.get_or_insert_with(HashMap::new);
    if map.len() >= 64 {
        map.clear(); // a long session: start over rather than grow for ever (the disk still has them)
    }
    map.insert(key.to_string(), Remembered { lyrics, asked });
}

/// Lower case one character at a time, the way .NET's invariant culture does it (the keys must match Pixo 2's).
fn lower(s: &str) -> String {
    s.chars()
        .map(|c| {
            let mut l = c.to_lowercase();
            match (l.next(), l.next()) {
                (Some(one), None) => one,
                _ => c,
            }
        })
        .collect()
}

/// The song's key: its cleaned names and its length to the second's ten (a remaster or a live take differs).
/// Instant.
pub fn key(title: &str, artist: &str, length: Duration) -> String {
    format!("{}|{}|{}", lower(&clean(artist, true)), lower(&clean(title, false)), (length.as_secs_f64() / 10.0).round_ties_even() as i64)
}

/// The lyrics, if they're already in memory: `Some(None)` is "looked up, there are none". Instant.
pub fn remembered(key: &str) -> Option<Option<Lyrics>> {
    let m = MEMORY.lock().unwrap_or_else(|e| e.into_inner());
    m.as_ref()?.get(key).map(|r| r.lyrics.clone())
}

/// The lyrics: from memory, from this PC, else asked online (when `online`). `None`: none found, or offline.
/// May block: the disk, then lrclib.net for up to ~9 s an attempt. Call it from a worker thread; there is no
/// cancelling, so check the song is still the one playing when it returns.
pub fn get(title: &str, artist: &str, album: &str, length: Duration, online: bool) -> Option<Lyrics> {
    if title.trim().is_empty() {
        return None;
    }
    let key = key(title, artist, length);
    let now = time::now_unix();
    let fresh = |asked: i64| asked <= now && now - asked < DAY;
    {
        let m = MEMORY.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(r) = m.as_ref().and_then(|m| m.get(&key)) {
            if r.lyrics.is_some() || !online || fresh(r.asked) {
                return r.lyrics.clone();
            }
        }
    }
    let kept = read(&key);
    if let Some(k) = &kept {
        let asked = time::parse_iso(&k.at).unwrap_or(0);
        if !k.none || !online || fresh(asked) {
            let lyrics = if k.none { None } else { Some(from_kept(k)).filter(Lyrics::any) };
            remember(&key, lyrics.clone(), asked);
            return lyrics;
        }
    }
    if !online {
        return None;
    }
    // (offline, or the site didn't answer: asked again next time)
    let found = ask(title, artist, album, length)?.filter(Lyrics::any);
    let synced = found.as_ref().filter(|l| !l.synced.is_empty()).map(|l| {
        let line = |l: &Line| {
            let ms = l.at.as_millis();
            format!("[{:02}:{:02}.{:02}]{}", ms / 60_000, ms / 1000 % 60, ms % 1000 / 10, l.text)
        };
        l.synced.iter().map(line).collect::<Vec<_>>().join("\n")
    });
    write(
        &key,
        &Kept {
            synced,
            plain: found.as_ref().map(|l| l.plain.clone()).filter(|p| !p.is_empty()),
            instrumental: found.as_ref().is_some_and(|l| l.instrumental),
            none: found.is_none(),
            at: time::iso_utc(now),
            offset_ms: kept.map_or(0, |k| k.offset_ms),
        },
    );
    remember(&key, found.clone(), now);
    found
}

fn from_kept(k: &Kept) -> Lyrics {
    Lyrics { synced: k.synced.as_deref().map(parse).unwrap_or_default(), plain: k.plain.clone().unwrap_or_default(), instrumental: k.instrumental }
}

fn fetch(url: &str) -> Option<http::Response> {
    match http::send(&http::Request::get(url).header("User-Agent", AGENT).timeout(9000)) {
        Ok(r) => Some(r),
        Err(e) => {
            pixo_core::log!("lyrics: {e}");
            None
        }
    }
}

/// Asks the site. `None`: no answer (offline, an error). `Some(None)`: it answered, and has nothing.
fn ask(title: &str, artist: &str, album: &str, length: Duration) -> Option<Option<Lyrics>> {
    let q = http::url_encode;
    let (title, first, whole) = (clean(title, false), clean(artist, true), clean_artist(artist));
    let secs = length.as_secs_f64().round_ties_even() as i64;
    // the exact song first (its length within a couple of seconds); the site wants both names for that
    if !first.is_empty() {
        let mut url = format!("https://lrclib.net/api/get?track_name={}&artist_name={}", q(&title), q(&first));
        if !album.is_empty() {
            url += &format!("&album_name={}", q(album));
        }
        if secs > 0 {
            url += &format!("&duration={secs}");
        }
        let r = fetch(&url)?;
        if r.ok() {
            if let Ok(o @ serde_json::Value::Object(_)) = r.json::<serde_json::Value>() {
                return Some(Some(from_json(&o)));
            }
        }
        if r.status != 404 {
            return None;
        }
    } else if secs <= 0 {
        return Some(None); // a name alone, no artist and no length: any song of that name would "match"
    }
    // then a search that takes the closest length: by the first artist, then by all of them as written
    // ("Earth, Wind & Fire" is one name), then by the title alone
    let mut tries = vec![format!("track_name={}&artist_name={}", q(&title), q(&first))];
    if whole != first {
        tries.push(format!("track_name={}&artist_name={}", q(&title), q(&whole)));
    }
    if first.is_empty() {
        tries = vec![format!("track_name={}", q(&title))];
    }
    for query in tries {
        let r = fetch(&format!("https://lrclib.net/api/search?{query}"))?;
        if !r.ok() {
            return None;
        }
        let list: Vec<serde_json::Value> = r.json().unwrap_or_default();
        if let Some(found) = best(&list, length) {
            return Some(Some(found));
        }
    }
    Some(None)
}

/// From search results: timed ones first, the length closest to the song's (a crossfading player reports a song up
/// to ~14 s short). Instant.
pub fn best(list: &[serde_json::Value], length: Duration) -> Option<Lyrics> {
    let want = length.as_secs_f64();
    let timed = |o: &serde_json::Value| o["syncedLyrics"].as_str().is_some_and(|s| !s.trim().is_empty());
    list.iter()
        .filter(|o| o.is_object())
        .map(|o| (o, o["duration"].as_f64().unwrap_or(0.0)))
        .filter(|(_, dur)| want <= 0.0 || *dur <= 0.0 || (-5.0..=14.0).contains(&(dur - want)))
        .min_by(|a, b| {
            let rank = |x: &(&serde_json::Value, f64)| (!timed(x.0), if want <= 0.0 { 0.0 } else { (x.1 - want).abs() });
            let (ra, rb) = (rank(a), rank(b));
            ra.0.cmp(&rb.0).then(ra.1.total_cmp(&rb.1))
        })
        .map(|(o, _)| from_json(o))
}

fn from_json(o: &serde_json::Value) -> Lyrics {
    let text = |name: &str| o[name].as_str().filter(|s| !s.trim().is_empty());
    Lyrics { synced: text("syncedLyrics").map(parse).unwrap_or_default(), plain: text("plainLyrics").unwrap_or("").trim().to_string(), instrumental: o["instrumental"].as_bool().unwrap_or(false) }
}

/// "[01:02.34]" at the start of `s`: (milliseconds, what follows).
fn stamp(s: &str) -> Option<(i64, &str)> {
    let (inner, rest) = s.strip_prefix('[')?.split_once(']')?;
    let (min, sec) = inner.split_once(':')?;
    let (sec, frac) = match sec.find(['.', ':']) {
        Some(i) => (&sec[..i], &sec[i + 1..]),
        None => (sec, "0"),
    };
    let digits = |s: &str, max: usize| (1..=max).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(min, 3) || !digits(sec, 2) || !digits(frac, 3) {
        return None;
    }
    let scale = [100, 10, 1][frac.len() - 1];
    Some((min.parse::<i64>().ok()? * 60_000 + sec.parse::<i64>().ok()? * 1000 + frac.parse::<i64>().ok()? * scale, rest))
}

/// LRC lines ("[01:02.34]words", several stamps on one line, an [offset:ms] tag) into timed lines, in order.
/// Instant.
pub fn parse(lrc: &str) -> Vec<Line> {
    let shift = lrc
        .lines()
        .find_map(|l| {
            let l = l.trim();
            starts_ci(l, "[offset:").then(|| l[8..].split(']').next().unwrap_or("").trim().parse::<i64>().ok()).flatten()
        })
        .unwrap_or(0);
    let mut lines = Vec::new();
    for raw in lrc.lines() {
        let mut rest = raw.trim_start();
        let mut stamps = Vec::new();
        while let Some((ms, after)) = stamp(rest) {
            stamps.push(ms);
            rest = after.trim_start();
        }
        for ms in stamps {
            lines.push(Line { at: Duration::from_millis((ms - shift).max(0) as u64), text: rest.trim_end().to_string() });
        }
    }
    lines.sort_by_key(|l| l.at);
    lines
}

/// The line playing at this moment (`None`: before the first). Instant.
pub fn line_at(lines: &[Line], at: Duration) -> Option<usize> {
    lines.partition_point(|l| l.at <= at).checked_sub(1)
}

const NOISE: &[&str] = &[
    "official", "lyric", "lyrics", "audio", "video", "visualizer", "hd", "4k", "explicit", "clean", "live", "remaster", "remastered", "mono", "stereo", "radio edit",
    "feat", "featuring", "ft", "with",
];

/// " - 2011 Remaster", " - Remastered 2011", " - Single Version", " - Radio Edit" at the end go.
fn strip_edition(s: &str) -> &str {
    for (i, _) in s.match_indices('-') {
        let (left, tail) = (&s[..i], &s[i + 1..]);
        if !left.ends_with(char::is_whitespace) || !tail.starts_with(char::is_whitespace) {
            continue;
        }
        let tail = tail.trim_start();
        let year = tail.len() > 4 && tail.as_bytes()[..4].iter().all(u8::is_ascii_digit) && tail[4..].starts_with(char::is_whitespace);
        let after_year = if year { tail[4..].trim_start() } else { tail };
        if starts_ci(after_year, "remaster") || ["single version", "single edit", "radio version", "radio edit"].iter().any(|w| starts_ci(tail, w)) {
            return left.trim_end();
        }
    }
    s
}

/// The artist as the site may list it, whole: no "(feat. …)", no "VEVO", " - Topic" or "Official" at the end.
fn clean_artist(s: &str) -> String {
    let s = strip_brackets(s, NOISE);
    let mut a = strip_edition(&s).trim();
    if ends_ci(a, "vevo") {
        a = &a[..a.len() - 4];
    } else if ends_ci(a, "official") {
        a = &a[..a.len() - 8];
    } else if ends_ci(a, "topic") {
        // only " - Topic": a band called "Topic" keeps its name
        let before = a[..a.len() - 5].trim_end();
        if let Some(b) = before.strip_suffix('-').filter(|b| b.ends_with(char::is_whitespace)) {
            a = b;
        }
    }
    a.trim().to_string()
}

/// A name as a lyrics site knows it: no "(Official Video)", "- Remastered 2011", "(feat. …)"; for an artist also
/// no "VEVO" or " - Topic", and the first artist only ("A, B & C" → "A"). Instant.
pub fn clean(s: &str, artist: bool) -> String {
    if !artist {
        let s = strip_brackets(s, NOISE);
        return strip_edition(&s).trim().to_string();
    }
    let a = clean_artist(s);
    match a.find([',', '&']) {
        Some(i) if i > 0 => a[..i].trim().to_string(), // the first artist is how the site lists it
        _ => a,
    }
}

// ───────────── the sync nudge, per song ─────────────

/// Your nudge for this song, in milliseconds. Reads a small file: quick, but not for the UI thread.
pub fn offset_ms(key: &str) -> i32 {
    read(key).map_or(0, |k| k.offset_ms)
}

/// Keeps your nudge for this song (-10 s to +10 s). Writes a small file: not for the UI thread.
pub fn set_offset(key: &str, ms: i32) {
    let mut k = read(key).unwrap_or(Kept { none: true, ..Default::default() });
    k.offset_ms = ms.clamp(-10_000, 10_000);
    write(key, &k);
}

fn folder() -> PathBuf {
    pixo_core::paths::data("lyrics")
}

fn path_of(key: &str) -> PathBuf {
    folder().join(format!("{}.json", &hex(&sha1(key.as_bytes()))[..20]))
}

fn read(key: &str) -> Option<Kept> {
    let path = path_of(key);
    if !path.exists() {
        return None;
    }
    store::load_path(&path)
}

fn write(key: &str, k: &Kept) {
    let _ = std::fs::create_dir_all(folder());
    let saved = serde_json::to_vec(k).is_ok_and(|json| store::write_bytes(&path_of(key), &json, false)); // (no .bak: it's only a cache)
    if !saved {
        pixo_core::log!("lyrics: not kept");
    }
}

/// Forgets every song's words kept on this PC (and the sync nudges with them). Deletes files: not for the UI thread.
pub fn clear_kept() {
    *MEMORY.lock().unwrap_or_else(|e| e.into_inner()) = None;
    let _ = std::fs::remove_dir_all(folder());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn lrc_lines_are_read_in_order() {
        let lines = parse("[ar: Someone]\r\n[00:12.5]second\r\n[00:03.58]first\n[01:02.345][02:00]twice\n[00:20:07] colon \nno stamp\n[00:30.00]");
        let got: Vec<(u64, &str)> = lines.iter().map(|l| (l.at.as_millis() as u64, l.text.as_str())).collect();
        assert_eq!(got, [(3580, "first"), (12500, "second"), (20070, "colon"), (30000, ""), (62345, "twice"), (120000, "twice")]);
    }

    #[test]
    fn lrc_offset_tag_moves_every_line() {
        let lines = parse("[offset: +500]\n[00:00.20]early\n[00:02.00]later");
        assert_eq!(lines[0].at, ms(0)); // never before the start
        assert_eq!(lines[1].at, ms(1500));
        assert_eq!(parse("[OFFSET:-250]\n[00:01.00]x")[0].at, ms(1250));
    }

    #[test]
    fn a_stamp_inside_the_words_is_words() {
        let lines = parse("[00:05.00]meet me at [10:30] tonight");
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].text, "meet me at [10:30] tonight");
    }

    #[test]
    fn the_line_for_a_moment() {
        let lines = parse("[00:01.00]a\n[00:02.00]b\n[00:03.00]c");
        assert_eq!(line_at(&lines, ms(500)), None);
        assert_eq!(line_at(&lines, ms(1000)), Some(0));
        assert_eq!(line_at(&lines, ms(2999)), Some(1));
        assert_eq!(line_at(&lines, ms(99_000)), Some(2));
        assert_eq!(line_at(&[], ms(1)), None);
    }

    #[test]
    fn names_are_cleaned_for_the_site() {
        assert_eq!(clean("Hello (Official Video)", false), "Hello");
        assert_eq!(clean("Heroes - 2017 Remaster", false), "Heroes");
        assert_eq!(clean("Heroes - Remastered 2011", false), "Heroes");
        assert_eq!(clean("Song (feat. Someone) [Live at Wembley]", false), "Song");
        assert_eq!(clean("Song - Radio Edit", false), "Song");
        assert_eq!(clean("Monolith (Monologue)", false), "Monolith (Monologue)"); // "mono" is a whole word
        assert_eq!(clean("Up - Down", false), "Up - Down");
        assert_eq!(clean("AdeleVEVO", true), "Adele");
        assert_eq!(clean("Adele - Topic", true), "Adele");
        assert_eq!(clean("Topic", true), "Topic");
        assert_eq!(clean("Daft Punk, Pharrell Williams & Nile Rodgers", true), "Daft Punk");
        assert_eq!(clean_artist("Earth, Wind & Fire"), "Earth, Wind & Fire");
    }

    #[test]
    fn keys_match_pixo_2() {
        // (.NET rounds a half to the even ten: 205 s → 20, 215 s → 22)
        assert_eq!(key("Hello (Official Video)", "AdeleVEVO", Duration::from_secs(295)), "adele|hello|30");
        assert_eq!(key("Hello", "Adele", Duration::from_secs(205)), "adele|hello|20");
        assert_eq!(key("Hello", "Adele", Duration::from_secs(215)), "adele|hello|22");
        assert_eq!(key("ΣΑΣ", "İstanbul", Duration::ZERO), "İstanbul|σασ|0");
        assert_eq!(path_of("lyrics-key").file_name().and_then(|f| f.to_str()), Some("D7ABE99CFC2348ABB1A8.json"));
    }

    #[test]
    fn a_pixo_2_file_reads_and_writes_back() {
        let text = r#"{"Synced":"[00:03.58]Do you remember?\n[00:09.49]I memorize","Plain":null,"Instrumental":false,"None":false,"At":"2026-11-02T18:04:11.5521187Z","OffsetMs":-300}"#;
        let k: Kept = serde_json::from_str(text).unwrap();
        assert_eq!(k.offset_ms, -300);
        assert!(time::parse_iso(&k.at).is_some());
        let l = from_kept(&k);
        assert_eq!(l.synced.len(), 2);
        assert_eq!(l.synced[1], Line { at: ms(9490), text: "I memorize".into() });
        let back = serde_json::to_string(&k).unwrap();
        assert!(back.contains(r#""OffsetMs":-300"#) && back.contains(r#""None":false"#) && back.contains(r#""Plain":null"#));
    }

    #[test]
    fn search_results_prefer_timed_and_the_closest_length() {
        let list: Vec<serde_json::Value> = serde_json::from_str(
            r#"[{"duration":200,"plainLyrics":"plain, exact length"},
                {"duration":260,"syncedLyrics":"[00:01.00]too long"},
                {"duration":207,"syncedLyrics":"[00:01.00]timed, 7 s longer"},
                {"duration":203,"syncedLyrics":"[00:01.00]timed, 3 s longer"},
                {"duration":190,"syncedLyrics":"[00:01.00]too short"}]"#,
        )
        .unwrap();
        assert_eq!(best(&list, Duration::from_secs(200)).unwrap().synced[0].text, "timed, 3 s longer");
        assert_eq!(best(&list[..1], Duration::from_secs(200)).unwrap().plain, "plain, exact length");
        assert!(best(&list[1..2], Duration::from_secs(200)).is_none());
        assert_eq!(best(&list, Duration::ZERO).unwrap().synced[0].text, "too long"); // no length known: the first timed
    }
}
