//! Reply after explicit confirmation in Calls or Send in Flow. Never search by partial name,
//! overwrite an existing draft or assume that an Enter key means delivery.
use crate::{calls, text::chat_app_key};
use windows::Win32::{
    Foundation::HWND,
    System::Variant::VARIANT,
    UI::{Accessibility::*, WindowsAndMessaging::*},
};

#[path = "discord_switcher.rs"]
mod discord_switcher;

fn process(app: &str, path: &str) -> bool {
    let exe = std::path::Path::new(path)
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    match app {
        "discord" => matches!(exe.as_str(), "discord" | "discordptb" | "discordcanary"),
        "teams" => matches!(exe.as_str(), "teams" | "ms-teams" | "msteams"),
        "telegram" => matches!(exe.as_str(), "telegram" | "telegramdesktop"),
        "whatsapp" => matches!(exe.as_str(), "whatsapp" | "whatsapp.root"),
        "slack" | "signal" | "messenger" | "skype" => app == exe,
        _ => false,
    }
}
fn recipient(who: &str) -> Option<String> {
    let name = who.trim().trim_start_matches('@').trim().to_lowercase();
    if name.is_empty()
        || name.starts_with('#')
        || name.ends_with('…')
        || name.ends_with("...")
        || name.chars().any(char::is_control)
        || matches!(name.as_str(), "myself" | "everyone" | "here")
    {
        return None;
    }
    Some(name)
}
fn title_matches(app: &str, title: &str, who: &str) -> bool {
    let Some(name) = recipient(who) else {
        return false;
    };
    let title = title.trim().to_lowercase();
    let normalized = strip_unread(&title).replace(['–', '—', '|'], "-");
    let parts: Vec<_> = normalized.split(" - ").map(str::trim).collect();
    let target = match parts.as_slice() {
        [person, brand] if *brand == app || *brand == format!("microsoft {app}") => *person,
        ["discord", person] if app == "discord" => *person,
        ["chat" | "conversation" | "discussion", person, "microsoft teams"] if app == "teams" => {
            *person
        }
        _ => return false,
    };
    target.trim_start_matches('@') == name
}

fn strip_unread(title: &str) -> &str {
    title
        .strip_prefix('(')
        .and_then(|s| s.split_once(')'))
        .filter(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        .map_or(title, |(_, rest)| rest.trim_start())
}

const DIRECT_PREFIXES: &[&str] = &[
    "message ",
    "reply to ",
    "send a message to ",
    "type a message to ",
    "envoyer un message à ",
    "répondre à ",
    "mensaje a ",
    "enviar mensaje a ",
    "nachricht an ",
    "messaggio a ",
    "إرسال رسالة إلى ",
];
fn addressed(label: &str, who: &str) -> bool {
    let Some(name) = recipient(who) else {
        return false;
    };
    let label = label.trim().to_lowercase();
    DIRECT_PREFIXES.iter().any(|prefix| {
        label
            .strip_prefix(prefix)
            .is_some_and(|s| s.trim().trim_start_matches('@') == name)
    })
}

// A Discord title with no @ is ambiguous. Require the editor itself to display
// the full @handle in that case, even when the user only typed the display name.
fn direct_editor(app: &str, title: &str, label: &str, who: &str) -> bool {
    if !addressed(label, who) {
        return false;
    }
    if app != "discord" {
        return true;
    }
    let target = format!("@{}", who.trim().trim_start_matches('@').to_lowercase());
    let title = title.trim().to_lowercase();
    let normalized = strip_unread(&title).replace(['–', '—', '|'], "-");
    normalized.split(" - ").any(|part| part.trim() == target)
        || DIRECT_PREFIXES.iter().any(|p| {
            label
                .trim()
                .to_lowercase()
                .strip_prefix(p)
                .is_some_and(|s| s.trim() == target)
        })
}

fn draft(e: &IUIAutomationElement) -> Option<String> {
    unsafe {
        if let Ok(v) = e.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) {
            return v
                .CurrentValue()
                .ok()
                .map(|s| s.to_string().trim_end_matches(['\r', '\n']).to_owned());
        }
        let t = e
            .GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
            .ok()?;
        Some(
            t.DocumentRange()
                .ok()?
                .GetText(-1)
                .ok()?
                .to_string()
                .trim_end_matches(['\r', '\n'])
                .to_string(),
        )
    }
}
pub fn send(app: &str, who: &str, body: &str) -> &'static str {
    send_while(app, who, body, &|| true)
}

/// A reviewed AI draft may navigate outside the visible Discord DM list.
/// Never use this for badge/Flow rows that carry a specific channel identity.
pub fn send_assistant(app: &str, who: &str, body: &str, active: &dyn Fn() -> bool) -> &'static str {
    if app != "discord" {
        return send_while(app, who, body, active);
    }
    send_discord_chat(who, false, body, active)
}

fn discord_clients() -> Vec<calls::Win> {
    calls::visible_windows().into_iter().filter(|w| process("discord", &w.path)
        && w.title.to_ascii_lowercase().contains("discord")).collect()
}

/// Discord closed to the tray keeps no visible window. Its protocol brings the
/// running client back (or starts it); wait for exactly one window.
fn discord_client(active: &dyn Fn() -> bool) -> Result<calls::Win, &'static str> {
    let mut clients = discord_clients();
    if clients.is_empty() {
        if !launch("discord://-/channels/@me") {
            return Err("Open Discord first. Draft kept.");
        }
        for _ in 0..40 {
            if !active() { return Err("Cancelled"); }
            std::thread::sleep(std::time::Duration::from_millis(250));
            clients = discord_clients();
            if !clients.is_empty() { break; }
        }
        // A window coming back from the tray needs a moment before it takes keys.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        clients = discord_clients();
    }
    match clients.len() {
        1 => Ok(clients.remove(0)),
        0 => Err("Open Discord first. Draft kept."),
        _ => Err("Multiple Discord windows. Draft kept."),
    }
}

fn launch(target: &str) -> bool {
    use windows::{core::PCWSTR, Win32::UI::Shell::ShellExecuteW};
    let wide: Vec<u16> = target.encode_utf16().chain([0]).collect();
    unsafe {
        ShellExecuteW(None, PCWSTR::null(), PCWSTR(wide.as_ptr()), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL).0 as isize > 32
    }
}

/// Reply to a Discord person or group DM by name, as Pixo 2 did: the visible DM,
/// its sidebar link, or Discord's Quick Switcher. Submission stays in verified_editor.
pub fn send_discord_chat(who: &str, is_group: bool, body: &str, active: &dyn Fn() -> bool) -> &'static str {
    let app = "discord";
    if !active() { return "Cancelled"; }
    if recipient(who).is_none() || body.trim().is_empty() || body.chars().any(char::is_control)
        || body.encode_utf16().count() > 2000 { return "Check recipient and message"; }
    let client = match discord_client(active) {
        Ok(c) => c,
        Err(e) => return e,
    };
    let by_handle = who.starts_with('@');
    let display = if !by_handle && (title_matches(app, &client.title, who)
        || (!is_group && crate::discord::open_dm(who, None))) {
        who.to_owned()
    } else {
        let Some(display) = discord_switcher::open(&client, who, is_group, active) else {
            return if is_group {
                "Could not find this group in Discord. Draft kept."
            } else {
                "Could not verify a unique Discord user. Try the exact @username or open the DM first."
            };
        };
        display
    };
    // Allow the conversation to finish loading. Wait only for its editor.
    // Once an editor is selected, submission has exactly one attempt.
    for _ in 0..12 {
        if !active() { return "Cancelled"; }
        std::thread::sleep(std::time::Duration::from_millis(120));
        let wins = calls::visible_windows();
        let Some(w) = wins.iter().find(|w| w.hwnd == client.hwnd && w.pid == client.pid && w.path == client.path)
            else { return "Discord changed. Draft kept." };
        if !title_matches(app, &w.title, &display) { continue; }
        if !active() { return "Cancelled"; }
        let result = verified_editor(w, body,
            &|label| if is_group { addressed(label, &display) } else { direct_editor(app, &w.title, label, &display) },
            &|title| active() && title_matches(app, title, &display)
                && strip_unread(title) == strip_unread(&w.title));
        return result;
    }
    "Open this DM in Discord first. Draft kept."
}

/// The assistant can be stopped while the editor is being located.
pub fn send_while(app: &str, who: &str, body: &str, active: &dyn Fn() -> bool) -> &'static str {
    if crate::text::web_chat(app) {
        return "Open the conversation in your browser";
    }
    send_direct(&chat_app_key(app), who, None, false, body, active)
}

/// Flow's Discord fallback knows the conversation ID. Require its exact link,
/// even when the title already matches the displayed name.
pub fn send_discord(who: &str, channel: &str, body: &str) -> &'static str {
    if !crate::discord::valid_id(channel) {
        return "Could not verify chat · use Copy";
    }
    send_direct("discord", who, Some(channel), true, body, &|| true)
}

/// A rail badge is only a hint. Require a unique, freshly rechecked
/// direct-message link before even looking for a matching editor.
pub fn send_discord_badge(who: &str, body: &str) -> &'static str {
    send_direct("discord", who, None, true, body, &|| true)
}

fn send_direct(
    app: &str,
    who: &str,
    channel: Option<&str>,
    require_navigation: bool,
    body: &str,
    active: &dyn Fn() -> bool,
) -> &'static str {
    let body = body.trim();
    if body.is_empty() || body.chars().any(char::is_control) || body.encode_utf16().count() > 2000 {
        return "Check your reply";
    }
    if recipient(who).is_none() {
        return "Could not verify chat · use Copy";
    }
    let mut opened = false;
    let mut attempts = 0;
    loop {
        if !active() {
            return "Cancelled";
        }
        let wins = calls::visible_windows();
        let mut matches = wins
            .iter()
            .filter(|w| process(app, &w.path) && title_matches(app, &w.title, who));
        let target = matches.next();
        if matches.next().is_some() {
            return "Multiple matching chats";
        }
        if let Some(w) = target.filter(|_| !require_navigation || opened) {
            return verified_editor(
                w,
                body,
                &|label| direct_editor(app, &w.title, label, who),
                &|title| {
                    active()
                        && title_matches(app, title, who)
                        && strip_unread(title) == strip_unread(&w.title)
                },
            );
        }
        // Navigation is a single verified link invocation, never a search or a
        // best-guess keystroke. Only wait for the title. Never retry submission.
        if !opened {
            if !active() || app != "discord" || !crate::discord::open_dm(who, channel) {
                return "Open this chat in the app first";
            }
            opened = true;
        } else if attempts >= 10 {
            return "Open this chat in the app first";
        }
        attempts += 1;
        std::thread::sleep(std::time::Duration::from_millis(120));
    }
}

/// An explicitly selected desktop conversation. Never infer a DM from who last
/// sent a notification, or match a channel solely on its name.
#[derive(Clone, Debug, PartialEq)]
pub struct Conversation {
    window: calls::Win,
    labels: Vec<String>,
}

impl Conversation {
    pub fn title(&self) -> &str {
        &self.window.title
    }
    fn current(&self) -> bool {
        let wins = calls::visible_windows();
        wins.iter()
            .filter(|w| w.path == self.window.path && w.title == self.window.title)
            .count()
            == 1
            && wins.iter().any(|w| {
                w.hwnd == self.window.hwnd
                    && w.pid == self.window.pid
                    && w.title == self.window.title
                    && w.path == self.window.path
            })
    }
    pub fn open(&self) -> &'static str {
        if !self.current() {
            return "Chat changed · refresh";
        }
        let h = HWND(self.window.hwnd as _);
        unsafe {
            if IsIconic(h).as_bool() {
                let _ = ShowWindow(h, SW_RESTORE);
            }
            if SetForegroundWindow(h).as_bool() {
                "Check conversation in app"
            } else {
                "Open this chat in the app first"
            }
        }
    }
    pub fn submit(&self, body: &str, active: &dyn Fn() -> bool) -> &'static str {
        if !active() || !self.current() {
            return "Call or chat changed · refresh";
        }
        if self.labels.is_empty() {
            return "Use Copy and open the chat";
        }
        verified_editor(
            &self.window,
            body,
            &|name| self.labels.iter().any(|s| s == &name.trim().to_lowercase()),
            &|title| title == self.title() && active(),
        )
    }
    pub fn supported(&self) -> bool {
        !self.labels.is_empty()
    }
}

pub fn conversations(key: &str) -> Vec<Conversation> {
    let app = chat_app_key(key.rsplit(['\\', '/']).next().unwrap_or(key));
    if !matches!(
        app.as_str(),
        "teams"
            | "discord"
            | "zoom"
            | "slack"
            | "whatsapp"
            | "telegram"
            | "messenger"
            | "signal"
            | "skype"
    ) {
        return Vec::new();
    }
    calls::visible_windows()
        .into_iter()
        .filter(|w| process(&app, &w.path) && !w.title.trim().is_empty())
        .map(|w| Conversation {
            labels: labels_for(&app, &w.title),
            window: w,
        })
        .collect()
}

/// Discord notification format: Sender (#channel, Server).
/// Never infer a channel from a DM, an unqualified room or a truncated label.
pub fn discord_room(title: &str) -> Option<(&str, &str)> {
    let (_, room) = title.strip_suffix(')')?.rsplit_once(" (")?;
    let (channel, server) = room.split_once(", ")?;
    let channel = channel.strip_prefix('#')?;
    for part in [channel, server] {
        if part.trim().is_empty() || part != part.trim() || part.ends_with("...")
            || part.contains(['…', '|', ',', '#', '@']) || part.contains(" - ")
            || part.chars().any(char::is_control) { return None; }
    }
    Some((channel, server))
}

fn room_matches(title: &str, channel: &str, server: &str) -> bool {
    let title = strip_unread(title.trim()).replace(['–', '—', '|'], "-");
    let parts: Vec<_> = title.split(" - ").map(str::trim).collect();
    match parts.as_slice() {
        [room, guild, "Discord"] | ["Discord", room, guild] =>
            room.trim_start_matches('#') == channel && *guild == server,
        _ => false,
    }
}

pub fn send_discord_room(title: &str, body: &str) -> &'static str {
    let Some((room, server)) = discord_room(title) else { return "Check channel · use Copy" };
    let mut matches = conversations("discord").into_iter()
        .filter(|c| c.supported() && room_matches(c.title(), room, server));
    let Some(chat) = matches.next() else { return "Open this channel in Discord first" };
    if matches.next().is_some() { return "Multiple matching chats"; }
    chat.submit(body, &|| true)
}

#[test]
fn discord_channel_requires_both_names() {
    let (room, server) = discord_room("Sam (#general, Design Club)").unwrap();
    assert!(room_matches("(1) #general | Design Club - Discord", room, server));
    assert!(!room_matches("#general | Other - Discord", room, server));
    assert!(!room_matches("@general - Discord", room, server));
    assert!(discord_room("Sam (general, Design Club)").is_none());
    assert!(discord_room("Sam (#general, Design…)").is_none());
}

fn labels_for(app: &str, title: &str) -> Vec<String> {
    let title = title.trim().to_lowercase();
    let title = strip_unread(&title);
    let normalized = title.replace(['–', '—', '|'], "-");
    let parts: Vec<_> = normalized.split(" - ").map(str::trim).collect();
    let who = match parts.as_slice() {
        [name, brand] if *brand == app || *brand == format!("microsoft {app}") => *name,
        ["discord", name] if app == "discord" => *name,
        [name, server, "discord"] | ["discord", name, server]
            if app == "discord" && name.starts_with('#') && !server.is_empty() =>
        {
            *name
        }
        // Discord also shows “room | server - Discord” without the leading #,
        // including emoji-only rooms. Require the exact channel composer, not a DM.
        [name, server, "discord"] | ["discord", name, server]
            if app == "discord"
                && !name.is_empty()
                && !name.starts_with(['@', '#'])
                && !name.chars().any(char::is_control)
                && !server.is_empty() =>
        {
            return channel_labels(&format!("#{name}"));
        }
        ["chat", name, "microsoft teams"] if app == "teams" => *name,
        ["meeting", name, "microsoft teams"] if app == "teams" && !name.is_empty() => {
            return vec![
                "meeting chat".into(),
                "type a message in meeting chat".into(),
                "send a message to everyone".into(),
            ]
        }
        _ => return Vec::new(),
    };
    if who.is_empty()
        || who.chars().any(char::is_control)
        || who == "chat"
        || who == "meeting"
        || who == "friends"
    {
        return Vec::new();
    }
    if app == "discord" && who.starts_with('#') {
        return channel_labels(who);
    }
    let mut labels = vec![
        format!("message {who}"),
        format!("send a message to {who}"),
        format!("type a message to {who}"),
    ];
    if app == "discord" && !who.starts_with(['#', '@']) {
        labels.push(format!("message @{who}"));
    }
    labels
}

fn channel_labels(channel: &str) -> Vec<String> {
    [
        "message ",
        "send a message to ",
        "envoyer un message à ",
        "mensaje a ",
        "enviar mensaje a ",
        "nachricht an ",
        "messaggio a ",
    ]
    .iter()
    .map(|prefix| format!("{prefix}{channel}"))
    .collect()
}

fn verified_editor(
    w: &calls::Win,
    body: &str,
    matches_editor: &dyn Fn(&str) -> bool,
    matches_title: &dyn Fn(&str) -> bool,
) -> &'static str {
    if body.trim().is_empty()
        || body.chars().any(char::is_control)
        || body.encode_utf16().count() > 2000
    {
        return "Check your reply";
    }
    let h = HWND(w.hwnd as *mut _);
    calls::uia::with(|a| unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
            std::thread::sleep(std::time::Duration::from_millis(120));
        }
        let root = a.ElementFromHandle(h).ok()?;
        let kind = a
            .CreatePropertyCondition(
                UIA_ControlTypePropertyId,
                &VARIANT::from(UIA_EditControlTypeId.0),
            )
            .ok()?;
        let edits = root.FindAll(TreeScope_Descendants, &kind).ok()?;
        let mut target = None;
        for i in 0..edits.Length().ok()? {
            let e = edits.GetElement(i).ok()?;
            if !e.CurrentIsOffscreen().ok()?.as_bool()
                && !e.CurrentIsPassword().ok()?.as_bool()
                && e.CurrentIsEnabled().ok()?.as_bool()
                && matches_editor(&e.CurrentName().ok()?.to_string())
            {
                if target.is_some() {
                    return None;
                }
                target = Some(e);
            }
        }
        let e = target?;
        if !draft(&e)?.is_empty() {
            return Some("Existing draft kept");
        }
        let _ = SetForegroundWindow(h);
        e.SetFocus().ok()?;
        std::thread::sleep(std::time::Duration::from_millis(100));
        let ready = |expected: &str| -> Option<bool> {
            let mut title = [0u16; 512];
            let n = GetWindowTextW(h, &mut title);
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            Some(
                pid == w.pid
                    && !e.CurrentIsPassword().ok()?.as_bool()
                    && matches_title(&String::from_utf16_lossy(&title[..n as usize]))
                    && matches_editor(&e.CurrentName().ok()?.to_string())
                    && draft(&e)? == expected
                    && e.CurrentHasKeyboardFocus().ok()?.as_bool()
                    && GetForegroundWindow() == h,
            )
        };
        if !ready("")? {
            return None;
        }
        if let Some(v) = e
            .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
            .ok()
            .filter(|v| v.CurrentIsReadOnly().is_ok_and(|b| !b.as_bool()))
        {
            v.SetValue(&windows::core::BSTR::from(body)).ok()?;
        } else {
            use windows::Win32::UI::Input::KeyboardAndMouse::*;
            let keys: Vec<_> = body
                .encode_utf16()
                .flat_map(|scan| {
                    [KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP].map(|flags| INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wScan: scan,
                                dwFlags: flags,
                                ..Default::default()
                            },
                        },
                    })
                })
                .collect();
            if !ready("")?
                || SendInput(&keys, std::mem::size_of::<INPUT>() as i32) != keys.len() as u32
            {
                return Some("Check draft in app");
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
        if ready(body) != Some(true)
            || !calls::press(w.hwnd, calls::Shortcut { mods: &[], key: 13 })
        {
            return Some("Check draft in app");
        }
        // A key injection succeeding does not mean the app accepted the draft.
        // Never send a second Enter if the first one was ignored.
        for _ in 0..8 {
            std::thread::sleep(std::time::Duration::from_millis(75));
            if ready("") == Some(true) {
                return Some("Submitted · check delivery in app");
            }
        }
        Some("Check draft in app")
    })
    .unwrap_or("Could not verify chat · use Copy")
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn room_and_direct_targets_require_identifiable_editors() {
        for (app, title, label) in [
            ("discord", "Discord | #music | Studio", "message #music"),
            ("discord", "🧠 | Next Nightmare - Discord", "message #🧠"),
            (
                "discord",
                "(2) 🧠 | Next Nightmare - Discord",
                "envoyer un message à #🧠",
            ),
            ("discord", "(2) @Sam | Discord", "message @sam"),
            (
                "teams",
                "Chat | Alex | Microsoft Teams",
                "send a message to alex",
            ),
            (
                "teams",
                "Meeting | Weekly | Microsoft Teams",
                "meeting chat",
            ),
        ] {
            let labels = labels_for(app, title);
            assert!(labels.contains(&label.to_string()));
            assert!(!labels.contains(&"type a message".into()));
        }
        assert!(labels_for("discord", "@Sam | Team - Discord").is_empty());
        assert!(!labels_for("discord", "Sam | Team - Discord").contains(&"message @sam".to_owned()));
        assert!(labels_for("teams", "Microsoft Teams").is_empty());
        assert!(labels_for("discord", "Discord | #music | Studio | Extra").is_empty());
    }
    #[test]
    fn discord_and_teams_must_identify_a_single_recipient() {
        for title in ["(2)@lex | Discord", "Discord — @Lex", "lex - Discord"] {
            assert!(title_matches("discord", title, "lex"));
            assert!(direct_editor("discord", title, "Message @lex", "lex"));
            assert!(!direct_editor("discord", title, "Message @lexious", "lex"));
        }
        assert!(!direct_editor(
            "discord",
            "Lex | Discord",
            "Message Lex",
            "Lex"
        ));
        assert!(direct_editor(
            "discord",
            "Lex | Discord",
            "Envoyer un message à @Lex",
            "Lex"
        ));
        assert!(title_matches(
            "teams",
            "(3) Chat | Lex | Microsoft Teams",
            "Lex"
        ));
        assert!(addressed("Type a message to Lex", "Lex"));
        assert!(!title_matches(
            "teams",
            "Meeting | Lex | Microsoft Teams",
            "Lex"
        ));
        assert!(!title_matches("discord", "@Lex… | Discord", "Lex…"));
        assert!(!title_matches("discord", "@myself | Discord", "myself"));
        assert_eq!(
            send_discord("lex", "invalid", "hi"),
            "Could not verify chat · use Copy"
        );
    }

    #[test]
    fn require_exact_dm_and_composer() {
        assert_eq!(send_while("discord", "lex", "test", &|| false), "Cancelled");
        assert!(title_matches("discord", "(2) @Sam | Discord", "Sam"));
        assert!(title_matches("discord", "Discord | @Sam", "Sam"));
        assert!(!title_matches("discord", "Discord | #Sam", "Sam"));
        assert!(!title_matches("discord", "Discord | @Sam | Project", "Sam"));
        assert!(!title_matches("discord", "@Samantha - Discord", "Sam"));
        assert!(!title_matches(
            "discord",
            "#general | Project | Discord",
            "#general"
        ));
        assert!(addressed("Envoyer un message à @Sam", "Sam"));
        assert!(!addressed("Message @Alex", "Sam"));
        assert!(!addressed("Search", "Sam"));
        assert!(!process("discord", "DiscordHelper.exe"));
    }
}
