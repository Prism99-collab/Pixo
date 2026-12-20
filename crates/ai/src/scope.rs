//! Only the user's own words can authorize actions. Model replies, tool results, message bodies and remembered
//! recipes are never parsed as additional commands. All instant.

use crate::guard;
use crate::util::{fold, rx};
use serde_json::Value;

/// A message the user asked, in so many words, to send.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Message {
    pub app: String,
    pub to: String,
    pub body: String,
}

pub(crate) const PREFIX: &str = r"^\s*(?:(?:please|can you|could you|would you|can u|could u|pls|peux-tu|tu peux|(?:hey|yo)(?:\s+pixo)?,?)\s+)*";
const VERB: &str = r"(?:tell|message|text|msg|dm|send(?:\s+(?:a\s+)?(?:message|dm|text))?|reply|ping|envoie(?:r)?(?:\s+un\s+message)?|dis|sift|b3at)";
const APP: &str = r"(?<app>discord|whatsapp|teams|slack|telegram|signal|messenger|skype)";
const TO: &str = r"(?<to>[^:\r\n]{1,100}?)";
const IN: &str = r"(?:in|on|via|using|sur|dans|f)";
// "send lex in discord this : hi": a pointing word before the colon is not part of the name.
const BODY: &str = r#"(?:(?:\s+(?:this|that|the following|ceci|ça))?\s*:\s*|\s+saying(?:\s+this)?\s*:\s*|\s+(?:saying|that says|that|disant)\s+|\s+(?=["“]))(?<body>[\s\S]+)$"#;

/// The exact single-sentence form: "tell Sam on Discord: I'm late". `None`: not that, or not safe to act on.
pub fn parse(text: &str) -> Option<Message> {
    if !is_message(text) {
        return None;
    }
    let formats = [
        rx!(format!(r"{PREFIX}{VERB}\s+(?:(?:to|à)\s+)?{TO}\s+{IN}\s+{APP}{BODY}")),
        rx!(format!(r"{PREFIX}{VERB}\s+(?:{IN}\s+)?{APP}\s+(?:(?:to|à)\s+)?{TO}{BODY}")),
        rx!(format!(r#"{PREFIX}send\s+(?<body>["“].+["”])\s+to\s+{TO}\s+{IN}\s+{APP}\s*$"#)),
    ];
    for pattern in formats {
        let Some(m) = pattern.find(text) else { continue };
        let who = m.name("to").trim();
        let mut body = m.name("body").trim();
        if who.is_empty()
            || who == "@"
            || who == "#"
            || who.starts_with('~')
            || who.chars().any(char::is_control)
            || who.ends_with('…')
            || rx!(r"\b(and|or|everyone|here|them|him|her|it|me|also|then)\b|[;&]").is_match(who)
            || (who.starts_with('#') && guard::destination(who).1.is_none_or(|s| s.trim().is_empty()))
        {
            return None;
        }
        body = unquote(body, false);
        if body.trim().is_empty() || body.chars().any(|c| c.is_control() && c != '\r' && c != '\n') {
            return None;
        }
        return Some(Message { app: m.name("app").to_lowercase(), to: who.to_string(), body: body.to_string() });
    }
    None
}

/// The text without the pair of quotes around it ("…", “…”, and '…' when `single`).
pub(crate) fn unquote(body: &str, single: bool) -> &str {
    let mut chars = body.chars();
    match (chars.next(), chars.next_back()) {
        (Some('"'), Some('"')) | (Some('“'), Some('”')) => chars.as_str(),
        (Some('\''), Some('\'')) if single => chars.as_str(),
        _ => body,
    }
}

pub fn is_retry(text: &str) -> bool {
    rx!(format!(r"{PREFIX}(?:try (?:it )?again|retry|re-?try (?:it|that)|send (?:it )?again|do (?:it|that) again|réessaie|reessaie|réessaye|عاود)[.!?\s]*$")).is_match(text)
}

pub fn is_message(text: &str) -> bool {
    crate::dialogue::begins(text)
}

/// What a turn asks to send. A retry belongs only to the immediately preceding user turn (`previous`: that stored
/// chat message), never to an older message found by searching the transcript, and unknown outcomes cannot be
/// replayed: then the second value says why nothing is sent.
pub fn resolve(text: &str, previous: Option<&Value>) -> (Option<Message>, Option<String>) {
    if !is_retry(text) {
        return (parse(text), None);
    }
    let field = |name: &str| previous.and_then(|p| p.get(name)).and_then(Value::as_str);
    let request = parse(field("originalSend").or(field("shown")).unwrap_or(""));
    let stop = |text: &str| (None, Some(text.to_string()));
    match field("dispatch") {
        Some("Failed") if request.is_some() => (request, None),
        Some("Sent") => stop("I already saw that message in the chat. I won’t send a duplicate."),
        Some("Typed") => stop("There may be a draft in the message box. Check the chat before sending."),
        Some("Busy" | "Unconfirmed" | "Started") => stop("Check the chat first. Repeating that send could create a duplicate."),
        _ if request.is_some() => stop("I can’t verify what happened to that message. Check the chat before sending again."),
        _ => (None, None),
    }
}

/// Did the user's own words ask to play something?
pub fn may_play(text: &str) -> bool {
    !is_message(text)
        && rx!(format!(r"{PREFIX}(?:play|listen|resume|put on|throw on|start playing|joue|jouer|mets|mettre|lance|écoute|ecoute|reproduce|pon|spiel|suona|blast|queue up|shgel|tla9|chghl|شغل)\b")).is_match(text)
        && !rx!(r"\b(?:don['’]?t|do not|never|without|avoid|ne pas)\s+(?:play|start|resume|open|launch)\b").is_match(text)
}

/// Is that video (its title and channel) what was asked for? Every word asked must be there.
pub fn video_matches(query: &str, title: &str, channel: &str) -> bool {
    fn words(s: &str) -> Vec<String> {
        let folded = fold(s);
        rx!(r"[\p{L}\p{N}]+").find_all(&folded).iter().map(|m| m.as_str().to_string()).filter(|w| !matches!(w.as_str(), "the" | "a" | "an" | "of" | "for" | "live" | "stream" | "on" | "youtube")).collect()
    }
    let wanted = words(query);
    let actual = words(&format!("{title} {channel}"));
    !wanted.is_empty() && wanted.iter().all(|w| actual.contains(w))
}

/// Is that track ("Song by Artist") the one asked for?
pub fn track_matches(query: &str, candidate: &str) -> bool {
    fn normalize(s: &str) -> String {
        rx!(r"[^\p{L}\p{N}]+").replace(&fold(s), " ").trim().to_string()
    }
    let q = normalize(query);
    let actual = normalize(candidate);
    if q.is_empty() || candidate.ends_with('…') {
        return false;
    }
    if q == actual {
        return true;
    }
    let parts = rx!(r"\s+(?:by|par|von|por|di)\s+").split(&actual);
    if parts.len() != 2 {
        return false;
    }
    parts[0] == q || q == format!("{} {}", parts[0], parts[1]) || q == format!("{} {}", parts[1], parts[0])
}

/// A tool payload printed as assistant text never ran.
pub fn tool_payload(text: &str) -> bool {
    rx!(r#"^\s*(?:```(?:json)?\s*)?[\[{]\s*(?:\{\s*)?"(?:action|tool|tool_calls|function|arguments|name)"\s*:"#).is_match(text)
}

/// The process name an app's display name stands for ("Google Chrome" → "chrome").
pub fn app_key(name: &str) -> String {
    let key = rx!(r"\.exe$", "").replace(&name.trim().to_lowercase(), "");
    match key.as_str() {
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
        other => other,
    }
    .to_string()
}

/// Does this tool (with this `action` argument) change something on the PC, rather than only look?
pub fn changes_pc(tool: &str, action: &str) -> bool {
    match tool {
        "use_app" => !matches!(action, "look" | "read"),
        "clipboard" => action != "read",
        "do_on_pc" | "open" | "manage_window" | "play_music" | "youtube" | "send_message" | "run_powershell" | "write_file" | "create_image" | "undo_last" | "add_note" | "notch_page" | "notify" | "learn"
        | "remember" | "forget" => true,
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
    fn exact_sends() {
        assert_eq!(parse("tell Sam on Discord: I'm late"), msg("discord", "Sam", "I'm late"));
        assert_eq!(parse("hey send lex in discord this : see you soon"), msg("discord", "lex", "see you soon"));
        assert_eq!(parse("hey pixo, tell Sam on Discord that: hi"), msg("discord", "Sam", "hi"));
        assert_eq!(parse("please send a message on WhatsApp to Mia Lee saying see you at 5"), msg("whatsapp", "Mia Lee", "see you at 5"));
        assert_eq!(parse("send \"hi there\" to Tom on Slack"), msg("slack", "Tom", "hi there"));
        assert_eq!(parse("dm #general, My Server on discord: “deploy done”"), msg("discord", "#general, My Server", "deploy done"));
        for unsafe_one in ["tell Sam and Tom on Discord: hi", "tell them on Discord: hi", "dm #general on discord: hi", "tell me on discord: a joke", "tell Sam on Discord:  "] {
            assert_eq!(parse(unsafe_one), None, "{unsafe_one}");
        }
        assert_eq!(parse("what's the weather"), None);
    }

    #[test]
    fn retries_only_replay_a_known_failure() {
        let failed = json!({"shown": "tell Sam on Discord: hi", "dispatch": "Failed"});
        assert_eq!(resolve("try again", Some(&failed)), (msg("discord", "Sam", "hi"), None));
        let sent = json!({"shown": "tell Sam on Discord: hi", "dispatch": "Sent"});
        assert_eq!(resolve("send it again", Some(&sent)).1.as_deref(), Some("I already saw that message in the chat. I won’t send a duplicate."));
        let unknown = json!({"shown": "tell Sam on Discord: hi"});
        assert_eq!(resolve("retry", Some(&unknown)).1.as_deref(), Some("I can’t verify what happened to that message. Check the chat before sending again."));
        assert_eq!(resolve("retry", Some(&json!({"shown": "hello"}))), (None, None));
        assert_eq!(resolve("retry", None), (None, None));
        assert_eq!(resolve("tell Sam on Discord: hi", Some(&sent)).0, msg("discord", "Sam", "hi"));
        assert!(is_retry("please try it again.") && !is_retry("try the other one"));
    }

    #[test]
    fn playing_and_matching() {
        assert!(may_play("play some jazz") && may_play("can you put on Daft Punk") && !may_play("don't play anything") && !may_play("what is playing"));
        assert!(video_matches("the lofi girl stream", "Lofi Hip Hop Radio", "Lofi Girl") && !video_matches("lofi girl", "Jazz radio", "Cafe"));
        assert!(track_matches("Étoile daft punk", "Etoile by Daft Punk") && track_matches("Around the World", "around the world") && !track_matches("Around", "Around the World by Daft Punk") && !track_matches("x", "x…"));
    }

    #[test]
    fn payloads_keys_and_changes() {
        assert!(tool_payload("```json\n{\"action\": \"open\"}") && tool_payload("[{\"name\":\"x\"}]") && !tool_payload("Here is {\"action\": 1}"));
        assert_eq!((app_key("Google Chrome"), app_key(" Spotify.exe "), app_key("Notepad")), ("chrome".into(), "spotify".into(), "notepad".into()));
        assert!(changes_pc("use_app", "type") && !changes_pc("use_app", "read") && !changes_pc("clipboard", "read") && changes_pc("write_file", "") && !changes_pc("web_search", ""));
    }
}
