//! Explicit, local Spotify requests. No keystrokes or fallback to a different player.
use pixo_search::command_scope::track_matches;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use windows::{
    Media::Control::{
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    },
    Win32::{
        Foundation::HWND,
        System::{
            Com::{CoCreateInstance, CLSCTX_INPROC_SERVER},
            Variant::VARIANT,
            WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
        },
        UI::{Accessibility::*, WindowsAndMessaging::GetForegroundWindow},
    },
};

pub(super) fn query(text: &str) -> Option<&str> {
    fn word<'a>(s: &'a str, expected: &str, suffix: bool) -> Option<&'a str> {
        let (w, rest) = if suffix {
            let (r, w) = s.rsplit_once(char::is_whitespace)?;
            (w, r.trim_end())
        } else {
            let (w, r) = s.split_once(char::is_whitespace)?;
            (w, r.trim_start())
        };
        (w.eq_ignore_ascii_case(expected) || expected == "spotify"
            && matches!(w.to_ascii_lowercase().as_str(), "spotfy" | "spotiy" | "spotfiy"))
            .then_some(rest)
    }
    let text = text.trim().trim_end_matches(['?', '!']).trim_end();
    let text = word(text, "please", false).unwrap_or(text);
    let prefix = |p: &str| p.split_whitespace().try_fold(text, |s, w| word(s, w, false));
    let q = if let Some(q) = [
        "open spotify and play", "launch spotify and play", "open spotify then play",
        "open spotify and then play", "open spotify & play", "open spotify play",
        "ouvre spotify et joue", "ouvre spotify et mets", "lance spotify et joue",
        "play on spotify", "play spotify", "mets sur spotify",
    ].iter().find_map(|p| prefix(p)) {
        q
    } else {
        let rest = ["play", "listen to", "put on", "open", "joue", "mets", "ouvre"].iter().find_map(|p| prefix(p))?;
        let rest = word(rest, "spotify", true)?;
        ["on", "in", "sur", "via"].iter().find_map(|w| word(rest, w, true))?
    };
    let q = q.trim_matches([' ', '"', '“', '”']);
    let q = ["the song ", "the track ", "la chanson "].iter()
        .find_map(|s| q.get(..s.len()).filter(|v| v.eq_ignore_ascii_case(s)).map(|_| q[s.len()..].trim()))
        .unwrap_or(q);
    if q.chars().count() < 2
        || q.len() > 300
        || q.chars().any(char::is_control)
        || q.contains("://")
        || q.contains(';')
        || q.to_ascii_lowercase().contains(" and then ")
    {
        return None;
    }
    Some(q)
}
/// A request that names no track ("the latest song of Rihanna", "something by Daft Punk", "her top hit"): a
/// literal search can't match it, so the AI looks the title up first.
pub(super) fn vague(q: &str) -> bool {
    if liked(q) {
        return false;
    }
    let lower = q.to_lowercase();
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    // Words no title is made of alone; "New Rules" or "Last Friday Night" stay literal.
    const ALONE: &[&str] = &[
        "latest", "newest", "trending", "something", "anything", "random", "similar", "dernière", "derniere", "dernier",
        "último", "última", "ultimo", "ultima", "quelque",
    ];
    const PAIRS: &[&str] = &[
        "new song", "new single", "new album", "last song", "last album", "last single", "recent song", "top song", "top hit",
        "top songs", "top hits", "best song", "best songs", "biggest hit", "biggest song", "most popular", "popular song",
        "famous song", "nouvelle chanson", "nouveau son", "nouvel album", "meilleure chanson", "plus connue",
    ];
    let joined = words.join(" ");
    words.iter().any(|w| ALONE.contains(w)) || PAIRS.iter().any(|p| format!(" {joined} ").contains(&format!(" {p} ")))
}

fn liked(q: &str) -> bool {
    matches!(
        q.to_lowercase().as_str(),
        "my liked songs"
            | "liked songs"
            | "my favorites"
            | "my favourites"
            | "liked tracks"
            | "titres likés"
            | "mes titres likés"
            | "canciones que te gustan"
            | "lieblingssongs"
            | "brani che ti piacciono"
            | "músicas curtidas"
    )
}
fn label(name: &str) -> Option<&str> {
    let (verb, what) = name.trim().split_once(char::is_whitespace)?;
    if !matches!(
        verb.trim_end_matches([':', '：']).to_lowercase().as_str(),
        "play"
            | "lire"
            | "reproducir"
            | "abspielen"
            | "riproduci"
            | "tocar"
            | "reproduzir"
            | "spela"
            | "afspelen"
            | "odtwórz"
            | "oynat"
            | "воспроизвести"
            | "再生"
            | "播放"
            | "재생"
    ) {
        return None;
    }
    let what = what.trim_start_matches([' ', ':', '：']);
    (!what.is_empty() && !what.ends_with("...") && !what.ends_with('…')).then_some(what)
}
// Only treat a short, explicit style request as a playlist. A track title
// containing any additional words still needs an exact recording match.
fn style_query(q: &str) -> Option<&'static str> {
    let lower = q.trim().trim_end_matches(['.', '!', '?']).to_lowercase();
    let words = lower.split_whitespace().collect::<Vec<_>>().join(" ");
    let style = ["some ", "a ", "du ", "de la "].iter()
        .find_map(|prefix| words.strip_prefix(prefix)).unwrap_or(&words);
    match style.replace("lo-fi", "lofi").replace("lo fi", "lofi").replace("loofi", "lofi").as_str() {
        "chill lofi" | "lofi chill" | "chill lofi music" => Some("chill lofi"),
        "lofi" | "lofi music" | "lofi beats" => Some("lofi beats"),
        _ => None,
    }
}

fn style_result(style: &str, what: &str) -> bool {
    let lower = what.to_lowercase().replace("lo-fi", "lofi").replace("lo fi", "lofi");
    style.split_whitespace().all(|term| lower.split(|c: char| !c.is_alphanumeric()).any(|w| w == term))
}

fn recording_matches(query: &str, candidate: &str) -> bool {
    if track_matches(query, candidate) { return true; }
    // The request and the Spotify client may use different languages.
    let lower = query.to_ascii_lowercase();
    [" by ", " par "].iter().any(|sep| {
        let Some(i) = lower.rfind(sep) else { return false };
        let title = query[..i].trim();
        let artist = query[i + sep.len()..].trim();
        !title.is_empty() && !artist.is_empty()
            && track_matches(&format!("{title} {artist}"), candidate)
    })
}
fn matches(q: &str, name: &str) -> bool {
    label(name).is_some_and(|what| {
        if liked(q) {
            liked(what)
        } else {
            recording_matches(q, what)
        }
    })
}
fn unique<'a>(q: &str, names: impl Iterator<Item = &'a str>) -> Option<usize> {
    let style = style_query(q);
    let mut exact = None;
    let mut related = None;
    let mut ambiguous = false;
    for (i, name) in names.enumerate() {
        if matches(q, name) {
            if exact.replace(i).is_some() { return None; }
        } else if let Some(style) = style {
            if label(name).is_some_and(|s| style_result(style, s)) && related.replace(i).is_some() {
                ambiguous = true;
            }
        }
    }
    exact.or(if ambiguous { None } else { related })
}

fn window() -> Option<HWND> {
    pixo_notify::calls::visible_windows()
        .into_iter()
        .filter(|w| {
            w.area > 0
                && w.path
                    .rsplit('\\')
                    .next()
                    .is_some_and(|exe| exe.eq_ignore_ascii_case("Spotify.exe"))
        })
        .max_by_key(|w| w.area)
        .map(|w| HWND(w.hwnd as *mut _))
}

fn buttons(
    uia: &IUIAutomation,
    hwnd: HWND,
    flag: &AtomicBool,
) -> Option<Vec<(String, IUIAutomationElement)>> {
    unsafe {
        let root = uia.ElementFromHandle(hwnd).ok()?;
        let kind = uia
            .CreatePropertyCondition(
                UIA_ControlTypePropertyId,
                &VARIANT::from(UIA_ButtonControlTypeId.0),
            )
            .ok()?;
        let list = root.FindAll(TreeScope_Descendants, &kind).ok()?;
        let len = list.Length().ok()?;
        if len > 1500 {
            return None;
        }
        let mut found = vec![];
        for i in 0..len {
            if flag.load(Ordering::Acquire) {
                return None;
            }
            let el = list.GetElement(i).ok()?;
            let name = el.CurrentName().ok()?.to_string();
            if label(&name).is_some()
                && el.CurrentIsEnabled().ok()?.as_bool()
                && !el.CurrentIsOffscreen().ok()?.as_bool()
            {
                found.push((name, el));
            }
        }
        Some(found)
    }
}

#[derive(Default, Debug, PartialEq)]
struct Track {
    title: String,
    artist: String,
    playing: bool,
}
fn playing(q: &str, before: &Track, now: &Track) -> bool {
    now.playing
        && !now.title.trim().is_empty()
        && before != now
        && (liked(q)
            || recording_matches(q, &format!("{} by {}", now.title, now.artist))
            || track_matches(q, &now.title))
}
macro_rules! wait {
    ($op:expr,$flag:expr) => {{
        let op = $op.ok()?;
        let start = Instant::now();
        while op.Status().ok()?.0 == 0 {
            if start.elapsed() > Duration::from_secs(2) || $flag.load(Ordering::Acquire) {
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        op.GetResults().ok()?
    }};
}
fn media(flag: &AtomicBool) -> Option<Manager> {
    Some(wait!(Manager::RequestAsync(), flag))
}
fn current(mgr: &Manager, flag: &AtomicBool) -> Option<Track> {
    let mut found = None;
    for session in mgr.GetSessions().ok()? {
        let id = session
            .SourceAppUserModelId()
            .ok()?
            .to_string()
            .to_ascii_lowercase();
        if !(id == "spotify.exe"
            || id == "spotify"
            || id.starts_with("spotifyab.spotifymusic_") && id.ends_with("!spotify"))
        {
            continue;
        }
        if found.is_some() {
            return None;
        }
        let props = wait!(session.TryGetMediaPropertiesAsync(), flag);
        found = Some(Track {
            title: props.Title().ok()?.to_string(),
            artist: props.Artist().ok()?.to_string(),
            playing: session.GetPlaybackInfo().ok()?.PlaybackStatus().ok()? == Status::Playing,
        });
    }
    Some(found.unwrap_or_default())
}
fn check(flag: &AtomicBool) -> Result<(), String> {
    if flag.load(Ordering::Acquire) {
        Err("Cancelled".into())
    } else {
        Ok(())
    }
}

/// A URI association covers both classic Spotify and its Store edition. A
/// running Store window is also enough if the shell can't read its app name.
fn registered() -> bool {
    use windows::core::{w, PCWSTR, PWSTR};
    use windows::Win32::UI::Shell::{
        AssocQueryStringW, ASSOCF_IS_PROTOCOL, ASSOCSTR_FRIENDLYAPPNAME, ASSOCSTR_PROGID,
    };
    [ASSOCSTR_PROGID, ASSOCSTR_FRIENDLYAPPNAME].into_iter().any(|kind| {
        let mut name = [0u16; 512];
        let mut len = name.len() as u32;
        unsafe {
            AssocQueryStringW(ASSOCF_IS_PROTOCOL, kind, w!("spotify"),
                PCWSTR::null(), Some(PWSTR(name.as_mut_ptr())), &mut len).is_ok() && name[0] != 0
        }
    }) || window().is_some()
}

fn route(query: &str, desktop: bool, mut launch: impl FnMut(&str) -> bool) -> bool {
    let encoded = pixo_core::http::url_encode(query);
    if desktop && launch(&format!("spotify:search:{encoded}")) {
        return true;
    }
    launch(&format!("https://open.spotify.com/search/{encoded}"));
    false
}

/// Home and Music both use this route. A new choice supersedes a pending
/// result. Never open a second player just because playback was unverified.
pub(crate) fn recognized(title: String, artist: String) {
    use std::sync::{Arc, Mutex, Weak};
    static LAST: Mutex<Weak<AtomicBool>> = Mutex::new(Weak::new());
    if cfg!(test) || title.trim().is_empty() { return; }
    let flag = Arc::new(AtomicBool::new(false));
    if let Ok(mut last) = LAST.lock() {
        if let Some(old) = last.upgrade() { old.store(true, Ordering::Release); }
        *last = Arc::downgrade(&flag);
    }
    let _ = std::thread::Builder::new().name("pixo-spotify".into()).spawn(move || {
        let query = format!("{} {}", title.trim(), artist.trim());
        let q = query.trim_end();
        let mut launched = false;
        let mut open = || {
            launched = true;
            route(q, registered(), crate::search_page::launch)
        };
        // Without both title and artist we can't safely choose a result.
        if !artist.trim().is_empty() && !liked(q) {
            let _ = play_with(q, &flag, &mut open);
        }
        // Even if Windows media or accessibility services failed before
        // launch, let the user pick the result inside the desktop app.
        if !launched && !flag.load(Ordering::Acquire) {
            route(q, registered(), crate::search_page::launch);
        }
    });
}

pub(super) fn play(q: &str, flag: &AtomicBool) -> Result<String, String> {
    let q = style_query(q).unwrap_or(q);
    play_with(q, flag, || {
        let uri = if liked(q) {
            "spotify:collection:tracks".into()
        } else {
            format!("spotify:search:{}", pixo_core::http::url_encode(q))
        };
        crate::search_page::launch(&uri)
    })
}

fn play_with(q: &str, flag: &AtomicBool, launch: impl FnOnce() -> bool) -> Result<String, String> {
    check(flag)?;
    if cfg!(test) {
        return Err("Live playback is disabled during tests.".into());
    }
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }
        .map_err(|_| "Cannot connect to Windows media controls.")?;
    struct Apartment;
    impl Drop for Apartment {
        fn drop(&mut self) {
            unsafe { RoUninitialize() };
        }
    }
    let _guard = Apartment;
    let uia: IUIAutomation =
        unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
            .map_err(|_| "Windows accessibility is unavailable.")?;
    let manager = media(flag).ok_or("Windows media controls are unavailable.")?;
    let before = current(&manager, flag).ok_or("Could not verify the active Spotify session.")?;
    let old = if let Some(hwnd) = window() {
        buttons(&uia, hwnd, flag)
            .ok_or("Could not read Spotify's current controls.")?
            .into_iter()
            .map(|(n, _)| n)
            .collect::<Vec<_>>()
    } else {
        vec![]
    };
    check(flag)?;
    if !launch() {
        return Err("Could not open the Spotify app.".into());
    }
    // A second search for the same track may leave Spotify's page unchanged.
    static LAST_SEARCH: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
    let repeated = LAST_SEARCH.lock().is_ok_and(|mut previous| {
        let same = previous.eq_ignore_ascii_case(q);
        previous.clear();
        previous.push_str(q);
        same
    });
    let start = Instant::now();
    let mut seen = None;
    let mut focused = false;
    loop {
        check(flag)?;
        if start.elapsed() > Duration::from_secs(15) {
            return Err("No unique, fresh Spotify result. Choose a track in Spotify.".into());
        }
        std::thread::sleep(Duration::from_millis(350));
        let Some(hwnd) = window() else {
            continue;
        };
        if unsafe { GetForegroundWindow() } != hwnd {
            if focused {
                return Err("Spotify lost focus before Pixo could press Play.".into());
            }
            continue;
        }
        focused = true;
        let Some(items) = buttons(&uia, hwnd, flag) else {
            continue;
        };
        if items.iter().map(|(n, _)| n).eq(old.iter()) && !(repeated && start.elapsed() >= Duration::from_millis(2500)) {
            seen = None;
            continue;
        }
        let Some(i) = unique(q, items.iter().map(|(n, _)| n.as_str())) else {
            seen = None;
            continue;
        };
        let (name, el) = &items[i];
        if seen.as_ref() != Some(&(hwnd, name.clone())) {
            seen = Some((hwnd, name.clone()));
            continue;
        }
        unsafe {
            let pattern = el
                .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                .map_err(|_| "Use Play in Spotify to start this track.")?;
            if el.CurrentName().ok().map(|s| s.to_string()).as_ref() != Some(name)
                || !el.CurrentIsEnabled().is_ok_and(|b| b.as_bool())
                || !el.CurrentIsOffscreen().is_ok_and(|b| !b.as_bool())
                || window() != Some(hwnd)
                || GetForegroundWindow() != hwnd
            {
                return Err("Spotify changed. Please choose a result.".into());
            }
            if start.elapsed() > Duration::from_secs(15) {
                return Err("Spotify took too long. Please choose a track.".into());
            }
            check(flag)?;
            pattern
                .Invoke()
                .map_err(|_| "Could not confirm Spotify received Play.")?;
        }
        break;
    }
    let verify = Instant::now();
    while verify.elapsed() < Duration::from_secs(5) {
        check(flag)?;
        std::thread::sleep(Duration::from_millis(250));
        if let Some(now) = current(&manager, flag) {
            if playing(q, &before, &now) || (style_query(q).is_some() && now.playing && !now.title.trim().is_empty() && now != before) {
                return Ok(format!("Playing {} — {} on Spotify", now.title, now.artist));
            }
        }
    }
    Err("Pressed Play in Spotify. Windows could not confirm playback.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn identification_prefers_desktop_and_falls_back_only_on_launch_failure() {
        for (present, succeeds, expected) in [
            (true, true, vec!["spotify:search:Night%20Drive%20A%26B"]),
            (false, false, vec!["https://open.spotify.com/search/Night%20Drive%20A%26B"]),
            (true, false, vec!["spotify:search:Night%20Drive%20A%26B", "https://open.spotify.com/search/Night%20Drive%20A%26B"]),
        ] {
            let mut urls = vec![];
            let app = route("Night Drive A&B", present, |url| {
                urls.push(url.to_owned());
                succeeds
            });
            assert_eq!(app, present && succeeds);
            assert_eq!(urls, expected);
        }
        let q = "Night Drive Lumen Coast";
        assert_eq!(unique(q, ["Lire Night Drive par Someone", "Lire Night Drive par Lumen Coast"].into_iter()), Some(1));
        assert_eq!(unique(q, ["Play Night Drive", "Play Night Drive by Another"].into_iter()), None);
    }
    #[test]
    fn style_search_preserves_named_recordings_and_rejects_ambiguous_results() {
        let q = query("open spotify and play a chill lofi").unwrap();
        assert_eq!(style_query(q), Some("chill lofi"));
        assert_eq!(query("open  Spotfy and   play Get Lucky"), Some("Get Lucky"));
        let song = query("open the song Night Drive by Lumen Coast in Spotify").unwrap();
        assert!(matches(song, "Lire Night Drive par Lumen Coast"));
        assert!(!matches(song, "Lire Night Drive par Another"));
        assert_eq!(query("play   音楽  on  Spotify"), Some("音楽"));
        assert_eq!(style_query("Chill Lofi by Someone"), None);
        assert_eq!(unique("chill lofi", ["Lire Chill Lo-Fi Beats", "Play Random"].into_iter()), Some(0));
        assert_eq!(unique("chill lofi", ["Play Chill Lofi Radio", "Play Chill Lofi Mix"].into_iter()), None);
        assert_eq!(unique("chill lofi", ["Play Chill Lofi Mix", "Play Chill Lofi"].into_iter()), Some(1));
    }

    #[test]
    fn parses_only_explicit_requests() {
        assert_eq!(
            query("Open Spotify and play Get Lucky by Daft Punk"),
            Some("Get Lucky by Daft Punk")
        );
        assert_eq!(query("play 音楽 on Spotify"), Some("音楽"));
        assert_eq!(
            query("ouvre Spotify et joue mes titres likés"),
            Some("mes titres likés")
        );
        for text in [
            "don't play Imagine on Spotify",
            "play on spotify",
            "open spotify",
            "send John play it on spotify",
            "play https://example.com on spotify",
        ] {
            assert_eq!(query(text), None);
        }
    }
    #[test]
    fn rejects_duplicates_truncations_and_unverified_playback() {
        let q = "Get Lucky";
        assert_eq!(
            unique(
                q,
                ["Play Get Lucky by Daft Punk", "Play Get Lucky by Other"].into_iter()
            ),
            None
        );
        assert_eq!(
            unique(
                q,
                [
                    "Play Get Lucky…",
                    "Play Get Lucky (Remix)",
                    "Pause Get Lucky"
                ]
                .into_iter()
            ),
            None
        );
        assert_eq!(
            unique(
                q,
                ["Play next", "Lire : Get Lucky par Daft Punk"].into_iter()
            ),
            Some(1)
        );
        assert!(matches("my liked songs", "Lire Titres likés"));
        let track = Track {
            playing: true,
            title: q.into(),
            artist: "Daft Punk".into(),
        };
        assert!(playing(q, &Track::default(), &track));
        assert!(!playing(q, &track, &track));
        assert!(!playing("other song", &Track::default(), &track));
        assert!(play(q, &AtomicBool::new(true)).is_err());
    }

    #[test]
    fn tools_off_and_confirmation_do_not_launch_or_clear_the_prompt() {
        use super::super::{ChatPanel, Cx};
        let prompt = "open Spotify and play Get Lucky";
        let mut panel = ChatPanel::default();
        panel.prompt = prompt.into();
        panel.wake = Some(pixo_core::no_wake());
        let mut settings = pixo_core::settings::Settings::default();
        settings.ai_chat = true;
        settings.ai_tools = false;
        settings.ai_confirm = true;
        settings.ai_ask = "changes".into();
        let mut menu = Default::default();
        let mut cmds = vec![];
        let th = pixo_kit::Theme::for_key("mono", 12);
        let cx = Cx {
            settings: &mut settings,
            th: &th,
            cmds: &mut cmds,
            menu: &mut menu,
            current: true,
        };
        panel.ask(&cx);
        assert!(panel.pending.is_none());
        assert!(panel.confirm_play.is_none());
        assert_eq!(panel.prompt, prompt);
        cx.settings.ai_tools = true;
        panel.ask(&cx);
        assert_eq!(panel.confirm_play.as_deref(), Some(prompt));
        assert!(panel.pending.is_none());
        assert_eq!(panel.prompt, prompt);
    }
}
