//! What the AI remembers about you: short facts it saves when you tell it something lasting ("I work in
//! Casablanca", "answer in French", "my project folder is D:\Work"). Kept on this PC only (`ai-memory.json`, the
//! same file as Pixo 2: a plain list of texts), shown and deletable in Preferences, handed to the AI with each chat.
//!
//! Three kinds, told apart by how they start: "Rule: …" (how you want it to act from now on: always followed),
//! "Note (18 Nov): …" (something to keep and give back later: a code, a list, an idea, a link), or a plain fact.
//!
//! Everything here is quick: the list is read from disk once, and a change writes one small file.

use crate::util::{cut, len, lock, month_name, rx};
use pixo_core::{paths, store};
use std::sync::Mutex;

const MAX: usize = 150;
const MAX_LENGTH: usize = 220;
const NOTE_LENGTH: usize = 1200;
const FILE: &str = "ai-memory.json";

static FACTS: Mutex<Option<Vec<String>>> = Mutex::new(None);

pub fn is_rule(m: &str) -> bool {
    m.starts_with("Rule: ")
}

pub fn is_note(m: &str) -> bool {
    m.starts_with("Note (")
}

/// The rules, without their "Rule: " start.
pub fn rules() -> Vec<String> {
    all().into_iter().filter(|m| is_rule(m)).map(|m| m[6..].to_string()).collect()
}

pub fn notes() -> Vec<String> {
    all().into_iter().filter(|m| is_note(m)).collect()
}

pub fn facts() -> Vec<String> {
    all().into_iter().filter(|m| !is_rule(m) && !is_note(m)).collect()
}

pub fn all() -> Vec<String> {
    with(|list| list.clone())
}

fn with<R>(f: impl FnOnce(&mut Vec<String>) -> R) -> R {
    let mut guard = lock(&FACTS);
    f(guard.get_or_insert_with(|| store::load(FILE).unwrap_or_default()))
}

/// `forgetting`: something was forgotten, so no old copy of it is kept beside the file. (A file that couldn't be
/// read is never written over: the store refuses.)
fn save(list: &[String], forgetting: bool) -> bool {
    let path = paths::data(FILE);
    let json = serde_json::to_vec_pretty(list).unwrap_or_default();
    if !store::write_bytes(&path, &json, !forgetting) {
        pixo_core::log!("ai memory: not saved");
        return false;
    }
    if forgetting {
        store::delete_backup(&path);
    }
    true
}

/// Is this something that must never be written down in plain text (a password, a card number, a private key)?
pub fn is_secret(text: &str) -> bool {
    rx!(r"\b(password|passcode|mot de passe|pin code|code pin|cvv|card number|num[ée]ro de carte|seed phrase|private key)\b").is_match(text)
        // a key or token pasted on its own, whatever words come with it
        || rx!(r"(?:\bsk-[A-Za-z0-9_-]{20,}|\bgsk_[A-Za-z0-9]{20,}|\bAIza[0-9A-Za-z_-]{30,}|\bAQ\.[0-9A-Za-z_.-]{30,}|\bgh[pousr]_[A-Za-z0-9]{30,}|\bgithub_pat_[A-Za-z0-9_]{30,}|\bxox[abprs]-[A-Za-z0-9-]{10,}|-----BEGIN [A-Z ]*PRIVATE KEY-----)").is_match(text)
}

/// Saves a rule (`kind` "rule"), a note ("note") or a fact (anything else). Returns what was kept, as a sentence
/// for the model. Passwords, card numbers and private keys are never kept.
pub fn remember(text: &str, kind: &str) -> String {
    remember_reviewed(text,kind).0
}

pub fn remember_fact(fact:&str)->String {
    remember(fact,"fact")
}

/// A single local change. No transcript or on-disk undo log.
pub struct Change {
    before:Vec<String>,
    after:Vec<String>,
    at:std::time::Instant,
}

impl Change {
    pub fn undo(self)->bool {
        with(|list|{
            if self.at.elapsed().as_secs()>=600 || *list!=self.after {return false}
            let disk=std::fs::read(paths::data(FILE)).ok()
                .and_then(|bytes|serde_json::from_slice::<Vec<String>>(&bytes).ok());
            if disk.as_ref()!=Some(&self.after) || !save(&self.before,true){return false}
            *list=self.before;
            true
        })
    }
}

pub fn remember_reviewed(text:&str,kind:&str)->(String,Option<Change>) {
    let text=text.trim();
    if is_secret(text) {
        return ("Not kept: passwords, card numbers and private keys don't go in memory (it's plain text on this PC). A password manager is the safe place.".into(),None);
    }
    let note=kind=="note";
    let item=if note {
        let now=pixo_core::time::local_now();
        let body=if len(text)>NOTE_LENGTH {format!("{}…",cut(text,NOTE_LENGTH))} else {text.to_owned()};
        format!("Note ({} {}): {body}",now.day,&month_name(now.month)[..3])
    }else{
        let mut value=text.replace('\n'," ");
        if kind=="rule" {value=format!("Rule: {value}");}
        let value=cut(&value,MAX_LENGTH).to_string();
        if len(&value)<3{return ("Nothing to remember.".into(),None)}
        value
    };
    with(|list| {
        let mut next=list.clone();
        next.retain(|f| !(crate::guard::same_text(f,&item) || !note && is_rule(f)==is_rule(&item) && !is_note(f) && similar(f,&item)));
        next.push(item.clone());
        while next.len()>MAX {
            let oldest=if note {next.iter().position(|m|!is_rule(m)).unwrap_or(0)}else{0};
            next.remove(oldest);
        }
        let message=format!("Remembered: {item}");
        if next==*list {return (message,None)}
        if !save(&next,false){return ("Could not save memory. Nothing changed.".into(),None)}
        let before=std::mem::replace(list,next.clone());
        (message,Some(Change{before,after:next,at:std::time::Instant::now()}))
    })
}

/// Forgets every fact containing the words.
pub fn forget(about: &str) -> String {
    let about = about.trim();
    if about.is_empty() {
        return "Nothing to forget.".into();
    }
    let needle = about.to_lowercase();
    with(|list| {
        let before = list.len();
        list.retain(|f| !f.to_lowercase().contains(&needle));
        let n = before - list.len();
        save(list, n > 0);
        if n == 0 {
            format!("Nothing matched “{about}”.")
        } else {
            format!("Forgot {n} fact{}.", if n == 1 { "" } else { "s" })
        }
    })
}

/// Removes exactly this entry (the Preferences list's delete button).
pub fn remove(fact: &str) {
    with(|list| {
        if let Some(i) = list.iter().position(|f| f == fact) {
            list.remove(i);
        }
        save(list, true);
    });
}

pub fn clear() {
    with(|list| {
        list.clear();
        save(list, true);
    });
}

/// Two facts about the same thing ("my editor is VS Code" / "my editor is Rider"): the first words match.
fn similar(a: &str, b: &str) -> bool {
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    let wa: Vec<&str> = a.split(' ').filter(|w| !w.is_empty()).collect();
    let wb: Vec<&str> = b.split(' ').filter(|w| !w.is_empty()).collect();
    let n = 4.min(wa.len()).min(wb.len());
    n >= 3 && wa[..n - 1] == wb[..n - 1]
}

#[cfg(test)]
pub(crate) fn reset() {
    *lock(&FACTS) = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guarded_memory_undo() {
        let (_guard,_dir)=crate::util::testing::data();
        reset();
        remember("my editor is Code","fact");
        let before=all();
        let (_,change)=remember_reviewed("my editor is Rider","fact");
        assert!(change.unwrap().undo());
        reset();
        assert_eq!(all(),before);
        let (_,change)=remember_reviewed("save this","note");
        remember("use French","rule");
        assert!(!change.unwrap().undo());
        assert_eq!(rules(),["use French"]);
    }

    #[test]
    fn remembers_replaces_and_forgets() {
        let (_guard, dir) = crate::util::testing::data();
        // a file as Pixo 2 wrote it
        std::fs::write(dir.join(FILE), "[\r\n  \"I work in Casablanca\",\r\n  \"Rule: answer in French\",\r\n  \"Note (18 Nov): wifi code\\nABCD-1234\"\r\n]").expect("write");
        let _ = std::fs::remove_file(dir.join("ai-memory.json.bak"));
        reset();
        assert_eq!(facts(), ["I work in Casablanca"]);
        assert_eq!(rules(), ["answer in French"]);
        assert_eq!(notes(), ["Note (18 Nov): wifi code\nABCD-1234"]);

        assert_eq!(remember("my editor is VS Code", "fact"), "Remembered: my editor is VS Code");
        assert_eq!(remember("my editor is Rider", ""), "Remembered: my editor is Rider");
        assert_eq!(facts(), ["I work in Casablanca", "my editor is Rider"], "the same thing said again replaces the old fact");
        assert_eq!(remember("always answer\nbriefly", "rule"), "Remembered: Rule: always answer briefly");
        assert_eq!(remember("hi", "fact"), "Nothing to remember.");
        assert!(remember("my password is hunter2", "note").starts_with("Not kept: passwords"));
        assert!(remember("le numéro de carte 4111", "fact").starts_with("Not kept"));
        assert!(!all().iter().any(|m| m.contains("hunter2") || m.contains("4111")));
        let note = remember("line one\nline two", "note");
        assert!(note.starts_with("Remembered: Note (") && note.ends_with("): line one\nline two"), "{note}");
        assert_eq!(remember(&"x".repeat(300), "fact").len(), "Remembered: ".len() + 220);

        // what's on disk is what Pixo 2 reads: a list of texts
        reset();
        assert_eq!(all().len(), 7);
        assert_eq!(forget("EDITOR"), "Forgot 1 fact.");
        assert!(!dir.join("ai-memory.json.bak").exists(), "nothing forgotten stays behind");
        assert_eq!(forget("zzz"), "Nothing matched “zzz”.");
        assert_eq!(forget(" "), "Nothing to forget.");
        remove("I work in Casablanca");
        assert!(facts().iter().all(|f| f != "I work in Casablanca"));
        clear();
        reset();
        assert!(all().is_empty());
    }

    #[test]
    fn full_memory_drops_the_oldest_but_rules_last() {
        let (_guard, _dir) = crate::util::testing::data();
        reset();
        clear();
        remember("be brief", "rule");
        for i in 0..MAX + 5 {
            remember(&format!("thing number {i} is here"), "note");
        }
        let list = all();
        assert_eq!(list.len(), MAX);
        assert!(is_rule(&list[0]), "notes pushed out notes, not the rule");
        clear();
    }
}

#[test]
fn keys_alone_are_secrets() {
    assert!(is_secret(concat!("my key is AIza", "SyA-0123456789abcdefghijklmnopqrstu")));
    assert!(is_secret(concat!("gsk_", "abcdefghij0123456789ABCD")));
    assert!(!is_secret("I like sk-8 skating and gsk_short"));
}
