//! Notifications from other apps, their history, calls (ringing, answer, leave), and small shell helpers.
//!
//! The heart is [`center::NotificationCenter`]: the one place that decides whether anything pops up.

mod rx;

pub mod calls;
pub mod discord;
pub mod reply;
pub mod center;
pub mod message_dialogue;
pub mod notif_history;
pub mod notify;
pub mod permissions;
pub mod script_notices;
pub mod shell;
pub mod text;

/// Tests never touch the real data folder: Pixo's data (its log too) goes to a folder of their own.
#[cfg(test)]
pub(crate) fn sandbox() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| std::env::set_var("PIXO_DATA", std::env::temp_dir().join("pixo-notify-test-data")));
}
