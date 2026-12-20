//! One short-lived, local exchange about a message to send. Only the user's own turns can fill these fields. A
//! clarification or correction always shows a fresh preview before it can be sent. All instant; no model involved.

use crate::guard;
use crate::rx::Caps;
use crate::scope::{self, Message};
use crate::util::{len, rx};

/// The message being put together.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Draft {
    pub app: String,
    pub to: String,
    pub body: String,
    /// The user named the app's web version (no recipient can be verified there).
    pub web: bool,
}

/// What one user turn did to the exchange: a draft to keep waiting on (`pending`), a confirmed message to send
/// now (`send`), and what to tell the user (`reply`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Turn {
    pub pending: Option<Draft>,
    pub send: Option<Message>,
    pub reply: Option<String>,
}

const APPS: &str = r"(?:whats\s*app|discord|(?:microsoft\s+)?teams|slack|telegram|signal|(?:facebook\s+)?messenger|skype)";
const PREP: &str = r"(?:on|in|via|using|through|over|sur|dans|f)";
const VERB: &str = r"(?:send|message|text|msg|dm|tell|ping|reply|envoie|envoyer|dis|sift|b3at)";
const NOUN: &str = r"(?:(?:a|an|the|un|une)\s+)?(?:note(?:\s+message)?|message|msg|text|dm)";
const LEAD: &str = r"^(?:(?:(?:hey|yo)(?:\s+pixo)?[ ,]+|please\s+|pls\s+|(?:can|could|would|will)\s+(?:you|u)\s+|i\s+(?:want|need)\s+(?:you|u)\s+to\s+|peux-tu\s+|tu peux\s+))*";

fn named_app() -> String {
    format!(r"(?<app>{APPS})\b(?<web>\s+web)?")
}

fn start() -> &'static crate::rx::Rx {
    rx!(format!(r"{LEAD}(?:(?:(?:open|launch|go to|ouvre)\s+|{PREP}\s+)?{}(?:\s*,\s*|\s+)(?:(?:and|then|and then|et)\s+)?)?(?<verb>{VERB})\b\s*(?<rest>[\s\S]*)$", named_app()))
}

fn confirm() -> &'static crate::rx::Rx {
    rx!(r"^(?:yes|yeah|yep|ok(?:ay)?|confirm|go ahead|oui|نعم|(?:(?:yes|yeah|ok(?:ay)?)[, ]+)?(?:please\s+)?(?:now\s+)?send(?: (?:it|that|the message|me a message|a message))?(?: to (?:him|her|them|myself))?(?: as i told (?:u|you))?(?: now| please)?)\s*[.!]*$")
}

/// "send it", "yes send" and the like, with no draft being started in the same breath.
pub fn send_follow_up(text: &str) -> bool {
    !begins(text) && confirm().is_match(text.trim()) && rx!(r"\b(?:send|confirm)\b").is_match(text)
}

fn app_of(m: &Caps) -> String {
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

/// An app's name as shown to the user ("whatsapp" → "WhatsApp").
pub fn display(app: &str) -> String {
    match app {
        "whatsapp" => "WhatsApp".into(),
        _ => {
            let mut c = app.chars();
            c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
        }
    }
}

fn name(name: &str) -> String {
    let name = name.trim().trim_end_matches(['.', '!', '?']).trim();
    if rx!(r"^(?:me|my\s*self[e]?|my own number|my own chat|moi[- ]même|moi|نفسي)$").is_match(name) {
        return "myself".into();
    }
    if name.is_empty()
        || len(name) > 100
        || name.chars().any(char::is_control)
        || name.ends_with('…')
        || rx!(r#"\b(and|or|everyone|here|them|him|her|it|me|also|then|to|instead|saying|please|myself)\b|[;&:<>"“”]|^[~]|^[@#]$"#).is_match(name)
        || (name.starts_with('#') && guard::destination(name).1.is_none_or(|s| s.trim().is_empty()))
    {
        return String::new();
    }
    name.to_string()
}

fn literal(body: &str) -> String {
    let body = scope::unquote(body.trim(), true);
    if body.chars().any(|c| c.is_control() && c != '\r' && c != '\n') {
        String::new()
    } else {
        body.to_string()
    }
}

/// Does this text start a message to someone? (This predicate also keeps drafts out of launcher search providers.)
pub fn begins(text: &str) -> bool {
    let s = text.trim();
    if !s.chars().next().is_some_and(char::is_alphabetic) {
        return false;
    }
    let Some(m) = start().find(s) else { return false };
    if rx!(format!(r"{LEAD}(?:tell\s+(?:me|us|a story)|message\s+history|text\s+size)\b")).is_match(s) {
        return false;
    }
    if m.has("app") || rx!(format!(r"\b{APPS}\b")).is_match(s) {
        return true;
    }
    rx!(format!(r#"{LEAD}(?:(?:send|envoie)\s+(?:{NOUN}\b|["“]|to\b)|(?:message|text|dm|msg|tell)\s+.+?(?:\s*:|\s+saying\b))"#)).is_match(s)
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

fn say(text: &str) -> Turn {
    Turn { reply: Some(text.to_string()), ..Default::default() }
}

fn begin(s: &str) -> Turn {
    let Some(st) = start().find(s) else { return say("Which app and recipient do you mean? Include the message you want to send.") };
    let mut app = app_of(&st);
    let mut web = st.has("web");
    let rest = st.name("rest").trim();
    // Quoted or short unquoted text before the destination, e.g. send "hi" to Mia via Signal.
    let first = rx!(format!(r#"^(?<body>["“].+?["”]|[^\r\n:]+?)\s+to\s+(?<who>[^:\r\n]+?)(?:\s+{PREP}\s+{})?$"#, named_app())).find(rest);
    if let Some(first) = first {
        let body = first.name("body");
        if !rx!(format!("^{NOUN}$")).is_match(body)
            && !rx!(r"\b(?:saying|that|disant|to)\b").is_match(body)
            && !rx!(r"^(?:a |the )?(?:file|photo|video|attachment|email|link|picture)\b").is_match(body)
            && !rx!(format!(r"\b{APPS}\b")).is_match(body)
        {
            let named = app_of(&first);
            if !app.is_empty() && !named.is_empty() && app != named {
                return say("I found two apps. Please repeat the request with just one.");
            }
            if !named.is_empty() {
                app = named;
            }
            return review(Draft { app, to: name(first.name("who")), body: literal(body), web: web || first.has("web") });
        }
    }
    let split = rx!(r#"(?:\s*:\s*|\s+(?:saying\s+this\s*(?=:)|saying|that says|that|disant|with the message|here is (?:it|the message))\s*:?\s*|\s+(?=["“]))"#).find(rest);
    let mut target = split.as_ref().map_or(rest, |m| &rest[..m.start()]).to_string();
    let body = split.as_ref().map_or(String::new(), |m| literal(&rest[m.end()..]));
    // "a WhatsApp message to Sam", "a message on Teams to Sam",
    // "Sam a Telegram message", and the usual trailing "on <app>".
    target = rx!(format!(r"^{NOUN}\s+(?={PREP}\s+{APPS}\b)")).replace(&target, "");
    target = rx!(format!(r"^(?:a|an)\s+(?={APPS}\b)")).replace(&target, "");
    let platform = rx!(format!(r"\s+(?:a\s+)?{}\s+{NOUN}$", named_app()))
        .find(&target)
        .or_else(|| rx!(format!(r"^(?:(?:{PREP}\s+)?{0}(?:\s+|$))|(?:\s+{PREP}\s+{0}\s*$)", named_app())).find(&target))
        .map(|m| (app_of(&m), m.has("web"), m.start(), m.end()));
    if let Some((named, named_web, from, to)) = platform {
        if !app.is_empty() && app != named {
            return say("I found two apps. Please repeat the request with just one.");
        }
        app = named;
        web |= named_web;
        target = format!("{}{}", &target[..from], &target[to..]).trim().to_string();
    }
    target = rx!(format!(r"^{NOUN}(?:\s+|$)")).replace(&target, "");
    target = rx!(r"^(?:to|à)\s+").replace(&target, "");
    target = rx!(format!(r"\s+{NOUN}(?:\s+here is it)?$")).replace(&target, "");
    if rx!(r"^(?:a |the )?(?:file|photo|attachment|video|email|picture)\b").is_match(&target) {
        return say("I can only send plain text here. Nothing was sent.");
    }
    review(Draft { app, to: name(&target), body, web })
}

/// Reads one user turn. `pending`: the draft still waiting for a detail or a confirmation (the caller forgets it
/// after ten minutes). `None`: this turn isn't about a message, the chat goes on as usual.
pub fn read(text: &str, pending: Option<&Draft>) -> Option<Turn> {
    let s = text.trim();
    if let Some(p) = pending {
        if rx!(r"^(?:no|no thanks|cancel|stop|never mind|nevermind|forget it|don['’]?t send(?: it)?|annule|لا)[.!]*$").is_match(s) {
            return Some(say("Cancelled. Nothing was sent."));
        }
        if (confirm().is_match(s) && !begins(s) && !p.body.is_empty()) || scope::is_retry(s) {
            if p.app.is_empty() || p.to.is_empty() || p.body.is_empty() || p.web || scope::is_retry(s) {
                return Some(review(p.clone()));
            }
            return Some(Turn { send: Some(Message { app: p.app.clone(), to: p.to.clone(), body: p.body.clone() }), ..Default::default() });
        }
        // While waiting for the literal body, "hello" or "play music" is text,
        // not a greeting, an app command or permission to send.
        if p.body.is_empty() && !p.app.is_empty() && !p.to.is_empty() && !s.starts_with('/') && !rx!(r"^(?:(?:no|actually)[, ]+|use |switch to |to |change |i meant )").is_match(s) {
            return Some(review(Draft { body: literal(s), ..p.clone() }));
        }
        // A platform-only answer completes the current draft. In particular
        // "send it on Discord" must not start a new message addressed to "it".
        if let Some(choice) = rx!(format!(
            r"^(?:(?:please|pls|actually)[, ]+)?(?:(?:send (?:it|that|the message) (?:on|via|in|using)|use|switch to|on|using|via|in|through|sur|avec|utilise|the app is|i choose)\s+)?{}(?:\s+(?:instead|app|desktop))?(?:[, ]+(?:please|pls|svp))?[.!?]*$",
            named_app()
        )).find(s) {
            return Some(review(Draft { app: app_of(&choice), web: choice.has("web"), ..p.clone() }));
        }
        let correction = rx!(format!(
            r"^(?:(?:no|actually|instead|sorry)[, ]+)?(?:not\s+{APPS}[, ]+)?(?:(?:it['’]?s|i meant|use|switch to|on|via|in)\s+)?{}(?:\s+instead)?(?:(?:\s*[:,]\s*|\s+to\s+)(?<name>[^:\r\n]*))?[.!?]*$",
            named_app()
        ));
        if let Some(app) = correction.find(s).filter(|_| !start().is_match(s)) {
            let named = app.name("name").trim();
            return Some(review(Draft { app: app_of(&app), web: app.has("web"), to: if named.is_empty() { p.to.clone() } else { name(named) }, ..p.clone() }));
        }
        if let Some(who) = rx!(r"^(?:(?:no|actually)[, ]+)?(?:to\s+|recipient[: ]\s*|change (?:it|the recipient) to\s+|send (?:it|that) to\s+|i meant\s+)(?<who>.+)$").find(s) {
            let named = who.name("who").trim();
            if let Some(on) = rx!(format!(r"\s+{PREP}\s+{}\s*$", named_app())).find(named) {
                return Some(review(Draft { app: app_of(&on), web: on.has("web"), to: name(&named[..on.start()]), ..p.clone() }));
            }
            return Some(review(Draft { to: name(named), ..p.clone() }));
        }
        if let Some(edit) = rx!(r"^(?:say\b|make it say\b|change (?:the )?(?:text|message) to\b|message:|text:|body:)\s*(?<text>[\s\S]+)$").find(s) {
            return Some(review(Draft { body: literal(edit.name("text")), ..p.clone() }));
        }
    }
    if begins(s) {
        // The original exact, single-turn format is already an explicit send.
        if let Some(exact) = scope::parse(s).filter(|m| !rx!(r"\b(?:my\s*self[e]?|a note|a message|web|a file)\b").is_match(&m.to)) {
            return Some(Turn { send: Some(exact), ..Default::default() });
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
        return Some(review(p.clone()));
    }
    if p.to.is_empty() {
        return Some(review(Draft { to: name(s), ..p.clone() }));
    }
    if p.body.is_empty() {
        return Some(review(Draft { body: literal(s), ..p.clone() }));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saying_this_colon_is_a_separator() {
        let m = read("send a message to lex in discord saying this : hello there", None).unwrap().send.unwrap();
        assert_eq!((m.to.as_str(),m.app.as_str(),m.body.as_str()), ("lex","discord","hello there"));
    }

    fn draft(app: &str, to: &str, body: &str) -> Draft {
        Draft { app: app.into(), to: to.into(), body: body.into(), web: false }
    }

    #[test]
    fn begins_only_on_real_message_requests() {
        for yes in ["send a message to Sam", "tell Sam on Discord I'm late", "open WhatsApp and message Mia", "message Tom: hello", "send \"hi\" to Mia via Signal", "dm sam on slack"] {
            assert!(begins(yes), "{yes}");
        }
        for no in ["tell me a joke", "message history", "make the text size bigger", "send the report", "what's up", "", "/key", "text me"] {
            assert!(!begins(no), "{no}");
        }
    }

    #[test]
    fn a_draft_is_built_then_reviewed_then_sent() {
        let t = read("send a WhatsApp message to Sam", None).expect("a turn");
        assert_eq!(t.pending, Some(draft("whatsapp", "Sam", "")));
        assert_eq!(t.reply.as_deref(), Some("What should the message on WhatsApp say?"));
        let t = read("hello there", t.pending.as_ref()).expect("the body");
        assert_eq!(t.pending, Some(draft("whatsapp", "Sam", "hello there")));
        assert_eq!(t.reply.as_deref(), Some("Send to Sam on WhatsApp?\n\nhello there\n\nReply “send it” to confirm, change a detail, or say “cancel”."));
        let sent = read("send it", t.pending.as_ref()).expect("confirmed");
        assert_eq!(sent.send, Some(Message { app: "whatsapp".into(), to: "Sam".into(), body: "hello there".into() }));
        assert_eq!(read("cancel", t.pending.as_ref()).and_then(|t| t.reply).as_deref(), Some("Cancelled. Nothing was sent."));
    }

    #[test]
    fn choosing_the_app_keeps_the_recipient_and_literal_message() {
        let first = read("Send a message to Lex saying are you there?", None).unwrap().pending.unwrap();
        assert_eq!(first, draft("", "Lex", "are you there?"));
        for answer in ["Discord", "Discord please", "use Discord", "send it on Discord", "via Discord", "sur Discord", "Discord, pls"] {
            let next = read(answer, Some(&first)).unwrap();
            assert_eq!(next.pending, Some(draft("discord", "Lex", "are you there?")), "{answer}");
            assert!(next.send.is_none());
        }
    }

    #[test]
    fn corrections_show_a_fresh_preview() {
        let p = draft("whatsapp", "Sam", "hi");
        assert_eq!(read("actually use Telegram", Some(&p)).and_then(|t| t.pending), Some(draft("telegram", "Sam", "hi")));
        assert_eq!(read("to Mia Lee", Some(&p)).and_then(|t| t.pending), Some(draft("whatsapp", "Mia Lee", "hi")));
        assert_eq!(read("say see you at 5", Some(&p)).and_then(|t| t.pending), Some(draft("whatsapp", "Sam", "see you at 5")));
        assert_eq!(read("send it to Tom on Signal", Some(&p)).and_then(|t| t.pending), Some(draft("signal", "Tom", "hi")));
        assert_eq!(read("what time is it", Some(&p)), None);
        let retry = read("try again", Some(&p)).expect("a preview, not a send");
        assert!(retry.send.is_none() && retry.pending == Some(p));
    }

    #[test]
    fn shapes_of_a_first_request() {
        assert_eq!(read("send hi to Mia via Signal", None).and_then(|t| t.pending), Some(draft("signal", "Mia", "hi")));
        assert_eq!(read("send \"hi\" to Mia via Signal", None).and_then(|t| t.send), Some(Message { app: "signal".into(), to: "Mia".into(), body: "hi".into() }));
        assert_eq!(read("message me on telegram: buy milk", None).and_then(|t| t.pending), Some(draft("telegram", "myself", "buy milk")));
        assert_eq!(read("send a message to Sam", None).and_then(|t| t.reply).as_deref(), Some("Which messaging app should I use?"));
        assert_eq!(read("send a message on discord", None).and_then(|t| t.reply).as_deref(), Some("Who should receive this on Discord? Give the exact chat name, or say “myself”."));
        assert_eq!(read("send a file to Sam on discord", None).and_then(|t| t.reply).as_deref(), Some("I can only send plain text here. Nothing was sent."));
        assert_eq!(read("open discord and send hi to Sam on slack", None).and_then(|t| t.reply).as_deref(), Some("I found two apps. Please repeat the request with just one."));
        let web = read("send a message on WhatsApp Web to Sam: hi", None).expect("a turn");
        assert!(web.pending.as_ref().is_some_and(|d| d.web) && web.reply.is_some_and(|r| r.starts_with("I can’t verify a recipient in WhatsApp Web.")));
        // the exact single-sentence form is already an explicit send
        assert_eq!(read("tell Sam on Discord: I'm late", None).and_then(|t| t.send), Some(Message { app: "discord".into(), to: "Sam".into(), body: "I'm late".into() }));
        assert_eq!(read("send it", None).and_then(|t| t.reply).as_deref(), Some("I don’t have a current draft. Please give me the app, recipient and message."));
        assert_eq!(read("hello", None), None);
    }
}
