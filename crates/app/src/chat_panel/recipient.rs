//! Recent Flow conversations can suggest an app, never authorize a send.
use super::ChatPanel;
use pixo_ai::dialogue::Draft;
use pixo_core::settings::Settings;
use pixo_notify::{
    discord,
    notif_history::{from_person, parse_at, Entry},
    text::{sense, SenseKind},
};

const WINDOW_MS: i64 = 3 * 86_400_000;

impl ChatPanel {
    pub(super) fn suggest_app(&self, d: &Draft, settings: &Settings) -> Option<&'static str> {
        if d.to.starts_with('#') || d.to == "myself" || d.to.trim().is_empty() {
            return None;
        }
        let service = self.notifications.as_ref()?.upgrade()?;
        if !service.available() {
            return None;
        }
        let now = pixo_core::time::now_unix() * 1000 + 999;
        let history = service.history().matching_titles(&d.to, now - WINDOW_MS)?;
        let (_, live) = service.unread_dms();
        unique_app(&d.to, history.iter().chain(&live), settings, now)
    }
}

fn unique_app<'a>(
    who: &str,
    entries: impl Iterator<Item = &'a Entry>,
    settings: &Settings,
    now: i64,
) -> Option<&'static str> {
    let who = who.trim().trim_start_matches('@').to_lowercase();
    let mut choice = None;
    let mut channel = None;
    for e in entries {
        if !(now - WINDOW_MS..=now).contains(&e.at_ms)
            || e.title.trim().trim_start_matches('@').to_lowercase() != who
            || !from_person(e)
        {
            continue;
        }
        let key = if discord::is_row(&e.id) {
            e.id.clone()
        } else {
            let source = sense(&e.app, &e.title, &e.body, &e.title, &e.body, None);
            if source.kind != SenseKind::Person || source.group.is_some() {
                continue;
            }
            format!("{}|{}", e.app, source.sender).to_lowercase()
        };
        if settings
            .chats_cleared
            .get(&key)
            .and_then(|v| parse_at(v))
            .is_some_and(|at| at >= e.at_ms)
        {
            continue;
        }
        // A browser notification isn't proof of a desktop account.
        let app = match e.app.trim().to_ascii_lowercase().as_str() {
            "discord" => "discord",
            "teams" | "microsoft teams" => "teams",
            "whatsapp" => "whatsapp",
            "signal" => "signal",
            "slack" => "slack",
            "telegram" => "telegram",
            "messenger" => "messenger",
            "skype" => "skype",
            _ => return None,
        };
        if let Some(id) = discord::channel(&e.id) {
            if channel.replace(id).is_some_and(|old| old != id) {
                return None;
            }
        }
        if choice.replace(app).is_some_and(|old| old != app) {
            return None;
        }
    }
    choice
}

#[test]
fn only_unique_recent_direct_chats_can_suggest_an_app() {
    let now = 1_800_000_000_000;
    let dm = Entry {
        title: "Sam".into(),
        app: "Discord".into(),
        body: "Hi".into(),
        at_ms: now,
        ..Default::default()
    };
    let lookup = |rows: &[Entry]| unique_app("@sam", rows.iter(), &Settings::default(), now);
    assert_eq!(lookup(&[dm.clone(), dm.clone()]), Some("discord"));
    for other in [
        Entry {
            app: "Microsoft Teams".into(),
            ..dm.clone()
        },
        Entry {
            app: "Discord · Web · Chrome".into(),
            ..dm.clone()
        },
    ] {
        assert_eq!(lookup(&[dm.clone(), other]), None);
    }
    for invalid in [
        Entry {
            title: "Samira".into(),
            ..dm.clone()
        },
        Entry {
            body: "Alex: hi".into(),
            ..dm.clone()
        },
        Entry {
            at_ms: now - WINDOW_MS - 1,
            ..dm.clone()
        },
    ] {
        assert_eq!(lookup(&[invalid]), None);
    }
    let mut settings = Settings::default();
    settings.chats_cleared.insert(
        "discord|sam".into(),
        pixo_notify::notif_history::format_at(now),
    );
    assert_eq!(unique_app("Sam", [&dm].into_iter(), &settings, now), None);
    let live = |id: &str| Entry {
        id: format!("discord-dm:{id}"),
        ..dm.clone()
    };
    assert_eq!(
        lookup(&[live("123456789012345"), live("123456789012346")]),
        None
    );
}
