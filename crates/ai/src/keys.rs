//! The AI keys, encrypted for this Windows user only (`gemini.key`, `groq.key`, `openrouter.key`, the same files
//! as Pixo 2), and which provider is in use. A key is never logged, never shown, never part of a `Debug` text.
//! Everything here is instant (a file's existence, one small read).

use crate::util::{lock, rx};
use pixo_core::{paths, secret};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

// Invalidate connection labels across windows without reading secrets every frame.
static REVISION: AtomicU64 = AtomicU64::new(1);
pub fn revision() -> u64 {
    REVISION.load(Ordering::Acquire)
}
pub(crate) fn changed() {
    REVISION.fetch_add(1, Ordering::Release);
}

pub(crate) const GEMINI_FILE: &str = "gemini.key";
pub(crate) const GROQ_FILE: &str = "groq.key";
pub(crate) const OPENROUTER_FILE: &str = "openrouter.key";

/// "gemini" (Google and Groq, working as one engine) or "openrouter".
static PROVIDER: Mutex<&'static str> = Mutex::new("gemini");

pub fn provider() -> &'static str {
    *lock(&PROVIDER)
}

pub fn is_gemini() -> bool {
    provider() == "gemini"
}

pub fn provider_name() -> &'static str {
    if is_gemini() {
        "Google Gemini"
    } else {
        "OpenRouter"
    }
}

pub fn has_gemini_key() -> bool {
    paths::data(GEMINI_FILE).is_file()
}

pub fn has_groq_key() -> bool {
    paths::data(GROQ_FILE).is_file()
}

pub fn has_openrouter_key() -> bool {
    paths::data(OPENROUTER_FILE).is_file()
}

/// Sets the provider in use from the user's preference (the `ai_provider` setting): their choice, or Gemini when
/// its key (or Groq's: one engine, two keys) is set, else OpenRouter. Returns what's in use.
pub fn choose(preference: &str) -> &'static str {
    let chosen = if preference == "openrouter" {
        "openrouter"
    } else if matches!(preference, "gemini" | "groq") || has_gemini_key() || has_groq_key() {
        "gemini"
    } else if has_openrouter_key() {
        "openrouter"
    } else {
        "gemini"
    };
    *lock(&PROVIDER) = chosen;
    chosen
}

/// Which kind of key this is, by its shape: "gemini" (AIza… or the newer AQ.…), "groq" (gsk_…), "openrouter"
/// (sk-or-…), or `None`.
pub fn kind_of(key: &str) -> Option<&'static str> {
    if rx!(r"^(?:AIza[0-9A-Za-z_\-]{30,}|AQ\.[0-9A-Za-z_\-]{30,})$", "").is_match(key) {
        Some("gemini")
    } else if rx!(r"^gsk_[A-Za-z0-9]{20,}$", "").is_match(key) {
        Some("groq")
    } else if rx!(r"^sk-or-[A-Za-z0-9_\-]{20,}$", "").is_match(key) {
        Some("openrouter")
    } else {
        None
    }
}

fn key_file() -> &'static str {
    if !is_gemini() {
        OPENROUTER_FILE
    } else if has_gemini_key() || !has_groq_key() {
        GEMINI_FILE
    } else {
        GROQ_FILE
    }
}

/// Is there a key for the provider in use?
pub fn has_key() -> bool {
    paths::data(key_file()).is_file()
}

#[cfg(test)]
pub(crate) fn load_key() -> Option<String> {
    secret::load_key(key_file())
}

pub(crate) fn load_gemini_key() -> Option<String> {
    secret::load_key(GEMINI_FILE)
}

pub(crate) fn load_groq_key() -> Option<String> {
    secret::load_key(GROQ_FILE)
}

pub(crate) fn load_openrouter_key() -> Option<String> {
    secret::load_key(OPENROUTER_FILE)
}

/// The Groq key when there is one and Groq hasn't turned it down.
pub(crate) fn groq_key_if_usable() -> Option<String> {
    load_groq_key().filter(|k| !crate::usage::key_refused(Some(k)))
}

/// Is the Groq key there but refused by Groq?
pub fn groq_refused() -> bool {
    load_groq_key().is_some_and(|k| crate::usage::key_refused(Some(&k)))
}

/// Keeps a key for its own provider (told apart by its shape; one of no known shape goes to the provider in use),
/// and makes that provider the one in use: Google and Groq work as one (the smart router), OpenRouter on its own.
/// Returns the provider now in use (store it in the `ai_provider` setting), or `None` when it couldn't be kept.
pub fn save_key(key: &str) -> Option<&'static str> {
    let key = key.trim();
    let kind = kind_of(key).unwrap_or(provider());
    let file = match kind {
        "gemini" => GEMINI_FILE,
        "groq" => GROQ_FILE,
        _ => OPENROUTER_FILE,
    };
    if !secret::save_key(file, key) {
        return None;
    }
    let now = if kind == "openrouter" { "openrouter" } else { "gemini" };
    *lock(&PROVIDER) = now;
    // a new key: nothing carried over from the old one (its used-up models, its list, its account)
    crate::models::forget();
    crate::openrouter::forget_account();
    crate::gemini::forget_spent();
    changed();
    Some(now)
}

/// Preferences verifies one provider at a time. Never route an unknown credential
/// through a fallback endpoint or let a background result change the active engine.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Provider { Gemini, Groq, OpenRouter }
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Connection { Missing, Saved, Verified, Rejected, WrongType, Unavailable, StorageError }

impl Provider {
    fn file(self) -> &'static str {
        match self { Self::Gemini => GEMINI_FILE, Self::Groq => GROQ_FILE, Self::OpenRouter => OPENROUTER_FILE }
    }
    pub fn accepts(self, key: &str) -> bool {
        kind_of(key.trim()) == Some(match self { Self::Gemini => "gemini", Self::Groq => "groq", Self::OpenRouter => "openrouter" })
    }
    pub fn status(self) -> Connection {
        if !paths::data(self.file()).is_file() { return Connection::Missing; }
        match secret::load_key(self.file()) {
            Some(key) if self.accepts(&key) => if crate::usage::key_refused(Some(&key)) { Connection::Rejected } else { Connection::Saved },
            _ => Connection::StorageError,
        }
    }
    pub fn remove(self) -> Connection {
        secret::delete_key(self.file());
        if paths::data(self.file()).is_file() { return Connection::StorageError; }
        crate::models::forget();
        crate::openrouter::forget_account();
        crate::gemini::forget_spent();
        changed();
        Connection::Missing
    }
    pub fn check(self, input: &str) -> Connection {
        self.verify(input, crate::openrouter::check_key)
    }
    fn verify(self, input: &str, check: impl FnOnce(&str) -> Option<bool>) -> Connection {
        let input = input.trim();
        let stored;
        let key = if input.is_empty() {
            let Some(previous) = secret::load_key(self.file()) else { return Connection::StorageError; };
            stored = previous;
            stored.as_str()
        } else { input };
        if !self.accepts(key) { return Connection::WrongType; }
        match check(key) {
            Some(false) => {
                // Reject the saved credential only when it was the one actually tested.
                if secret::load_key(self.file()).as_deref() == Some(key) {
                    crate::usage::refuse_key(Some(key));
                }
                Connection::Rejected
            },
            None => Connection::Unavailable,
            Some(true) => {
                if !input.is_empty() && !secret::save_key(self.file(), key) { return Connection::StorageError; }
                crate::usage::accept_key(key);
                crate::models::forget();
                crate::openrouter::forget_account();
                crate::gemini::forget_spent();
                changed();
                Connection::Verified
            }
        }
    }
}

/// Deletes the key of the provider in use.
pub fn forget_key() {
    secret::delete_key(key_file());
    changed();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_checks_are_isolated_and_protect_working_keys() {
        use Connection::*;
        let (_guard, _dir) = crate::util::testing::data();
        let g = Provider::Gemini;
        let q = Provider::Groq;
        let google = concat!("AIza", "SyA-0123456789abcdefghijklmnopqrstu");
        let groq = "gsk_abcdefghij0123456789ABCD";
        assert_eq!(g.verify(groq, |_| panic!("wrong endpoint")), WrongType);
        assert_eq!(q.verify(groq, |_| Some(true)), Verified);
        assert_eq!(g.verify(google, |_| Some(true)), Verified);
        assert_eq!(g.verify(&format!("{google}x"), |_| Some(false)), Rejected);
        assert_eq!(g.verify(&format!("{google}y"), |_| None), Unavailable);
        assert_eq!(g.verify("", |k| Some(k == google)), Verified);
        assert_eq!(q.verify("gsk_abcdefghij0123456789ABCDx", |_| Some(false)), Rejected);
        assert_eq!(q.status(), Saved);
        assert_eq!(q.verify("", |_| Some(false)), Rejected);
        assert_eq!(q.status(), Rejected);
        assert!(groq_key_if_usable().is_none());
        assert_eq!(q.verify("", |_| Some(true)), Verified);
        assert!(groq_key_if_usable().is_some());
        assert_eq!(q.remove(), Missing);
        assert_eq!(g.status(), Saved);
        assert_eq!(g.remove(), Missing);
    }

    #[test]
    fn key_shapes() {
        assert_eq!(kind_of(concat!("AIza", "SyA-0123456789abcdefghijklmnopqrstu")), Some("gemini"));
        assert_eq!(kind_of("AQ.Ab8RN6-0123456789abcdefghijklmnopqrstu"), Some("gemini"));
        assert_eq!(kind_of("gsk_abcdefghij0123456789ABCD"), Some("groq"));
        assert_eq!(kind_of("sk-or-v1-0123456789abcdef0123"), Some("openrouter"));
        for other in ["", "AIzaShort", "aiza0123456789abcdefghijklmnopqrstuvwxyz", "gsk_with-dash-0123456789abcd", "sk-ant-0123456789abcdef0123", concat!(" AIza", "SyA-0123456789abcdefghijklmnopqrstu")] {
            assert_eq!(kind_of(other), None, "{other}");
        }
    }

    #[test]
    fn keys_are_kept_sealed_and_pick_the_provider() {
        let (_guard, dir) = crate::util::testing::data();
        for file in [GEMINI_FILE, GROQ_FILE, OPENROUTER_FILE] {
            let _ = std::fs::remove_file(dir.join(file));
        }
        assert_eq!(choose(""), "gemini");
        assert!(!has_key());
        assert_eq!(choose("openrouter"), "openrouter");
        assert!(!has_key(), "an explicit choice must never use another provider silently");

        let router = "sk-or-v1-0123456789abcdef0123";
        assert_eq!(save_key(&format!("  {router}\n")), Some("openrouter"));
        assert!(has_key() && has_openrouter_key() && !has_gemini_key());
        assert_eq!(load_key().as_deref(), Some(router));
        let on_disk = std::fs::read(dir.join(OPENROUTER_FILE)).unwrap_or_default();
        assert!(!on_disk.is_empty() && !on_disk.windows(router.len()).any(|w| w == router.as_bytes()), "never in plain text");
        assert!(!dir.join("openrouter.key.bak").exists(), "no old copy of a key is ever kept");

        let groq = "gsk_abcdefghij0123456789ABCD";
        assert_eq!(save_key(groq), Some("gemini"));
        assert_eq!((key_file(), load_key().as_deref()), (GROQ_FILE, Some(groq)), "Groq alone answers for the Google engine");
        assert_eq!(groq_key_if_usable().as_deref(), Some(groq));
        assert_eq!(save_key(concat!("AIza", "SyA-0123456789abcdefghijklmnopqrstu")), Some("gemini"));
        assert_eq!(key_file(), GEMINI_FILE);
        assert_eq!(choose("openrouter"), "openrouter");
        assert_eq!(choose("gemini"), "gemini");
        forget_key();
        assert!(!has_gemini_key() && has_groq_key());
        for file in [GEMINI_FILE, GROQ_FILE, OPENROUTER_FILE] {
            let _ = std::fs::remove_file(dir.join(file));
        }
        assert_eq!(choose(""), "gemini");
    }
}
