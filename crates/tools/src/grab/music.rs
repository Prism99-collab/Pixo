//! Music services that don't hand out their files (Spotify, Apple Music, Deezer) still say which songs a link holds.
//! Each song is found on YouTube Music (the official studio audio first, then YouTube, by title and length), saved as
//! audio, and named and tagged with the service's own title, artist and album. An album, a playlist or an artist's
//! top songs go into a folder of their own. A song typed in words is found the same way.
use super::*;

/// One song, as the music service names it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Song {
    pub title: String,
    pub artist: String,
    pub album: String,
    /// 0 when unknown.
    pub seconds: f64,
}

/// What a link holds: one song, or a named list of them.
#[derive(Debug, Default, PartialEq)]
pub struct Songs {
    pub name: String,
    pub list: Vec<Song>,
    pub single: bool,
    /// Items the service listed but didn't identify as searchable music.
    pub skipped: usize,
}

/// What YouTube had for a search.
#[derive(Clone, Debug, PartialEq)]
struct Hit {
    url: String,
    title: String,
    credit: String,
    seconds: f64,
}

const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";

fn tidy_text(s: &str) -> String {
    s.replace('\u{a0}', " ").split_whitespace().collect::<Vec<_>>().join(" ").chars().filter(|c| !c.is_control()).take(200).collect()
}

/// A link this module answers: a music service's song, album, playlist or artist, or a YouTube Music search.
pub fn recognizes(link: &Link) -> bool {
    let host = link.host();
    spotify::recognizes(link)
        || on_domain(host, "deezer.com")
        || matches!(host, "deezer.page.link" | "link.deezer.com" | "dzr.page.link")
        || host == "music.apple.com"
        || (host == "music.youtube.com" && link.path == "/search")
}

/// The link that finds `words` as a song (what the Downloads page queues for a song typed without a link).
pub fn search_link(words: &str) -> Option<String> {
    // Never turn a rejected URL, local file path or malformed service URI into
    // a public music search. Valid links have already been handled by Grab.
    let words = words.trim();
    if words.contains("://") || words.contains('\\') || words.starts_with('/')
        || words.starts_with("./") || words.starts_with("../")
        || words.split_once(':').is_some_and(|(scheme, rest)| {
            !rest.starts_with(char::is_whitespace) && !scheme.is_empty()
                && scheme.bytes().all(|b| b.is_ascii_alphanumeric() || b"+.-".contains(&b))
        })
        || words.chars().count() > 200
    {
        return None;
    }
    let words = tidy_text(words);
    (words.chars().count() >= 2 && words.chars().count() <= 200).then(|| format!("https://music.youtube.com/search?q={}", http::url_encode(&words)))
}

fn get(url: &str, cancel: &Cancel) -> Result<String, String> {
    let mut req = Request::get(url).header("User-Agent", BROWSER_UA).header("Accept-Language", "en-US,en;q=0.8");
    req.timeout_ms = 12_000;
    let (res, body) = fetch_request(&req, 8_000_000, true, cancel).map_err(|e| e.message)?;
    if !res.ok() {
        return Err(format!("the music service answered {}", res.status));
    }
    Ok(String::from_utf8_lossy(&body).into_owned())
}

fn json(url: &str, cancel: &Cancel) -> Result<serde_json::Value, String> {
    serde_json::from_str(&get(url, cancel)?).map_err(|_| "the music service's answer couldn't be read".to_string())
}

/// The first `kind/id` a page names for `host` ("open.spotify.com/album/…"): where a short link leads.
fn named_in(body: &str, host: &str, kinds: &[&str], id_ok: fn(&str) -> bool) -> Option<(String, String)> {
    let mut at = 0;
    while let Some(i) = body[at..].find(host) {
        at += i + host.len();
        let rest = body[at..].trim_start_matches('/');
        let rest = rest.split_once('/').filter(|(lang, _)| lang.len() == 2 || lang.starts_with("intl-")).map_or(rest, |(_, r)| r);
        for kind in kinds {
            if let Some(tail) = rest.strip_prefix(kind).and_then(|t| t.strip_prefix('/')) {
                let id: String = tail.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
                if id_ok(&id) {
                    return Some((kind.to_string(), id));
                }
            }
        }
    }
    None
}

// ───────────────────────────── Spotify ─────────────────────────────

fn spotify_id(id: &str) -> bool {
    id.len() == 22 && id.bytes().all(|c| c.is_ascii_alphanumeric())
}

/// "track", "album", "playlist" or "artist", and the id.
fn spotify_target(link: &Link, cancel: &Cancel) -> Result<(String, String), String> {
    const KINDS: [&str; 4] = ["track", "album", "playlist", "artist"];
    if matches!(link.host(), "spotify.link" | "spotify.app.link") {
        let page = get(&link.as_string(), cancel)?;
        if let Some(url) = spotify::meta(&page, "og:url") {
            // A playlist page can mention its first track before its canonical URL.
            let canonical = Link::parse(&url).filter(|l| l.host() == "open.spotify.com")
                .ok_or("Please paste the full Spotify link")?;
            return spotify_target(&canonical, cancel);
        }
        return named_in(&page, "open.spotify.com", &KINDS, spotify_id).ok_or_else(|| "This Spotify link doesn't lead to a song, album or playlist".into());
    }
    let mut parts = link.path.trim_matches('/').split('/').filter(|p| !p.starts_with("intl-") && *p != "embed");
    let mut kind = parts.next().unwrap_or("");
    if kind == "user" && parts.next().is_some_and(|name| !name.is_empty()) && parts.next() == Some("playlist") {
        kind = "playlist";
    }
    let id = parts.next().unwrap_or("");
    if !KINDS.contains(&kind) {
        return Err(if matches!(kind, "episode" | "show") { "Podcasts on Spotify can't be saved".into() } else { "Paste a Spotify song, album, playlist or artist".into() });
    }
    spotify_id(id).then(|| (kind.to_string(), id.to_string())).ok_or_else(|| "That Spotify link is cut short".into())
}

/// The songs of a Spotify page, from the public player Spotify gives every site (no account).
pub(super) fn spotify(link: &Link, cancel: &Cancel) -> Result<Songs, String> {
    let (kind, id) = spotify_target(link, cancel)?;
    let result = get(&format!("https://open.spotify.com/embed/{kind}/{id}"), cancel)
        .and_then(|html| spotify_songs(&html, &kind));
    // Share the same fallback with the Versions picker. Never mistake the
    // first track on a playlist or album for a single song.
    if result.is_err() && kind == "track" && !is_cancelled(cancel) {
        if let Some(songs) = Link::parse(&format!("https://open.spotify.com/track/{id}"))
            .and_then(|url| spotify::preview(&url, cancel))
            .and_then(|html| spotify::preview_song(&html, &id))
        {
            return Ok(songs);
        }
    }
    result
}

fn spotify_songs(html: &str, kind: &str) -> Result<Songs, String> {
    let data = tags(html, &["script"]).find_map(|(at, tag)| {
        if attr(tag, "id")? != "__NEXT_DATA__" { return None; }
        html[at + tag.len()..].split_once("</script>").map(|(json, _)| json)
    }).ok_or("Spotify's page has changed: the songs couldn't be read")?;
    let data: serde_json::Value = serde_json::from_str(data).map_err(|_| "Spotify's page couldn't be read")?;
    let e = &data["props"]["pageProps"]["state"]["data"]["entity"];
    let text = |v: &serde_json::Value| tidy_text(v.as_str().unwrap_or(""));
    let name = [&e["name"], &e["title"]].into_iter().map(text).find(|s| !s.is_empty()).unwrap_or_default();
    let track = |t: &serde_json::Value, title: String| {
        let mut artist = t["artists"].as_array().into_iter().flatten()
            .map(|a| text(&a["name"])).filter(|a| !a.is_empty()).collect::<Vec<_>>().join(", ");
        if artist.is_empty() {
            artist = text(&t["subtitle"]);
        }
        let seconds = t["duration"].as_f64().unwrap_or(0.) / 1000.;
        Song { title, artist, seconds, ..Song::default() }
    };
    if kind == "track" {
        let song = track(e, name.clone());
        if name.is_empty() || song.artist.is_empty() {
            return Err("Spotify didn't say which song this is".into());
        }
        return Ok(Songs { name, list: vec![song], single: true, skipped: 0 });
    }
    let album = if kind == "album" { name.clone() } else { String::new() };
    let rows = e["trackList"].as_array().map(Vec::as_slice).unwrap_or_default();
    // Don't send local files, podcasts or ambiguous artistless rows to a public search.
    let list: Vec<_> = rows.iter().filter_map(|t| {
        if t["entityType"].as_str().is_some_and(|ty| !ty.eq_ignore_ascii_case("track"))
            || t["uri"].as_str().is_some_and(|uri| !uri.is_empty() && !uri.starts_with("spotify:track:"))
        {
            return None;
        }
        let title = [&t["title"], &t["name"]].into_iter().map(text).find(|s| !s.is_empty())?;
        let mut song = track(t, title);
        song.album.clone_from(&album);
        (!song.artist.is_empty()).then_some(song)
    }).collect();
    if list.is_empty() {
        if !rows.is_empty() {
            return Err("Spotify didn't list any identifiable songs here".into());
        }
        return Err("This Spotify list is empty or private".into());
    }
    let name = if kind == "artist" { format!("{name} · top songs") } else { name };
    Ok(Songs { name, skipped: rows.len() - list.len(), list, single: false })
}

// ───────────────────────────── Deezer ─────────────────────────────

fn deezer_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 20 && id.bytes().all(|c| c.is_ascii_digit())
}

/// The songs of a Deezer link, from Deezer's public API.
fn deezer(link: &Link, cancel: &Cancel) -> Result<Songs, String> {
    const KINDS: [&str; 3] = ["track", "album", "playlist"];
    let (kind, id) = if on_domain(link.host(), "deezer.com") {
        named_in(&link.as_string(), "deezer.com", &KINDS, deezer_id)
    } else {
        named_in(&get(&link.as_string(), cancel)?, "deezer.com", &KINDS, deezer_id)
    }
    .ok_or("Paste a Deezer song, album or playlist")?;
    let v = json(&format!("https://api.deezer.com/{kind}/{id}"), cancel)?;
    if v.get("error").is_some() {
        return Err("Deezer doesn't share this one".into());
    }
    let text = |v: &serde_json::Value| tidy_text(v.as_str().unwrap_or(""));
    let song = |t: &serde_json::Value, album: &str| Song {
        title: text(&t["title"]),
        artist: text(&t["artist"]["name"]),
        album: [text(&t["album"]["title"]), album.to_string()].into_iter().find(|a| !a.is_empty()).unwrap_or_default(),
        seconds: t["duration"].as_f64().unwrap_or(0.),
    };
    let name = text(&v["title"]);
    if kind == "track" {
        return Ok(Songs { name, list: vec![song(&v, "")], single: true, skipped: 0 });
    }
    let album = if kind == "album" { name.clone() } else { String::new() };
    let list: Vec<Song> = v["tracks"]["data"].as_array().into_iter().flatten().map(|t| song(t, &album)).filter(|s| !s.title.is_empty()).collect();
    if list.is_empty() {
        return Err("This Deezer list is empty or private".into());
    }
    Ok(Songs { name, list, single: false, skipped: 0 })
}

// ───────────────────────────── Apple Music ─────────────────────────────

/// The songs of an Apple Music song or album, from Apple's public catalogue lookup.
fn apple(link: &Link, cancel: &Cancel) -> Result<Songs, String> {
    let parts: Vec<&str> = link.path.trim_matches('/').split('/').collect();
    let country = parts.first().filter(|c| c.len() == 2 && c.bytes().all(|b| b.is_ascii_alphabetic())).copied().unwrap_or("us");
    let song_id = link.query.trim_start_matches('?').split('&').find_map(|p| p.strip_prefix("i=")).filter(|i| deezer_id(i));
    let last = parts.last().copied().unwrap_or("");
    let (kind, id) = match (parts.get(1).copied(), song_id) {
        (_, Some(song)) => ("song", song),
        (Some("song"), None) if deezer_id(last) => ("song", last),
        (Some("album"), None) if deezer_id(last) => ("album", last),
        (Some("playlist"), _) => return Err("Apple Music playlists can't be read: paste a song or an album".into()),
        _ => return Err("Paste an Apple Music song or album".into()),
    };
    let entity = if kind == "album" { "&entity=song&limit=200" } else { "" };
    let v = json(&format!("https://itunes.apple.com/lookup?id={id}&country={country}{entity}"), cancel)?;
    let text = |v: &serde_json::Value| tidy_text(v.as_str().unwrap_or(""));
    let results = v["results"].as_array().cloned().unwrap_or_default();
    let list: Vec<Song> = results
        .iter()
        .filter(|r| r["wrapperType"] == "track")
        .map(|r| Song { title: text(&r["trackName"]), artist: text(&r["artistName"]), album: text(&r["collectionName"]), seconds: r["trackTimeMillis"].as_f64().unwrap_or(0.) / 1000. })
        .filter(|s| !s.title.is_empty())
        .collect();
    if list.is_empty() {
        return Err("Apple Music doesn't list this one".into());
    }
    let name = if kind == "album" { results.iter().find(|r| r["wrapperType"] == "collection").map(|r| text(&r["collectionName"])).unwrap_or_default() } else { list[0].title.clone() };
    Ok(Songs { name, single: kind == "song", list, skipped: 0 })
}

/// The songs a link holds. Blocks on the network.
fn songs_of(link: &Link, cancel: &Cancel) -> Result<Songs, String> {
    let host = link.host();
    if spotify::recognizes(link) {
        spotify(link, cancel)
    } else if host == "music.apple.com" {
        apple(link, cancel)
    } else if host == "music.youtube.com" {
        let words = link.query.trim_start_matches('?').split('&').find_map(|p| p.strip_prefix("q=")).map(|q| String::from_utf8_lossy(&percent_decode(&q.replace('+', " "))).into_owned()).unwrap_or_default();
        let words = tidy_text(&words);
        if words.is_empty() {
            return Err("Type the song to look for".into());
        }
        Ok(Songs { name: words.clone(), list: vec![Song { title: words, ..Default::default() }], single: true, skipped: 0 })
    } else {
        deezer(link, cancel)
    }
}

// ───────────────────────────── finding a song ─────────────────────────────

/// Only for comparisons. Keep the original spelling in searches, file names and tags.
/// Compatibility composition joins decomposed accents and normalizes full-width text.
fn comparison(text: &str) -> String {
    use windows::Win32::Globalization::{NormalizeString, NormalizationD, NormalizationKC};
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    let src: Vec<_> = text.encode_utf16().collect();
    let mut dst = vec![0; src.len() * 3];
    let n = unsafe { NormalizeString(NormalizationKC, &src, Some(&mut dst)) };
    let normalized = if n > 0 { String::from_utf16_lossy(&dst[..n as usize]) } else { text.to_owned() };
    normalized.chars().flat_map(char::to_lowercase).filter_map(|c| match c {
        // Drop optional Arabic stretching and vowel marks, never letters.
        '\u{0640}' | '\u{064b}'..='\u{0652}' | '\u{0670}' | '\u{200e}' | '\u{200f}' => None,
        '–' | '—' | '−' => Some('-'),
        // Restrict accent folding to Latin script. Decomposing arbitrary
        // letters would change Japanese and Korean words into different ones.
        '\u{00c0}'..='\u{024f}' | '\u{1e00}'..='\u{1eff}' => {
            let mut chars = [0u16; 8];
            let n = unsafe { NormalizeString(NormalizationD, &[c as u16], Some(&mut chars)) };
            Some(if n > 1 && chars[0] < 128 { chars[0] as u8 as char } else { c })
        }
        _ => Some(c),
    }).collect()
}

/// A title as words to compare: lower case, without "(feat. …)", "[Official Video]", " - 2011 Remaster" and the like.
fn words_of(title: &str) -> Vec<String> {
    let title = comparison(title);
    let mut t = String::new();
    let mut depth = 0;
    for c in title.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = (depth - 1).max(0),
            _ if depth == 0 => t.push(c),
            _ => {}
        }
    }
    // "Title - 2011 Remaster", "Title - Radio Edit": the version, not the name ("Artist - Title" stays whole)
    let t = match t.rsplit_once(" - ") {
        Some((name, version)) if ["remaster", "version", "edit", "mix", "mono", "stereo", "from ", "demo", "bonus", "single"].iter().any(|w| version.contains(w)) => name.to_string(),
        _ => t,
    };
    let words: Vec<_> = t.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty() && !matches!(*w, "feat" | "ft" | "the" | "a")).map(str::to_string).collect();
    if words.is_empty() {
        // Some tracks are entirely parenthesized, e.g. "(Intro)".
        title.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect()
    } else {
        words
    }
}

/// A bilingual title can use a dash on one service and parentheses on
/// another. Match the complete subtitle before dropping parenthesized tags.
fn full_title(title: &str) -> Vec<String> {
    words_of(&title.replace(['(', ')', '[', ']', '（', '）', '【', '】'], " "))
}

/// A typed search may contain artist and title in either order. Require each
/// requested word, including repeats, before auto-selecting a recording.
fn same_song(want: &str, got: &str) -> bool {
    let (want, mut remaining) = (words_of(want), words_of(got));
    if want.is_empty() {
        return false;
    }
    for word in &want {
        let Some(i) = remaining.iter().position(|w| w == word) else { return false };
        remaining.swap_remove(i);
    }
    true
}

/// A different recording than the one wanted (live, a cover, a remix, sped up…), unless the wanted title says so.
fn other_version(want: &str, got: &str) -> bool {
    // Mark whole words only. An artist like Oliver is not a live performance.
    let normalized = |s: &str| format!(" {} ", comparison(s).split(|c: char| !c.is_alphanumeric()).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" "));
    let (want, got) = (normalized(want), normalized(got));
    ["live", "cover", "karaoke", "instrumental", "remix", "sped up", "speed up", "slowed", "reverb", "8d", "nightcore", "reaction", "acoustic", "mashup", "1 hour", "loop",
        "radio edit", "clean version", "en vivo", "ao vivo", "acustico", "acoustique", "现场版", "翻唱", "ライブ", "ريمكس", "مسرعة"]
        .iter()
        .any(|w| {
            let marker = format!(" {w} ");
            got.contains(&marker) != want.contains(&marker)
        })
}

fn check_stop(cancel: &Cancel) -> Result<(), GrabError> {
    if is_cancelled(cancel) { Err(stopped()) } else { Ok(()) }
}

pub(super) fn available(row: &serde_json::Value) -> bool {
    !matches!(row["live_status"].as_str(), Some("is_live" | "is_upcoming"))
        && row["is_live"].as_bool() != Some(true)
        && !matches!(row["availability"].as_str(),
            Some("private" | "premium_only" | "subscriber_only" | "needs_auth"))
}

fn hits(exe: &Path, what: &str, cancel: &Cancel) -> Result<Vec<Hit>, GrabError> {
    check_stop(cancel)?;
    let mut cmd = Command::new(exe);
    cmd.env("PYTHONIOENCODING", "utf-8");
    cmd.args(["--ignore-config", "--flat-playlist", "--playlist-end", "6", "--dump-json", "--no-warnings", "--skip-download", "--socket-timeout", "10", "--retries", "2", "--", what]);
    let mut found = Vec::new();
    let result = run_program(&mut cmd, Some(Duration::from_secs(40)), cancel, &mut |line| {
        let Ok(row) = serde_json::from_str::<serde_json::Value>(line) else { return };
        let id = row["id"].as_str().unwrap_or("");
        if id.len() == 11 && id.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_')) && available(&row) {
            let title = tidy_text(row["title"].as_str().unwrap_or(""));
            if !title.is_empty() && found.len() < 6 {
                let credit = ["artist", "channel", "uploader"].iter()
                    .filter_map(|key| row[*key].as_str()).find(|s| !s.trim().is_empty())
                    .or_else(|| row["artists"].as_array()?.first()?.as_str()).unwrap_or("");
                found.push(Hit { url: format!("https://www.youtube.com/watch?v={id}"), title, credit: tidy_text(credit), seconds: row["duration"].as_f64().unwrap_or(0.) });
            }
        }
    });
    check_stop(cancel)?;
    match result {
        Ok(Ended::Cancelled) => Err(stopped()),
        Ok(Ended::Exit(true)) => Ok(found),
        _ if !found.is_empty() => Ok(found),
        _ => Err(fail("YouTube search failed. Try again.")),
    }
}

/// YouTube may put a guest after the song instead of in the artist line.
/// Only strip explicit credits when the catalog also names those artists.
fn without_guests<'a>(title: &'a str, guests: &[String]) -> &'a str {
    if !guests.is_empty() {
        for marker in [" ft. ", " feat. ", " ft ", " feat ", " featuring "] {
            if let Some((name, artists)) = title.rsplit_once(marker) {
                if words_of(artists) == guests {
                    return name;
                }
            }
        }
    }
    title
}

/// Both search providers must pass the same checks. A search ranking alone
/// is never enough to label a recording with another service's metadata.
fn best_hit(song: &Song, results: Vec<Hit>) -> Option<Hit> {
    let artist = song.artist.split(',').next().unwrap_or("").trim();
    let artist_words = words_of(artist);
    let credits = words_of(&song.artist);
    let guests = song.artist.split_once(',').map(|(_, rest)| words_of(rest)).unwrap_or_default();
    let title_words = words_of(&song.title);
    let full = full_title(&song.title);
    let rank = |hit: &Hit| -> Option<(bool, u64, bool)> {
        let normalized = comparison(&hit.title);
        let prefix = normalized.split_once(" - ").filter(|(prefix, _)| {
            let words = words_of(prefix);
            !artist_words.is_empty() && (words == artist_words || words == credits)
        });
        let bare_title = prefix.map_or(normalized.as_str(), |(_, title)| title);
        if other_version(&song.title, bare_title) {
            return None;
        }
        let bare_title = without_guests(bare_title, &guests);
        let title = if !full.is_empty() && full == full_title(bare_title) {
            title_words.clone()
        } else {
            words_of(bare_title)
        };
        let mut credit = words_of(&hit.credit);
        let mut from_artist = false;
        let single_word = credit.len() == 1;
        if let Some(last) = credit.last_mut() {
            if let Some(name) = last.strip_suffix("vevo") {
                from_artist = !name.is_empty() && single_word && name == artist_words.concat();
                last.truncate(name.len());
            }
        }
        if artist_words.is_empty() {
            // A typed query can include the artist even when the title doesn't.
            if !same_song(&song.title, &hit.title) && !(title.iter().any(|w| title_words.contains(w))
                && same_song(&song.title, &format!("{} {}", hit.credit.trim_end_matches(" - Topic"), hit.title))) {
                return None;
            }
        } else {
            let credited = |words: &[String]| words.windows(artist_words.len()).any(|w| w == artist_words);
            from_artist |= credited(&credit);
            if !from_artist && prefix.is_none() && (title == title_words || !credited(&title)) {
                return None;
            }
            if title_words.is_empty() || title.is_empty() {
                return None;
            }
            let start = title.windows(title_words.len()).position(|w| w == title_words)?;
            // "Home" must not silently become "Coming Home" by the same artist.
            let extras = title[..start].iter().chain(&title[start + title_words.len()..]);
            for w in extras {
                if !artist_words.contains(w) && !matches!(w.as_str(), "official" | "audio" | "video" | "music" | "lyric" | "lyrics" | "visualizer" | "hd" | "4k") {
                    return None;
                }
            }
        }
        let distance = if song.seconds > 0. && hit.seconds > 0. {
            let delta = (hit.seconds - song.seconds).abs();
            if delta > (song.seconds * 0.15).clamp(6., 45.) {
                return None;
            }
            (delta * 1000.) as u64
        } else {
            u64::MAX
        };
        Some((title != title_words, distance, !from_artist))
    };
    results.into_iter().filter_map(|hit| rank(&hit).map(|key| (key, hit))).min_by_key(|(key, _)| *key).map(|(_, hit)| hit)
}

fn find(song: &Song, exe: &Path, cancel: &Cancel) -> Result<Option<Hit>, GrabError> {
    let artist = song.artist.split(',').next().unwrap_or("").trim();
    let words = if artist.is_empty() { song.title.clone() } else { format!("{artist} {}", song.title) };
    // The flat Music results often omit both artist and duration. For a
    // catalog track try ordinary results with verifiable credits first.
    let videos = format!("ytsearch6:{words} audio");
    let music = format!("https://music.youtube.com/search?q={}#songs", http::url_encode(&words));
    let (first, second) = if artist.is_empty() { (music, videos) } else { (videos, music) };
    match hits(exe, &first, cancel) {
        Err(e) if e.cancelled => return Err(e),
        Ok(candidates) => {
            if let Some(hit) = best_hit(song, candidates) {
                return Ok(Some(hit));
            }
        }
        Err(_) => {}
    }
    Ok(best_hit(song, hits(exe, &second, cancel)?))
}

// ───────────────────────────── saving ─────────────────────────────

/// The saved file renamed "Artist - Title" and tagged with the song's own names (what YouTube called it is no
/// song's name). Gives where it ends up.
fn tag(path: &Path, song: &Song, cancel: &Cancel) -> Result<PathBuf, GrabError> {
    check_stop(cancel)?;
    let Some(dir) = path.parent() else { return Ok(path.to_path_buf()) };
    let ext = extension(&path.to_string_lossy()).to_string();
    let artist = song.artist.trim();
    let name = if artist.is_empty() { song.title.clone() } else { format!("{artist} - {}", song.title) };
    let want = safe_name(&name) + &ext;
    let ffmpeg = heavy::ffmpeg_dir().join("ffmpeg.exe");
    let mut cmd = Command::new(&ffmpeg);
    cmd.args(["-v", "error", "-y", "-i"]).arg(path).args(["-map", "0", "-c", "copy", "-id3v2_version", "3"]);
    for (key, value) in [("title", song.title.as_str()), ("artist", artist), ("album_artist", artist.split(',').next().unwrap_or("").trim()), ("album", song.album.as_str())] {
        if !value.is_empty() {
            cmd.arg("-metadata").arg(format!("{key}={value}"));
        }
    }
    if !song.title.is_empty() {
        write_tags(path, &ext, cancel, |tmp, flag| {
            cmd.arg(tmp);
            run_program(&mut cmd, Some(Duration::from_secs(60)), flag, &mut |_| {})
        })?;
    }
    check_stop(cancel)?;
    if path.file_name().is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(&want)) {
        return Ok(path.to_path_buf());
    }
    let to = free(dir, &want);
    // Another job can finish the same song between free() and the move.
    // MoveFileW fails if that name was just claimed.
    let moved = unsafe {
        windows::Win32::Storage::FileSystem::MoveFileW(
            &windows_core::HSTRING::from(path.as_os_str()),
            &windows_core::HSTRING::from(to.as_os_str()),
        )
    };
    Ok(if moved.is_ok() { to } else { path.to_path_buf() })
}

/// Only replace the complete download after FFmpeg has finished successfully.
/// A Stop, timeout or failed write must leave the playable original intact.
fn write_tags(
    path: &Path,
    ext: &str,
    cancel: &Cancel,
    run: impl FnOnce(&Path, &Cancel) -> std::io::Result<Ended>,
) -> Result<(), GrabError> {
    check_stop(cancel)?;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let tmp = path.with_file_name(format!(".pixo-tag-{}-{}{ext}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    if File::create_new(&tmp).is_err() {
        return Ok(());
    }
    let result = run(&tmp, cancel);
    let cancelled = is_cancelled(cancel) || matches!(result, Ok(Ended::Cancelled));
    let ready = !cancelled && matches!(result, Ok(Ended::Exit(true))) && tmp.metadata().is_ok_and(|m| m.len() > 0);
    if !ready || fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(&tmp);
    }
    if cancelled { Err(stopped()) } else { Ok(()) }
}

// Spotify's public player can stop at 100 items without reporting a
// playlist total. Keep that distinction visible, even for a long list name.
fn list_label(name: &str, spotify: bool, listed: usize, finished: bool) -> String {
    if spotify && listed >= 100 {
        format!("{} · {name}", pixo_core::loc::fmt("Spotify preview ({0})", &[&listed]))
    } else if spotify && finished {
        format!("{name} · {}", pixo_core::loc::fmt("{0} listed by Spotify", &[&listed]))
    } else {
        name.to_owned()
    }
}

/// Finds, saves and tags every song a music service's link holds (a list goes into a folder named after it).
pub fn download(link: &Link, o: &Options, st: &mut State, report: Report, cancel: &Cancel) -> Result<PathBuf, GrabError> {
    check_stop(cancel)?;
    st.stage = Stage::Read;
    report(st);
    let songs = songs_of(link, cancel).map_err(|e| if is_cancelled(cancel) { stopped() } else { fail(e) })?;
    check_stop(cancel)?;
    // Resolve the link first. Invalid/private links must not start a large
    // tool installation, and the user should see the song during setup.
    let from_spotify = !songs.single && spotify::recognizes(link);
    let listed = songs.list.len() + songs.skipped;
    let display = list_label(&songs.name, from_spotify, listed, false);
    st.title.clone_from(&display);
    prepare_tools(&[Tool::YtDlp], st, report, cancel)?;
    let exe = heavy::tool_path(Tool::YtDlp);
    let mut o = o.clone();
    o.playlist = false;
    if !songs.single {
        o.folder = o.folder.join(safe_name(&songs.name));
        fs::create_dir_all(&o.folder).map_err(|e| fail(format!("The folder can't be written ({e})")))?;
    }
    let total = songs.list.len();
    let (mut saved, mut missed, mut last) = (0, songs.skipped, None);
    let mut last_error = None;
    let mut saved_bytes = 0i64;
    let mut prepared = false;
    for (i, song) in songs.list.iter().enumerate() {
        check_stop(cancel)?;
        let label = if song.artist.is_empty() { song.title.clone() } else { format!("{} – {}", song.artist, song.title) };
        let label = if songs.single { label } else { format!("{display} · {}/{total} · {label}", i + 1) };
        *st = State { stage: Stage::FindSong, title: label.clone(), files: saved, ..State::default() };
        report(st);
        let search = find(song, &exe, cancel);
        check_stop(cancel)?;
        let hit = match search {
            Ok(Some(hit)) => hit,
            Err(e) if e.cancelled || songs.single => return Err(e),
            Ok(None) if songs.single => {
                let message = if spotify::track_url(&link.as_string()).is_some() {
                    "No exact match. Click to choose a version."
                } else {
                    "No matching recording found. Try another title or a direct audio link."
                };
                return Err(fail(message));
            }
            result => {
                if let Err(e) = result {
                    last_error = Some(e);
                }
                missed += 1;
                log!("grab: no recording found for a song ({}/{total})", i + 1);
                continue;
            }
        };
        // a song typed in words is named after what was found
        let song = if song.artist.is_empty() && song.album.is_empty() { Song { title: clean_title(&hit.title), ..song.clone() } } else { song.clone() };
        if !prepared {
            prepare_tools(&[Tool::Ffmpeg, Tool::QuickJs], st, report, cancel)?;
            prepared = true;
        }
        st.stage = Stage::None;
        match media_prepared(&hit.url, &o, true, st, &mut *report, cancel) {
            Ok(path) => {
                check_stop(cancel)?;
                if !path.is_file() || path.parent() != Some(o.folder.as_path()) {
                    return Err(fail("The download didn't finish"));
                }
                let path = if songs.single && song.artist.is_empty() {
                    path
                } else {
                    st.stage = Stage::TagSong;
                    st.title.clone_from(&label);
                    report(st);
                    tag(&path, &song, cancel)?
                };
                if !songs.single {
                    saved_bytes = saved_bytes.saturating_add(path.metadata().map_or(0, |m| m.len() as i64));
                }
                st.file = path.to_string_lossy().into_owned();
                st.title = label;
                saved += 1;
                st.files = saved;
                last = Some(path);
            }
            Err(e) if e.cancelled || is_cancelled(cancel) => return Err(stopped()),
            Err(e) => {
                missed += 1;
                log!("grab: a song wasn't saved ({}/{total}): {}", i + 1, e.message);
                if songs.single {
                    return Err(e);
                }
                last_error = Some(e);
            }
        }
        report(st);
    }
    check_stop(cancel)?;
    st.stage = Stage::None;
    if songs.single {
        return last.ok_or_else(|| fail("This song wasn't found on YouTube"));
    }
    if saved == 0 {
        return Err(last_error.unwrap_or_else(|| fail("None of these songs were found on YouTube")));
    }
    let mut title = list_label(&songs.name, from_spotify, listed, true);
    if missed > 0 {
        title.push_str(" · ");
        title.push_str(&pixo_core::loc::fmt("{0} skipped", &[&missed]));
    }
    *st = State { title, files: saved, done: saved_bytes, total: saved_bytes, file: o.folder.to_string_lossy().into_owned(), ..State::default() };
    report(st);
    Ok(o.folder)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_requires_words_instead_of_a_rejected_link() {
        for text in ["ftp://example.org/a", "spotify:track:bad", "file:///tmp/song", r"C:\Music\song", "mailto:someone@example.org"] {
            assert_eq!(search_link(text), None);
        }
        assert!(search_link("Artist: Song name").is_some());
        assert!(search_link("Daft Punk - Get Lucky").is_some());
    }

    #[test]
    fn titles_compare_as_songs() {
        assert!(same_song("Don't Stop the Party (feat. TJR)", "Pitbull - Don't Stop The Party [Official Audio]") || same_song("Don't Stop the Party (feat. TJR)", "Don't Stop the Party"));
        assert!(same_song("Never Gonna Give You Up - 2022 Remaster", "Rick Astley - Never Gonna Give You Up (Official Video)"));
        assert!(!same_song("Never Gonna Give You Up", "Together Forever"));
        assert!(other_version("Housewife", "Housewife (Live at Wembley)") && !other_version("Housewife (Live)", "Housewife (Live)"));
        assert!(other_version("Song", "Song (sped up)") && !other_version("Song", "Song (Official Audio)"));
    }

    #[test]
    fn automatic_matches_require_a_recording_not_just_a_search_result() {
        let song = Song { title: "Home".into(), artist: "Oliver Lane".into(), seconds: 205., ..Song::default() };
        let hit = |title: &str, credit: &str, seconds| Hit { title: title.into(), credit: credit.into(), seconds, url: String::new() };
        let wrong = vec![
            hit("Unrelated", "Oliver Lane", 205.),
            hit("Home", "Another artist", 205.),
            hit("Home", "", 205.),
            hit("Coming Home", "Oliver Lane", 205.),
            hit("Home (Live)", "Oliver Lane", 205.),
            hit("Home (Remix)", "Oliver Lane", 205.),
            hit("Home", "Oliver Lane", 420.),
        ];
        assert!(best_hit(&song, wrong).is_none());
        let exact = hit("Oliver Lane - Home (Official Audio)", "Label", 205.);
        let loose = hit("Home", "Oliver Lane - Topic", 213.);
        assert_eq!(best_hit(&song, vec![loose, exact.clone()]), Some(exact));
        let live = Song { title: "Home (Live)".into(), ..song };
        assert!(best_hit(&live, vec![hit("Home", "Oliver Lane", 205.)]).is_none());
        assert!(best_hit(&live, vec![hit("Home (Live)", "Oliver Lane", 205.)]).is_some());
        let typed = Song { title: "Oliver Lane Home".into(), ..Song::default() };
        assert!(best_hit(&typed, vec![hit("Home", "Oliver Lane - Topic", 0.)]).is_some());
        assert!(best_hit(&typed, vec![hit("Other Song", "Oliver Lane", 0.)]).is_none());
        assert!(!same_song("Go Go Go", "Go"));
    }

    #[test]
    fn catalogs_compare_local_spellings_without_dropping_version_checks() {
        let hit = |title: &str, credit: &str| Hit {
            title: title.into(), credit: credit.into(), seconds: 205., url: String::new(),
        };
        for (artist, title, credit, video) in [
            ("Beyoncé", "Déjà Vu", "BeyonceVEVO", "De\u{301}ja Vu"),
            ("فيروز", "نَسَّم علينا الهوى", "Label", "فيـروز – نسم علينا الهوى"),
            ("Lumen Coast", "ＧＬＯＷ", "LumenCoastVEVO", "Glow"),
            ("Pitbull, TJR", "Don't Stop the Party (feat. TJR)", "Label", "Pitbull - Don't Stop The Party ft. TJR"),
        ] {
            let song = Song { title: title.into(), artist: artist.into(), seconds: 205., ..Default::default() };
            assert_eq!(best_hit(&song, vec![hit(video, credit)]), Some(hit(video, credit)), "{artist}");
            for version in ["En Vivo", "Ao Vivo", "Acústico", "Radio Edit", "现场版", "ريمكس"] {
                assert!(best_hit(&song, vec![hit(&format!("{video} ({version})"), credit)]).is_none());
            }
        }
        let song = Song { title: "Home".into(), artist: "Lumen Coast, TJR".into(), seconds: 205., ..Default::default() };
        assert!(best_hit(&song, vec![hit("Home feat. Someone Else", "Lumen Coast")]).is_none());
        assert!(best_hit(&song, vec![hit("Home", "LumenCoastFanVEVO")]).is_none());
        let official = hit("Home", "Lumen Coast");
        assert_eq!(best_hit(&song, vec![hit("Lumen Coast - Home", "Someone Else"), official.clone()]), Some(official));
        let live = Song { title: "Home (En Vivo)".into(), ..song };
        for title in ["Home", "Home (Live)", "Home (Remix)"] {
            assert!(best_hit(&live, vec![hit(title, "Lumen Coast")]).is_none());
        }
        assert!(best_hit(&live, vec![hit("Home (En Vivo)", "Lumen Coast")]).is_some());
        assert_ne!(words_of("가"), words_of("각"));
        assert_ne!(words_of("が"), words_of("か"));
    }

    #[test]
    fn translated_titles_keep_the_subtitle_across_separators() {
        let song = Song {
            title: "5000 years - 五千年的烟火".into(),
            artist: "嘿人李逵Noisemakers".into(),
            seconds: 173.,
            ..Default::default()
        };
        let hit = |title: &str| Hit {
            title: title.into(), credit: song.artist.clone(), seconds: 173., url: String::new(),
        };
        for title in ["5000 years (五千年的烟火)", "5000 years（五千年的烟火）"] {
            assert_eq!(best_hit(&song, vec![hit(title)]), Some(hit(title)));
        }
        assert!(best_hit(&song, vec![hit("5000 years (不同)"), hit("5000 years (五千年的烟火) Remix")]).is_none());
    }

    #[test]
    fn stop_before_search_and_during_tagging_preserves_original() {
        let dir = crate::test_dir("music-stop");
        let path = dir.join("song.mp3");
        fs::write(&path, b"original").unwrap();
        let cancel = new_cancel();
        let result = write_tags(&path, ".mp3", &cancel, |tmp, flag| {
            assert!(Arc::ptr_eq(flag, &cancel));
            fs::write(tmp, b"partial")?;
            cancel.store(true, Ordering::Relaxed);
            Ok(Ended::Exit(true)) // Stop races with FFmpeg's successful exit.
        });
        assert!(result.unwrap_err().cancelled);
        assert_eq!(fs::read(&path).unwrap(), b"original");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        assert!(find(&Song::default(), Path::new("no-such.exe"), &cancel).unwrap_err().cancelled);
        assert!(tag(&path, &Song::default(), &cancel).unwrap_err().cancelled);
    }

    #[test]
    fn failed_tags_never_replace_the_audio() {
        let dir = crate::test_dir("music-tag");
        let path = dir.join("song.flac");
        fs::write(&path, b"original").unwrap();
        for outcome in [Ended::TimedOut, Ended::Exit(false), Ended::Exit(true)] {
            write_tags(&path, ".flac", &new_cancel(), |tmp, _| {
                if !matches!(outcome, Ended::Exit(true)) {
                    fs::write(tmp, b"partial")?;
                }
                Ok(outcome)
            }).unwrap();
            assert_eq!(fs::read(&path).unwrap(), b"original");
        }
        write_tags(&path, ".flac", &new_cancel(), |tmp, _| {
            fs::write(tmp, b"complete")?;
            Ok(Ended::Exit(true))
        }).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"complete");
        assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
    }

    #[test]
    #[ignore = "requires ffmpeg on PATH, generates local silent audio only"]
    fn cancel_active_ffmpeg_write() {
        let dir = crate::test_dir("music-ffmpeg-stop");
        let path = dir.join("song.wav");
        fs::write(&path, b"original").unwrap();
        let cancel = new_cancel();
        let started = Instant::now();
        let result = write_tags(&path, ".wav", &cancel, |tmp, flag| {
            let mut cmd = Command::new("ffmpeg.exe");
            cmd.args(["-v", "error", "-y", "-re", "-f", "lavfi", "-i", "anullsrc", "-t", "30", "-progress", "pipe:1"]).arg(tmp);
            run_program(&mut cmd, Some(Duration::from_secs(8)), flag, &mut |line| {
                if line.starts_with("progress=") {
                    cancel.store(true, Ordering::Relaxed);
                }
            })
        });
        assert!(result.unwrap_err().cancelled);
        assert!(started.elapsed() < Duration::from_secs(5));
        assert_eq!(fs::read(path).unwrap(), b"original");
        assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
    }

    #[test]
    fn music_folders_stay_audio_after_restarting() {
        let dir = crate::test_dir("music-album");
        assert_eq!(kind_of(&dir, Mode::Audio), Kind::Audio);
        assert_eq!(kind_of(&dir, Mode::Images), Kind::Images);
        let old = Saved { kind: "images".into(), mode: "audio".into(), url: "https://example.org/album".into(),
            status: "done".into(), count: 5, duration: 121., ..Saved::default() };
        let job = old.into_job().unwrap();
        assert_eq!((job.kind, job.count, job.duration), (Kind::Audio, 5, -1.));
        assert_eq!(Saved::of(&job).into_job().unwrap().kind, Kind::Audio);
    }

    #[test]
    fn playlist_search_credit_and_flexible_track_embed() {
        let html = r#"<script type="application/json" nonce="abc" id='__NEXT_DATA__'>
            {"props":{"pageProps":{"state":{"data":{"entity":{"title":"Night Drive","subtitle":"Lumen Coast, Lex","duration":198000}}}}}}
        </script>"#;
        let song = spotify_songs(html, "track").unwrap().list.remove(0);
        assert_eq!(song.artist, "Lumen Coast, Lex");
        let hit = |title: &str| Hit { title: title.into(), credit: "Label".into(), seconds: 198., url: "test".into() };
        assert!(best_hit(&song, vec![hit("Lumen Coast & Lex - Night Drive (Official Audio)")]).is_some());
        assert!(best_hit(&song, vec![hit("Lumen Coast & Lex - Night Drive (Karaoke)")]).is_none());
    }

    #[test]
    #[ignore = "requires isolated yt-dlp and ffmpeg, uses generated audio on localhost"]
    fn local_recording_saves_and_tags() {
        assert!(pixo_core::paths::is_test_copy() && tools_ready());
        let folder = pixo_core::paths::data("music-export");
        fs::create_dir_all(&folder).unwrap();
        let silent = Command::new(heavy::tool_path(Tool::Ffmpeg))
            .args(["-v", "error", "-f", "lavfi", "-i", "anullsrc", "-t", "1", "-f", "wav", "pipe:1"])
            .output().unwrap();
        assert!(silent.status.success());
        let host = crate::grab::tests::serve(move |_, _| (200, vec![("Content-Type", "audio/wav".into())], silent.stdout.clone()));
        let song = Song { title: "Night Drive".into(), artist: "Lumen Coast".into(), ..Song::default() };
        let cancel = new_cancel();
        for ext in ["mp3", "m4a"] {
            let o = Options { folder: folder.clone(), mode: Mode::Audio, audio_format: ext.into(), ..Options::default() };
            let path = media_prepared(&format!("{host}/sample.wav"), &o, true, &mut State::default(), &mut |_| {}, &cancel).unwrap();
            let file = tag(&path, &song, &cancel).unwrap();
            assert!(file.ends_with(format!("Lumen Coast - Night Drive.{ext}")));
            let probe = Command::new(heavy::ffmpeg_dir().join("ffprobe.exe"))
                .args(["-v", "error", "-show_entries", "format_tags=title,artist"]).arg(&file).output().unwrap();
            let tags = String::from_utf8_lossy(&probe.stdout);
            assert!(probe.status.success() && tags.contains("Night Drive") && tags.contains("Lumen Coast"), "{tags}");
            fs::remove_file(&file).unwrap();
        }
    }

    #[test]
    #[ignore = "public search metadata with preinstalled yt-dlp in an isolated profile"]
    fn public_bilingual_recording() {
        assert!(pixo_core::paths::is_test_copy() && heavy::is_ready(Tool::YtDlp));
        let song = Song {
            title: "5000 years - 五千年的烟火".into(),
            artist: "嘿人李逵Noisemakers".into(),
            seconds: 173.,
            ..Default::default()
        };
        let hit = find(&song, &heavy::tool_path(Tool::YtDlp), &new_cancel()).unwrap().unwrap();
        assert!(hit.title.contains("五千年的烟火"));
        assert!(hit.credit.to_lowercase().contains("noisemakers"));
    }

    #[test]
    #[ignore = "reads public Spotify and YouTube metadata with a preinstalled, isolated yt-dlp"]
    fn public_spotify_recording_and_versions() {
        assert!(pixo_core::paths::is_test_copy() && heavy::is_ready(Tool::YtDlp));
        let url = "https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT";
        let cancel = new_cancel();
        let songs = spotify(&Link::parse(url).unwrap(), &cancel).unwrap();
        let hit = find(&songs.list[0], &heavy::tool_path(Tool::YtDlp), &cancel).unwrap().unwrap();
        assert!(hit.title.contains("Never Gonna Give You Up"));
        assert!(!spotify::matches_for(url, &cancel).unwrap().is_empty());
    }

    #[test]
    #[ignore = "public Spotify playlist metadata and public search only"]
    fn public_spotify_playlist_and_featured_artist() {
        assert!(pixo_core::paths::is_test_copy() && heavy::is_ready(Tool::YtDlp));
        let cancel = new_cancel();
        let fetch = |url| spotify(&Link::parse(url).unwrap(), &cancel).unwrap();
        let playlist = fetch("https://open.spotify.com/playlist/37i9dQZF1DWWQRwui0ExPn");
        assert!(!playlist.single && !playlist.list.is_empty());
        assert!(playlist.list.iter().all(|s| !s.artist.is_empty() && !s.title.is_empty()));
        let album = fetch("https://open.spotify.com/album/4aawyAB9vmqN3uQ7FjRGTy");
        let song = album.list.iter().find(|s| s.title.starts_with("Don't Stop the Party")).unwrap();
        let hit = find(song, &heavy::tool_path(Tool::YtDlp), &cancel).unwrap().unwrap();
        assert!(hit.title.to_lowercase().contains("don't stop the party"));
    }

    #[test]
    fn spotify_pages_give_their_songs() {
        let page = |entity: &str| format!(r#"<html><script id="__NEXT_DATA__" type="application/json">{{"props":{{"pageProps":{{"state":{{"data":{{"entity":{entity}}}}}}}}}}}</script></html>"#);
        let track = spotify_songs(&page(r#"{"name":"Night Drive","duration":198000,"artists":[{"name":"Lumen Coast"},{"name":"Lex"}]}"#), "track").unwrap();
        assert_eq!(track, Songs { name: "Night Drive".into(), list: vec![Song { title: "Night Drive".into(), artist: "Lumen Coast, Lex".into(), album: String::new(), seconds: 198. }], single: true, skipped: 0 });
        let album = spotify_songs(&page(r#"{"name":"Coastlines","trackList":[{"title":"One","subtitle":"Lumen Coast,\u00a0Lex","duration":1000},{"title":"","subtitle":"x"}]}"#), "album").unwrap();
        assert_eq!((album.name.as_str(), album.list.len(), album.list[0].artist.as_str(), album.list[0].album.as_str(), album.single), ("Coastlines", 1, "Lumen Coast, Lex", "Coastlines", false));
        assert!(spotify_songs("<html>login</html>", "album").is_err());
    }

    #[test]
    fn spotify_mixed_playlist_counts_unsupported_rows_and_keeps_track_order() {
        let html = r#"<script id="__NEXT_DATA__">
        {"props":{"pageProps":{"state":{"data":{"entity":{"name":"Radio","trackList":[
            {"title":"月","entityType":"track","subtitle":"光","duration":211000},
            {"title":"Show","subtitle":"Host","entityType":"episode"},
            {"title":"Private","subtitle":"Owner","uri":"spotify:local:Owner:Private"},
            {"title":"Unknown artist"},
            {"name":"Café","artists":[{"name":"Sol"},{"name":"Lune"}],"duration":123000}
        ]}}}}}}</script>"#;
        let songs = spotify_songs(html, "playlist").unwrap();
        assert_eq!(songs.skipped, 3);
        assert_eq!(list_label("Radio", true, 99, false), "Radio");
        assert_eq!(list_label("Radio", false, 100, true), "Radio");
        let preview = list_label("Radio", true, 100, false);
        assert!(preview.contains("100") && preview.ends_with("Radio"));
        assert_eq!(preview, list_label("Radio", true, 100, true));
        assert_eq!(songs.list.len(), 2);
        assert_eq!(songs.list[0].title, "月");
        assert_eq!(songs.list[1].title, "Café");
        assert_eq!(songs.list[1].artist, "Sol, Lune");
        assert_eq!(songs.list[1].seconds, 123.);
        let id = "37i9dQZF1DXcBWIGoYBM5M";
        let uri = format!("spotify:user:spotify:playlist:{id}");
        assert_eq!(spotify_address(&uri), Some(format!("https://open.spotify.com/playlist/{id}")));
        let link = Link::parse(&format!("https://open.spotify.com/user/spotify/playlist/{id}")).unwrap();
        assert_eq!(spotify_target(&link, &new_cancel()), Ok(("playlist".into(), id.into())));
    }

    #[test]
    fn links_say_what_they_hold() {
        let link = |s: &str| Link::parse(s).unwrap();
        let none = new_cancel();
        assert_eq!(spotify_target(&link("https://open.spotify.com/intl-fr/album/4aawyAB9vmqN3uQ7FjRGTy?si=x"), &none), Ok(("album".into(), "4aawyAB9vmqN3uQ7FjRGTy".into())));
        assert_eq!(spotify_target(&link("https://open.spotify.com/embed/playlist/37i9dQZF1DXcBWIGoYBM5M"), &none), Ok(("playlist".into(), "37i9dQZF1DXcBWIGoYBM5M".into())));
        assert!(spotify_target(&link("https://open.spotify.com/episode/4aawyAB9vmqN3uQ7FjRGTy"), &none).is_err());
        assert_eq!(named_in("https://www.deezer.com/fr/album/302127", "deezer.com", &["track", "album", "playlist"], deezer_id), Some(("album".into(), "302127".into())));
        assert_eq!(named_in("<a href=\"https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT?si=1\">", "open.spotify.com", &["track"], spotify_id), Some(("track".into(), "4cOdK2wGLETKBW3PvgPWqT".into())));
        assert!(recognizes(&link("https://music.apple.com/us/album/x/1440857781?i=1440857784")) && recognizes(&link("https://deezer.page.link/abc")));
        assert!(!recognizes(&link("https://music.youtube.com/watch?v=dQw4w9WgXcQ")));
        assert_eq!(search_link("never gonna give you up").as_deref(), Some("https://music.youtube.com/search?q=never%20gonna%20give%20you%20up"));
        assert_eq!(search_link(" "), None);
    }

    #[test]
    #[ignore = "reads Spotify, Deezer and Apple, and downloads a song with yt-dlp"]
    fn live_music_services() {
        let dir = crate::test_dir("music-live"); // (first: it points the data folder away from the real profile)
        let none = new_cancel();
        for url in [
            "https://open.spotify.com/album/4aawyAB9vmqN3uQ7FjRGTy",
            "https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M",
            "https://open.spotify.com/artist/0gxyHStUsqpMadRV0Di1Qt",
            "https://www.deezer.com/album/302127",
            "https://music.apple.com/us/album/random-access-memories/617154241",
            "https://music.apple.com/us/album/never-gonna-give-you-up/1559885420?i=1559885421&uo=4",
        ] {
            let s = songs_of(&Link::parse(url).unwrap(), &none);
            println!("{url}: {:?}", s.as_ref().map(|s| (&s.name, s.list.len(), s.list.first())));
            assert!(s.is_ok_and(|s| !s.list.is_empty()), "{url}");
        }
        let exe = heavy::ensure_tool(Tool::YtDlp, &mut |_| {}, &none).unwrap();
        for song in [Song { title: "Don't Stop the Party (feat. TJR)".into(), artist: "Pitbull, TJR".into(), seconds: 206., ..Default::default() }, Song { title: "Housewife".into(), artist: "Tate McRae".into(), seconds: 209., ..Default::default() }] {
            println!("{} -> {:?}", song.title, find(&song, &exe, &none));
        }
        let o = Options { folder: dir.clone(), mode: Mode::Audio, audio_format: "mp3".into(), ..Default::default() };
        let mut st = State::default();
        let got = download(&Link::parse("https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT").unwrap(), &o, &mut st, &mut |_| {}, &none);
        println!("track -> {got:?}");
        assert!(got.as_ref().is_ok_and(|p| p.file_name().unwrap().to_string_lossy() == "Rick Astley - Never Gonna Give You Up.mp3"), "{got:?}");
        let typed = download(&Link::parse(&search_link("daft punk get lucky").unwrap()).unwrap(), &o, &mut st, &mut |_| {}, &none);
        println!("typed -> {typed:?}");
        assert!(typed.is_ok());
    }
}
