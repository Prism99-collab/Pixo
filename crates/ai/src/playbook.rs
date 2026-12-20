//! The AI's know-how for harder things on Windows: how to install an app, free up space, see what slows the PC,
//! sort a folder, change the wallpaper, read the battery's health… Each one is a short, tested way to do it
//! (PowerShell 5.1, works on any Windows 10/11 in any language), handed to the AI only with a message that needs
//! it, so other messages don't pay for it. Anything that changes or deletes things still asks first. All instant.

use crate::playbook_text::{METHOD, PLAYS};
use crate::rx::Rx;
use crate::util::len;
use std::sync::LazyLock;

static WHEN: LazyLock<Vec<Rx>> = LazyLock::new(|| PLAYS.iter().map(|(_, when, _)| Rx::new(when)).collect());

/// The know-how for this message (at most two; none for a long message): its name and how it's done.
pub fn plays_for(text: &str) -> Vec<(&'static str, &'static str)> {
    if text.trim().is_empty() || len(text) > 600 {
        return Vec::new();
    }
    PLAYS.iter().zip(WHEN.iter()).filter(|(_, when)| when.is_match(text)).map(|((name, _, how), _)| (*name, *how)).take(2).collect()
}

/// The know-how, written for the AI's instructions.
pub fn brief(text: &str) -> Option<String> {
    let plays = plays_for(text);
    if plays.is_empty() {
        return None;
    }
    let lines: Vec<String> = plays.iter().map(|(name, how)| format!("KNOW-HOW ({name}, tested on Windows): {how}")).collect();
    Some(format!("{METHOD}\n{}", lines.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pattern_reads() {
        assert_eq!(PLAYS.len(), 29);
        for (rx, (name, ..)) in WHEN.iter().zip(PLAYS) {
            assert!(rx.ok, "{name}");
        }
    }

    #[test]
    fn know_how_only_when_needed() {
        assert_eq!(plays_for("install vlc").first().map(|p| p.0), Some("install an app"));
        assert!(plays_for("hello, how are you?").is_empty());
        assert!(plays_for(&format!("install vlc {}", "x".repeat(600))).is_empty());
        assert!(plays_for("install vlc and uninstall chrome then change a setting and free up space").len() <= 2);
        let brief = brief("install vlc").expect("a brief");
        assert!(brief.starts_with("HOW TO DO A PC TASK WELL: 1) look before acting") && brief.contains("\nKNOW-HOW (install an app, tested on Windows): Install with winget"));
        assert_eq!(super::brief("hello"), None);
    }
}
