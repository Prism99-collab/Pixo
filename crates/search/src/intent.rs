//! What the notch's search understands when you tell it to do something in your own words: "remind me to call mum at
//! 6", "volume 30 and dark mode", "turn off bluetooth", "focus for 45 minutes", "close spotify", "youtube lofi beats",
//! "shut down in an hour". Also the facts it knows without asking anyone: "time in tokyo", "days until new year",
//! "what day is 25 dec", "my ip", "storage", "password", "flip a coin". All read on the PC, nothing sent anywhere.
//! The parsing lives here (plain, testable); the notch does the doing.

use crate::answers::Answer;
use crate::date::{self, Wall};
use crate::num;
use crate::rx::{self, Hay};
use pixo_core::http::url_encode;
use pixo_core::time::LocalTime;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Do {
    #[default]
    Volume,
    Brightness,
    Media,
    NowPlaying,
    Wifi,
    Bluetooth,
    Airplane,
    DarkMode,
    Focus,
    Timer,
    Remind,
    Reminders,
    CancelReminders,
    Open,
    Close,
    Web,
    Power,
    Sleep,
    Lock,
    Screenshot,
    RecycleBin,
    DesktopIcons,
    ClipText,
}

/// One thing to do. `op` says exactly what ("set", "up", "mute", "next", "restart", "upper"…), `num` a level or a
/// step, `on` on/off (`None` flips it), `at` when (on this PC's clock), `for_secs` how long, `text` a name or a
/// message, `url` a page to open and `label` what to call it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Intent {
    pub kind: Do,
    pub op: &'static str,
    pub text: Option<String>,
    pub num: Option<f64>,
    pub on: Option<bool>,
    pub at: Option<LocalTime>,
    pub for_secs: Option<i64>,
    pub url: Option<String>,
    pub label: Option<String>,
}

impl Intent {
    fn of(kind: Do) -> Intent {
        Intent { kind, ..Default::default() }
    }

    fn op(kind: Do, op: &'static str) -> Intent {
        Intent { kind, op, ..Default::default() }
    }

    fn step(kind: Do, op: &'static str, num: f64) -> Intent {
        Intent { kind, op, num: Some(num), ..Default::default() }
    }

    fn switch(kind: Do, on: Option<bool>) -> Intent {
        Intent { kind, on, ..Default::default() }
    }
}

// ───────────────────────────── reading what was typed ─────────────────────────────

/// Lower case, one space, no "please", "hey", "can you", "?" around the actual words. Instant.
pub fn clean(query: &str) -> String {
    let lowered = query.trim().to_lowercase().replace(['’', '‘'], "'");
    let mut s = rx::replace_all(&lowered, r"\s+", |_| " ".into());
    s = rx::remove_all(&s, r"[?!.]+$").trim().to_string();
    loop {
        let prev = s.clone();
        s = rx::remove_all(
            &s,
            r"^(?:hey notch|hey|hi|ok|okay|yo|please|pls|plz|notch|can you|could you|would you|will you|can u|could u|i want to|i want you to|i'd like to|i need to|i need you to|let's|lets|go ahead and|just|quickly|do(?! not\b))\b[\s,]*",
        );
        s = rx::remove_all(&s, r"[\s,]+(?:please|pls|plz|for me|right now|thanks|thank you|thx)$");
        if s == prev || s.is_empty() {
            break;
        }
    }
    s.trim().to_string()
}

/// What to do: one step, a few chained with "and" / "then" / commas, or nothing (it's a search). `now`: the wall
/// clock, for "at 5" and "tomorrow". Instant (well under a millisecond once the rules have been used once).
pub fn parse(query: &str, now: &LocalTime) -> Vec<Intent> {
    let s = clean(query);
    if s.chars().count() < 2 {
        return Vec::new();
    }
    let now = Wall::from_local(now);
    // a chain only when every piece is a task on its own ("open spotify and discord" is one task with two names)
    let parts = rx::split(&s, r"\s*,\s*(?:and\s+)?(?:then\s+)?|\s+and\s+then\s+|\s+then\s+|\s+and\s+|\s*;\s*|\s*\+\s+");
    if (2..=6).contains(&parts.len()) {
        let mut chain = Vec::new();
        for p in &parts {
            match one(p.trim(), now) {
                Some(it) if !(it.kind == Do::Remind && it.at.is_none()) => chain.push(it),
                _ => {
                    chain.clear();
                    break;
                }
            }
        }
        if chain.len() >= 2 {
            return chain;
        }
    }
    one(&s, now).into_iter().collect()
}

fn one(s: &str, now: Wall) -> Option<Intent> {
    if s.chars().count() < 2 {
        return None;
    }
    let h = &Hay::new(s);
    ask_in(h)
        .or_else(|| reminder(h, now))
        .or_else(|| timer(h))
        .or_else(|| focus(h))
        .or_else(|| volume(h))
        .or_else(|| brightness(h))
        .or_else(|| radios(h))
        .or_else(|| dark_mode(h))
        .or_else(|| power(h, now))
        .or_else(|| little(h))
        .or_else(|| clip(h))
        .or_else(|| media(h))
        .or_else(|| web(h))
        .or_else(|| close(h))
        .or_else(|| open(h))
}

// ───────────────────────────── reminders and timers ─────────────────────────────

fn reminder(h: &Hay, now: Wall) -> Option<Intent> {
    if h.is(r"^(?:show |list |see |open |check )?(?:me )?(?:my |all |the )?reminders$") {
        return Some(Intent::of(Do::Reminders));
    }
    if h.is(r"^(?:cancel|clear|delete|remove|stop|forget) (?:all |my |the |every )*reminders?$") {
        return Some(Intent::of(Do::CancelReminders));
    }

    // an alarm is a reminder that says "Alarm"
    if let Some(a) = h.m(r"^(?:set |make |add )?(?:an |the |my )?alarm (?:for |at )?(.+)$") {
        let t = a.get(1);
        let at = when_at(t, now).or_else(|| when_at(&format!("at {t}"), now))?;
        return Some(Intent { text: Some("Alarm".into()), at: Some(at.to_local()), ..Intent::of(Do::Remind) });
    }

    let Some(m) = h.m(r"^(?:remind me|set (?:a |an )?reminder|add (?:a )?reminder|make (?:a )?reminder|new reminder|create (?:a )?reminder|reminder|remember)(?: to| that| about| of| for)?(?:\s+|$)(.*)$") else {
        // time first: "in 20 min remind me to stretch", "tomorrow at 9, remind me to call the bank"
        let f = h.m(r"^(.+?),? remind me(?: to| that| about| of)? (.+)$")?;
        let at = when_at(f.get(1), now)?;
        return Some(remind(f.get(2), at));
    };
    let rest = m.get(1).trim();
    if rest.is_empty() {
        return Some(Intent { text: Some(String::new()), ..Intent::of(Do::Remind) });
    }
    let w: Vec<&str> = rest.split(' ').collect();
    // "in 20 min to stretch"
    for j in 1..w.len().saturating_sub(1) {
        if matches!(w[j], "to" | "that" | "about" | "of") {
            if let Some(at) = when_at(&w[..j].join(" "), now) {
                return Some(remind(&w[j + 1..].join(" "), at));
            }
        }
    }
    // "to stretch in 20 min": the longest ending that reads as a time ("put the clothes in the dryer in 30 min")
    for i in 1..w.len() {
        if let Some(at) = when_at(&w[i..].join(" "), now) {
            return Some(remind(&w[..i].join(" "), at));
        }
    }
    Some(Intent { text: Some(tidy(rest)), ..Intent::of(Do::Remind) }) // no time yet: the notch asks when
}

fn remind(text: &str, at: Wall) -> Intent {
    Intent { text: Some(tidy(text)), at: Some(at.to_local()), ..Intent::of(Do::Remind) }
}

fn tidy(text: &str) -> String {
    let t = rx::remove_all(text.trim(), r"^(?:to|that|about) ");
    let t = t.trim_matches([' ', ',']);
    let mut c = t.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

fn timer(h: &Hay) -> Option<Intent> {
    if matches!(h.text, "pomodoro" | "start a pomodoro" | "start pomodoro") {
        return Some(Intent { for_secs: Some(25 * 60), label: Some("Pomodoro".into()), ..Intent::of(Do::Timer) });
    }
    let m = h
        .m(r"^(?:set |start |make |put on |run |add )?(?:a |an |the |my )?(?:timer|countdown)(?: for| of| on)?\s+(.+)$")
        .or_else(|| h.m(r"^(?:set |start )?(?:a |an )?(.+?) (?:timer|countdown)$"))
        .or_else(|| h.m(r"^t\s?(\d{1,3})$"))?;
    let d = duration(m.get(1), Some("min"))?;
    (d <= 24 * 3600).then(|| Intent { for_secs: Some(d), ..Intent::of(Do::Timer) })
}

macro_rules! focus_words {
    () => {
        r"(?:focus|focus mode|focus time|do not disturb|dnd|deep work)"
    };
}

fn focus(h: &Hay) -> Option<Intent> {
    if let Some(m) = h.m(concat!(r"^(?:start |turn on |begin |enable |go into |enter |set )?", focus_words!(), r"(?: mode)?(?: on)?(?: for)? (.+)$")) {
        if let Some(d) = duration(m.get(1), Some("min")) {
            return Some(Intent { on: Some(true), for_secs: Some(d), ..Intent::of(Do::Focus) });
        }
    }
    if h.is(concat!(r"^(?:start|turn on|begin|enable|go into|enter|activate) ", focus_words!(), r"(?: mode)?$")) || h.is(concat!("^", focus_words!(), "(?: mode)? on$")) {
        return Some(Intent::switch(Do::Focus, Some(true)));
    }
    if matches!(h.text, "do not disturb" | "dnd" | "focus mode" | "deep work") {
        return Some(Intent::of(Do::Focus));
    }
    if h.is(concat!(r"^(?:stop|end|turn off|disable|exit|leave|quit|cancel|deactivate) (?:the )?", focus_words!(), r"(?: mode)?$")) || h.is(concat!("^", focus_words!(), "(?: mode)? off$")) {
        return Some(Intent::switch(Do::Focus, Some(false)));
    }
    None
}

// ───────────────────────────── levels: volume and brightness ─────────────────────────────

fn up_or_down(word: &str) -> &'static str {
    if word == "up" {
        "up"
    } else {
        "down"
    }
}

fn volume(h: &Hay) -> Option<Intent> {
    if h.is(r"^(?:mute|silence)(?: (?:the |my )?(?:sound|volume|audio|pc|computer|laptop|speakers|everything|it))?$") || h.is(r"^(?:sound|volume|audio) off$") {
        return Some(Intent::op(Do::Volume, "mute"));
    }
    if h.is(r"^unmute(?: (?:the |my )?(?:sound|volume|audio|pc|computer|laptop|speakers|everything|it))?$") || h.is(r"^(?:sound|volume|audio) (?:back )?on$") {
        return Some(Intent::op(Do::Volume, "unmute"));
    }
    if matches!(h.text, "louder" | "a bit louder" | "turn it up" | "make it louder") {
        return Some(Intent::step(Do::Volume, "up", 10.0));
    }
    if matches!(h.text, "quieter" | "softer" | "a bit quieter" | "turn it down" | "make it quieter") {
        return Some(Intent::step(Do::Volume, "down", 10.0));
    }
    if let Some(t) = h.m(r"^(?:turn|put|crank|bring) (?:it|the music|music) (up|down)$") {
        return Some(Intent::step(Do::Volume, up_or_down(t.get(1)), 10.0));
    }
    level(h, Do::Volume, r"(?:volume|sound|audio)")
}

fn brightness(h: &Hay) -> Option<Intent> {
    if matches!(h.text, "brighter" | "a bit brighter" | "make it brighter" | "make the screen brighter") {
        return Some(Intent::step(Do::Brightness, "up", 15.0));
    }
    if h.is(r"^(?:dimmer|darker|a bit dimmer|a bit darker|dim(?: (?:the |my )?(?:screen|display))?|make (?:it|the screen) (?:darker|dimmer))$") {
        return Some(Intent::step(Do::Brightness, "down", 15.0));
    }
    level(h, Do::Brightness, r"(?:brightness|screen brightness|display brightness|screen|display)")
}

/// "volume 30", "set the volume to 30%", "volume up by 20", "lower the brightness", "brightness max".
fn level(h: &Hay, kind: Do, noun: &str) -> Option<Intent> {
    const N: &str = r"(\d{1,3}|max|maximum|full|min|minimum|half|zero|none)";
    const BY: &str = r"(?: (?:by )?(?:(a bit|a little|a lot|a tad)|(\d{1,3})\s*(?:%|percent)?))?$";
    let m = h
        .m(&format!(r"^(?:set |change |put |turn |make |adjust )?(?:the |my )?{noun}(?: level)?(?: to| at| on|:)? {N}\s*(?:%|percent)?$"))
        .or_else(|| h.m(&format!(r"^{N}\s*(?:%|percent)? {noun}$")));
    if let Some(m) = m {
        return value(m.get(1)).map(|v| Intent::step(kind, "set", v));
    }
    let m = h
        .m(&format!(r"^(?:turn |put |bring |crank |move |push )?(?:the |my )?{noun}(?: all the way)? (up|down){BY}"))
        .or_else(|| h.m(&format!(r"^(?:turn|put|bring|crank) (up|down) (?:the |my )?{noun}{BY}")));
    if let Some(m) = m {
        return Some(Intent::step(kind, up_or_down(m.get(1)), step(m.get(2), m.get(3))));
    }
    if let Some(m) = h.m(&format!(r"^(increase|raise|boost|up|lower|decrease|reduce|drop|cut) (?:the |my )?{noun}{BY}")) {
        let up = matches!(m.get(1), "increase" | "raise" | "boost" | "up");
        return Some(Intent::step(kind, if up { "up" } else { "down" }, step(m.get(2), m.get(3))));
    }
    if h.is(&format!("^(?:max|maximum|full) {noun}$")) {
        return Some(Intent::step(kind, "set", 100.0));
    }
    None
}

fn value(v: &str) -> Option<f64> {
    match v {
        "max" | "maximum" | "full" => Some(100.0),
        "min" | "minimum" | "zero" | "none" => Some(0.0),
        "half" => Some(50.0),
        _ => v.parse::<u32>().ok().filter(|n| *n <= 100).map(f64::from),
    }
}

fn step(words: &str, number: &str) -> f64 {
    match number.parse::<i32>() {
        Ok(n) => n.clamp(1, 100) as f64,
        Err(_) => match words {
            "a lot" => 25.0,
            "a tad" => 5.0,
            _ => 10.0,
        },
    }
}

// ───────────────────────────── switches ─────────────────────────────

fn radios(h: &Hay) -> Option<Intent> {
    for (words, kind) in [(r"wi-?fi|wireless|wlan", Do::Wifi), (r"bluetooth|bt", Do::Bluetooth), (r"airplane|aeroplane|flight|plane", Do::Airplane)] {
        let x = format!(r"(?:the |my )?(?:{words})(?: mode| connection| radio)?");
        let m = h.m(&format!(r"^(?:turn|switch|put|set) (on|off) {x}$")).or_else(|| h.m(&format!(r"^(?:turn |switch |set |put )?{x} (on|off)$")));
        if let Some(m) = m {
            return Some(Intent::switch(kind, Some(m.get(1) == "on")));
        }
        if let Some(m) = h.m(&format!(r"^(enable|disable|activate|deactivate|start|stop|kill|connect|disconnect|cut|no) {x}$")) {
            return Some(Intent::switch(kind, Some(matches!(m.get(1), "enable" | "activate" | "start" | "connect"))));
        }
        if kind == Do::Airplane && h.is(r"^(?:go into |enter |use |go )?(?:airplane|aeroplane|flight) mode$") {
            return Some(Intent::switch(kind, None));
        }
    }
    None
}

fn dark_mode(h: &Hay) -> Option<Intent> {
    if let Some(m) = h.m(r"^(?:turn |switch |set |go |change |put |use )?(?:on |to |into |the )?(dark|light) (?:mode|theme)(?: (on|off))?$") {
        return Some(Intent::switch(Do::DarkMode, Some((m.get(1) != "light") == (m.get(2) != "off"))));
    }
    if let Some(m) = h.m(r"^(?:turn|switch) (on|off) (?:the )?(dark|light) (?:mode|theme)$") {
        return Some(Intent::switch(Do::DarkMode, Some((m.get(2) != "light") == (m.get(1) == "on"))));
    }
    if let Some(m) = h.m(r"^(enable|disable|activate|deactivate) (?:the )?(dark|light) (?:mode|theme)$") {
        return Some(Intent::switch(Do::DarkMode, Some((m.get(2) != "light") == matches!(m.get(1), "enable" | "activate"))));
    }
    if matches!(h.text, "go dark" | "toggle dark mode" | "switch theme" | "switch dark mode") {
        return Some(Intent::switch(Do::DarkMode, (h.text == "go dark").then_some(true)));
    }
    None
}

// ───────────────────────────── the PC itself ─────────────────────────────

macro_rules! pc {
    () => {
        r"(?: (?:the |my |this )?(?:pc|computer|laptop|machine))?"
    };
}

fn power(h: &Hay, now: Wall) -> Option<Intent> {
    if h.is(r"^(?:cancel|abort|stop|don't|dont) (?:the )?(?:shut ?down|restart|reboot|power off)$") {
        return Some(Intent::op(Do::Power, "cancel"));
    }
    if h.is(r"^(?:sign|log) (?:out|off)(?: of windows)?$") {
        return Some(Intent::op(Do::Power, "signout"));
    }
    let (m, op) = match h.m(concat!(r"^(?:shut ?down|power off|turn off (?:the |my |this )?(?:pc|computer|laptop|machine)|shut (?:the |my |this )?(?:pc|computer|laptop) down)", pc!(), r"(?: (.+))?$")) {
        Some(m) => (m, "shutdown"),
        None => (h.m(concat!(r"^(?:restart|reboot)", pc!(), r"(?: (.+))?$"))?, "restart"),
    };
    let mut delay = 30; // a moment to say "cancel shutdown"
    let when = m.get(1).trim();
    if matches!(when, "now" | "immediately" | "right away") {
        delay = 5;
    } else if !when.is_empty() {
        let at = when_at(when, now)?;
        delay = at.0 - now.0;
        if !(10..=3 * 86400).contains(&delay) {
            return None;
        }
    }
    Some(Intent { for_secs: Some(delay), ..Intent::op(Do::Power, op) })
}

/// Sleep, lock, a screenshot, the Recycle Bin, the desktop's icons: said in a sentence.
fn little(h: &Hay) -> Option<Intent> {
    if h.is(r"^(?:go to sleep|put (?:the |my |this )?(?:pc|computer|laptop) to sleep|sleep (?:the |my |this )?(?:pc|computer|laptop)|sleep mode)$") {
        return Some(Intent::of(Do::Sleep));
    }
    if h.is(r"^lock (?:the |my |this )?(?:pc|computer|laptop|screen|machine|windows)$") {
        return Some(Intent::of(Do::Lock));
    }
    if h.is(r"^(?:take |make |grab |do )(?:a )?(?:screenshot|screen ?shot|snip|screen capture|screen grab)$|^(?:snip|capture|screenshot) (?:the |my )?screen$") {
        return Some(Intent::of(Do::Screenshot));
    }
    if h.is(r"^(?:empty|clear|clean|clean out|clean up) (?:the |my )?(?:recycle bin|recycling bin|trash|bin|rubbish|trash can)$") {
        return Some(Intent::of(Do::RecycleBin));
    }
    let m = h.m(r"^(hide|show|unhide|bring back|remove) (?:the |my |all |all the )*(?:desktop icons|icons on (?:the |my )?desktop|icons)$")?;
    Some(Intent::switch(Do::DesktopIcons, Some(matches!(m.get(1), "show" | "unhide" | "bring back"))))
}

macro_rules! clipboard {
    () => {
        r"(?:the |my )?(?:clipboard|copied text|what i copied|copied)"
    };
}

fn clip(h: &Hay) -> Option<Intent> {
    let m = h
        .m(concat!(r"^(?:make |convert |turn |change |put )?", clipboard!(), r"(?: (?:to|into|in))? (uppercase|upper case|caps|all caps|lowercase|lower case|title case|sentence case|plain text)$"))
        .or_else(|| h.m(concat!(r"^(uppercase|upper case|caps|lowercase|lower case|title case|sentence case) ", clipboard!(), "$")));
    if let Some(m) = m {
        let w = m.get(1);
        let op = if w.starts_with("upper") || w.contains("caps") {
            "upper"
        } else if w.starts_with("lower") {
            "lower"
        } else if w.starts_with("title") {
            "title"
        } else if w.starts_with("sentence") {
            "sentence"
        } else {
            "plain"
        };
        return Some(Intent::op(Do::ClipText, op));
    }
    if h.is(concat!(r"^(?:count (?:the )?(?:words|characters|chars|letters)|word count|character count|how many (?:words|characters|chars))(?: (?:in|on) ", clipboard!(), ")?$")) {
        return Some(Intent::op(Do::ClipText, "count"));
    }
    if h.is(concat!(r"^(?:paste as plain text|strip (?:the )?formatting|remove (?:the )?formatting|clean (?:up )?", clipboard!(), "|plain text)$")) {
        return Some(Intent::op(Do::ClipText, "plain"));
    }
    if h.is(concat!(r"^(?:clear|empty|wipe) ", clipboard!(), "$")) {
        return Some(Intent::op(Do::ClipText, "clear"));
    }
    None
}

// ───────────────────────────── music ─────────────────────────────

macro_rules! it {
    () => {
        r"(?: (?:the |my |this )?(?:music|song|track|media|video|podcast|it|playback|audio))?"
    };
}

fn media(h: &Hay) -> Option<Intent> {
    let s = h.text;
    if h.is(r"^(?:what(?:'s| is) (?:this |the )?(?:song|playing|track)|what song is (?:this|playing)|now playing|current song|what am i listening to|which song is this)$") {
        return Some(Intent::of(Do::NowPlaying));
    }
    if h.is(concat!("^(?:play|resume|unpause|continue|start)", it!(), "$")) && s != "start" {
        return Some(Intent::op(Do::Media, "play"));
    }
    if h.is(concat!("^(?:pause|stop|hold)", it!(), "$")) {
        return Some(Intent::op(Do::Media, "pause"));
    }
    if h.is(r"^(?:play ?pause|play/pause|toggle (?:the )?(?:music|playback))$") {
        return Some(Intent::op(Do::Media, "toggle"));
    }
    if h.is(r"^(?:next|skip)(?: (?:the |this )?(?:song|track|one|video|it))?$|^(?:play |go to )?(?:the )?next (?:song|track|one|video)$") {
        return Some(Intent::op(Do::Media, "next"));
    }
    if h.is(r"^(?:previous|prev|last|go back)(?: (?:song|track|one|video))?$|^(?:play |go to )?(?:the )?(?:previous|last) (?:song|track|one|video)$") && s != "last" && s != "go back" {
        return Some(Intent::op(Do::Media, "prev"));
    }
    if let Some(m) = h.m(r"^(?:play|put on|listen to) (.+?) on (youtube|yt|spotify|soundcloud|deezer|apple music)$") {
        return site(if m.get(2) == "yt" { "youtube" } else { m.get(2) }, m.get(1), true);
    }
    let m = h.m(r"^(?:play|put on|listen to) (.{2,})$")?;
    site("youtube", m.get(1), true)
}

// ───────────────────────────── the web ─────────────────────────────

/// A site that can be searched: its key, its name, and the address a search starts with.
const SITES: [(&str, &str, &str); 25] = [
    ("google", "Google", "https://www.google.com/search?q="),
    ("youtube", "YouTube", "https://www.youtube.com/results?search_query="),
    ("wikipedia", "Wikipedia", "https://en.wikipedia.org/w/index.php?search="),
    ("amazon", "Amazon", "https://www.amazon.com/s?k="),
    ("github", "GitHub", "https://github.com/search?q="),
    ("reddit", "Reddit", "https://www.reddit.com/search/?q="),
    ("maps", "Maps", "https://www.google.com/maps/search/?api=1&query="),
    ("images", "Images", "https://www.google.com/search?tbm=isch&q="),
    ("news", "News", "https://news.google.com/search?q="),
    ("spotify", "Spotify", "https://open.spotify.com/search/"),
    ("soundcloud", "SoundCloud", "https://soundcloud.com/search?q="),
    ("deezer", "Deezer", "https://www.deezer.com/search/"),
    ("apple music", "Apple Music", "https://music.apple.com/search?term="),
    ("stack overflow", "Stack Overflow", "https://stackoverflow.com/search?q="),
    ("bing", "Bing", "https://www.bing.com/search?q="),
    ("duckduckgo", "DuckDuckGo", "https://duckduckgo.com/?q="),
    ("x", "X", "https://x.com/search?q="),
    ("twitter", "X", "https://x.com/search?q="),
    ("pinterest", "Pinterest", "https://www.pinterest.com/search/pins/?q="),
    ("imdb", "IMDb", "https://www.imdb.com/find/?q="),
    ("translate", "Translate", "https://translate.google.com/?sl=auto&tl=en&text="),
    // assistants that take the question in the address: the page opens with it asked
    ("chatgpt", "ChatGPT", "https://chatgpt.com/?q="),
    ("claude", "Claude", "https://claude.ai/new?q="),
    ("perplexity", "Perplexity", "https://www.perplexity.ai/search?q="),
    ("copilot", "Copilot", "https://copilot.microsoft.com/?q="),
];

const ASSISTANTS: [&str; 4] = ["chatgpt", "claude", "perplexity", "copilot"];

/// Build a browser action locally. Only launching the selected result opens the URL.
pub fn browser_assistant(key: &str, query: &str) -> Option<Intent> {
    if !ASSISTANTS.contains(&key) || query.trim().chars().take(3).count() < 3 {
        return None;
    }
    site(key, query, false)
}

fn site_key(w: &str) -> &str {
    match w {
        "wiki" => "wikipedia",
        "yt" => "youtube",
        "google maps" | "map" => "maps",
        "image" | "pictures" | "photos" => "images",
        "stackoverflow" => "stack overflow",
        "ddg" => "duckduckgo",
        "gpt" | "chat gpt" | "chat" | "openai" => "chatgpt",
        _ => w,
    }
}

fn web_intent(text: &str, url: String, label: String) -> Intent {
    Intent { text: Some(text.to_string()), url: Some(url), label: Some(label), ..Intent::of(Do::Web) }
}

fn site(name: &str, what: &str, play: bool) -> Option<Intent> {
    let key = site_key(name);
    let &(_, shown, url) = SITES.iter().find(|s| s.0 == key)?;
    let q = what.trim();
    if q.is_empty() {
        return None;
    }
    let label = if ASSISTANTS.contains(&key) {
        format!("Ask {shown}: “{q}”")
    } else if play {
        format!("Play “{q}” on {shown}")
    } else if key == "maps" {
        format!("“{q}” on the map")
    } else {
        format!("Search {shown} for “{q}”")
    };
    Some(web_intent(q, format!("{url}{}", url_encode(q)), label))
}

pub const LANGUAGES: [(&str, &str); 25] = [
    ("english", "en"),
    ("french", "fr"),
    ("arabic", "ar"),
    ("spanish", "es"),
    ("german", "de"),
    ("italian", "it"),
    ("portuguese", "pt"),
    ("dutch", "nl"),
    ("russian", "ru"),
    ("chinese", "zh-CN"),
    ("japanese", "ja"),
    ("korean", "ko"),
    ("turkish", "tr"),
    ("hindi", "hi"),
    ("polish", "pl"),
    ("swedish", "sv"),
    ("greek", "el"),
    ("hebrew", "iw"),
    ("persian", "fa"),
    ("urdu", "ur"),
    ("indonesian", "id"),
    ("ukrainian", "uk"),
    ("romanian", "ro"),
    ("vietnamese", "vi"),
    ("thai", "th"),
];

macro_rules! who {
    () => {
        r"(chatgpt|chat gpt|gpt|openai|claude|perplexity|copilot)"
    };
}

/// "ask chatgpt how to…", "chatgpt: write a poem", "gpt what is…", "explain recursion with claude": the page of
/// that assistant, opened with the question asked. `s`: what was typed, already through `clean`. Instant.
pub fn ask(s: &str) -> Option<Intent> {
    ask_in(&Hay::new(s))
}

fn ask_in(h: &Hay) -> Option<Intent> {
    let m = h.m(concat!("^(?:ask|ask to|hey|use|open) ", who!(), r"[:,]?(?: to| about| for| if| whether| how| what| why)? ?(.+)$")).or_else(|| h.m(concat!("^", who!(), r"[:,]? (.+)$")));
    if let Some(m) = m.filter(|m| !m.get(2).trim().is_empty()) {
        // keep the question word the "ask … how/what/why" form swallowed
        let mut q = m.get(2).to_string();
        if let Some(lead) = h.m(concat!("^(?:ask|ask to|hey|use|open) ", who!(), r"[:,]? (how|what|why) ")) {
            q = format!("{} {q}", lead.get(2));
        }
        return site(m.get(1), &q, false);
    }
    let m = h.m(concat!(r"^(.+?),? (?:on|in|with|using|via) ", who!(), "$"))?;
    site(m.get(2), m.get(1), false)
}

fn web(h: &Hay) -> Option<Intent> {
    if let Some(found) = ask_in(h) {
        return Some(found);
    }
    const NAMES: &str = r"youtube|yt|google|wikipedia|wiki|amazon|github|reddit|maps|google maps|map|images|image|pictures|photos|news|spotify|soundcloud|stack ?overflow|bing|duckduckgo|ddg|twitter|x|pinterest|imdb";
    if let Some(m) = h.m(&format!(r"^(?:search|look up|lookup|find|look for|google)(?: for)? (.+?) (?:on|in|at|with) ({NAMES})$")) {
        return site(m.get(2), m.get(1), false);
    }
    if let Some(m) = h.m(r"^(?:search )?(youtube|yt|wiki|wikipedia|amazon|reddit|maps|images|imdb|pinterest)(?: for| search)? (.+)$") {
        return site(m.get(1), m.get(2), false);
    }
    if let Some(m) = h.m(r"^(?:search|look up|lookup|google|search the web for|search online for|web search)(?: for)? (.+)$") {
        return site("google", m.get(1), false);
    }
    if let Some(m) = h.m(r"^(?:directions|route|navigate|drive|how do i get|how to get|take me) to (.+)$") {
        let to = m.get(1);
        return Some(web_intent(to, format!("https://www.google.com/maps/dir/?api=1&destination={}", url_encode(to)), format!("Directions to “{to}”")));
    }
    if let Some(m) = h.m(r"^(?:where is|where's|show me|map of|find) (.+?) on (?:the )?map$|^where is (.+)$") {
        return site("maps", if m.has(1) { m.get(1) } else { m.get(2) }, false);
    }
    if let Some(m) = h.m(r"^(?:define|definition of|meaning of|what does (.+) mean|synonyms? (?:of|for)) ?(.*)$") {
        let word = if !m.get(1).is_empty() { m.get(1) } else { m.get(2) };
        let synonyms = h.text.starts_with("synonym");
        if word.trim().is_empty() {
            return None;
        }
        let url = format!("https://www.google.com/search?q={}", url_encode(&format!("{}{word}", if synonyms { "synonyms " } else { "define " })));
        return Some(web_intent(word, url, if synonyms { format!("Synonyms of “{word}”") } else { format!("Define “{word}”") }));
    }
    if let Some(m) = h.m(r"^translate (.+?)(?: (?:to|into|in) ([a-z]+))?$") {
        let (text, lang) = (m.get(1), if m.has(2) { m.get(2) } else { "english" });
        let code = LANGUAGES.iter().find(|l| l.0 == lang).map(|l| l.1).unwrap_or("en");
        let url = format!("https://translate.google.com/?sl=auto&tl={code}&text={}&op=translate", url_encode(text));
        return Some(web_intent(text, url, format!("Translate “{text}” to {}", capital(lang))));
    }
    if let Some(m) = h.m(r"^(?:what(?:'s| is) the |how(?:'s| is) the |the )?(?:weather|forecast|temperature)(?: (?:like|today|tomorrow|now))?(?: (?:in|at|for) (.+?))?(?: (?:today|tomorrow|this week))?$") {
        let place = m.get(1);
        let url = format!("https://www.google.com/search?q={}", url_encode(format!("weather {place}").trim()));
        let label = if place.is_empty() { "The weather where you are".to_string() } else { format!("Weather in {}", title_case(place)) };
        return Some(web_intent(place, url, label));
    }
    if let Some(m) = h.m(r"^(?:news|headlines|latest news)(?: (?:about|on|for) (.+))?$") {
        if m.has(1) {
            return site("news", m.get(1), false);
        }
        return Some(Intent { url: Some("https://news.google.com/".into()), label: Some("Today's headlines".into()), ..Intent::of(Do::Web) });
    }
    let m = h.m(r"^(?:pictures|photos|images) of (.+)$")?;
    site("images", m.get(1), false)
}

fn capital(word: &str) -> String {
    let mut c = word.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// "new york" → "New York" (every word's first letter).
fn title_case(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev = ' ';
    for c in s.chars() {
        if c.is_alphabetic() && !prev.is_alphabetic() && prev != '\'' {
            out.extend(c.to_uppercase());
        } else {
            out.push(c);
        }
        prev = c;
    }
    out
}

// ───────────────────────────── apps ─────────────────────────────

fn close(h: &Hay) -> Option<Intent> {
    let m = h.m(r"^(close|quit|exit|kill|end|terminate|force quit|force close|force-quit|shut) (?:the |my |all |all the )*(.+?)(?: app| application| window| windows| program| down)?$")?;
    let name = m.get(2).trim();
    if name.chars().count() < 2 || rx::is_match(name, r"^(?:it|this|that|everything|all|all apps|all windows|pc|computer|laptop|windows|down|focus|search|notch)$") {
        return None;
    }
    let force = matches!(m.get(1), "kill" | "terminate" | "force quit" | "force close" | "force-quit");
    Some(Intent { text: Some(name.to_string()), ..Intent::op(Do::Close, if force { "force" } else { "close" }) })
}

fn open(h: &Hay) -> Option<Intent> {
    let m = h.m(r"^(open|launch|start|run|fire up|bring up|pull up|show me|show|go to|take me to|switch to|open up|get me) (?:the |my |up )?(.+?)(?: app| application| program)?$")?;
    let name = m.get(2).trim();
    if name.chars().count() < 2 {
        return None;
    }
    let switch = matches!(m.get(1), "switch to" | "go to" | "bring up" | "pull up");
    Some(Intent { text: Some(name.to_string()), ..Intent::op(Do::Open, if switch { "switch" } else { "open" }) })
}

// ───────────────────────────── durations and times ─────────────────────────────

fn number_word(w: &str) -> Option<f64> {
    Some(match w {
        "a" | "an" | "one" => 1.0,
        "two" | "a couple of" | "couple of" | "a couple" => 2.0,
        "three" | "a few" | "few" => 3.0,
        "four" => 4.0,
        "five" => 5.0,
        "six" => 6.0,
        "seven" => 7.0,
        "eight" => 8.0,
        "nine" => 9.0,
        "ten" => 10.0,
        "eleven" => 11.0,
        "twelve" => 12.0,
        "fifteen" => 15.0,
        "twenty" => 20.0,
        "thirty" => 30.0,
        "forty" => 40.0,
        "forty five" => 45.0,
        "fifty" => 50.0,
        "sixty" => 60.0,
        "ninety" => 90.0,
        _ => return None,
    })
}

const DUR_PIECE: &str = r"\G\s*(?:and\s+|,\s*)?(\d+(?:\.\d+)?|a couple of|couple of|a couple|a few|few|forty[- ]five|an|a|one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|fifteen|twenty|thirty|forty|fifty|sixty|ninety)\s*(hours?|hrs?|h|minutes?|mins?|m|seconds?|secs?|s|days?|d)(?![a-z])(?:\s*(\d{1,2})(?![\d.]|\s*[a-z]))?";

/// "20 min", "1h30", "an hour and a half", "90 seconds", "2 hours 15 minutes", in seconds; a bare number takes
/// the unit in `bare` ("min"). `None`: not a length of time (or under a second, or over thirty days). Instant.
pub fn duration(text: &str, bare: Option<&str>) -> Option<i64> {
    let mut t = text.trim().to_lowercase();
    t = rx::replace_all(&t, r"\b(?:an|one|a) hour and a half\b", |_| "90 min".into());
    t = rx::replace_all(&t, r"\b(?:half an hour|half hour|a half hour|half an hr)\b", |_| "30 min".into());
    t = rx::replace_all(&t, r"\b(?:a )?quarter (?:of an )?hour\b", |_| "15 min".into());
    t = rx::replace_all(&t, r"\b(\d+) and a half (hours?|minutes?|mins?)\b", |m| format!("{}.5 {}", m.get(1), m.get(2)));
    t = match t.as_str() {
        "minute" | "a minute" | "one minute" | "a moment" | "a min" => "1 min".into(),
        "a sec" | "a second" | "a few seconds" => "10 s".into(),
        _ => t,
    };
    if let Some(unit) = bare {
        if rx::is_match(&t, r"^\d+(?:\.\d+)?$") {
            t = format!("{t} {unit}");
        }
        // 1:30 → 1 h 30 (minutes for a timer: 25:00 → 25 min)
        if let Some(hm) = rx::captures(&t, r"^(\d{1,2}):(\d{2})$") {
            return (unit == "min").then(|| hm.get(1).parse::<i64>().unwrap_or(0) * 60 + hm.get(2).parse::<i64>().unwrap_or(0));
        }
    }
    let (mut secs, mut pos, mut any) = (0f64, 0usize, false);
    while pos < t.len() {
        let Some(m) = rx::captures_at(&t, DUR_PIECE, pos) else { break };
        if m.end() == m.start() {
            break;
        }
        let w = m.get(1).replace('-', " ");
        let n = w.parse::<f64>().ok().or_else(|| number_word(&w))?;
        let unit = match m.get(2).as_bytes()[0] {
            b'h' => 3600.0,
            b'm' => 60.0,
            b'd' => 86400.0,
            _ => 1.0,
        };
        secs += n * unit;
        if m.has(3) {
            secs += m.get(3).parse::<f64>().unwrap_or(0.0) * unit / 60.0;
        }
        pos = m.end();
        any = true;
    }
    if !any || !t[pos..].trim().is_empty() || !(1.0..=30.0 * 86400.0).contains(&secs) {
        return None;
    }
    Some(secs.round_ties_even() as i64)
}

const WEEKDAYS: [&str; 7] = ["sunday", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday"];

/// "in 20 min", "at 5pm", "at 17:30", "tomorrow", "tomorrow at 9", "tonight", "on friday at 10", "at noon",
/// "this evening". Always the next time it comes round; `None` for anything else (or for a time already gone
/// today, when a day was named). `now` and the answer are on this PC's clock. Instant.
pub fn when(text: &str, now: &LocalTime) -> Option<LocalTime> {
    when_at(text, Wall::from_local(now)).map(Wall::to_local)
}

fn when_at(text: &str, now: Wall) -> Option<Wall> {
    let t = text.trim().to_lowercase().replace("o'clock", "").replace("oclock", "");
    let t = t.trim();
    if let Some(m) = rx::captures(t, r"^(?:in|after|within) (.+)$") {
        return duration(m.get(1), None).map(|d| now.add_secs(d));
    }
    if let Some(m) = rx::captures(t, r"^(.+) (?:from now|later)$") {
        return duration(m.get(1), None).map(|d| now.add_secs(d));
    }

    // the day, wherever it is in the phrase
    let dm = rx::captures(t, r"\b(today|tonight|tomorrow|tmrw|tomorow|this (?:morning|afternoon|evening)|(?:on |next |this )?(?:mon|tues|wednes|thurs|fri|satur|sun)day)(?: (morning|afternoon|evening|night))?\b");
    let (mut day_word, mut part) = dm.as_ref().map(|m| (m.get(1), m.get(2))).unwrap_or(("", ""));
    let rest = match &dm {
        Some(m) => format!("{} {}", &t[..m.start()], &t[m.end()..]),
        None => t.to_string(),
    };
    let rest = rx::replace_all(rest.trim(), r"\s+", |_| " ".into());
    let rest = rest.trim().trim_end_matches(',');
    // "this morning" is today's morning. ("this friday" stays a weekday: Pixo 2 read it as today, "friday" as the
    // part of the day, and set the reminder for 9 this morning.)
    if let Some(p) = day_word.strip_prefix("this ").filter(|p| !p.ends_with("day")) {
        part = p;
        day_word = "today";
    }
    if day_word == "tonight" {
        part = "night";
    }

    let (mut hour, mut minute, mut ampm): (Option<i64>, i64, String) = (None, 0, String::new());
    if !rest.is_empty() {
        let tm = rx::captures(rest, r"^(?:(at|by|around) )?(?:(noon|midday|midnight)|(\d{1,2})(?:[:.h](\d{2}))?\s*(am|pm|a\.m\.|p\.m\.)?)(?: (?:in the )?(morning|afternoon|evening|night))?$")?;
        let had_at = tm.has(1);
        if tm.has(2) {
            hour = Some(if tm.get(2) == "midnight" { 0 } else { 12 });
            ampm = "fixed".into();
        } else {
            let hr: i64 = tm.get(3).parse().ok()?;
            if tm.has(4) {
                minute = tm.get(4).parse().ok()?;
            }
            ampm = tm.get(5).replace('.', "");
            if hr > 23 || minute > 59 || !ampm.is_empty() && (hr > 12 || hr == 0) {
                return None;
            }
            hour = Some(hr);
        }
        if tm.has(6) {
            part = tm.get(6);
        }
        // a bare "5" says nothing about time: it needs "at", am/pm, a colon or a day
        if !had_at && ampm.is_empty() && !tm.has(4) && day_word.is_empty() && part.is_empty() {
            return None;
        }
    } else if day_word.is_empty() {
        return None;
    }

    let today = now.date();
    let mut day = today;
    let named_day = !day_word.is_empty();
    let weekday_named = day_word.ends_with("day") && day_word != "today";
    if matches!(day_word, "tomorrow" | "tmrw" | "tomorow") {
        day = day.add_days(1);
    } else if weekday_named {
        let name = rx::remove_all(day_word, r"^(?:on|next|this) ");
        let target = WEEKDAYS.iter().position(|&w| w == name)? as i64;
        let mut ahead = (target - now.weekday() + 7) % 7;
        if ahead == 0 && day_word.starts_with("next ") {
            ahead = 7;
        }
        day = day.add_days(ahead);
    }

    let h = match hour {
        None => match part {
            "afternoon" => 14,
            "evening" => 19,
            "night" => 21,
            _ => 9,
        },
        Some(mut h) => {
            if ampm == "pm" && h < 12 {
                h += 12;
            } else if ampm == "am" && h == 12 {
                h = 0;
            } else if ampm.is_empty() {
                if matches!(part, "afternoon" | "evening" | "night") && h < 12 {
                    h += 12;
                } else if part.is_empty() && (1..=11).contains(&h) {
                    if named_day {
                        // "tomorrow at 5": the afternoon
                        if h <= 6 {
                            h += 12;
                        }
                    } else if today.add_secs(h * 3600 + minute * 60) <= now && today.add_secs((h + 12) * 3600 + minute * 60) > now {
                        // "at 5" means the next 5 o'clock that comes round. (Both gone today: tomorrow morning's.
                        // Pixo 2 took the afternoon's even then, so "at 2", asked at 3 pm, waited 23 hours.)
                        h += 12;
                    }
                }
            }
            h
        }
    };
    let mut result = day.add_secs(h * 3600 + minute * 60);
    if result <= now {
        if !named_day {
            result = result.add_days(1);
        } else if weekday_named {
            result = result.add_days(7);
        } else {
            return None;
        }
    }
    Some(result)
}

// ───────────────────────────── facts ─────────────────────────────

/// Something the notch can just tell you (Enter copies it). Battery and music are the notch's own to answer.
/// Instant for clocks, dates and chance; "my ip", "storage" and "ram" ask Windows (a millisecond or two).
pub fn fact(query: &str, now: &LocalTime) -> Option<Answer> {
    let raw = query.trim();
    let s = clean(query);
    if s.chars().count() < 2 {
        return None;
    }
    let now = Wall::from_local(now);
    let h = &Hay::new(&s);
    clock(h, now).or_else(|| calendar(h, now)).or_else(|| machine(h)).or_else(|| chance(h, raw))
}

// the time anywhere

/// What people call a place, Windows' name for its time zone, and how the answer names it.
const CITIES: &[(&str, &str, &str)] = &[
    ("tokyo", "Tokyo Standard Time", "Tokyo"),
    ("japan", "Tokyo Standard Time", "Japan"),
    ("osaka", "Tokyo Standard Time", "Osaka"),
    ("seoul", "Korea Standard Time", "Seoul"),
    ("korea", "Korea Standard Time", "Seoul"),
    ("beijing", "China Standard Time", "Beijing"),
    ("shanghai", "China Standard Time", "Shanghai"),
    ("china", "China Standard Time", "China"),
    ("hong kong", "China Standard Time", "Hong Kong"),
    ("taipei", "Taipei Standard Time", "Taipei"),
    ("singapore", "Singapore Standard Time", "Singapore"),
    ("bangkok", "SE Asia Standard Time", "Bangkok"),
    ("jakarta", "SE Asia Standard Time", "Jakarta"),
    ("manila", "Singapore Standard Time", "Manila"),
    ("kuala lumpur", "Singapore Standard Time", "Kuala Lumpur"),
    ("mumbai", "India Standard Time", "Mumbai"),
    ("delhi", "India Standard Time", "Delhi"),
    ("new delhi", "India Standard Time", "New Delhi"),
    ("india", "India Standard Time", "India"),
    ("bangalore", "India Standard Time", "Bangalore"),
    ("karachi", "Pakistan Standard Time", "Karachi"),
    ("pakistan", "Pakistan Standard Time", "Pakistan"),
    ("dhaka", "Bangladesh Standard Time", "Dhaka"),
    ("dubai", "Arabian Standard Time", "Dubai"),
    ("abu dhabi", "Arabian Standard Time", "Abu Dhabi"),
    ("uae", "Arabian Standard Time", "UAE"),
    ("doha", "Arab Standard Time", "Doha"),
    ("qatar", "Arab Standard Time", "Qatar"),
    ("riyadh", "Arab Standard Time", "Riyadh"),
    ("mecca", "Arab Standard Time", "Mecca"),
    ("makkah", "Arab Standard Time", "Makkah"),
    ("saudi arabia", "Arab Standard Time", "Saudi Arabia"),
    ("tehran", "Iran Standard Time", "Tehran"),
    ("istanbul", "Turkey Standard Time", "Istanbul"),
    ("turkey", "Turkey Standard Time", "Turkey"),
    ("jerusalem", "Israel Standard Time", "Jerusalem"),
    ("beirut", "Middle East Standard Time", "Beirut"),
    ("amman", "Jordan Standard Time", "Amman"),
    ("baghdad", "Arabic Standard Time", "Baghdad"),
    ("kuwait", "Arab Standard Time", "Kuwait"),
    ("cairo", "Egypt Standard Time", "Cairo"),
    ("egypt", "Egypt Standard Time", "Egypt"),
    ("casablanca", "Morocco Standard Time", "Casablanca"),
    ("rabat", "Morocco Standard Time", "Rabat"),
    ("marrakech", "Morocco Standard Time", "Marrakech"),
    ("morocco", "Morocco Standard Time", "Morocco"),
    ("tangier", "Morocco Standard Time", "Tangier"),
    ("fes", "Morocco Standard Time", "Fes"),
    ("agadir", "Morocco Standard Time", "Agadir"),
    ("algiers", "W. Central Africa Standard Time", "Algiers"),
    ("algeria", "W. Central Africa Standard Time", "Algeria"),
    ("tunis", "W. Central Africa Standard Time", "Tunis"),
    ("tunisia", "W. Central Africa Standard Time", "Tunisia"),
    ("lagos", "W. Central Africa Standard Time", "Lagos"),
    ("nairobi", "E. Africa Standard Time", "Nairobi"),
    ("johannesburg", "South Africa Standard Time", "Johannesburg"),
    ("cape town", "South Africa Standard Time", "Cape Town"),
    ("dakar", "Greenwich Standard Time", "Dakar"),
    ("accra", "Greenwich Standard Time", "Accra"),
    ("london", "GMT Standard Time", "London"),
    ("uk", "GMT Standard Time", "the UK"),
    ("dublin", "GMT Standard Time", "Dublin"),
    ("lisbon", "GMT Standard Time", "Lisbon"),
    ("paris", "Romance Standard Time", "Paris"),
    ("france", "Romance Standard Time", "France"),
    ("madrid", "Romance Standard Time", "Madrid"),
    ("barcelona", "Romance Standard Time", "Barcelona"),
    ("spain", "Romance Standard Time", "Spain"),
    ("berlin", "W. Europe Standard Time", "Berlin"),
    ("germany", "W. Europe Standard Time", "Germany"),
    ("munich", "W. Europe Standard Time", "Munich"),
    ("amsterdam", "W. Europe Standard Time", "Amsterdam"),
    ("brussels", "Romance Standard Time", "Brussels"),
    ("rome", "W. Europe Standard Time", "Rome"),
    ("milan", "W. Europe Standard Time", "Milan"),
    ("italy", "W. Europe Standard Time", "Italy"),
    ("zurich", "W. Europe Standard Time", "Zurich"),
    ("geneva", "W. Europe Standard Time", "Geneva"),
    ("vienna", "W. Europe Standard Time", "Vienna"),
    ("stockholm", "W. Europe Standard Time", "Stockholm"),
    ("oslo", "W. Europe Standard Time", "Oslo"),
    ("copenhagen", "Romance Standard Time", "Copenhagen"),
    ("helsinki", "FLE Standard Time", "Helsinki"),
    ("warsaw", "Central European Standard Time", "Warsaw"),
    ("prague", "Central Europe Standard Time", "Prague"),
    ("athens", "GTB Standard Time", "Athens"),
    ("kyiv", "FLE Standard Time", "Kyiv"),
    ("moscow", "Russian Standard Time", "Moscow"),
    ("russia", "Russian Standard Time", "Moscow"),
    ("new york", "Eastern Standard Time", "New York"),
    ("nyc", "Eastern Standard Time", "New York"),
    ("boston", "Eastern Standard Time", "Boston"),
    ("miami", "Eastern Standard Time", "Miami"),
    ("washington", "Eastern Standard Time", "Washington"),
    ("toronto", "Eastern Standard Time", "Toronto"),
    ("montreal", "Eastern Standard Time", "Montreal"),
    ("chicago", "Central Standard Time", "Chicago"),
    ("houston", "Central Standard Time", "Houston"),
    ("dallas", "Central Standard Time", "Dallas"),
    ("denver", "Mountain Standard Time", "Denver"),
    ("phoenix", "US Mountain Standard Time", "Phoenix"),
    ("los angeles", "Pacific Standard Time", "Los Angeles"),
    ("la", "Pacific Standard Time", "Los Angeles"),
    ("san francisco", "Pacific Standard Time", "San Francisco"),
    ("seattle", "Pacific Standard Time", "Seattle"),
    ("vancouver", "Pacific Standard Time", "Vancouver"),
    ("las vegas", "Pacific Standard Time", "Las Vegas"),
    ("california", "Pacific Standard Time", "California"),
    ("mexico city", "Central Standard Time (Mexico)", "Mexico City"),
    ("mexico", "Central Standard Time (Mexico)", "Mexico City"),
    ("sao paulo", "E. South America Standard Time", "São Paulo"),
    ("rio", "E. South America Standard Time", "Rio"),
    ("brazil", "E. South America Standard Time", "Brazil"),
    ("buenos aires", "Argentina Standard Time", "Buenos Aires"),
    ("bogota", "SA Pacific Standard Time", "Bogotá"),
    ("lima", "SA Pacific Standard Time", "Lima"),
    ("santiago", "Pacific SA Standard Time", "Santiago"),
    ("honolulu", "Hawaiian Standard Time", "Honolulu"),
    ("hawaii", "Hawaiian Standard Time", "Hawaii"),
    ("anchorage", "Alaskan Standard Time", "Anchorage"),
    ("sydney", "AUS Eastern Standard Time", "Sydney"),
    ("melbourne", "AUS Eastern Standard Time", "Melbourne"),
    ("brisbane", "E. Australia Standard Time", "Brisbane"),
    ("perth", "W. Australia Standard Time", "Perth"),
    ("auckland", "New Zealand Standard Time", "Auckland"),
    ("new zealand", "New Zealand Standard Time", "New Zealand"),
    ("utc", "UTC", "UTC"),
    ("gmt", "UTC", "GMT"),
];

fn clock(h: &Hay, now: Wall) -> Option<Answer> {
    let m = h
        .m(r"^(?:what(?:'s| is) the )?(?:current |local )?time(?: is it)?(?: now| right now)?(?: (?:in|at) (.+?))?(?: now| right now)?$")
        .or_else(|| h.m(r"^what time is it(?: now| right now)?(?: (?:in|at) (.+?))?(?: now| right now)?$"))
        .or_else(|| h.m(r"^(.+?) time$"))?;
    // (Pixo 2 meant "local time", "my time" and "current time" to answer too, but a check written for "screen time"
    // turned exactly those three away; "screen time" never reaches here, it isn't a place.)
    if !m.has(1) || matches!(m.get(1), "local" | "my" | "current") {
        return Some(Answer::new(now.short_time(), format!("{} · Enter copies", now.text("dddd d MMMM")), now.short_time()));
    }
    let place = m.get(1).trim();
    let &(_, zone, name) = CITIES.iter().find(|c| c.0 == place)?;
    let (there, offset) = date::zone_now(zone)?;
    let utc = pixo_core::time::now_unix();
    let here_offset = (Wall::from_unix(utc).0 - utc) / 60;
    let diff = (offset - here_offset) as f64 / 60.0;
    let rel = if diff.abs() < 0.01 { "same time as you".to_string() } else { format!("{} {} you", hours(diff.abs()), if diff > 0.0 { "ahead of" } else { "behind" }) };
    let day_note = match there.date().cmp(&now.date()) {
        std::cmp::Ordering::Equal => "",
        std::cmp::Ordering::Greater => " · tomorrow",
        std::cmp::Ordering::Less => " · yesterday",
    };
    Some(Answer::new(there.short_time(), format!("{name} · {}{day_note} · {rel}", there.text("ddd d MMM")), there.short_time()))
}

fn hours(h: f64) -> String {
    if h % 1.0 == 0.0 {
        format!("{h:.0} h")
    } else {
        format!("{:.0} h {:.0} min", h.floor(), (h % 1.0 * 60.0).round_ties_even())
    }
}

// days, dates, holidays

fn calendar(h: &Hay, now: Wall) -> Option<Answer> {
    let s = h.text;
    let today = now.date();
    if h.is(r"^(?:today|date|today's date|todays date|the date|what(?:'s| is) (?:the )?date(?: today)?|what day is (?:it|today)|what(?:'s| is) today|what day it is)$") {
        let (week, _) = today.iso_week();
        let days_in_year = if date::is_leap(today.year()) { 366 } else { 365 };
        return Some(Answer::new(today.text("dddd d MMMM yyyy"), format!("Week {week} · day {} of {days_in_year}", today.day_of_year()), today.long_date()));
    }
    if h.is(r"^(?:week|week number|what week is it|which week is it|week no|current week|what(?:'s| is) the week(?: number)?)$") {
        let (week, _) = today.iso_week();
        // (the Monday of the week today is in. Pixo 2 looked the week number up in today's year, which showed the
        // first week of the wrong year on the last days of December.)
        let monday = today.add_days(-((today.weekday() + 6) % 7));
        return Some(Answer::new(format!("Week {week}"), format!("{} – {}", monday.text("d MMM"), monday.add_days(6).text("d MMM")), week.to_string()));
    }

    let m = h
        .m(r"^(?:how many )?(?:days|sleeps|weeks) (?:until|till|til|to|before|left (?:until|till|to|before|for)?|left) ?(.+)$")
        .or_else(|| h.m(r"^how (?:long|many days) (?:until|till|til|to|is it until|is it till|left until) (.+)$"))
        .or_else(|| h.m(r"^countdown to (.+)$"));
    if let Some(until) = m.and_then(|m| day(m.get(1), today, true)) {
        let days = until.date.days() - today.days();
        let title = match days {
            0 => "Today".to_string(),
            1 => "Tomorrow".to_string(),
            _ if s.contains("weeks") => format!("{} weeks{}", days / 7, if days % 7 > 0 { format!(" {} days", days % 7) } else { String::new() }),
            _ => format!("{} days", date::local_grouped(days)),
        };
        return Some(Answer::new(title, format!("until {} · {}{}", until.name, until.date.text("ddd d MMM yyyy"), until.note), days.to_string()));
    }
    if let Some(m) = h.m(r"^(?:how many )?days (?:since|from|after) (.+)$|^how long (?:ago|since) (?:was )?(.+)$") {
        if let Some(since) = day(if m.has(1) { m.get(1) } else { m.get(2) }, today, false).filter(|d| d.date <= today) {
            let days = today.days() - since.date.days();
            return Some(Answer::new(format!("{} days", date::local_grouped(days)), format!("since {} · {}", since.name, since.date.text("ddd d MMM yyyy")), days.to_string()));
        }
    }
    if let Some(m) = h.m(r"^when (?:is|will be|does) (.+?)(?: start| begin)?$") {
        if let Some(when) = day(m.get(1), today, true).filter(|d| d.holiday) {
            let days = when.date.days() - today.days();
            let rel = match days {
                0 => "today".to_string(),
                1 => "tomorrow".to_string(),
                _ => format!("in {days} days"),
            };
            return Some(Answer::new(when.date.text("dddd d MMMM yyyy"), format!("{} · {rel}{}", when.name, when.note), when.date.long_date()));
        }
    }
    if let Some(m) = h.m(r"^what day (?:is|was|will be|falls on|is it on|of the week is) (.+)$|^(?:which|what) weekday is (.+)$") {
        if let Some(wd) = day(if m.has(1) { m.get(1) } else { m.get(2) }, today, true) {
            return Some(Answer::new(wd.date.text("dddd"), format!("{}{}", wd.date.text("d MMMM yyyy"), wd.note), wd.date.text("dddd")));
        }
    }
    let m = h.m(r"^(?:what(?:'s| is| will be) the )?date (?:in|after) (.+)$|^(.+) from (?:now|today)$|^in (\d+ (?:days?|weeks?|months?|years?))$")?;
    let span = if m.has(1) {
        m.get(1)
    } else if m.has(2) {
        m.get(2)
    } else {
        m.get(3)
    };
    let sm = rx::captures(span, r"^(\d+|a|an|one|two|three|four|five|six|seven|eight|nine|ten|twelve)\s+(days?|weeks?|months?|years?)$")?;
    let n = match sm.get(1).parse::<i64>() {
        Ok(n) => n,
        Err(_) => number_word(sm.get(1))? as i64,
    };
    if n > 100_000 {
        return None; // (further than any calendar goes)
    }
    let date = match sm.get(2).as_bytes()[0] {
        b'd' => today.add_days(n),
        b'w' => today.add_days(7 * n),
        b'm' => today.add_months(n),
        _ => today.add_months(12 * n),
    };
    if date.year() > 9999 {
        return None;
    }
    Some(Answer::new(date.text("dddd d MMMM yyyy"), format!("{n} {} from today", sm.get(2)), date.long_date()))
}

struct Dated {
    date: Wall,
    name: String,
    note: &'static str,
    holiday: bool,
}

const MONTHS: [&str; 12] = ["january", "february", "march", "april", "may", "june", "july", "august", "september", "october", "november", "december"];

/// A month's number from its name, full or short, in English or the PC's own language.
fn month_number(word: &str, local: &[(String, String)]) -> Option<i64> {
    let word = word.trim_end_matches('.');
    if let Some(i) = MONTHS.iter().position(|m| *m == word || m[..3] == *word) {
        return Some(i as i64 + 1);
    }
    local.iter().position(|(full, short)| full == word || short == word).map(|i| i as i64 + 1)
}

/// A day named in words: a holiday, a weekday, "25 dec", "december 25 2027", "2026-12-25", "25/12".
fn day(text: &str, today: Wall, future: bool) -> Option<Dated> {
    let t = text.trim().trim_matches(['?', '.']).replace('’', "'");
    let t = rx::remove_all(&t, r"^(?:the |next |this |upcoming )");
    let t = t.as_str();
    let (year, month, _) = today.civil();
    // the next time a day of the year comes round (or the last time it did)
    let yearly = |m: i64, d: i64| {
        let this = Wall::ymd(year, m, d);
        if future {
            if this < today {
                Wall::ymd(year + 1, m, d)
            } else {
                this
            }
        } else if this > today {
            Wall::ymd(year - 1, m, d)
        } else {
            this
        }
    };
    let holiday = |m: i64, d: i64, name: &str| Some(Dated { date: yearly(m, d), name: name.into(), note: "", holiday: true });
    let hijri = |m: i32, d: i32, name: &str| {
        let y = date::hijri_year(today)?;
        let mut best = today;
        for k in -1..=1 {
            let Some(found) = date::hijri_to_wall(y + k, m, d) else { continue };
            if if future { found >= today } else { found <= today } {
                best = found;
                if future {
                    break;
                }
            }
        }
        Some(Dated { date: best, name: name.into(), note: " · approx., the moon decides", holiday: true })
    };
    let plain = |date: Wall, name: &str| Some(Dated { date, name: name.into(), note: "", holiday: false });
    match t {
        "christmas" | "xmas" | "christmas day" => return holiday(12, 25, "Christmas"),
        "christmas eve" => return holiday(12, 24, "Christmas Eve"),
        "new year" | "new years" | "new year's" | "new year's day" | "new years day" | "nye day" => return holiday(1, 1, "New Year"),
        "new year's eve" | "new years eve" | "nye" => return holiday(12, 31, "New Year's Eve"),
        "halloween" => return holiday(10, 31, "Halloween"),
        "valentine's day" | "valentines day" | "valentine's" | "valentines" | "valentine" => return holiday(2, 14, "Valentine's Day"),
        "ramadan" | "ramadhan" | "ramzan" => return hijri(9, 1, "Ramadan"),
        "eid" | "eid al fitr" | "eid al-fitr" | "eid alfitr" | "eid ul fitr" | "eid-ul-fitr" | "eid fitr" => return hijri(10, 1, "Eid al-Fitr"),
        "eid al adha" | "eid al-adha" | "eid ul adha" | "eid-ul-adha" | "eid adha" | "eid kabir" | "eid el kebir" => return hijri(12, 10, "Eid al-Adha"),
        "islamic new year" | "hijri new year" | "muharram" => return hijri(1, 1, "the Islamic New Year"),
        "tomorrow" => return plain(today.add_days(1), "tomorrow"),
        "today" => return plain(today, "today"),
        "yesterday" => return plain(today.add_days(-1), "yesterday"),
        "weekend" | "the weekend" => return plain(today.add_days((6 - today.weekday() + 7) % 7), "the weekend"),
        "end of the year" | "end of year" | "year end" => return plain(Wall::ymd(year, 12, 31), "the end of the year"),
        "end of the month" | "end of month" | "month end" => return plain(Wall::ymd(year, month, date::days_in_month(year, month)), "the end of the month"),
        _ => {}
    }
    if let Some(wd) = WEEKDAYS.iter().position(|&w| w == t) {
        let mut ahead = (wd as i64 - today.weekday() + 7) % 7;
        if ahead == 0 {
            ahead = 7;
        }
        return plain(if future { today.add_days(ahead) } else { today.add_days(ahead - 7) }, &title_case(t));
    }
    let d0 = rx::replace_all(t, r"(\d+)(?:st|nd|rd|th)\b", |m| m.get(1).to_string()).replace(" of ", " ").replace(',', "");
    let d0 = rx::replace_all(&d0, r"\s+", |_| " ".into());
    let d0 = d0.trim();
    let num = |s: &str| s.parse::<i64>().ok();
    let real = |y: i64, m: i64, d: i64| ((1..=9999).contains(&y) && (1..=12).contains(&m) && d >= 1 && d <= date::days_in_month(y, m)).then(|| Wall::ymd(y, m, d));
    // month names in English or the PC's own language
    let local = if d0.chars().any(char::is_alphabetic) { date::local_months() } else { Vec::new() };

    let full = if let Some(m) = rx::captures(d0, r"^(\d{4})-(\d{1,2})-(\d{1,2})$") {
        real(num(m.get(1))?, num(m.get(2))?, num(m.get(3))?)
    } else if let Some(m) = rx::captures(d0, r"^(\d{1,2})/(\d{1,2})/(\d{4})$|^(\d{1,2})-(\d{1,2})-(\d{4})$|^(\d{1,2})\.(\d{1,2})\.(\d{4})$") {
        let k = if m.has(1) {
            1
        } else if m.has(4) {
            4
        } else {
            7
        };
        real(num(m.get(k + 2))?, num(m.get(k + 1))?, num(m.get(k))?)
    } else if let Some(m) = rx::captures(d0, r"^(\d{1,2}) ([^\d\s]+) (\d{4})$") {
        month_number(m.get(2), &local).and_then(|mo| real(num(m.get(3))?, mo, num(m.get(1))?))
    } else if let Some(m) = rx::captures(d0, r"^([^\d\s]+) (\d{1,2}) (\d{4})$") {
        month_number(m.get(1), &local).and_then(|mo| real(num(m.get(3))?, mo, num(m.get(2))?))
    } else {
        None
    };
    if let Some(full) = full {
        return plain(full, &full.text("d MMM yyyy"));
    }
    let part = if let Some(m) = rx::captures(d0, r"^(\d{1,2}) ([^\d\s]+)$") {
        month_number(m.get(2), &local).zip(num(m.get(1)))
    } else if let Some(m) = rx::captures(d0, r"^([^\d\s]+) (\d{1,2})$") {
        month_number(m.get(1), &local).zip(num(m.get(2)))
    } else if let Some(m) = rx::captures(d0, r"^(\d{1,2})/(\d{1,2})$") {
        num(m.get(2)).zip(num(m.get(1)))
    } else {
        None
    };
    let (m, d) = part?;
    real(year, m, d)?; // (29 February only in a year that has one, as before)
    let date = yearly(m, d);
    plain(date, &date.text("d MMM"))
}

// this PC

/// "12.5 GB": binary sizes with the user's own decimal sign.
fn bytes(b: f64) -> String {
    const GB: f64 = (1u64 << 30) as f64;
    if b >= GB * 1024.0 {
        date::local_decimal(format!("{} TB", num::fixed(b / (GB * 1024.0), 1, false)))
    } else if b >= GB {
        date::local_decimal(format!("{} GB", num::fixed(b / GB, 1, false)))
    } else {
        format!("{} MB", num::fixed(b / (1u64 << 20) as f64, 0, false))
    }
}

fn machine(h: &Hay) -> Option<Answer> {
    if h.is(r"^(?:my |local |what(?:'s| is) my |show (?:me )?my )?(?:local )?ip(?: address)?$|^ip address$") {
        return Some(match crate::shell::local_ip() {
            Some((ip, adapter)) => Answer::new(ip.clone(), format!("On your network · {adapter} · Enter copies"), ip),
            None => Answer::new("Not connected", "No network with an address right now", ""),
        });
    }
    if h.is(r"^(?:uptime|up time|how long (?:has|have) (?:my |the |this )?(?:pc|computer|laptop) been (?:on|running|up)|time since (?:last )?(?:boot|restart))$") {
        let up = (pixo_core::time::tick_ms() / 1000) as i64;
        let (d, hr, min) = (up / 86400, up % 86400 / 3600, up % 3600 / 60);
        let title = if d >= 1 {
            format!("{d} d {hr} h")
        } else if hr >= 1 {
            format!("{hr} h {min} min")
        } else {
            format!("{min} min")
        };
        let since = Wall::from_unix(pixo_core::time::now_unix() - up);
        return Some(Answer::new(title.clone(), format!("On since {}, {} · a restart now and then keeps Windows quick", since.text("ddd d MMM"), since.short_time()), title));
    }
    if h.is(r"^(?:disk|disks|storage|disk space|free space|space left|drive space|how much (?:disk |free )?space(?: (?:is )?left| do i have)?|storage left|free storage)(?: left)?$") {
        let drives = crate::shell::fixed_drives();
        let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into());
        let main = drives.iter().find(|d| d.0.eq_ignore_ascii_case(&system)).or(drives.first())?;
        let others: Vec<String> = drives.iter().filter(|d| d.0 != main.0).map(|d| format!("{} {} free", d.0, bytes(d.1 as f64))).collect();
        let pct = 100.0 * main.1 as f64 / (main.2.max(1)) as f64;
        let rest = if others.is_empty() { String::new() } else { format!(" · {}", others.join(" · ")) };
        return Some(Answer::new(
            format!("{} free", bytes(main.1 as f64)),
            format!("on {} of {} ({}%){rest}", main.0, bytes(main.2 as f64), num::fixed(pct, 0, false)),
            bytes(main.1 as f64),
        ));
    }
    if h.is(r"^(?:ram|memory|ram usage|memory usage|how much (?:ram|memory)(?: (?:is )?(?:used|free|left))?|free (?:ram|memory))$") {
        let (load, total, avail) = crate::shell::memory()?;
        return Some(Answer::new(format!("{} of {} in use", bytes((total - avail) as f64), bytes(total as f64)), format!("{load}% · {} free", bytes(avail as f64)), format!("{load}%")));
    }
    if h.is(r"^(?:(?:my )?(?:pc|computer|laptop) name|computer name|device name|hostname|host name|what(?:'s| is) my (?:pc|computer|device) (?:called|name))$") {
        let name = std::env::var("COMPUTERNAME").unwrap_or_default();
        let user = std::env::var("USERNAME").unwrap_or_default();
        return Some(Answer::new(name.clone(), format!("Windows {} · signed in as {user}", crate::shell::windows_build()), name));
    }
    None
}

// chance and things to copy

fn chance(h: &Hay, raw: &str) -> Option<Answer> {
    use crate::shell::random_below;
    let s = h.text;
    if h.is(r"^(?:flip|toss)(?: a| the)? coin$|^coin(?: flip| toss)?$|^heads or tails$") {
        let side = if random_below(2) == 0 { "Heads" } else { "Tails" };
        return Some(Answer::new(side, "Flipped just now · type it again for another go", side));
    }
    if let Some(m) = h.m(r"^(?:roll|throw)(?: a| the| some)? (?:die|dice|d6)$|^dice$|^roll (\d{1,2})?d(\d{1,3})$|^roll (\d) dice$") {
        let count: u32 = if m.has(1) {
            m.get(1).parse().ok()?
        } else if m.has(3) {
            m.get(3).parse().ok()?
        } else {
            1
        };
        let sides: u32 = if m.has(2) { m.get(2).parse().ok()? } else { 6 };
        if !(1..=20).contains(&count) || sides < 2 {
            return None;
        }
        let rolls: Vec<u32> = (0..count).map(|_| 1 + random_below(sides)).collect();
        let sum: u32 = rolls.iter().sum();
        let faces = if sides == 6 && count <= 6 { rolls.iter().filter_map(|r| "⚀⚁⚂⚃⚄⚅".chars().nth(*r as usize - 1)).collect::<String>() + "  " } else { String::new() };
        let detail = if count > 1 { rolls.iter().map(u32::to_string).collect::<Vec<_>>().join(" + ") } else { format!("A d{sides}") };
        return Some(Answer::new(format!("{faces}{sum}"), detail, sum.to_string()));
    }
    if let Some(m) = h.m(r"^(?:random|random number|pick a number|rand|rng|random int)(?: (?:between|from))?(?: (-?\d+)\s*(?:and|to|-)\s*(-?\d+))?$") {
        let mut lo: i64 = if m.has(1) { m.get(1).parse().ok()? } else { 1 };
        let mut hi: i64 = if m.has(2) { m.get(2).parse().ok()? } else { 100 };
        if lo > hi {
            (lo, hi) = (hi, lo);
        }
        let span = hi.checked_sub(lo).filter(|d| *d <= i32::MAX as i64 - 1)?;
        let n = lo + random_below(span as u32 + 1) as i64;
        return Some(Answer::new(date::local_grouped(n), format!("Between {lo} and {hi}"), n.to_string()));
    }
    let asked = h.m(r"^(?:pick|choose|decide|select|which)(?: one)?(?: between| from| for me)?:? (.+)$");
    let options = match &asked {
        Some(m) => Some(m.get(1)),
        None => (raw.trim_end().ends_with('?') && s.contains(" or ") && s.split(' ').count() <= 12).then_some(s),
    };
    if let Some(options) = options.filter(|o| o.contains(" or ") || o.contains(',')) {
        let mut choices: Vec<&str> = Vec::new();
        for c in rx::split(options, r"\s*,\s*(?:or\s+)?|\s+or\s+").into_iter().map(str::trim).filter(|c| !c.is_empty()) {
            if !choices.contains(&c) {
                choices.push(c);
            }
        }
        if (2..=10).contains(&choices.len()) {
            let pick = tidy(choices[random_below(choices.len() as u32) as usize]);
            return Some(Answer::new(format!("→ {pick}"), format!("Picked from {} at random", choices.len()), pick));
        }
    }
    if let Some(m) = h.m(r"^(?:generate |make |create |new |give me |random )?(?:a )?(?:strong |random |secure |new )?(?:password|passphrase)(?: of)?(?: (\d{1,2}))?(?: chars| characters| letters| long)?$") {
        let len = if m.has(1) { m.get(1).parse::<usize>().ok()?.clamp(8, 64) } else { 18 };
        let pw = password(len);
        return Some(Answer { secret: true, ..Answer::new(pw.clone(), format!("{len} characters · made on this PC · Enter copies it, kept out of clipboard history"), pw) });
    }
    if h.is(r"^(?:new |generate |random )?(?:a )?(?:uuid|guid)$") {
        let g = crate::shell::new_guid();
        return Some(Answer::new(g.clone(), "A new unique id · Enter copies", g));
    }
    None
}

fn password(len: usize) -> String {
    use crate::shell::random_below;
    // (no l, o, I, O, 0, 1: nothing that reads as something else)
    const LOWER: &[u8] = b"abcdefghijkmnpqrstuvwxyz";
    const UPPER: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ";
    const DIGITS: &[u8] = b"23456789";
    const SIGNS: &[u8] = b"!@#$%&*-_+=?";
    let all = [LOWER, UPPER, DIGITS, SIGNS].concat();
    let pick = |from: &[u8]| from[random_below(from.len() as u32) as usize];
    let mut chars: Vec<u8> = vec![pick(LOWER), pick(UPPER), pick(DIGITS), pick(SIGNS)];
    chars.extend((4..len).map(|_| pick(&all)));
    for i in (1..chars.len()).rev() {
        chars.swap(i, random_below(i as u32 + 1) as usize);
    }
    String::from_utf8_lossy(&chars).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Saturday 19 December 2026, 15:00.
    fn now() -> LocalTime {
        Wall::ymd(2026, 12, 19).add_secs(15 * 3600).to_local()
    }

    fn at(y: i64, mo: i64, d: i64, h: i64, mi: i64) -> Option<LocalTime> {
        Some(Wall::ymd(y, mo, d).add_secs(h * 3600 + mi * 60).to_local())
    }

    fn p(q: &str) -> Vec<Intent> {
        parse(q, &now())
    }

    fn single(q: &str) -> Intent {
        let mut list = p(q);
        assert_eq!(list.len(), 1, "{q}: {list:?}");
        list.remove(0)
    }

    fn kinds(q: &str) -> Vec<Do> {
        p(q).iter().map(|i| i.kind).collect()
    }

    #[test]
    fn cleans() {
        assert_eq!(clean("  Hey Notch, can you   please turn off Bluetooth?? "), "turn off bluetooth");
        assert_eq!(clean("OK just mute it for me, thanks"), "mute it");
        assert_eq!(clean("do not disturb"), "do not disturb");
        assert_eq!(clean("do a screenshot"), "a screenshot");
        assert_eq!(clean("okay"), "");
        assert_eq!(clean("What’s the time?"), "what's the time");
        assert_eq!(clean("I'd like to open spotify right now"), "open spotify");
    }

    #[test]
    fn reminders() {
        let r = single("remind me to call mum at 6");
        assert_eq!((r.kind, r.text.as_deref(), r.at), (Do::Remind, Some("Call mum"), at(2026, 12, 19, 18, 0)));
        let r = single("remind me to stretch in 20 min");
        assert_eq!((r.text.as_deref(), r.at), (Some("Stretch"), at(2026, 12, 19, 15, 20)));
        let r = single("remind me in 20 min to stretch");
        assert_eq!((r.text.as_deref(), r.at), (Some("Stretch"), at(2026, 12, 19, 15, 20)));
        let r = single("in 20 min remind me to stretch");
        assert_eq!((r.text.as_deref(), r.at), (Some("Stretch"), at(2026, 12, 19, 15, 20)));
        let r = single("tomorrow at 9, remind me to call the bank");
        assert_eq!((r.text.as_deref(), r.at), (Some("Call the bank"), at(2026, 12, 20, 9, 0)));
        // the longest ending that reads as a time
        let r = single("remind me to put the clothes in the dryer in 30 min");
        assert_eq!((r.text.as_deref(), r.at), (Some("Put the clothes in the dryer"), at(2026, 12, 19, 15, 30)));
        // no time yet: the notch asks when
        let r = single("remind me to buy milk");
        assert_eq!((r.text.as_deref(), r.at), (Some("Buy milk"), None));
        assert_eq!(single("remind me").text.as_deref(), Some(""));
        let a = single("set an alarm for 7am");
        assert_eq!((a.kind, a.text.as_deref(), a.at), (Do::Remind, Some("Alarm"), at(2026, 12, 20, 7, 0)));
        assert_eq!(single("alarm 7:30").at, at(2026, 12, 19, 19, 30));
        assert_eq!(kinds("show my reminders"), [Do::Reminders]);
        assert_eq!(kinds("cancel all my reminders"), [Do::CancelReminders]);
    }

    #[test]
    fn timers_and_focus() {
        assert_eq!(single("timer 10").for_secs, Some(600));
        assert_eq!(single("set a timer for 1h30").for_secs, Some(5400));
        assert_eq!(single("5 minute timer").for_secs, Some(300));
        assert_eq!(single("t 25").for_secs, Some(1500));
        assert_eq!(single("timer 25:00").for_secs, Some(1500));
        assert_eq!(single("countdown 90 seconds").for_secs, Some(90));
        let pomo = single("pomodoro");
        assert_eq!((pomo.kind, pomo.for_secs, pomo.label.as_deref()), (Do::Timer, Some(1500), Some("Pomodoro")));
        assert!(p("timer 3 days").is_empty()); // a day at most

        let f = single("focus for 45 minutes");
        assert_eq!((f.kind, f.on, f.for_secs), (Do::Focus, Some(true), Some(2700)));
        assert_eq!(single("do not disturb").on, None);
        assert_eq!(single("turn on focus mode").on, Some(true));
        assert_eq!(single("dnd off").on, Some(false));
        assert_eq!(single("stop focus").on, Some(false));
    }

    #[test]
    fn levels() {
        let v = single("volume 30");
        assert_eq!((v.kind, v.op, v.num), (Do::Volume, "set", Some(30.0)));
        assert_eq!(single("set the volume to 30%").num, Some(30.0));
        let v = single("volume up by 20");
        assert_eq!((v.op, v.num), ("up", Some(20.0)));
        let b = single("lower the brightness");
        assert_eq!((b.kind, b.op, b.num), (Do::Brightness, "down", Some(10.0)));
        assert_eq!(single("brightness max").num, Some(100.0));
        assert_eq!(single("50% volume").num, Some(50.0));
        assert_eq!(single("turn up the volume a lot").num, Some(25.0));
        assert_eq!(single("volume half").num, Some(50.0));
        assert_eq!(single("max brightness").num, Some(100.0));
        assert!(p("volume 150").is_empty());
        assert_eq!(single("mute").op, "mute");
        assert_eq!(single("unmute the sound").op, "unmute");
        assert_eq!((single("louder").op, single("louder").num), ("up", Some(10.0)));
        assert_eq!(single("turn it down").op, "down");
        assert_eq!((single("dim the screen").kind, single("dim the screen").op, single("brighter").num), (Do::Brightness, "down", Some(15.0)));
    }

    #[test]
    fn switches() {
        assert_eq!((single("turn off bluetooth").kind, single("turn off bluetooth").on), (Do::Bluetooth, Some(false)));
        assert_eq!((single("wifi on").kind, single("wifi on").on), (Do::Wifi, Some(true)));
        assert_eq!(single("disable wi-fi").on, Some(false));
        assert_eq!((single("airplane mode").kind, single("airplane mode").on), (Do::Airplane, None));
        assert_eq!(single("enable flight mode").on, Some(true));
        assert_eq!((single("dark mode").kind, single("dark mode").on), (Do::DarkMode, Some(true)));
        assert_eq!(single("light mode").on, Some(false));
        assert_eq!(single("dark mode off").on, Some(false));
        assert_eq!(single("turn off the light theme").on, Some(true));
        assert_eq!(single("disable dark mode").on, Some(false));
        assert_eq!(single("go dark").on, Some(true));
        assert_eq!(single("toggle dark mode").on, None);
    }

    #[test]
    fn the_pc_itself() {
        let s = single("shut down in an hour");
        assert_eq!((s.kind, s.op, s.for_secs), (Do::Power, "shutdown", Some(3600)));
        assert_eq!(single("shutdown").for_secs, Some(30));
        assert_eq!(single("restart now").for_secs, Some(5));
        assert_eq!((single("reboot my pc").op, single("turn off the computer").op), ("restart", "shutdown"));
        assert_eq!(single("cancel shutdown").op, "cancel");
        assert_eq!(single("log out").op, "signout");
        assert_eq!(single("shut down at 6pm").for_secs, Some(3 * 3600));
        assert_ne!(kinds("shut down in 5 days"), [Do::Power]); // three days at most
        assert_eq!(kinds("lock my pc"), [Do::Lock]);
        assert_eq!(kinds("go to sleep"), [Do::Sleep]);
        assert_eq!(kinds("take a screenshot"), [Do::Screenshot]);
        assert_eq!(kinds("empty the recycle bin"), [Do::RecycleBin]);
        assert_eq!((single("hide desktop icons").kind, single("hide desktop icons").on, single("show all the icons").on), (Do::DesktopIcons, Some(false), Some(true)));
        assert_eq!((single("clipboard to uppercase").kind, single("clipboard to uppercase").op), (Do::ClipText, "upper"));
        assert_eq!(single("title case what i copied").op, "title");
        assert_eq!(single("word count").op, "count");
        assert_eq!(single("strip formatting").op, "plain");
        assert_eq!(single("clear the clipboard").op, "clear");
    }

    #[test]
    fn music_and_the_web() {
        assert_eq!((single("pause").kind, single("pause").op), (Do::Media, "pause"));
        assert_eq!(single("play the music").op, "play");
        assert_eq!(single("next song").op, "next");
        assert_eq!(single("previous").op, "prev");
        assert_eq!(single("play/pause").op, "toggle");
        assert_eq!(kinds("what's this song"), [Do::NowPlaying]);
        assert!(p("start").is_empty() && p("last").is_empty());

        let y = single("youtube lofi beats");
        assert_eq!((y.kind, y.url.as_deref(), y.label.as_deref()), (Do::Web, Some("https://www.youtube.com/results?search_query=lofi%20beats"), Some("Search YouTube for “lofi beats”")));
        let y = single("play daft punk on spotify");
        assert_eq!((y.url.as_deref(), y.label.as_deref()), (Some("https://open.spotify.com/search/daft%20punk"), Some("Play “daft punk” on Spotify")));
        assert_eq!(single("play some jazz").label.as_deref(), Some("Play “some jazz” on YouTube"));
        assert_eq!(single("google rust lifetimes").url.as_deref(), Some("https://www.google.com/search?q=rust%20lifetimes"));
        assert_eq!(single("search for cats on reddit").label.as_deref(), Some("Search Reddit for “cats”"));
        assert_eq!(single("directions to the airport").label.as_deref(), Some("Directions to “the airport”"));
        assert_eq!(single("where is tangier").label.as_deref(), Some("“tangier” on the map"));
        assert_eq!(single("define serendipity").label.as_deref(), Some("Define “serendipity”"));
        assert_eq!(single("what does ubiquitous mean").url.as_deref(), Some("https://www.google.com/search?q=define%20ubiquitous"));
        assert_eq!(single("synonyms for happy").label.as_deref(), Some("Synonyms of “happy”"));
        let t = single("translate good morning to french");
        assert_eq!((t.url.as_deref(), t.label.as_deref()), (Some("https://translate.google.com/?sl=auto&tl=fr&text=good%20morning&op=translate"), Some("Translate “good morning” to French")));
        assert_eq!(single("translate bonjour").label.as_deref(), Some("Translate “bonjour” to English"));
        assert_eq!(single("weather in new york").label.as_deref(), Some("Weather in New York"));
        assert_eq!(single("weather").label.as_deref(), Some("The weather where you are"));
        assert_eq!(single("news").url.as_deref(), Some("https://news.google.com/"));
        assert_eq!(single("news about spacex").label.as_deref(), Some("Search News for “spacex”"));
        assert_eq!(single("pictures of mount fuji").label.as_deref(), Some("Search Images for “mount fuji”"));
    }

    #[test]
    fn assistants() {
        let a = single("ask chatgpt how to bake bread");
        assert_eq!((a.url.as_deref(), a.label.as_deref()), (Some("https://chatgpt.com/?q=how%20to%20bake%20bread"), Some("Ask ChatGPT: “how to bake bread”")));
        assert_eq!(single("chatgpt: write a poem").label.as_deref(), Some("Ask ChatGPT: “write a poem”"));
        assert_eq!(single("gpt what is rust").label.as_deref(), Some("Ask ChatGPT: “what is rust”"));
        assert_eq!(single("explain recursion with claude").label.as_deref(), Some("Ask Claude: “explain recursion”"));
        assert_eq!(ask("ask perplexity about mars").and_then(|i| i.label).as_deref(), Some("Ask Perplexity: “mars”"));
        assert!(ask("ask my mum").is_none());
    }

    #[test]
    fn apps_and_chains() {
        let o = single("open spotify");
        assert_eq!((o.kind, o.op, o.text.as_deref()), (Do::Open, "open", Some("spotify")));
        assert_eq!((single("switch to the calculator app").op, single("switch to the calculator app").text), ("switch", Some("calculator".into())));
        let c = single("close spotify");
        assert_eq!((c.kind, c.op, c.text.as_deref()), (Do::Close, "close", Some("spotify")));
        assert_eq!(single("kill chrome").op, "force");
        assert!(p("close it").is_empty() && p("spotify").is_empty() && p("x").is_empty());

        assert_eq!(kinds("volume 30 and dark mode"), [Do::Volume, Do::DarkMode]);
        assert_eq!(kinds("mute, lock my pc"), [Do::Volume, Do::Lock]);
        assert_eq!(kinds("wifi off; bluetooth off + pause"), [Do::Wifi, Do::Bluetooth, Do::Media]);
        // one task with two names, not a chain
        let o = single("open spotify and discord");
        assert_eq!((o.kind, o.text.as_deref()), (Do::Open, Some("spotify and discord")));
        // a reminder with no time can't be one step of a chain: the whole sentence is the reminder
        assert_eq!(single("remind me to buy milk and eggs").text.as_deref(), Some("Buy milk and eggs"));
    }

    #[test]
    fn durations() {
        assert_eq!(duration("20 min", None), Some(1200));
        assert_eq!(duration("1h30", None), Some(5400));
        assert_eq!(duration("an hour and a half", None), Some(5400));
        assert_eq!(duration("90 seconds", None), Some(90));
        assert_eq!(duration("2 hours 15 minutes", None), Some(8100));
        assert_eq!(duration("2 hours and 15 minutes", None), Some(8100));
        assert_eq!(duration("half an hour", None), Some(1800));
        assert_eq!(duration("a quarter of an hour", None), Some(900));
        assert_eq!(duration("2 and a half hours", None), Some(9000));
        assert_eq!(duration("a couple of hours", None), Some(7200));
        assert_eq!(duration("forty-five minutes", None), Some(2700));
        assert_eq!(duration("a few seconds", None), Some(10));
        assert_eq!(duration("1.5h", None), Some(5400));
        assert_eq!(duration("2 days", None), Some(172800));
        assert_eq!(duration("25", Some("min")), Some(1500));
        assert_eq!(duration("1:30", Some("min")), Some(90));
        assert_eq!(duration("25", None), None);
        assert_eq!(duration("soon", None), None);
        assert_eq!(duration("5 minutes of fame", None), None);
        assert_eq!(duration("40 days", None), None);
        assert_eq!(duration("0 min", None), None);
    }

    #[test]
    fn times() {
        let w = |t: &str| when(t, &now());
        assert_eq!(w("in 20 min"), at(2026, 12, 19, 15, 20));
        assert_eq!(w("2 hours from now"), at(2026, 12, 19, 17, 0));
        assert_eq!(w("at 5pm"), at(2026, 12, 19, 17, 0));
        assert_eq!(w("at 17:30"), at(2026, 12, 19, 17, 30));
        assert_eq!(w("at 5"), at(2026, 12, 19, 17, 0)); // the next 5 o'clock that comes round
        assert_eq!(w("at 2"), at(2026, 12, 20, 2, 0));
        assert_eq!(w("at 9am"), at(2026, 12, 20, 9, 0)); // gone today: tomorrow's
        assert_eq!(w("tomorrow"), at(2026, 12, 20, 9, 0));
        assert_eq!(w("tomorrow at 9"), at(2026, 12, 20, 9, 0));
        assert_eq!(w("tomorrow at 5"), at(2026, 12, 20, 17, 0)); // the afternoon
        assert_eq!(w("tomorrow evening"), at(2026, 12, 20, 19, 0));
        assert_eq!(w("tonight"), at(2026, 12, 19, 21, 0));
        assert_eq!(w("this evening"), at(2026, 12, 19, 19, 0));
        assert_eq!(w("this morning"), None); // already gone
        assert_eq!(w("on friday at 10"), at(2026, 12, 25, 10, 0));
        assert_eq!(w("this friday at 10"), at(2026, 12, 25, 10, 0));
        assert_eq!(w("saturday"), at(2026, 12, 26, 9, 0)); // today is Saturday, 9 has gone: next week's
        assert_eq!(w("next saturday at 8pm"), at(2026, 12, 26, 20, 0));
        assert_eq!(w("monday morning"), at(2026, 12, 21, 9, 0));
        assert_eq!(w("at noon"), at(2026, 12, 20, 12, 0));
        assert_eq!(w("midnight"), at(2026, 12, 20, 0, 0));
        assert_eq!(w("8 in the evening"), at(2026, 12, 19, 20, 0));
        assert_eq!(w("5 o'clock"), None); // a bare "5" says nothing about time
        assert_eq!(w("5"), None);
        assert_eq!(w("at 25"), None);
        assert_eq!(w("at 13pm"), None);
        assert_eq!(w("today at 9"), None); // gone, and a day was named
        assert_eq!(w("whenever"), None);
    }

    #[test]
    fn facts_about_dates() {
        let f = |q: &str| fact(q, &now());
        let today = f("what day is it").expect("today");
        assert!(today.detail == "Week 51 · day 353 of 365" && today.title.contains("2026"), "{today:?}");
        assert_eq!(f("week number").map(|a| (a.title, a.copy)), Some(("Week 51".into(), "51".into())));
        let x = f("days until christmas").expect("christmas");
        assert!(x.title == "6 days" && x.copy == "6" && x.detail.starts_with("until Christmas · "), "{x:?}");
        let x = f("how many days until new year").expect("new year");
        assert_eq!((x.title.as_str(), x.copy.as_str()), ("13 days", "13"));
        assert_eq!(f("weeks until new year").map(|a| a.title).as_deref(), Some("1 weeks 6 days"));
        assert_eq!(f("days until tomorrow").map(|a| a.title).as_deref(), Some("Tomorrow"));
        assert_eq!(f("days since 1 dec").map(|a| a.copy).as_deref(), Some("18"));
        assert_eq!(f("days since 2026-01-01").map(|a| a.copy).as_deref(), Some("352"));
        assert_eq!(f("days until 25/12").map(|a| a.copy).as_deref(), Some("6"));
        assert_eq!(f("days until december 25 2027").map(|a| a.copy).as_deref(), Some("371"));
        assert_eq!(f("days until the 1st of january").map(|a| a.copy).as_deref(), Some("13"));
        assert_eq!(f("days until 30 feb"), None);
        let x = f("when is halloween").expect("halloween");
        assert!(x.detail == "Halloween · in 316 days" && x.title.contains("2027"), "{x:?}");
        assert_eq!(f("when is friday"), None); // not a holiday: nothing to tell
        let wd = f("what day is 25 dec").expect("weekday");
        assert_eq!(wd.title, Wall::ymd(2026, 12, 25).text("dddd"));
        let x = f("date in 3 weeks").expect("span");
        assert!(x.detail == "3 weeks from today" && x.title == Wall::ymd(2027, 1, 9).text("dddd d MMMM yyyy"), "{x:?}");
        assert_eq!(f("two months from now").map(|a| a.detail).as_deref(), Some("2 months from today"));
        assert_eq!(f("in 10 days").map(|a| a.title), Some(Wall::ymd(2026, 12, 29).text("dddd d MMMM yyyy")));
        assert_eq!(f("in 999999999999 days"), None);
        let r = f("days until ramadan").expect("ramadan");
        assert!(r.detail.contains("Ramadan") && r.detail.ends_with("the moon decides") && r.copy == "51", "{r:?}"); // 8 February 2027
    }

    #[test]
    fn facts_about_clocks_and_this_pc() {
        let f = |q: &str| fact(q, &now());
        for q in ["time", "what time is it", "what's the time", "current time", "local time", "what is the current time right now"] {
            let t = f(q).unwrap_or_else(|| panic!("{q}"));
            assert!(t.detail.ends_with(" · Enter copies") && t.title == t.copy && t.title.contains("00"), "{q}: {t:?}");
        }
        let tokyo = f("time in tokyo").expect("tokyo");
        assert!(tokyo.detail.starts_with("Tokyo · ") && (tokyo.detail.contains(" you") || tokyo.detail.contains("same time")), "{tokyo:?}");
        assert!(f("tokyo time").is_some() && f("what time is it in new york now").is_some());
        assert_eq!(f("screen time"), None);
        assert_eq!(f("time in atlantis"), None);
        assert_eq!(hours(9.0), "9 h");
        assert_eq!(hours(5.5), "5 h 30 min");

        assert!(f("uptime").is_some_and(|a| a.title.contains("min") || a.title.contains(" h")));
        assert!(f("storage").is_some_and(|a| a.title.ends_with(" free") && a.detail.starts_with("on ")));
        assert!(f("ram").is_some_and(|a| a.title.ends_with(" in use") && a.copy.ends_with('%')));
        assert!(f("my ip").is_some());
        assert!(f("computer name").is_some_and(|a| !a.title.is_empty() && a.detail.starts_with("Windows ")));
    }

    #[test]
    fn chance_and_things_to_copy() {
        let f = |q: &str| fact(q, &now());
        assert!(f("flip a coin").is_some_and(|a| a.title == "Heads" || a.title == "Tails"));
        let d = f("roll a dice").expect("dice");
        assert!((1..=6).contains(&d.copy.parse::<u32>().unwrap_or(0)) && d.detail == "A d6" && d.title.ends_with(&d.copy), "{d:?}");
        let d = f("roll 3d20").expect("3d20");
        assert!(d.detail.matches(" + ").count() == 2 && (3..=60).contains(&d.copy.parse::<u32>().unwrap_or(0)), "{d:?}");
        assert_eq!(f("roll 30d6"), None);
        for _ in 0..50 {
            let n: i64 = f("random 5 to 7").expect("random").copy.parse().unwrap_or(0);
            assert!((5..=7).contains(&n));
        }
        assert_eq!(f("random number").map(|a| a.detail).as_deref(), Some("Between 1 and 100"));
        assert_eq!(f("random 10 and -10").map(|a| a.detail).as_deref(), Some("Between -10 and 10"));
        let pick = f("pick pizza, sushi or tacos").expect("pick");
        assert!(["Pizza", "Sushi", "Tacos"].contains(&pick.copy.as_str()) && pick.detail == "Picked from 3 at random" && pick.title.starts_with("→ "), "{pick:?}");
        assert!(fact("tea or coffee?", &now()).is_some_and(|a| a.copy == "Tea" || a.copy == "Coffee"));
        assert_eq!(f("tea or coffee"), None); // no question mark: a search

        let pw = f("password").expect("password");
        assert!(pw.secret && pw.title.len() == 18 && pw.copy == pw.title && pw.detail.starts_with("18 characters"), "{}", pw.detail);
        for _ in 0..20 {
            let p = f("generate a strong password of 12 characters").expect("password").copy;
            assert_eq!(p.len(), 12);
            assert!(p.bytes().any(|b| b.is_ascii_lowercase()) && p.bytes().any(|b| b.is_ascii_uppercase()) && p.bytes().any(|b| b.is_ascii_digit()) && p.bytes().any(|b| !b.is_ascii_alphanumeric()));
        }
        assert_eq!(f("password 99").map(|a| a.copy.len()), Some(64));
        assert_eq!(f("password 4").map(|a| a.copy.len()), Some(8));
        let g = f("uuid").expect("uuid").copy;
        assert!(g.len() == 36 && g.as_bytes()[14] == b'4' && g.matches('-').count() == 4 && f("new guid").is_some_and(|a| a.copy != g), "{g}");
    }
}
