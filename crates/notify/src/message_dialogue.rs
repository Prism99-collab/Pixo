//! "Send a message to Sam on WhatsApp saying…": one short-lived, local exchange (Pixo 2's MessageDialogue, with the
//! part of CommandScope it leans on). Only the user's own turns can fill a draft's fields, and a clarification or a
//! correction always shows a fresh preview before anything can be sent. Nothing here sends: [`read`] says what the
//! turn means ([`Turn`]), the caller acts. All instant.

use crate::rx::rx;

/// A message being put together: which app, to whom, what it says. `web`: asked for the app's web version (whose
/// recipient can't be verified: never sent as it is).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Draft {
    pub app: String,
    pub to: String,
    pub body: String,
    pub web: bool,
}

/// A message the user's own words fully spelled out and approved.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Message {
    pub app: String,
    pub to: String,
    pub body: String,
}

/// What one turn of the user's led to: a draft to keep for the next turn, a message to send now, something to say.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Turn {
    pub pending: Option<Draft>,
    pub send: Option<Message>,
    pub reply: Option<String>,
}

const APPS: &str = r"(?:whats\s*app|discord|(?:microsoft\s+)?teams|slack|telegram|signal|(?:facebook\s+)?messenger|skype)";
const NAMED_APP: &str = r"(?<app>(?:whats\s*app|discord|(?:microsoft\s+)?teams|slack|telegram|signal|(?:facebook\s+)?messenger|skype))\b(?<web>\s+web)?";
const PREP: &str = r"(?:on|in|via|using|through|over|sur|dans|f)";
const VERB: &str = r"(?:send|message|text|msg|dm|tell|ping|reply|envoie|envoyer|dis|sift|b3at)";
const NOUN: &str = r"(?:(?:a|an|the|un|une)\s+)?(?:note(?:\s+message)?|message|msg|text|dm)";
const LEAD: &str = r"^(?:(?:hey\s+pixo[ ,]+|please\s+|pls\s+|(?:can|could|would|will)\s+(?:you|u)\s+|i\s+(?:want|need)\s+(?:you|u)\s+to\s+|peux-tu\s+|tu peux\s+))*";

/// A pattern made of parts, compiled once.
macro_rules! rxc {
    ($($part:expr),+ $(,)?) => { rx!(&[$($part),+].concat()) };
}

fn start() -> &'static crate::rx::Rx {
    rxc!(LEAD, r"(?:(?:(?:open|launch|go to|ouvre)\s+|", PREP, r"\s+)?", NAMED_APP, r"(?:\s*,\s*|\s+)(?:(?:and|then|and then|et)\s+)?)?(?<verb>", VERB, r")\b\s*(?<rest>[\s\S]*)$")
}

fn confirm() -> &'static crate::rx::Rx {
    rx!(r"^(?:yes|yeah|yep|ok(?:ay)?|confirm|go ahead|oui|نعم|(?:(?:yes|yeah|ok(?:ay)?)[, ]+)?(?:please\s+)?(?:now\s+)?send(?: (?:it|that|the message|me a message|a message))?(?: to (?:him|her|them|myself))?(?: as i told (?:u|you))?(?: now| please)?)\s*[.!]*$")
}

/// "send it", "yes, send it now": an approval of the draft on the table, not a fresh request.
pub fn send_follow_up(text: &str) -> bool {
    !begins(text) && confirm().is_match(text.trim()) && rx!(r"\b(?:send|confirm)\b").is_match(text)
}

fn app_of(m: &crate::rx::M) -> String {
    let a = m.name("app").to_lowercase();
    if a.starts_with("whats") {
        "whatsapp".into()
    } else if a.ends_with("teams") {
        "teams".into()
    } else if a.ends_with("messenger") {
        "messenger".into()
    } else {
        a
    }
}

/// "whatsapp" → "WhatsApp", "slack" → "Slack".
pub fn display(app: &str) -> String {
    match app {
        "whatsapp" => "WhatsApp".into(),
        _ => app.chars().next().map_or(String::new(), |c| c.to_uppercase().collect::<String>() + &app[c.len_utf8()..]),
    }
}

/// A "#channel, Server" recipient: its name, and its server (`Some("")`: more than one given; `None`: none).
fn destination(recipient: &str) -> (String, Option<String>) {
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

fn no_server(name: &str) -> bool {
    name.starts_with('#') && destination(name).1.is_none_or(|s| s.trim().is_empty())
}

// an exact chat name, "myself", or "" when the words can't be one
fn name(raw: &str) -> String {
    let n = raw.trim().trim_end_matches(['.', '!', '?']).trim();
    if rx!(r"^(?:me|my\s*self[e]?|my own number|my own chat|moi[- ]même|moi|نفسي)$").is_match(n) {
        return "myself".into();
    }
    let bad = n.is_empty()
        || n.chars().count() > 100
        || n.chars().any(char::is_control)
        || n.ends_with('…')
        || rx!(r#"\b(and|or|everyone|here|them|him|her|it|me|also|then|to|instead|saying|please|myself)\b|[;&:<>"“”]|^[~]|^[@#]$"#).is_match(n)
        || no_server(n);
    if bad { String::new() } else { n.to_string() }
}

// the message's words exactly as given, without the quotes around them
fn literal(body: &str) -> String {
    let mut body = body.trim();
    let mut chars = body.chars();
    if let (Some(first), Some(last)) = (chars.next(), chars.next_back()) {
        if matches!((first, last), ('"', '"') | ('“', '”') | ('\'', '\'')) {
            body = &body[first.len_utf8()..body.len() - last.len_utf8()];
        }
    }
    if body.chars().any(|c| c.is_control() && c != '\r' && c != '\n') { String::new() } else { body.to_string() }
}

/// Does this line begin a message to someone ("send…", "tell Sam on Slack…")? Also keeps drafts out of launcher
/// search. "Tell me about Discord", "message history" and "text size" are not.
pub fn begins(text: &str) -> bool {
    let s = text.trim();
    if !s.chars().next().is_some_and(char::is_alphabetic) {
        return false;
    }
    let Some(m) = start().find(s) else { return false };
    if rxc!(LEAD, r"(?:tell\s+(?:me|us|a story)|message\s+history|text\s+size)\b").is_match(s) {
        return false;
    }
    if m.has("app") || rxc!(r"\b", APPS, r"\b").is_match(s) {
        return true;
    }
    rxc!(LEAD, r#"(?:(?:send|envoie)\s+(?:"#, NOUN, r#"\b|["“]|to\b)|(?:message|text|dm|msg|tell)\s+.+?(?:\s*:|\s+saying\b))"#).is_match(s)
}

fn say(reply: &str) -> Turn {
    Turn { reply: Some(reply.to_string()), ..Turn::default() }
}

fn review(draft: Draft) -> Turn {
    let app = display(&draft.app);
    let question = if draft.app.is_empty() {
        "Which messaging app should I use?".to_string()
    } else if draft.to.is_empty() {
        format!("Who should receive this on {app}? Give the exact chat name, or say “myself”.")
    } else if draft.body.is_empty() {
        format!("What should the message on {app} say?")
    } else if draft.web {
        format!("I can’t verify a recipient in {app} Web. Say “use {app}” to review it for the desktop app, or “cancel”.")
    } else {
        format!("Send to {} on {app}?\n\n{}\n\nReply “send it” to confirm, change a detail, or say “cancel”.", if draft.to == "myself" { "yourself" } else { &draft.to }, draft.body)
    };
    Turn { pending: Some(draft), send: None, reply: Some(question) }
}

const TWO_APPS: &str = "I found two apps. Please repeat the request with just one.";

fn begin(s: &str) -> Turn {
    let Some(st) = start().find(s) else { return say("Which app and recipient do you mean? Include the message you want to send.") };
    let mut app = app_of(&st);
    let mut web = st.has("web");
    let rest = st.name("rest").trim();
    // Quoted or short unquoted text before the destination, e.g. send "hi" to Mia via Signal.
    if let Some(first) = rxc!(r#"^(?<body>["“].+?["”]|[^\r\n:]+?)\s+to\s+(?<who>[^:\r\n]+?)(?:\s+"#, PREP, r"\s+", NAMED_APP, r")?$").find(rest) {
        let body = first.name("body");
        if !rxc!("^", NOUN, "$").is_match(body)
            && !rx!(r"\b(?:saying|that|disant|to)\b").is_match(body)
            && !rx!(r"^(?:a |the )?(?:file|photo|video|attachment|email|link|picture)\b").is_match(body)
            && !rxc!(r"\b", APPS, r"\b").is_match(body)
        {
            let named = app_of(&first);
            if !app.is_empty() && !named.is_empty() && app != named {
                return say(TWO_APPS);
            }
            if !named.is_empty() {
                app = named;
            }
            return review(Draft { app, to: name(first.name("who")), body: literal(body), web: web || first.has("web") });
        }
    }
    let split = rx!(r#"(?:\s*:\s*|\s+(?:saying|that says|that|disant|with the message|here is (?:it|the message))\s*:?\s*|\s+(?=["“]))"#).find(rest);
    let (mut target, body) = match &split {
        Some(m) => (rest[..m.start()].to_string(), literal(&rest[m.end()..])),
        None => (rest.to_string(), String::new()),
    };
    let cut = |text: &str, rx: &crate::rx::Rx| rx.replace_all(text, |_| String::new());
    // "a WhatsApp message to Sam", "a message on Teams to Sam", "Sam a Telegram message", and the usual trailing
    // "on <app>".
    target = cut(&target, rxc!("^", NOUN, r"\s+(?=", PREP, r"\s+", APPS, r"\b)"));
    target = cut(&target, rxc!(r"^(?:a|an)\s+(?=", APPS, r"\b)"));
    let platform = rxc!(r"\s+(?:a\s+)?", NAMED_APP, r"\s+", NOUN, "$")
        .find(&target)
        .or_else(|| rxc!(r"^(?:(?:", PREP, r"\s+)?", NAMED_APP, r"(?:\s+|$))|(?:\s+", PREP, r"\s+", NAMED_APP, r"\s*$)").find(&target))
        .map(|m| (app_of(&m), m.has("web"), m.start(), m.end()));
    if let Some((named, on_web, from, to)) = platform {
        if !app.is_empty() && app != named {
            return say(TWO_APPS);
        }
        app = named;
        web |= on_web;
        target = format!("{}{}", &target[..from], &target[to..]).trim().to_string();
    }
    target = cut(&target, rxc!("^", NOUN, r"(?:\s+|$)"));
    target = cut(&target, rx!(r"^(?:to|à)\s+"));
    target = cut(&target, rxc!(r"\s+", NOUN, r"(?:\s+here is it)?$"));
    if rx!(r"^(?:a |the )?(?:file|photo|attachment|video|email|picture)\b").is_match(&target) {
        return say("I can only send plain text here. Nothing was sent.");
    }
    review(Draft { app, to: name(&target), body, web })
}

/// "try again", "retry", "send it again".
fn is_retry(text: &str) -> bool {
    rxc!(PREFIX, r"(?:try (?:it )?again|retry|re-?try (?:it|that)|send (?:it )?again|do (?:it|that) again|réessaie|reessaie|réessaye|عاود)[.!?\s]*$").is_match(text)
}

const PREFIX: &str = r"^\s*(?:(?:please|can you|could you|would you|can u|could u|pls|peux-tu|tu peux)\s+)*";
const SCOPE_VERB: &str = r"(?:tell|message|text|msg|dm|send(?:\s+(?:a\s+)?(?:message|dm|text))?|reply|ping|envoie(?:r)?(?:\s+un\s+message)?|dis|sift|b3at)";
const SCOPE_APP: &str = r"(?<app>discord|whatsapp|teams|slack|telegram|signal|messenger|skype)";
const SCOPE_TO: &str = r"(?<to>[^:\r\n]{1,100}?)";
const SCOPE_IN: &str = r"(?:in|on|via|using|sur|dans|f)";
const SCOPE_BODY: &str = r#"(?:\s*:\s*|\s+(?:saying|that says|that|disant)\s+|\s+(?=["“]))(?<body>[\s\S]+)$"#;

/// The exact, single-turn form ("tell alex in discord: hello"): already an explicit send. `None` for anything less
/// exact (a vague recipient, no body, a file, a question).
pub fn parse(text: &str) -> Option<Message> {
    if !begins(text) {
        return None;
    }
    let formats = [
        rxc!(PREFIX, SCOPE_VERB, r"\s+(?:(?:to|à)\s+)?", SCOPE_TO, r"\s+", SCOPE_IN, r"\s+", SCOPE_APP, SCOPE_BODY),
        rxc!(PREFIX, SCOPE_VERB, r"\s+(?:", SCOPE_IN, r"\s+)?", SCOPE_APP, r"\s+(?:(?:to|à)\s+)?", SCOPE_TO, SCOPE_BODY),
        rxc!(PREFIX, r#"send\s+(?<body>["“].+["”])\s+to\s+"#, SCOPE_TO, r"\s+", SCOPE_IN, r"\s+", SCOPE_APP, r"\s*$"),
    ];
    let m = formats.iter().find_map(|f| f.find(text))?;
    let who = m.name("to").trim();
    let vague = who.is_empty()
        || who == "@"
        || who == "#"
        || who.starts_with('~')
        || who.chars().any(char::is_control)
        || who.ends_with('…')
        || rx!(r"\b(and|or|everyone|here|them|him|her|it|me|also|then)\b|[;&]").is_match(who)
        || no_server(who);
    if vague {
        return None;
    }
    let mut body = m.name("body").trim();
    let mut chars = body.chars();
    if let (Some(first), Some(last)) = (chars.next(), chars.next_back()) {
        if matches!((first, last), ('"', '"') | ('“', '”')) {
            body = &body[first.len_utf8()..body.len() - last.len_utf8()];
        }
    }
    if body.trim().is_empty() || body.chars().any(|c| c.is_control() && c != '\r' && c != '\n') {
        return None;
    }
    Some(Message { app: m.name("app").to_lowercase(), to: who.to_string(), body: body.to_string() })
}

/// One turn of the user's. `pending`: the draft the last turn left (never one from another session). `None`: these
/// words aren't about a message (an unrelated question or action ends the exchange).
pub fn read(text: &str, pending: Option<&Draft>) -> Option<Turn> {
    let s = text.trim();
    if let Some(p) = pending {
        if rx!(r"^(?:no|no thanks|cancel|stop|never mind|nevermind|forget it|don['’]?t send(?: it)?|annule|لا)[.!]*$").is_match(s) {
            return Some(say("Cancelled. Nothing was sent."));
        }
        if (confirm().is_match(s) && !begins(s) && !p.body.is_empty()) || is_retry(s) {
            if p.app.is_empty() || p.to.is_empty() || p.body.is_empty() || p.web || is_retry(s) {
                return Some(review(p.clone()));
            }
            return Some(Turn { send: Some(Message { app: p.app.clone(), to: p.to.clone(), body: p.body.clone() }), ..Turn::default() });
        }
        // While waiting for the literal body, "hello" or "play music" is text, not a greeting, an app command or
        // permission to send.
        if p.body.is_empty() && !p.app.is_empty() && !p.to.is_empty() && !s.starts_with('/') && !rx!(r"^(?:(?:no|actually)[, ]+|use |switch to |to |change |i meant )").is_match(s) {
            return Some(review(Draft { body: literal(s), ..p.clone() }));
        }
        let correction = rxc!(r"^(?:(?:no|actually|instead|sorry)[, ]+)?(?:not\s+", APPS, r"[, ]+)?(?:(?:it['’]?s|i meant|use|switch to|on|via|in)\s+)?", NAMED_APP, r"(?:\s+instead)?(?:(?:\s*[:,]\s*|\s+to\s+)(?<name>[^:\r\n]*))?[.!?]*$");
        if let Some(app) = correction.find(s).filter(|_| !start().is_match(s)) {
            let who = app.name("name").trim();
            return Some(review(Draft { app: app_of(&app), web: app.has("web"), to: if who.is_empty() { p.to.clone() } else { name(who) }, ..p.clone() }));
        }
        if let Some(who) = rx!(r"^(?:(?:no|actually)[, ]+)?(?:to\s+|recipient[: ]\s*|change (?:it|the recipient) to\s+|send (?:it|that) to\s+|i meant\s+)(?<who>.+)$").find(s) {
            let who = who.name("who").trim();
            return Some(review(match rxc!(r"\s+", PREP, r"\s+", NAMED_APP, r"\s*$").find(who) {
                Some(on) => Draft { app: app_of(&on), web: on.has("web"), to: name(&who[..on.start()]), ..p.clone() },
                None => Draft { to: name(who), ..p.clone() },
            }));
        }
        if let Some(edit) = rx!(r"^(?:say\b|make it say\b|change (?:the )?(?:text|message) to\b|message:|text:|body:)\s*(?<text>[\s\S]+)$").find(s) {
            return Some(review(Draft { body: literal(edit.name("text")), ..p.clone() }));
        }
    }
    if begins(s) {
        // The original exact, single-turn format is already an explicit send.
        if let Some(exact) = parse(s).filter(|m| !rx!(r"\b(?:my\s*self[e]?|a note|a message|web|a file)\b").is_match(&m.to)) {
            return Some(Turn { send: Some(exact), ..Turn::default() });
        }
        return Some(begin(s));
    }
    let Some(p) = pending else {
        return send_follow_up(s).then(|| say("I don’t have a current draft. Please give me the app, recipient and message."));
    };
    if s.is_empty() || s.starts_with('/') || rx!(r"^(?:what|why|how|where|when|who|open|play|search|launch|remind|show|find|hello|hey)\b").is_match(s) {
        return None;
    }
    if p.app.is_empty() {
        Some(review(p.clone()))
    } else if p.to.is_empty() {
        Some(review(Draft { to: name(s), ..p.clone() }))
    } else if p.body.is_empty() {
        Some(review(Draft { body: literal(s), ..p.clone() }))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft(app: &str, to: &str, body: &str) -> Draft {
        Draft { app: app.into(), to: to.into(), body: body.into(), web: false }
    }
    fn message(app: &str, to: &str, body: &str) -> Message {
        Message { app: app.into(), to: to.into(), body: body.into() }
    }
    fn pending(text: &str, p: Option<&Draft>) -> Option<Draft> {
        read(text, p).and_then(|t| t.pending)
    }
    fn sent(text: &str, p: Option<&Draft>) -> Option<Message> {
        read(text, p).and_then(|t| t.send)
    }

    // Pixo 2's own checks (tests\AiChecks\PrecisionChecks.cs), case for case
    #[test]
    fn exact_requests_are_explicit_sends() {
        let ask = "tell alex in discord : hello from the studio";
        assert_eq!(parse(ask), Some(message("discord", "alex", "hello from the studio")));
        assert_eq!(parse("please send a message to @Zoë on Discord: Bonjour 🙂\nça va?"), Some(message("discord", "@Zoë", "Bonjour 🙂\nça va?")));
        assert_eq!(parse("Message #work (Studio) on Discord: 10:02").map(|m| m.to).as_deref(), Some("#work (Studio)"));
        assert_eq!(parse("message alex in discord: play music on Spotify").map(|m| m.body).as_deref(), Some("play music on Spotify"));
        assert_eq!(parse("dm sam via slack: don't play this").map(|m| m.body).as_deref(), Some("don't play this"));
        for blocked in [&format!("don't {ask}"), &format!("draft: {ask}"), &format!("how do I {ask}"), "tell alex on Discord:", "tell #work in discord: hello", "tell him in discord: xyz", "tell Lee and Sam in discord: hi"] {
            assert_eq!(parse(blocked), None, "no implicit send: {blocked}");
        }
        assert_eq!(parse("tell alex on discord that I’ll arrive at 6:30").map(|m| m.body).as_deref(), Some("I’ll arrive at 6:30"));
        assert_eq!(parse("send “hey” to alex via discord").map(|m| m.body).as_deref(), Some("hey"));
        assert_eq!(parse("send a file to alex via discord"), None, "never turn a file into a text message");
        for q in ["tell me about Discord", "message history on Slack", "text size in Teams"] {
            assert!(!begins(q), "a question is not an outbound message: {q}");
        }
        assert!(is_retry("try again") && is_retry("please retry!") && !is_retry("try the soup again"));
    }

    #[test]
    fn a_conversation_fills_and_reviews_a_draft() {
        let note = read("open whatsapp and send to my selfe a note message here is it : early tomorrow", None).unwrap();
        assert_eq!((note.send.clone(), note.pending.clone()), (None, Some(draft("whatsapp", "myself", "early tomorrow"))), "self-note typo and opening clause");
        let changed = read("not discord its whatsapp: Sam Lee", note.pending.as_ref()).unwrap();
        assert_eq!((changed.send.clone(), changed.pending.clone()), (None, Some(draft("whatsapp", "Sam Lee", "early tomorrow"))), "a correction keeps the draft");
        let changed = changed.pending;
        let c = changed.as_ref();
        assert_eq!(sent("yes now send me a message to him as i told u", c), Some(message("whatsapp", "Sam Lee", "early tomorrow")));
        assert_eq!(sent("send it", None), None, "no confirmation across sessions");
        assert_eq!(read("cancel", c).map(|t| (t.send, t.pending)), Some((None, None)), "cancel drops the draft");
        assert_eq!(read("what is the weather?", c), None, "an unrelated question ends the exchange");
        assert_eq!(read("play a song", c), None, "an unrelated action ends the exchange");
        assert_eq!(pending("use Signal instead", c), Some(draft("signal", "Sam Lee", "early tomorrow")));
        assert_eq!(pending("say bring milk", c), Some(draft("whatsapp", "Sam Lee", "bring milk")));
        assert_eq!(pending("actually to Morgan", c), Some(draft("whatsapp", "Morgan", "early tomorrow")));
        assert_eq!(pending("send it to Jo on Slack", c), Some(draft("slack", "Jo", "early tomorrow")), "contact and platform together");

        let mut partial = pending("send a message", None);
        for answer in ["WhatsApp", "Sam", "See you at 10:30"] {
            partial = pending(answer, partial.as_ref());
        }
        assert_eq!(partial, Some(draft("whatsapp", "Sam", "See you at 10:30")), "details asked one at a time");
        assert_eq!(sent("send it", partial.as_ref()).map(|m| m.to).as_deref(), Some("Sam"));
        assert_eq!(pending("try again", partial.as_ref()), partial, "a retry reviews again, never resends");
    }

    #[test]
    fn every_app_and_word_order() {
        for app in ["discord", "whatsapp", "teams", "slack", "telegram", "signal", "messenger", "skype"] {
            let ask = format!("Can you open {app} and send a message to Alex saying meet at 8:15?");
            let d = pending(&ask, None);
            assert!(begins(&ask));
            assert_eq!(d, Some(draft(app, "Alex", "meet at 8:15?")), "natural request on {app}");
            assert_eq!(sent("send it", d.as_ref()), Some(message(app, "Alex", "meet at 8:15?")), "confirmation on {app}");
            assert_eq!(sent(&format!("send a message to Alex via {app}: hello"), None), Some(message(app, "Alex", "hello")), "explicit direct request on {app}");
            assert_eq!(pending(&format!("send hello to Alex on {app}"), None), Some(draft(app, "Alex", "hello")), "body first on {app}");
            assert_eq!(pending(&format!("open {app} and message Sam: play Mozart on Spotify"), None).map(|d| d.body).as_deref(), Some("play Mozart on Spotify"), "literal body on {app}");
        }
        for text in ["don't send a message to Alex on Telegram: hey", "how to send a message on slack", "open WhatsApp", "tell me about Discord", "play Message in a Bottle", "message history on Teams", "draft a message to Lin on Slack"] {
            assert_eq!(read(text, None), None, "no dispatch for {text}");
        }
        assert_eq!(sent("send a message on WhatsApp to Zoe: hello", None), Some(message("whatsapp", "Zoe", "hello")));
        assert!(!send_follow_up("send a message") && send_follow_up("send it"), "a fresh message is not a confirmation");
        for phrase in ["send a WhatsApp message to Zoe saying hello", "send Zoe a WhatsApp message: hello", "can u open WhatsApp and send Zoe a message saying hello"] {
            assert_eq!(pending(phrase, None), Some(draft("whatsapp", "Zoe", "hello")), "word order: {phrase}");
        }
        assert_eq!(pending("play music", Some(&draft("telegram", "Zoe", ""))).map(|d| d.body).as_deref(), Some("play music"), "a body answer can't run a PC action");
        assert_eq!(pending("open Teams and tell Alex saying talk to Sam", None), Some(draft("teams", "Alex", "talk to Sam")), "a name in the body is not the recipient");
        let web = pending("open WhatsApp Web and send to Alex: hello", None).unwrap();
        assert!(web.web && sent("yes", Some(&web)).is_none(), "no silent switch from web to desktop");
        assert_eq!((display("whatsapp"), display("slack"), display("")), ("WhatsApp".into(), "Slack".into(), String::new()));
        assert_eq!(destination("#work (Studio)"), ("#work".into(), Some("Studio".into())));
        assert_eq!(destination("#work"), ("#work".into(), None));
    }
}
