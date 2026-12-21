//! Reading a notification's words (Pixo 2's AlertStory, AlertCard and AlertTidy, without their drawing): tidy text,
//! who wrote it and where, whether it's for you, urgent, an offer, a sign-in code, a link, or one of Windows' wordy
//! alerts that has a short form. All instant, no I/O.

use crate::rx::{rx, rxs, Rx};

/// What kind of sender a notification has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SenseKind {
    #[default]
    App,
    Person,
    Group,
    Promo,
}

/// Who, where, and what kind of message a notification is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sense {
    pub kind: SenseKind,
    pub sender: String,
    pub group: Option<String>,
    pub text: String,
    pub mention: bool,
    pub urgent: bool,
    pub join_url: Option<String>,
    pub link: Option<String>,
}

// Browser attribution is for display and manual handoff only. Never trust a
// notification label to select an editor, account, or destination for sending.
const SITES: &[(&str, &str, &str)] = &[
    ("discord.com", "Discord", "https://discord.com/channels/@me"),
    ("canary.discord.com", "Discord", "https://discord.com/channels/@me"),
    ("ptb.discord.com", "Discord", "https://discord.com/channels/@me"),
    ("teams.microsoft.com", "Teams", "https://teams.microsoft.com/"),
    ("teams.live.com", "Teams Live", "https://teams.live.com/"),
    ("teams.cloud.microsoft", "Teams", "https://teams.cloud.microsoft/"),
    ("web.whatsapp.com", "WhatsApp", "https://web.whatsapp.com/"),
    ("messenger.com", "Messenger", "https://www.messenger.com/"),
    ("web.telegram.org", "Telegram", "https://web.telegram.org/"),
    ("slack.com", "Slack", "https://app.slack.com/"),
    ("instagram.com", "Instagram", "https://www.instagram.com/direct/inbox/"),
    ("messages.google.com", "Messages", "https://messages.google.com/web/"),
    ("mail.google.com", "Gmail", "https://mail.google.com/"),
    ("outlook.office.com", "Outlook", "https://outlook.office.com/"),
    ("outlook.live.com", "Outlook Live", "https://outlook.live.com/"),
];

pub fn web_chat_url(app: &str) -> Option<&'static str> {
    let (service, _) = app.split_once(" · Web · ")?;
    SITES.iter().find(|(_, label, _)| *label == service).map(|(_, _, url)| *url)
}

pub fn web_chat(app: &str) -> bool {
    web_chat_url(app).is_some()
}

pub(crate) fn browser_of(app: &str) -> Option<&str> {
    app.split_once(" · Web · ").map(|(_, browser)| browser)
}

pub(crate) fn browser_name(app: &str) -> bool {
    matches!(app.trim().to_ascii_lowercase().as_str(), "google chrome" | "chrome" | "microsoft edge" | "edge" |
        "firefox" | "mozilla firefox" | "brave" | "opera" | "opera gx" | "vivaldi" | "arc" |
        "brave browser" | "librewolf" | "zen browser" | "chrome beta" | "google chrome beta" |
        "brave beta" | "brave nightly" | "chromium" | "firefox nightly" | "microsoft edge canary" |
        "google chrome canary" | "microsoft edge beta" | "microsoft edge dev" | "firefox developer edition")
}

pub(crate) fn attributed_chat(app: &str, texts: &mut Vec<String>) -> Option<String> {
    if !browser_name(app) {
        return None;
    }
    // Only a separate browser footer may identify the site. A link in a
    // two-line notification or arbitrary text inside a message is not evidence.
    if texts.iter().filter(|s| !s.trim().is_empty()).take(3).count() < 3 { return None; }
    let index = texts.iter().rposition(|s| !s.trim().is_empty())?;
    let footer = texts[index].trim().to_ascii_lowercase();
    // Some shells put the browser label alongside the origin. Accept
    // only the actual browser and keep matching the whole remaining host.
    let label = app.trim().to_ascii_lowercase();
    let origin = [" • ", " · ", " - ", " via "].iter().find_map(|sep| {
        let (left, right) = footer.split_once(sep)?;
        if right == label { Some(left) } else if left == label { Some(right) } else { None }
    }).unwrap_or(&footer);
    let host = origin.strip_prefix("https://").unwrap_or(origin).trim_end_matches('/');
    let host = host.strip_prefix("www.").unwrap_or(host);
    let (_, service, _) = SITES.iter().find(|(site, _, _)| host == *site ||
        (*site == "slack.com" && host.strip_suffix(".slack.com").is_some_and(|workspace|
            !workspace.is_empty() && workspace.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))))?;
    texts.truncate(index);
    Some(format!("{service} · Web · {app}"))
}

const MESSENGERS: &[&str] = &["whatsapp", "telegram", "discord", "teams", "slack", "messenger", "signal", "instagram", "skype", "phone link", "your phone", "messages", "line", "viber", "wechat", "snapchat"];

/// A messaging app, by its name. Instant.
pub fn is_messenger(app: &str) -> bool {
    let a = app.to_lowercase();
    MESSENGERS.iter().any(|m| a.contains(m))
}

/// Messages from people (chats, mail): shown word for word, never sent anywhere. Instant.
pub fn is_personal(app: &str) -> bool {
    rx!(r"whatsapp|telegram|discord|signal|messenger|instagram|teams|slack|skype|mail|outlook|gmail|thunderbird|sms|messages|phone link|lien avec votre t[ée]l[ée]phone|your phone|wechat|line|viber|snapchat|facebook|x\.com|twitter|reddit").is_match(app)
}

/// "Microsoft Teams (work)" → "teams": the short key calls and chats know an app by; other apps: their name, lower case. Instant.
pub fn chat_app_key(app: &str) -> String {
    let a = app.to_lowercase();
    for k in ["discord", "slack", "teams", "whatsapp", "telegram", "signal", "messenger", "zoom", "skype"] {
        if a.contains(k) {
            return k.to_string();
        }
    }
    a
}

fn links() -> &'static Rx {
    rx!(r"https?://(?:www\.)?([^/\s]+)\S*")
}

/// Text ready to show: a link is its site, line breaks become " · ", runs of spaces one space. Instant.
pub fn clean(s: &str) -> String {
    if s.trim().is_empty() {
        return String::new();
    }
    let s = links().replace_all(s, |m| m.get(1).unwrap_or("").to_string());
    let s = s.replace('\r', " ").replace('\n', " · ");
    rx!(r"\s+").replace_all(&s, |_| " ".into()).trim_matches(|c| c == ' ' || c == '·').to_string()
}

/// Cut at a word, near `max` characters, with "…". Instant.
pub fn short(s: &str, max: usize) -> String {
    let c: Vec<char> = s.chars().collect();
    if c.len() <= max {
        return s.to_string();
    }
    let cut = (0..=max).rev().find(|&i| c[i] == ' ');
    let keep = match cut {
        Some(i) if (i as f64) > max as f64 * 0.6 => i,
        _ => max,
    };
    let head: String = c[..keep].iter().collect();
    head.trim_end_matches([' ', ',', '·', '-']).to_string() + "…"
}

/// A sign-in code in the text ("Your code: 482913", "482 913 is your code", "G-482913 is your Google verification
/// code"), digits only; never an order number, a year, a price or a time. Instant.
pub fn find_code(text: &str) -> Option<String> {
    if let Some(m) = rx!(r"\b[A-Z]{1,3}-(\d{4,8})\b(?=.{0,60}\b(?:code|otp|verification|login|sign[- ]?in|passcode)\b)").find(text) {
        return m.get(1).map(str::to_string);
    }
    let m = rx!(r"\b(?:code|otp|passcode|pin|verification|security code|login code|one[- ]time password|code de v[ée]rification|c[óo]digo|كود|رمز)\b\D{0,24}?(?<![\d#$€£])(\d{3}[ -]\d{3}|\d{4,8})(?![\d\-/:.,%])")
        .find(text)
        .or_else(|| rx!(r"(?<![\d#$€£\-/:.,])(\d{3}[ -]\d{3}|\d{4,8})(?![\d\-/:.,%])\s+(?:is your|is the|est votre|est ton|es tu|هو)\b").find(text))?;
    let (from, to) = m.span(1)?;
    let before: Vec<char> = text[..from].chars().collect();
    let before: String = before[before.len().saturating_sub(14)..].iter().collect();
    if rx!(r"(order|commande|invoice|facture|tracking|suivi|ticket|n°|no\.|#|ref)\W{0,3}$").is_match(&before) {
        return None;
    }
    let code: String = text[from..to].chars().filter(|c| *c != ' ' && *c != '-').collect();
    if code.len() == 4 && code.parse::<u32>().is_ok_and(|y| (1990..=2099).contains(&y)) {
        return None; // a year
    }
    Some(code)
}

fn escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if r"\.+*?()[]{}|^$".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn trim_link(s: &str) -> String {
    s.trim_end_matches(['.', ',', ')']).to_string()
}

/// Who, where and what kind (see [`Sense`]). `raw_*` are the notification's words as they came, `title`/`body` the
/// cleaned ones; `my_name` is the user's first name when known ("it's for you"). Instant.
pub fn sense(app: &str, raw_title: &str, raw_body: &str, title: &str, body: &str, my_name: Option<&str>) -> Sense {
    let raw_all = format!("{raw_title} {raw_body}");
    let join = rx!(r"https?://(?:[\w-]+\.)*(?:teams\.microsoft\.com/l/meetup|teams\.live\.com/meet|zoom\.us/(?:j|my|w)/|meet\.google\.com/|[\w-]+\.webex\.com/)\S*").find(&raw_all).map(|m| trim_link(m.text()));
    let link = if join.is_none() { rx!(r"https?://\S+").find(&raw_all).map(|m| trim_link(m.text())) } else { None };
    let all = format!("{title} {body}");
    let urgent = rx!(r"\b(urgent|asap|emergency|important|call me|right now|immediately|urgente|dringend|imm[ée]diatement|tout de suite|ahora mismo)\b|!!!").is_match(&all);
    let mention = rx!(r"\b(mentioned you|replied to you|tagged you|vous a mentionn[ée]|t.a mentionn[ée]|te mencion[óo]|hat dich erw[äa]hnt)\b|(?<![\w@])@(here|everyone|channel)\b").is_match(&all)
        || my_name.is_some_and(|me| me.trim().chars().count() >= 2 && Rx::new(&format!(r"(^|[\s@,]){}\b", escape(me.trim()))).is_match(body));
    let promo_words = rx!(r"(\d{1,2}\s?%\s?(off|de r[ée]duction|de descuento|rabatt)|\b(sale|deal of|special offer|limited time|discount|coupon|promo(code)?|newsletter|unsubscribe|free shipping|black friday|cyber monday|soldes|r[ée]duction|offre sp[ée]ciale|oferta|descuento|angebot)\b)").is_match(&all);

    if !is_messenger(app) {
        let kind = if promo_words && !urgent { SenseKind::Promo } else { SenseKind::App };
        return Sense { kind, sender: title.to_string(), group: None, text: body.to_string(), mention, urgent, join_url: join, link };
    }

    // a messaging app: a person, or someone in a group / channel
    let (mut sender, mut text, mut group) = (title.to_string(), body.to_string(), None);
    if let Some(m) = rxs!(r"^(?<who>[^()\[\]]{1,40}?)\s*[\(\[](?<where>[^)\]]{1,48})[\)\]]$").find(title) {
        sender = m.name("who").trim().to_string();
        group = Some(m.name("where").trim().to_string());
    } else if let Some(m) = rxs!(r"^(?<who>.{1,40}?)\s+(?:in|@|on|dans|en)\s+(?<where>#?.{1,40})$").find(title).filter(|m| m.name("where").chars().count() > 1) {
        sender = m.name("who").trim().to_string();
        group = Some(m.name("where").trim().to_string());
    } else if let Some(m) = rxs!(r"^~?\s*(?<who>[^:\d][^:]{0,30}):\s+(?<text>.+)$").find(body).filter(|m| m.name("who").split(' ').count() <= 4) {
        group = Some(title.to_string());
        sender = m.name("who").trim().to_string();
        text = m.name("text").trim().to_string();
    }
    if let Some(g) = &group {
        if g.contains(',') {
            group = Some(g.split(',').next().unwrap_or("").trim().to_string()); // "#general, Server" → "#general"
        }
    }
    let promo = promo_words && !urgent && group.is_none() && !mention;
    let kind = if promo { SenseKind::Promo } else if group.is_some() { SenseKind::Group } else { SenseKind::Person };
    Sense { kind, sender, group, text, mention, urgent, join_url: join, link }
}

/// Two letters for a person's avatar ("Alex Martin" → "AM"). Instant.
pub fn initials(name: &str) -> String {
    let plain = rx!(r"[^\p{L}\p{N}\s]").replace_all(name, |_| " ".into());
    let parts: Vec<Vec<char>> = plain.split(' ').filter(|p| !p.is_empty()).map(|p| p.chars().collect()).collect();
    let Some(first) = parts.first() else { return "?".into() };
    let mut out = String::from(first[0]);
    if parts.len() > 1 {
        out.push(parts[parts.len() - 1][0]);
    } else if first.len() > 1 {
        out.push(first[1]);
    }
    out.to_uppercase()
}

/// A person's own colour (r, g, b): picked from their name, the same every time, bright enough on black. Instant.
pub fn person_color(name: &str) -> (u8, u8, u8) {
    let mut h: u32 = 2166136261;
    for c in name.to_lowercase().encode_utf16() {
        h = (h ^ c as u32).wrapping_mul(16777619);
    }
    let (hue, s, v) = ((h % 360) as f64 / 360.0, 0.62, 0.86);
    let i = (hue * 6.0).floor();
    let f = hue * 6.0 - i;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - f * s), v * (1.0 - (1.0 - f) * s));
    let (r, g, b) = match i as i32 % 6 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    ((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8)
}

/// Brand colours of common apps (their icons are often too dark or too grey to pick one from). Instant.
pub fn brand_color(app: &str) -> Option<(u8, u8, u8)> {
    const BRANDS: &[(&str, u32)] = &[
        ("discord", 0x5865F2), ("whatsapp", 0x25D366), ("telegram", 0x2AABEE), ("teams", 0x7B83EB), ("slack", 0xE01E5A), ("outlook", 0x1E90FF),
        ("gmail", 0xEA4335), ("mail", 0x1E90FF), ("spotify", 0x1ED760), ("steam", 0x66C0F4), ("messenger", 0x0084FF), ("instagram", 0xE1306C),
        ("signal", 0x3A76F0), ("zoom", 0x2D8CFF), ("skype", 0x00AFF0), ("calendar", 0xFF9F0A), ("github", 0xA371F7), ("chrome", 0x4C8BF5),
        ("edge", 0x2EB8E6), ("brave", 0xFB542B), ("firefox", 0xFF7A18), ("xbox", 0x10C010), ("epic", 0xE6E6E6), ("riot", 0xFF4655),
        ("security", 0x30D158), ("defender", 0x30D158),
    ];
    let a = app.to_lowercase();
    BRANDS.iter().find(|(k, _)| a.contains(k)).map(|(_, c)| ((c >> 16) as u8, (c >> 8) as u8, *c as u8))
}

/// Words that mean "something went wrong" (English, French, Spanish). Instant.
pub fn sounds_like_failure(text: &str) -> bool {
    const WORDS: &[&str] = &[
        "fail", "error", "incorrect", "invalid", "wrong password", "denied", "couldn't", "could not", "unable to", "échec", "échoué", "erreur", "refusé",
        "impossible de", "fallo", "falló", "no se pudo", "denegado", "contraseña incorrecta",
    ];
    let t = text.to_lowercase();
    WORDS.iter().any(|w| t.contains(w))
}

/// Windows' wordy alerts in a few words (English keys, for the UI to translate): `(title, sub)`, or `None`. Instant.
pub fn known_alert(all: &str) -> Option<(&'static str, Option<&'static str>)> {
    let table: [(&Rx, &'static str, Option<&'static str>); 11] = [
        (rx!(r"(game )?clip (recorded|enregistr|grabado|aufgezeichnet)|enregistrement de jeu"), "Clip saved", None),
        (rx!(r"usb.*(not recognized|non reconnu|no reconocido|nicht erkannt)|(not recognized|non reconnu).*usb"), "USB not recognized", Some("Try another port")),
        (rx!(r"(restart|red[ée]marr|reinici|neu ?start).*(update|mise à jour|actualiza|aktualisier)|(update|mise à jour|actualiza).*(restart|red[ée]marr|reinici|neustart)"), "Update ready", Some("Restart to finish")),
        (rx!(r"(threats?|menaces?|amenazas?|bedrohung).*(found|d[ée]tect|encontrad|gefunden)"), "Threat found", Some("Click to review")),
        (rx!(r"(no threats|aucune menace|ninguna amenaza|keine bedrohung)"), "Scan clean", Some("No threats")),
        (rx!(r"(low (disk|storage)|running out of (disk )?space|espace disque (insuffisant|faible)|poco espacio|wenig speicher)"), "Disk almost full", None),
        (rx!(r"(battery saver|[ée]conomiseur (de batterie|d.[ée]nergie)|ahorro de bater[ií]a|energiesparmodus).*(on|activ|aktiv)"), "Battery saver on", None),
        (rx!(r"(ready to pair|pr[êe]t.*(associ|coupl)|listo para emparejar)"), "Ready to pair", None),
        (rx!(r"(was|has been|is now) installed|a [ée]t[ée] install[ée]|se ha instalado|wurde installiert"), "Installed", None),
        (rx!(r"(was|has been) updated|a [ée]t[ée] mis(e)? à jour|se ha actualizado|wurde aktualisiert"), "Updated", None),
        (rx!(r"(driver|pilote|controlador|treiber).*(install|ready|prêt|listo|bereit)"), "Device ready", None),
    ];
    table.iter().find(|(r, _, _)| r.is_match(all)).map(|(_, t, s)| (*t, *s))
}

/// Something Pixo already tells in its own way, so the app's notification about it is one too many.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Covered {
    /// A screenshot was taken (Pixo shows the picture itself).
    Screenshot,
    /// "Copied to clipboard" (Pixo's "Copied" said it).
    Copied,
    /// "Your microphone / camera is being used" (Pixo's privacy dot shows it).
    MicOrCamera,
}

/// Is this notification about something Pixo announces itself? By the app's id for the Snipping Tool (any language),
/// by its words otherwise. Instant.
pub fn covered(app_id: &str, all: &str) -> Option<Covered> {
    let id = app_id.to_lowercase();
    if id.contains("screensketch") || id.contains("snippingtool") {
        return Some(Covered::Screenshot);
    }
    let copied = rx!(r"(copied|copi[ée]e?s?|copiad[oa]|kopiert|copiat[oa])\b.*(clipboard|presse.papiers|portapapeles|zwischenablage|appunti)").is_match(all);
    if rx!(r"capture d.[ée]cran|screenshot|screen ?shot|captura( de pantalla)?|bildschirmfoto|schermata|snip").is_match(all) && (copied || rx!(r"saved|enregistr|guardad|gespeichert|dossier|folder|carpeta").is_match(all)) {
        return Some(Covered::Screenshot);
    }
    if copied && all.chars().count() < 140 {
        return Some(Covered::Copied);
    }
    if rx!(r"(microphone|micro|camera|cam[ée]ra|c[áa]mara|kamera|webcam)\b.*(in use|being used|utilis|en uso|verwendet)").is_match(all) {
        return Some(Covered::MicOrCamera);
    }
    None
}

/// Lower case letters and digits only: how two names for one app are compared ("ms-teams" and "MSTeams").
pub(crate) fn squash(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// A stable 64-bit hash (FNV-1a): the same from one run to the next, unlike the standard hasher.
pub(crate) fn fnv64(parts: &[&str]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for p in parts {
        for b in p.as_bytes() {
            h = (h ^ *b as u64).wrapping_mul(0x100000001b3);
        }
        h = (h ^ 0x1f).wrapping_mul(0x100000001b3);
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_and_shortens() {
        assert_eq!(clean("  hello\r\nworld   again "), "hello · world again");
        assert_eq!(clean("see https://www.example.com/a/b?c now"), "see example.com now");
        assert_eq!(clean(" \n "), "");
        assert_eq!(short("short", 10), "short");
        assert_eq!(short("the quick brown fox jumps over", 20), "the quick brown fox…");
        assert_eq!(short("abcdefghijklmnopqrstuvwxyz", 10), "abcdefghij…");
        assert_eq!(short("héllo wörld, ça va très bien", 12), "héllo wörld…");
    }

    #[test]
    fn finds_codes_only() {
        assert_eq!(find_code("G-482913 is your Google verification code.").as_deref(), Some("482913"));
        assert_eq!(find_code("Your code: 482 913").as_deref(), Some("482913"));
        assert_eq!(find_code("482913 is your Instagram code").as_deref(), Some("482913"));
        assert_eq!(find_code("OTP is 4829").as_deref(), Some("4829"));
        assert_eq!(find_code("Votre code de vérification : 771204").as_deref(), Some("771204"));
        assert_eq!(find_code("Order #482913 has shipped"), None);
        assert_eq!(find_code("Meeting at 10:30, room 4829"), None);
        assert_eq!(find_code("code 2026"), None, "a year");
        assert_eq!(find_code("Your invoice code ref 482913"), None);
        assert_eq!(find_code("no numbers here"), None);
    }

    #[test]
    fn senses_people_groups_and_offers() {
        let s = sense("WhatsApp", "Alex Martin", "Call me when you're free, it's urgent!", "Alex Martin", "Call me when you're free, it's urgent!", None);
        assert_eq!((s.kind, s.sender.as_str(), s.group.as_deref(), s.urgent), (SenseKind::Person, "Alex Martin", None, true));
        let s = sense("Discord", "Sam (#general, Design Club)", "@everyone the notes are up", "Sam (#general, Design Club)", "@everyone the notes are up", None);
        assert_eq!((s.kind, s.sender.as_str(), s.group.as_deref(), s.mention), (SenseKind::Group, "Sam", Some("#general"), true));
        let s = sense("Telegram", "Family", "Mum: dinner at eight", "Family", "Mum: dinner at eight", None);
        assert_eq!((s.kind, s.sender.as_str(), s.group.as_deref(), s.text.as_str()), (SenseKind::Group, "Mum", Some("Family"), "dinner at eight"));
        let s = sense("Slack", "Lina in #design", "new mockups", "Lina in #design", "new mockups", None);
        assert_eq!((s.sender.as_str(), s.group.as_deref()), ("Lina", Some("#design")));
        let s = sense("Microsoft Store", "Weekend deals", "Up to 50% off on games", "Weekend deals", "Up to 50% off on games", None);
        assert_eq!(s.kind, SenseKind::Promo);
        let s = sense("Outlook", "Team sync", "Join: https://teams.microsoft.com/l/meetup-join/abc.", "Team sync", "Join: teams.microsoft.com", None);
        assert_eq!((s.kind, s.join_url.as_deref(), s.link.is_none()), (SenseKind::App, Some("https://teams.microsoft.com/l/meetup-join/abc"), true));
        let s = sense("WhatsApp", "Zoé", "hey Karim, tu viens ?", "Zoé", "hey Karim, tu viens ?", Some("Karim"));
        assert!(s.mention);
        assert!(!sense("WhatsApp", "Zoé", "karimo is here", "Zoé", "karimo is here", Some("Karim")).mention);
        assert!(!sense("Mail", "a.b (c)", "x", "a.b (c)", "x", Some("a.b (c)")).mention, "a name with symbols is not a pattern");
    }

    #[test]
    fn small_helpers() {
        assert_eq!(initials("Alex Martin"), "AM");
        assert_eq!(initials("zoé"), "ZO");
        assert_eq!(initials("…"), "?");
        assert_eq!(person_color("Alex"), person_color("ALEX"));
        assert_eq!(brand_color("Discord PTB"), Some((0x58, 0x65, 0xF2)));
        assert_eq!(chat_app_key("Microsoft Teams (work or school)"), "teams");
        assert_eq!(chat_app_key("NVIDIA App"), "nvidia app");
        assert!(is_messenger("Phone Link") && !is_messenger("ChatGPT") && is_personal("Outlook (new)"));
        assert!(sounds_like_failure("Sign-in failed") && !sounds_like_failure("All good"));
        assert_eq!(squash("ms-teams.exe"), "msteamsexe");
        assert_ne!(fnv64(&["ab", "c"]), fnv64(&["a", "bc"]));
    }

    #[test]
    fn knows_windows_alerts_and_what_pixo_covers() {
        assert_eq!(known_alert("USB device not recognized"), Some(("USB not recognized", Some("Try another port"))));
        assert_eq!(known_alert("Redémarrez pour terminer la mise à jour"), Some(("Update ready", Some("Restart to finish"))));
        assert_eq!(known_alert("Discord was updated"), Some(("Updated", None)));
        assert_eq!(known_alert("hello there"), None);
        assert_eq!(covered("Microsoft.ScreenSketch_8wekyb3d8bbwe!App", "anything"), Some(Covered::Screenshot));
        assert_eq!(covered("", "Capture d’écran copiée dans le Presse-papiers · Enregistrement automatique dans le dossier"), Some(Covered::Screenshot));
        assert_eq!(covered("", "Link copied to clipboard"), Some(Covered::Copied));
        assert_eq!(covered("", "Your microphone is being used by Zoom"), Some(Covered::MicOrCamera));
        assert_eq!(covered("x", "Alex: copied you on the mail"), None);
    }
}
