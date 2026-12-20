//! Exact checks before a message is sent for the user: is this window really that chat, is that box really the
//! recipient's, did the user really ask to send. All instant, no state.

use crate::util::rx;

fn normalize(text: &str) -> String {
    rx!(r"\s*,\s*").replace(&rx!(r"\s+").replace(text.trim(), " "), ", ")
}

pub(crate) fn same_text(a: &str, b: &str) -> bool {
    a == b || a.to_lowercase() == b.to_lowercase()
}

/// Is `exe` (a process name without ".exe") the messaging app `app`?
pub fn app_process(app: &str, exe: Option<&str>) -> bool {
    let exe = exe.map(str::to_lowercase);
    let exe = exe.as_deref();
    match app {
        "discord" => matches!(exe, Some("discord" | "discordptb" | "discordcanary")),
        "teams" => matches!(exe, Some("teams" | "ms-teams" | "msteams")),
        "whatsapp" => matches!(exe, Some("whatsapp" | "whatsapp.root")),
        "telegram" => matches!(exe, Some("telegram" | "telegramdesktop")),
        "slack" | "signal" | "messenger" | "skype" | "zoom" => exe == Some(app),
        _ => false,
    }
}

/// Is the chat labelled `label` the one meant by `recipient`? A self-note needs the app's own self-chat marker: a
/// contact simply named "Me", "You" or "myself" is not enough, and the PC's user name is never guessed from.
pub fn recipient(app: &str, label: &str, recipient: &str) -> bool {
    if recipient != "myself" {
        return same_name(label, recipient);
    }
    let name = normalize(label);
    match app {
        "whatsapp" | "slack" | "teams" => rx!(r"^.+\s+\((?:you|vous|toi|tú|você|du|أنت)\)$").is_match(&name),
        "telegram" => matches!(name.to_lowercase().as_str(), "saved messages" | "messages enregistrés" | "الرسائل المحفوظة"),
        "signal" => matches!(name.to_lowercase().as_str(), "note to self" | "notes perso" | "ملاحظة لنفسي"),
        _ => false,
    }
}

pub fn same_name(actual: &str, expected: &str) -> bool {
    let (a, b) = (normalize(actual), normalize(expected));
    if a.starts_with('#') != b.starts_with('#') || a.ends_with('…') || b.ends_with('…') {
        return false;
    }
    let a = a.trim_start_matches(['@', '~']);
    let b = b.trim_start_matches(['@', '~']);
    !b.is_empty() && b != "#" && same_text(a, b)
}

/// "#channel, Server" → the channel and its server (`Some("")`: more than one server named; `None`: none).
pub fn destination(recipient: &str) -> (String, Option<String>) {
    let value = recipient.trim();
    if !value.starts_with('#') {
        return (value.to_string(), None);
    }
    let parts = rx!(r"\s*[,|(]\s*").split(value);
    let server = match parts.len() {
        2 => Some(parts[1].trim_end_matches(')').trim().to_string()),
        n if n > 2 => Some(String::new()),
        _ => None,
    };
    (parts[0].to_string(), server)
}

/// 2 to 4 distinct user names → "@name" each; anything else → nothing.
pub fn handles(values: &[String]) -> Vec<String> {
    let distinct = values.iter().enumerate().all(|(i, a)| values[..i].iter().all(|b| !same_text(a, b)));
    if !(2..=4).contains(&values.len()) || !distinct || values.iter().any(|s| !rx!(r"\A[a-zA-Z0-9_.]{2,32}\z").is_match(s)) {
        return Vec::new();
    }
    values.iter().map(|s| format!("@{s}")).collect()
}

fn title_parts(title: &str) -> Vec<String> {
    let bare = rx!(r"^\(\d+\)\s*").replace(title.trim(), "");
    rx!(r"\s+[|\-–—]\s+").split(&bare).into_iter().map(str::to_string).collect()
}

pub fn discord_title(title: &str, recipient: &str) -> bool {
    let parts = title_parts(title);
    if parts.len() < 2 || !same_text(&parts[parts.len() - 1], "Discord") {
        return false;
    }
    let (name, server) = destination(recipient);
    if !same_name(&parts[0], &name) {
        return false;
    }
    if name.starts_with('#') {
        return parts.len() == 3 && server.is_some_and(|s| same_name(&parts[1], &s));
    }
    parts.len() == 2 && (parts[0].starts_with('@') || name.contains(','))
}

pub fn discord_conversation(title: &str, label: &str, recipient: &str) -> bool {
    if !composer_matches(label, recipient, "") {
        return false;
    }
    if discord_title(title, recipient) {
        return true;
    }
    // Some builds omit @ in the title. Require an explicit @name in the
    // composer as an independent identity check in that case.
    if recipient.starts_with('#') || recipient.contains(',') {
        return false;
    }
    let Some(named) = rx!(r"^(?:message|envoyer un message à|send a message to|mensaje a|enviar mensaje a|nachricht an|messaggio a)\s+(@.+)$").find(label.trim()) else { return false };
    let parts = title_parts(title);
    same_name(named.get(1), recipient) && parts.len() == 2 && same_name(&parts[0], recipient) && same_text(&parts[1], "Discord")
}

/// Thread panes and the main conversation can have different recipients in the same window.
pub fn composer_matches(label: &str, to: &str, app: &str) -> bool {
    let named = rx!(r"^(?:message\s+([@#].+)|(?:reply to|send a message to|envoyer un message à|mensaje a|enviar mensaje a|nachricht an|messaggio a)\s+(.+))$").find(label.trim());
    match named {
        None => true,
        Some(m) => recipient(app, if m.span(1).is_some() { m.get(1) } else { m.get(2) }, &destination(to).0),
    }
}

fn lines(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

pub fn matches_draft(draft: Option<&str>, text: &str) -> bool {
    draft.is_some_and(|d| lines(d).trim_end_matches('\n') == lines(text))
}

/// The message count went up and the box is empty again: it left.
pub fn confirmed(before: i32, after: i32, draft: Option<&str>) -> bool {
    before >= 0 && after > before && matches_draft(draft, "")
}

/// Did the user's own words ask to send something (and not to draft it, or how to)?
pub fn send_requested(request: &str) -> bool {
    !rx!(r"\b(don['’]?t|do not|never|without|not yet|draft|unsent|how (do|can|to)|ne pas|n['’]envoie pas|brouillon)\b").is_match(request)
        && rx!(r"(?:^|[.!?,]\s*|\b(?:please|can you|could you|would you|go ahead and|peux-tu|tu peux|and)\s+)(?:send(?!\s+me\b)|message(?!\s+history\b)|msg|dm|text(?!\s+size\b)|tell(?!\s+(?:me|us|a story)\b)|reply|post|ping|envoie|envoyer|envoi|dis[- ]lui|réponds|reponds|b3at|sift|seft|ab3at|siftlo|b3atlo)\b").is_match(request.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_destinations() {
        assert!(same_name("  @Sam  Lee ", "sam lee") && !same_name("#general", "general") && !same_name("Sam…", "Sam") && !same_name("x", "#"));
        assert_eq!(destination("#general, My Server"), ("#general".into(), Some("My Server".into())));
        assert_eq!(destination("#general (My Server)"), ("#general".into(), Some("My Server".into())));
        assert_eq!(destination("#general"), ("#general".into(), None));
        assert_eq!(destination("#a, b, c").1, Some(String::new()));
        assert_eq!(destination(" Sam ").0, "Sam");
        assert_eq!(handles(&["sam".into(), "lee_9".into()]), ["@sam", "@lee_9"]);
        assert!(handles(&["sam".into()]).is_empty() && handles(&["sam".into(), "SAM".into()]).is_empty() && handles(&["sam".into(), "a b".into()]).is_empty());
    }

    #[test]
    fn self_notes_need_the_apps_own_marker() {
        assert!(recipient("whatsapp", "Sam Lee (You)", "myself") && !recipient("whatsapp", "Me", "myself"));
        assert!(recipient("telegram", "Saved Messages", "myself") && recipient("signal", "Note to Self", "myself"));
        assert!(!recipient("discord", "myself", "myself") && recipient("discord", "Sam", "sam"));
        assert!(app_process("discord", Some("DiscordPTB")) && app_process("slack", Some("slack")) && !app_process("slack", Some("teams")) && !app_process("x", None));
    }

    #[test]
    fn discord_windows() {
        assert!(discord_title("(3) @Sam - Discord", "Sam"));
        assert!(!discord_title("Sam - Discord", "Sam"), "no @ in the title: the composer must name them");
        assert!(discord_conversation("Sam - Discord", "Message @Sam", "Sam"));
        assert!(!discord_conversation("Sam - Discord", "Message @Tom", "Sam"));
        assert!(discord_title("#general | My Server - Discord", "#general, My Server") && !discord_title("#general | Other - Discord", "#general, My Server"));
        assert!(composer_matches("Type here", "Sam", "") && composer_matches("Reply to Sam", "Sam", "") && !composer_matches("Reply to Tom", "Sam", ""));
    }

    #[test]
    fn drafts_and_send_requests() {
        assert!(matches_draft(Some("hi\r\n"), "hi") && !matches_draft(None, "hi") && confirmed(3, 4, Some("")) && !confirmed(3, 4, Some("hi")) && !confirmed(-1, 4, Some("")));
        assert!(send_requested("send hi to Sam on Discord") && send_requested("can you tell Sam I'm late") && send_requested("ok, reply yes"));
        assert!(!send_requested("don't send it") && !send_requested("send me the file") && !send_requested("how do I send a message") && !send_requested("tell me a joke") && !send_requested("make the text size bigger"));
    }
}
