//! Only the user's own words can authorize actions. Model replies, tool results, message bodies and remembered
//! recipes are never parsed as additional commands. Everything here is instant.

use crate::fold::fold;
use crate::rx;
use serde_json::Value;

/// "tell sam on discord: running late": the app (lower case), who, and what to say.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Message {
    pub app: String,
    pub to: String,
    pub body: String,
}

macro_rules! prefix {
    () => {
        r"(?i)^\s*(?:(?:please|can you|could you|would you|can u|could u|pls|peux-tu|tu peux)\s+)*"
    };
}
macro_rules! verb {
    () => {
        r"(?:tell|message|text|msg|dm|send(?:\s+(?:a\s+)?(?:message|dm|text))?|reply|ping|envoie(?:r)?(?:\s+un\s+message)?|dis|sift|b3at)"
    };
}
macro_rules! app {
    () => {
        r"(?<app>discord|whatsapp|teams|slack|telegram|signal|messenger|skype)"
    };
}
macro_rules! to {
    () => {
        r"(?<to>[^:\r\n]{1,100}?)"
    };
}
macro_rules! in_ {
    () => {
        r"(?:in|on|via|using|sur|dans|f)"
    };
}
macro_rules! body {
    () => {
        r#"(?:\s*:\s*|\s+(?:saying|that says|that|disant)\s+|\s+(?=["“]))(?<body>[\s\S]+)$"#
    };
}

const FORMATS: [&str; 3] = [
    concat!(prefix!(), verb!(), r"\s+(?:(?:to|à)\s+)?", to!(), r"\s+", in_!(), r"\s+", app!(), body!()),
    concat!(prefix!(), verb!(), r"\s+(?:", in_!(), r"\s+)?", app!(), r"\s+(?:(?:to|à)\s+)?", to!(), body!()),
    concat!(prefix!(), r#"send\s+(?<body>["“].+["”])\s+to\s+"#, to!(), r"\s+", in_!(), r"\s+", app!(), r"\s*$"),
];

// (the message dialogue's own words for how a message starts)
macro_rules! apps {
    () => {
        r"(?:whats\s*app|discord|(?:microsoft\s+)?teams|slack|telegram|signal|(?:facebook\s+)?messenger|skype)"
    };
}
macro_rules! lead {
    () => {
        r"(?i)^(?:(?:hey\s+pixo[ ,]+|please\s+|pls\s+|(?:can|could|would|will)\s+(?:you|u)\s+|i\s+(?:want|need)\s+(?:you|u)\s+to\s+|peux-tu\s+|tu peux\s+))*"
    };
}
const START: &str = concat!(
    lead!(),
    r"(?:(?:(?:open|launch|go to|ouvre)\s+|(?:on|in|via|using|through|over|sur|dans|f)\s+)?(?<app>",
    apps!(),
    r")\b(?<web>\s+web)?(?:\s*,\s*|\s+)(?:(?:and|then|and then|et)\s+)?)?(?<verb>(?:send|message|text|msg|dm|tell|ping|reply|envoie|envoyer|dis|sift|b3at))\b\s*(?<rest>[\s\S]*)$"
);

/// Does this start the way a message to someone does ("tell…", "send a message…", "on discord, text…")?
pub fn is_message(text: &str) -> bool {
    let s = text.trim();
    if !s.chars().next().is_some_and(char::is_alphabetic) {
        return false;
    }
    let h = rx::Hay::new(s);
    let Some(m) = h.m(START) else { return false };
    if h.is(concat!(lead!(), r"(?:tell\s+(?:me|us|a story)|message\s+history|text\s+size)\b")) {
        return false;
    }
    if m.has_name("app") || h.is(concat!(r"(?i)\b", apps!(), r"\b")) {
        return true;
    }
    h.is(concat!(lead!(), r#"(?:(?:send|envoie)\s+(?:(?:(?:a|an|the|un|une)\s+)?(?:note(?:\s+message)?|message|msg|text|dm)\b|["“]|to\b)|(?:message|text|dm|msg|tell)\s+.+?(?:\s*:|\s+saying\b))"#))
}

/// "#general, My Server" → the channel and its server. `Some("")`: more than one server was named.
fn destination(recipient: &str) -> (&str, Option<&str>) {
    let value = recipient.trim();
    if !value.starts_with('#') {
        return (value, None);
    }
    let parts = rx::split(value, r"\s*[,|(]\s*");
    let server = match parts.len() {
        2 => Some(parts[1].trim_end_matches(')').trim()),
        n if n > 2 => Some(""),
        _ => None,
    };
    (parts[0], server)
}

/// The message asked for, when the sentence names the app, one person and the words. `None` for anything vaguer.
pub fn parse(text: &str) -> Option<Message> {
    if !is_message(text) {
        return None;
    }
    let h = rx::Hay::new(text);
    let m = FORMATS.iter().find_map(|f| h.m(f))?;
    let who = m.name("to").trim();
    let mut body = m.name("body").trim();
    if who.is_empty()
        || who == "@"
        || who == "#"
        || who.starts_with('~')
        || who.chars().any(char::is_control)
        || who.ends_with('…')
        || rx::is_match(who, r"(?i)\b(and|or|everyone|here|them|him|her|it|me|also|then)\b|[;&]")
        || who.starts_with('#') && destination(who).1.is_none_or(|s| s.trim().is_empty())
    {
        return None;
    }
    if body.chars().count() >= 2 && (body.starts_with('"') && body.ends_with('"') || body.starts_with('“') && body.ends_with('”')) {
        let (first, last) = (body.chars().next().map_or(0, char::len_utf8), body.chars().next_back().map_or(0, char::len_utf8));
        body = &body[first..body.len() - last];
    }
    if body.trim().is_empty() || body.chars().any(|c| c.is_control() && c != '\r' && c != '\n') {
        return None;
    }
    Some(Message { app: m.name("app").to_lowercase(), to: who.to_string(), body: body.to_string() })
}

/// "try again", "retry", "send it again", "réessaie".
pub fn is_retry(text: &str) -> bool {
    rx::is_match(text, concat!(prefix!(), r"(?:try (?:it )?again|retry|re-?try (?:it|that)|send (?:it )?again|do (?:it|that) again|réessaie|reessaie|réessaye|عاود)[.!?\s]*$"))
}

/// The message to send, or why not to. A retry belongs only to the immediately preceding user turn (`previous`,
/// with its "originalSend"/"shown" and "dispatch"), never to an older message found by searching the transcript.
/// Unknown outcomes cannot be replayed.
pub fn resolve(text: &str, previous: Option<&Value>) -> (Option<Message>, Option<&'static str>) {
    if !is_retry(text) {
        return (parse(text), None);
    }
    let field = |name: &str| previous.and_then(|p| p.get(name)).and_then(Value::as_str);
    let request = parse(field("originalSend").or(field("shown")).unwrap_or(""));
    match field("dispatch") {
        Some("Failed") if request.is_some() => (request, None),
        Some("Sent") => (None, Some("I already saw that message in the chat. I won’t send a duplicate.")),
        Some("Typed") => (None, Some("There may be a draft in the message box. Check the chat before sending.")),
        Some("Busy" | "Unconfirmed" | "Started") => (None, Some("Check the chat first. Repeating that send could create a duplicate.")),
        _ if request.is_some() => (None, Some("I can’t verify what happened to that message. Check the chat before sending again.")),
        _ => (None, None),
    }
}

/// Did the user ask for something to be played (and not say "don't")?
pub fn may_play(text: &str) -> bool {
    !is_message(text)
        && rx::is_match(text, concat!(prefix!(), r"(?:play|listen|resume|put on|throw on|start playing|joue|jouer|mets|mettre|lance|écoute|ecoute|reproduce|pon|spiel|suona|blast|queue up|shgel|tla9|chghl|شغل)\b"))
        && !rx::is_match(text, r"(?i)\b(?:don['’]?t|do not|never|without|avoid|ne pas)\s+(?:play|start|resume|open|launch)\b")
}

/// Is this video the one asked for: every word of the request in its title or channel?
pub fn video_matches(query: &str, title: &str, channel: &str) -> bool {
    fn words(s: &str) -> Vec<String> {
        let folded = fold(s);
        rx::find_all(&folded, r"[\p{L}\p{N}]+").into_iter().filter(|w| !matches!(*w, "the" | "a" | "an" | "of" | "for" | "live" | "stream" | "on" | "youtube")).map(str::to_string).collect()
    }
    let (asked, actual) = (words(query), words(&format!("{title} {channel}")));
    !asked.is_empty() && asked.iter().all(|w| actual.contains(w))
}

/// Is this track the one asked for: the same title, or title and artist either way round?
pub fn track_matches(query: &str, candidate: &str) -> bool {
    let normalize = |s: &str| rx::replace_all(&fold(s), r"[^\p{L}\p{N}]+", |_| " ".into()).trim().to_string();
    let (q, actual) = (normalize(query), normalize(candidate));
    if q.is_empty() || candidate.ends_with('…') {
        return false;
    }
    if q == actual {
        return true;
    }
    let parts = rx::split(&actual, r"\s+(?:by|par|von|por|di)\s+");
    parts.len() == 2 && (parts[0] == q || q == format!("{} {}", parts[0], parts[1]) || q == format!("{} {}", parts[1], parts[0]))
}

/// A tool payload printed as assistant text never ran.
pub fn tool_payload(text: &str) -> bool {
    rx::is_match(text, r#"(?i)^\s*(?:```(?:json)?\s*)?[\[{]\s*(?:\{\s*)?"(?:action|tool|tool_calls|function|arguments|name)"\s*:"#)
}

/// The name an app's program goes by: "Google Chrome" → "chrome", "Spotify.exe" → "spotify".
pub fn app_key(name: &str) -> String {
    let key = name.trim().to_lowercase();
    let key = key.strip_suffix(".exe").unwrap_or(&key);
    match key {
        "google chrome" => "chrome",
        "microsoft edge" | "edge" => "msedge",
        "mozilla firefox" => "firefox",
        "microsoft teams" | "ms-teams" => "teams",
        "file explorer" | "windows explorer" => "explorer",
        "visual studio code" => "code",
        "whatsapp desktop" => "whatsapp",
        "signal desktop" => "signal",
        "spotify music" => "spotify",
        "telegram desktop" => "telegram",
        _ => key,
    }
    .to_string()
}

/// Does this tool call change something on the PC (and so need the user's own words behind it)?
pub fn changes_pc(tool: &str, action: &str) -> bool {
    match tool {
        "use_app" => !matches!(action, "look" | "read"),
        "clipboard" => action != "read",
        "do_on_pc" | "open" | "manage_window" | "play_music" | "youtube" | "send_message" | "run_powershell" | "write_file" | "create_image" | "undo_last" | "add_note" | "notch_page" | "notify" | "learn" | "remember"
        | "forget" => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn msg(app: &str, to: &str, body: &str) -> Option<Message> {
        Some(Message { app: app.into(), to: to.into(), body: body.into() })
    }

    #[test]
    fn messages() {
        assert_eq!(parse("tell Sam on Discord: running late"), msg("discord", "Sam", "running late"));
        assert_eq!(parse("please message Léa Dupont in whatsapp saying on arrive"), msg("whatsapp", "Léa Dupont", "on arrive"));
        assert_eq!(parse("send a message on slack to Priya: \"deploy is done\""), msg("slack", "Priya", "deploy is done"));
        assert_eq!(parse("dm discord #general, My Server: hello all"), msg("discord", "#general, My Server", "hello all"));
        assert_eq!(parse("send “see you at 5” to Omar on telegram"), msg("telegram", "Omar", "see you at 5"));
        // vague or more than one person: never guessed
        for t in ["tell sam and joe on discord: hi", "tell everyone on slack: hi", "tell him on whatsapp: hi", "dm discord #general: hello", "tell me a story on discord: hi", "text size on teams: big", "discord", "tell sam on discord", "", "1 tell sam on discord: hi"] {
            assert_eq!(parse(t), None, "{t}");
        }
        assert!(is_message("send a message to mum") && is_message("on whatsapp, tell dad i'm late") && is_message("tell sam: hi"));
        assert!(!is_message("tell me the time") && !is_message("message history") && !is_message("send help") && !is_message("open discord"));
    }

    #[test]
    fn retries() {
        assert!(is_retry("try again") && is_retry("Please retry.") && is_retry("send it again!") && is_retry("réessaie") && is_retry("عاود"));
        assert!(!is_retry("try again tomorrow") && !is_retry("retry the build"));
        let before = |dispatch: &str| json!({ "originalSend": "tell Sam on Discord: running late", "dispatch": dispatch });
        assert_eq!(resolve("try again", Some(&before("Failed"))), (msg("discord", "Sam", "running late"), None));
        assert!(resolve("try again", Some(&before("Sent"))).1.is_some_and(|s| s.contains("duplicate")));
        assert!(resolve("try again", Some(&before("Typed"))).1.is_some_and(|s| s.contains("draft")));
        assert!(resolve("try again", Some(&before("Started"))).1.is_some_and(|s| s.contains("Check the chat first")));
        assert!(resolve("try again", Some(&before("?"))).1.is_some_and(|s| s.contains("can’t verify")));
        assert_eq!(resolve("try again", Some(&json!({ "shown": "hello", "dispatch": "Failed" }))), (None, None));
        assert_eq!(resolve("try again", None), (None, None));
        assert_eq!(resolve("tell Sam on Discord: hi", None), (msg("discord", "Sam", "hi"), None));
    }

    #[test]
    fn playing_and_matching() {
        assert!(may_play("play some jazz") && may_play("can you put on daft punk") && may_play("شغل فيروز") && may_play("mets du jazz"));
        assert!(!may_play("don't play anything") && !may_play("tell sam on discord: play it") && !may_play("playlist ideas") && !may_play("what is jazz"));
        assert!(video_matches("the lofi girl live", "Lofi hip hop radio", "LOFI GIRL") && !video_matches("lofi boy", "Lofi hip hop radio", "Lofi Girl") && !video_matches("the", "x", "y"));
        assert!(track_matches("Get Lucky", "get lucky") && track_matches("daft punk get lucky", "Get Lucky by Daft Punk") && track_matches("get lucky daft punk", "Get Lucky par Daft Punk"));
        assert!(!track_matches("get lucky", "Get Lucky (Remix)") && !track_matches("get lucky", "Get Luck…") && !track_matches("", ""));
    }

    #[test]
    fn tools() {
        assert!(tool_payload("```json\n{\"action\": \"open\"}") && tool_payload(" [{\"tool\":1}]") && !tool_payload("the \"action\": was"));
        assert_eq!((app_key(" Google Chrome "), app_key("Spotify.EXE"), app_key("ms-teams"), app_key("notepad")), ("chrome".into(), "spotify".into(), "teams".into(), "notepad".into()));
        assert!(changes_pc("use_app", "click") && !changes_pc("use_app", "read") && changes_pc("clipboard", "write") && !changes_pc("clipboard", "read") && changes_pc("open", "") && !changes_pc("search_web", ""));
    }
}
