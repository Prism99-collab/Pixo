//! What's playing, read the way a person would say it: a video's "Artist - Song (Official Video)" becomes the song by
//! the artist, a channel's "VEVO" / " - Topic" goes, a tab's " - YouTube" goes. And an app id ("Chrome",
//! "SpotifyAB.SpotifyMusic_…!Spotify", "308046B0AF4A39CB") becomes a name and a process to look for.
//! Everything here is instant.

const OPEN: [char; 4] = ['(', '[', '（', '【'];
const CLOSE: [char; 4] = [')', ']', '）', '】'];
const DASHES: [char; 3] = ['-', '–', '—'];

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `s` starts with `word` (ASCII, any case).
pub(crate) fn starts_ci(s: &str, word: &str) -> bool {
    s.len() >= word.len() && s.is_char_boundary(word.len()) && s[..word.len()].eq_ignore_ascii_case(word)
}

/// `s` ends with `word` (ASCII, any case).
pub(crate) fn ends_ci(s: &str, word: &str) -> bool {
    s.len() >= word.len() && s.is_char_boundary(s.len() - word.len()) && s[s.len() - word.len()..].eq_ignore_ascii_case(word)
}

/// `s` starts with one of `words` as a whole word ("live" in "live at…", not in "lives").
fn starts_word(s: &str, words: &[&str]) -> bool {
    words.iter().any(|w| starts_ci(s, w) && !s[w.len()..].chars().next().is_some_and(is_word))
}

/// Without every "(official video)"-like bracket: one that opens with one of `words`. The space before it goes too.
pub(crate) fn strip_brackets(s: &str, words: &[&str]) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find(OPEN) {
        let open_len = rest[i..].chars().next().map_or(1, char::len_utf8);
        let inner = &rest[i + open_len..];
        match inner.find(CLOSE) {
            Some(close) if starts_word(inner.trim_start(), words) => {
                out.push_str(rest[..i].trim_end());
                let close_len = inner[close..].chars().next().map_or(1, char::len_utf8);
                rest = &inner[close + close_len..];
            }
            _ => {
                out.push_str(&rest[..i + open_len]);
                rest = inner;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Runs of white space become one space; none at the ends.
fn squeeze(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The letters and digits only, lower case: how two names are compared.
pub(crate) fn key(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

const NOISE: &[&str] = &["official", "lyric", "lyrics", "audio", "video", "visualiser", "visualizer", "music video", "hd", "hq", "4k", "mv", "m/v"];
const SITES: &[&str] = &["YouTube Music", "YouTube", "SoundCloud", "Spotify", "Deezer", "Vimeo", "Twitch", "TikTok"];

/// "Song - YouTube" → "Song".
fn strip_site(t: &str) -> &str {
    let s = t.trim_end();
    for site in SITES {
        if !ends_ci(s, site) {
            continue;
        }
        let before = &s[..s.len() - site.len()];
        let sep = before.trim_end();
        if sep.len() == before.len() {
            continue; // no space before the site's name
        }
        let Some(c) = sep.chars().next_back().filter(|c| DASHES.contains(c) || *c == '|') else { continue };
        let left = &sep[..sep.len() - c.len_utf8()];
        if left.ends_with(char::is_whitespace) {
            return left.trim_end();
        }
    }
    t
}

/// A tab's "(3) " of unread goes.
fn strip_count(t: &str) -> &str {
    let Some(rest) = t.strip_prefix('(') else { return t };
    let digits = rest.trim_start_matches(|c: char| c.is_ascii_digit());
    if digits.len() == rest.len() {
        return t;
    }
    let Some(after) = digits.strip_prefix('+').unwrap_or(digits).strip_prefix(')') else { return t };
    let cut = after.trim_start();
    if cut.len() == after.len() { t } else { cut }
}

/// "Artist - Song" → ("Artist", "Song"): the first dash with spaces round it, the artist 60 characters at most.
fn split_dash(t: &str) -> Option<(&str, &str)> {
    for (i, c) in t.char_indices() {
        if !DASHES.contains(&c) {
            continue;
        }
        let (left, right) = (&t[..i], &t[i + c.len_utf8()..]);
        if !left.ends_with(char::is_whitespace) || !right.starts_with(char::is_whitespace) {
            continue;
        }
        let (left, right) = (left.trim(), right.trim());
        if left.is_empty() {
            continue;
        }
        return (left.chars().count() <= 60 && !right.is_empty()).then_some((left, right));
    }
    None
}

/// "Artist - Topic" / "ArtistVEVO" → "Artist" (None: neither).
fn strip_topic(a: &str) -> Option<&str> {
    if ends_ci(a, "vevo") {
        return Some(a[..a.len() - 4].trim_end());
    }
    if ends_ci(a, "topic") {
        return a[..a.len() - 5].trim_end().strip_suffix('-').map(str::trim_end);
    }
    None
}

/// A label's or an artist's own channel: its videos are named "Artist - Song".
fn is_channel(a: &str) -> bool {
    strip_topic(a).is_some() || ["official", "music", "records"].iter().any(|w| ends_ci(a, w) && a[..a.len() - w.len()].ends_with(char::is_whitespace))
}

/// The title and the artist to show. `video`: from a browser or a video site, where the title may carry the artist
/// ("Artist - Song"). Instant.
pub fn tidy(title: &str, artist: &str, video: bool) -> (String, String) {
    let (t0, a0) = (title.trim(), artist.trim());
    let mut t = strip_count(strip_site(t0));
    let channel = is_channel(a0);
    let mut a = strip_topic(a0).unwrap_or(a0);
    if video || a.is_empty() {
        if let Some((left, right)) = split_dash(t) {
            let (l, k) = (key(left), key(a));
            // the artist is in the title when the channel has none, is the same artist, or is the artist's label
            // channel (never a bare track number: "01 - Intro" from a player that names no artist)
            let same = !l.is_empty() && !k.is_empty() && (l.contains(&k) || k.contains(&l));
            let number = a.is_empty() && !video && left.chars().all(|c| c.is_ascii_digit());
            if !number && (a.is_empty() || channel || same) {
                (a, t) = (left, right);
            }
        }
    }
    let mut t = strip_brackets(t, NOISE);
    // "Song | Official Audio" → "Song"
    let mut from = 0;
    while let Some(i) = t[from..].find('|').map(|i| i + from) {
        if starts_word(t[i + 1..].trim_start(), &["official", "lyric", "lyrics", "audio"]) {
            t.truncate(i);
            break;
        }
        from = i + 1;
    }
    let t = squeeze(&t);
    (if t.is_empty() { t0.to_string() } else { t }, if a.is_empty() { a0.to_string() } else { a.to_string() })
}

// ───────────────────────────── app ids ─────────────────────────────

/// (what the id contains, the name to show, the process to look for, a browser?)
const KNOWN: &[(&str, &str, &str, bool)] = &[
    ("308046b0af4a39cb", "Firefox", "firefox", true), // Firefox names itself by a hash of where it's installed
    ("e7cf176e110c211b", "Firefox", "firefox", true),
    ("firefox", "Firefox", "firefox", true),
    ("msedge", "Edge", "msedge", true),
    ("chrome", "Chrome", "chrome", true),
    ("chromium", "Chromium", "chrome", true),
    ("brave", "Brave", "brave", true),
    ("vivaldi", "Vivaldi", "vivaldi", true),
    ("opera", "Opera", "opera", true),
    ("thebrowsercompany.arc", "Arc", "arc", true),
    ("zunemusic", "Media Player", "microsoft.media.player", false),
    ("zunevideo", "Films & TV", "video.ui", false),
    ("applemusic", "Apple Music", "applemusic", false),
];

fn known(app_id: &str) -> Option<&'static (&'static str, &'static str, &'static str, bool)> {
    let low = app_id.trim().to_lowercase();
    // ("arc" alone is too short to look for inside other names: only as the whole id)
    KNOWN.iter().find(|k| low.contains(k.0) || (k.1 == "Arc" && (low == "arc" || low == "arc.exe")))
}

/// The readable part of an app id: "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify" → "Spotify",
/// "C:\Apps\vlc.exe" → "vlc", "com.squirrel.TIDAL.TIDAL" → "TIDAL".
fn stem(app_id: &str) -> &str {
    let id = app_id.trim();
    let mut s = match id.rsplit_once('!') {
        // a Store app: the app inside the package, or the package's own name when that's just "App"
        Some((package, app)) if app.is_empty() || app.eq_ignore_ascii_case("app") => package.split('_').next().unwrap_or(package),
        Some((_, app)) => app,
        None if id.contains('_') && !id.contains(['\\', '/']) && !ends_ci(id, ".exe") => id.split('_').next().unwrap_or(id),
        None => id.rsplit(['\\', '/']).next().unwrap_or(id),
    };
    if ends_ci(s, ".exe") {
        s = &s[..s.len() - 4];
    }
    s.rsplit('.').next().unwrap_or(s)
}

/// "Brave", "Spotify", "Media Player": a name to show for a player's app id. Instant.
pub fn app_name(app_id: &str) -> String {
    if let Some(k) = known(app_id) {
        return k.1.to_string();
    }
    let s = stem(app_id);
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => "Media".to_string(),
    }
}

/// The player's process name, lower case, without ".exe" ("chrome", "spotify"): for its volume and its window.
/// A best guess for Store apps (their id doesn't name the process). Instant.
pub fn app_exe(app_id: &str) -> String {
    match known(app_id) {
        Some(k) => k.2.to_string(),
        None => stem(app_id).to_lowercase(),
    }
}

/// Browsers: their media is a web page's, so its title may carry the artist. Instant.
pub fn is_browser(app_id: &str) -> bool {
    known(app_id).is_some_and(|k| k.3)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(title: &str, artist: &str, video: bool) -> (String, String) {
        tidy(title, artist, video)
    }
    fn pair(a: &str, b: &str) -> (String, String) {
        (a.to_string(), b.to_string())
    }

    #[test]
    fn video_titles_become_songs() {
        assert_eq!(t("Daft Punk - Get Lucky (Official Audio) ft. Pharrell", "Daft Punk", true), pair("Get Lucky ft. Pharrell", "Daft Punk"));
        assert_eq!(t("Adele - Hello (Official Music Video)", "AdeleVEVO", true), pair("Hello", "Adele"));
        assert_eq!(t("Hello", "Adele - Topic", false), pair("Hello", "Adele"));
        assert_eq!(t("Queen – Bohemian Rhapsody [HD]", "Queen Official", true), pair("Bohemian Rhapsody", "Queen"));
        assert_eq!(t("Song | Official Audio", "Someone", true), pair("Song", "Someone"));
        assert_eq!(t("(3) Artist - Song - YouTube", "", true), pair("Song", "Artist"));
        assert_eq!(t("Lo-fi beats to relax - YouTube Music", "", true), pair("Lo-fi beats to relax", ""));
    }

    #[test]
    fn a_title_is_left_alone_when_the_artist_is_someone_else() {
        // a video by a channel that isn't the name before the dash: the title stays whole
        assert_eq!(t("Interview - Part 2", "Some Podcast", true), pair("Interview - Part 2", "Some Podcast"));
        // an app that names its artist: no splitting at all
        assert_eq!(t("Hello - Live", "Adele", false), pair("Hello - Live", "Adele"));
        assert_eq!(t("01 - Intro", "", false), pair("01 - Intro", ""));
        assert_eq!(t("Mono - Stereo", "!!!", true), pair("Mono - Stereo", "!!!")); // a name with no letters matches nothing
    }

    #[test]
    fn brackets_only_go_when_they_are_noise() {
        assert_eq!(t("Video Games (Remix)", "Lana Del Rey", false).0, "Video Games (Remix)");
        assert_eq!(t("Song (Videoclip mix)", "A", false).0, "Song (Videoclip mix)"); // "video" is a whole word
        assert_eq!(t("Song (Lyrics) [4K]", "A", false).0, "Song");
        assert_eq!(t("(Official Video)", "A", false).0, "(Official Video)"); // nothing left: as it came
        assert_eq!(t("Song (unclosed", "A", false).0, "Song (unclosed");
    }

    #[test]
    fn other_scripts_survive() {
        assert_eq!(t("米津玄師 - Lemon【MV】", "", true), pair("Lemon", "米津玄師"));
        assert_eq!(t("Тату — Нас не догонят (Official Video)", "t.A.T.u. - Topic", true), pair("Нас не догонят", "Тату"));
        assert_eq!(t("أغنية جميلة", "فنان", false), pair("أغنية جميلة", "فنان"));
        assert_eq!(t("  멋진 노래  ", "", true), pair("멋진 노래", ""));
    }

    #[test]
    fn app_ids_read_well() {
        assert_eq!(app_name("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"), "Spotify");
        assert_eq!(app_name("Spotify.exe"), "Spotify");
        assert_eq!(app_name("Chrome"), "Chrome");
        assert_eq!(app_name("MSEdge"), "Edge");
        assert_eq!(app_name("308046B0AF4A39CB"), "Firefox");
        assert_eq!(app_name("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"), "Media Player");
        assert_eq!(app_name("AppleInc.AppleMusicWin_nzyj5cx40ttqa!App"), "Apple Music");
        assert_eq!(app_name("Some.Vendor.Player_abc123!App"), "Player");
        assert_eq!(app_name("com.squirrel.TIDAL.TIDAL"), "TIDAL");
        assert_eq!(app_name(r"C:\Program Files\VideoLAN\VLC\vlc.exe"), "Vlc");
        assert_eq!(app_name(""), "Media");
        assert_eq!(app_exe("MSEdge"), "msedge");
        assert_eq!(app_exe(r"C:\Program Files\VideoLAN\VLC\vlc.exe"), "vlc");
        assert_eq!(app_exe("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"), "spotify");
    }

    #[test]
    fn browsers_are_told_apart_from_apps_that_sound_like_one() {
        for b in ["Chrome", "MSEdge", "Brave", "firefox.exe", "308046B0AF4A39CB", "opera.exe", "Vivaldi.ABC", "TheBrowserCompany.Arc_ttt1ap7aakyb4!Arc", "Arc.exe"] {
            assert!(is_browser(b), "{b}");
        }
        for b in ["Spotify.exe", "SearchApp", "Arcade.exe", "MarcPlayer", "Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic", ""] {
            assert!(!is_browser(b), "{b}");
        }
    }
}
