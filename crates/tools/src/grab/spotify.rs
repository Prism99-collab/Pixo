//! Spotify provides the search terms only. The user selects the actual source.
use super::*;

pub fn recognizes(link: &Link) -> bool {
    matches!(
        link.host(),
        "open.spotify.com"
            | "play.spotify.com"
            | "spotify.link"
            | "spotify.app.link"
            | "spotify.com"
            | "www.spotify.com"
    )
}

fn valid_id(id: &str, len: usize) -> bool {
    id.len() == len && id.bytes().all(|c| c.is_ascii_alphanumeric())
}

pub fn track_url(text: &str) -> Option<String> {
    let id = if let Some(id) = text.trim().strip_prefix("spotify:track:") {
        id.to_owned()
    } else {
        let link = link_from_text(text)?;
        if !recognizes(&link) {
            return None;
        }
        if matches!(link.host(), "spotify.link" | "spotify.app.link") {
            let slug = link.path.strip_prefix('/')?;
            return (slug.len() <= 100
                && !slug.is_empty()
                && slug
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'))
            .then(|| format!("https://{}/{slug}", link.host()));
        }
        let mut parts = link.path.trim_matches('/').split('/');
        let mut kind = parts.next()?;
        if kind.starts_with("intl-") {
            kind = parts.next()?;
        }
        if kind == "embed" {
            kind = parts.next()?;
        }
        let id = parts.next()?;
        if kind != "track" || parts.next().is_some() {
            return None;
        }
        id.to_owned()
    };
    valid_id(&id, 22).then(|| format!("https://open.spotify.com/track/{id}"))
}

#[derive(Debug)]
pub struct Source {
    pub title: String,
    pub by: String,
    pub url: String,
}

fn clean(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|c| !c.is_control())
        .take(150)
        .collect()
}

pub(super) fn meta(html: &str, key: &str) -> Option<String> {
    tags(html, &["meta"]).find_map(|(_, tag)| {
        if attr(tag, "property").or_else(|| attr(tag, "name"))? != key {
            return None;
        }
        let value = html_decode(attr(tag, "content")?).trim().to_owned();
        (!value.is_empty()).then_some(value)
    })
}

pub(super) fn preview_song(html: &str, expected_id: &str) -> Option<music::Songs> {
    if let Some(url) = meta(html, "og:url") {
        if track_url(&url)? != format!("https://open.spotify.com/track/{expected_id}") {
            return None;
        }
    }
    let title = clean(&meta(html, "og:title")?);
    if title.is_empty() || title.eq_ignore_ascii_case("spotify") {
        return None;
    }
    let desc = meta(html, "og:description")?;
    let artist = clean(desc.split_once('·')?.0);
    if artist.is_empty() || artist.eq_ignore_ascii_case("spotify") {
        return None;
    }
    Some(music::Songs {
        name: title.clone(),
        list: vec![music::Song { title, artist, ..Default::default() }],
        single: true,
        skipped: 0,
    })
}

fn candidate(line: &str) -> Option<Source> {
    let row: serde_json::Value = serde_json::from_str(line).ok()?;
    let id = row["id"].as_str()?;
    if id.len() != 11
        || !id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        || !music::available(&row)
    {
        return None;
    }
    let title = clean(row["title"].as_str()?);
    if title.is_empty() {
        return None;
    }
    let mut by = clean(
        row["channel"]
            .as_str()
            .or_else(|| row["uploader"].as_str())
            .unwrap_or("YouTube"),
    );
    if let Some(seconds) = row["duration"].as_f64().filter(|s| *s > 0.) {
        by.push_str(&format!("  ·  {}", length_text(seconds)));
    }
    Some(Source {
        title,
        by,
        url: format!("https://www.youtube.com/watch?v={id}"),
    })
}

// The desktop browser page can contain just the player shell without track metadata.
pub(super) fn preview(link: &Link, cancel: &Cancel) -> Option<String> {
    let mut req =
        Request::get(&link.as_string()).header("User-Agent", "Pixo/3.0 (track link preview)");
    req.timeout_ms = 8000;
    let (response, body) = fetch_request(&req, 2_000_000, true, cancel).ok()?;
    response
        .ok()
        .then(|| String::from_utf8_lossy(&body).into_owned())
}

/// Spotify's public track page can be an empty app shell. Use the same
/// embedded player metadata as automatic downloads, then try Open Graph.
fn track_query(link: &Link, cancel: &Cancel) -> Result<String, &'static str> {
    if let Ok(songs) = music::spotify(link, cancel) {
        if !songs.single {
            return Err("Paste a single Spotify track link.");
        }
        if let Some(song) = songs.list.first().filter(|s| !s.artist.is_empty()) {
            return Ok(format!("{} {}", song.artist, song.title));
        }
    }
    if is_cancelled(cancel) { return Err("Cancelled"); }
    Err("Could not read the track. Check the link and connection.")
}

/// Blocking, run only on explicit request and off the UI thread.
pub fn matches_for(text: &str, cancel: &Cancel) -> Result<Vec<Source>, &'static str> {
    let url = track_url(text).ok_or("Paste a single Spotify track link")?;
    let link = Link::parse(&url).ok_or("Invalid Spotify link")?;
    let query = track_query(&link, cancel)?;
    if is_cancelled(cancel) {
        return Err("Cancelled");
    }
    let exe = heavy::ensure_tool(Tool::YtDlp, &mut |_| {}, cancel)
        .map_err(|_| "Could not prepare the media tool")?;
    if is_cancelled(cancel) {
        return Err("Cancelled");
    }
    let mut cmd = Command::new(exe);
    cmd.env("PYTHONIOENCODING", "utf-8");
    cmd.args([
        "--ignore-config",
        "--flat-playlist",
        "--dump-json",
        "--no-warnings",
        "--skip-download",
        "--socket-timeout",
        "8",
        "--retries",
        "1",
        "--",
        &format!("ytsearch6:{query}"),
    ]);
    let mut sources = Vec::<Source>::new();
    let result = run_program(
        &mut cmd,
        Some(Duration::from_secs(25)),
        cancel,
        &mut |line| {
            if sources.len() < 3 {
                if let Some(source) = candidate(line) {
                    if !sources.iter().any(|s| s.url == source.url) {
                        sources.push(source);
                    }
                }
            }
        },
    );
    if is_cancelled(cancel) {
        return Err("Cancelled");
    }
    if !sources.is_empty() {
        return Ok(sources);
    }
    match result {
        Ok(Ended::Exit(true)) => Err("No matches. Try a direct audio link."),
        _ => Err("YouTube search failed. Try again."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "reads public track metadata from Spotify"]
    fn public_track_metadata() {
        let link = Link::parse("https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT").unwrap();
        let query = track_query(&link, &new_cancel()).expect("Spotify track response");
        assert!(query.contains("Rick Astley") && query.contains("Never Gonna Give You Up"));
    }
    #[test]
    fn normalize() {
        let url = "https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT";
        for text in [
            "spotify:track:4cOdK2wGLETKBW3PvgPWqT",
            "Song https://open.spotify.com/intl-fr/track/4cOdK2wGLETKBW3PvgPWqT?si=test",
        ] {
            assert_eq!(track_url(text).as_deref(), Some(url));
        }
        for text in [
            "spotify:track:bad",
            "https://open.spotify.com/album/4cOdK2wGLETKBW3PvgPWqT",
            "https://open.spotify.com.fake/track/4cOdK2wGLETKBW3PvgPWqT",
        ] {
            assert!(track_url(text).is_none());
        }
    }
    #[test]
    fn public_metadata_and_sources() {
        let html="<meta property='og:title' content='Here &amp; Now'><meta property='og:description' content='Artist · Album · Song'>";
        let id = "4cOdK2wGLETKBW3PvgPWqT";
        let songs = preview_song(html, id).unwrap();
        assert_eq!(songs.list[0].title, "Here & Now");
        assert_eq!(songs.list[0].artist, "Artist");
        assert!(songs.single);
        let canonical = format!("{html}<meta property='og:url' content='https://open.spotify.com/track/{id}'>");
        assert!(preview_song(&canonical, id).is_some());
        assert!(preview_song(&canonical, "4aawyAB9vmqN3uQ7FjRGTy").is_none());
        assert!(candidate(r#"{"id":"abcdefghi-_","title":"Private","availability":"private"}"#).is_none());
        assert!(candidate(r#"{"id":"abcdefghi-_","title":"Live","is_live":true}"#).is_none());
        assert!(candidate(r#"{"id":"xyz?&evil=1","title":"bad"}"#).is_none());
        let source = candidate(
            r#"{"id":"abcdefghi-_","title":"Live mix","channel":"Band","url":"file:///fake"}"#,
        )
        .unwrap();
        assert_eq!(source.url, "https://www.youtube.com/watch?v=abcdefghi-_");
    }
}
