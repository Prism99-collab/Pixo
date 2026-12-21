//! What the AI learns on this PC, as it works, so it gets it right faster each time:
//!  • recipes: for a request that got done, the steps that did it ("call sam on discord" → use_app keys ctrl+k,
//!    type "sam", keys enter, click "Start Voice Call"). A similar request later gets them as a head start;
//!  • lessons: short rules it saved itself after a correction or after finding what works on this PC;
//!  • habits: what this person reaches for (their music app, the apps they open, the people they call).
//!
//! All on this PC (`ai-learn.json`, the same shape as Pixo 2's), small, and wiped with one button in Preferences.
//! Reads are instant; a change writes one small file.

use crate::util::{cut, cut_with, field, len, lock, rx};
use pixo_core::{paths, store, time};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

const FILE: &str = "ai-learn.json";

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "PascalCase", default)]
pub struct Recipe {
    pub ask: String,
    pub steps: String,
    /// When it last worked (a date as C# wrote it).
    pub at: String,
    pub uses: i32,
    pub seconds: f64,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct Store {
    recipes: Vec<Recipe>,
    lessons: Vec<String>,
    habits: BTreeMap<String, BTreeMap<String, i32>>,
}

/// One step that ran: the tool, its arguments (JSON text) and whether it worked.
#[derive(Clone, Debug, Default)]
pub struct Step {
    pub tool: String,
    pub args: String,
    pub ok: bool,
}

static STORE: Mutex<Option<Store>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Store) -> R) -> R {
    let mut guard = lock(&STORE);
    f(guard.get_or_insert_with(|| store::load(FILE).unwrap_or_default()))
}

fn save(s: &Store) {
    store::save(FILE, s);
}

const STOP: [&str; 38] = [
    "the", "a", "an", "to", "on", "in", "of", "and", "my", "me", "for", "it", "is", "please", "can", "you", "i", "le", "la", "les", "de", "du", "des", "et", "sur", "mon", "ma", "mes", "un", "une", "pour", "stp", "bro",
    "with", "at", "this", "that", "",
];

fn words(s: &str) -> BTreeSet<String> {
    let lower = s.to_lowercase();
    rx!(r"[\p{L}\p{N}][\p{L}\p{N}'\-]*").find_all(&lower).iter().map(|m| m.as_str()).filter(|w| len(w) > 1 && !STOP.contains(w)).map(str::to_string).collect()
}

fn similarity(a: &BTreeSet<String>, b: &BTreeSet<String>) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    a.intersection(b).count() as f64 / a.union(b).count() as f64
}

fn days_since(at: &str) -> f64 {
    time::parse_iso(at).map_or(0.0, |t| (time::now_unix() - t) as f64 / 86400.0)
}

/// A request got done with these steps: kept (the same kind of request again updates it).
pub fn record(ask: &str, steps: &[Step], seconds: f64) {
    if steps.is_empty() || len(ask.trim()) < 3 {
        return;
    }
    let recipe = steps.iter().map(|s| format!("{}{}", if s.ok { "" } else { "(failed) " }, brief(&s.tool, &s.args))).collect::<Vec<_>>().join(" → ");
    let recipe = cut_with(&recipe, 400, "…");
    let now = crate::util::iso_local(time::now_unix());
    with(|s| {
        let w = words(ask);
        match s.recipes.iter_mut().find(|r| similarity(&words(&r.ask), &w) >= 0.75) {
            Some(same) => {
                same.steps = recipe;
                same.at = now;
                same.uses += 1;
                same.seconds = seconds;
            }
            None => s.recipes.push(Recipe { ask: cut(ask, 120).to_string(), steps: recipe, at: now, uses: 1, seconds }),
        }
        // the newest 60, and the ones used most
        if s.recipes.len() > 60 {
            let score = |r: &Recipe| r.uses as f64 * 3.0 - days_since(&r.at) * 0.2;
            s.recipes.sort_by(|a, b| score(b).total_cmp(&score(a)));
            s.recipes.truncate(60);
        }
        for step in steps.iter().filter(|s| s.ok) {
            note_habits(s, &step.tool, &step.args);
        }
        save(s);
    });
}

/// A step, the way a person would note it: "use_app discord: keys ctrl+k", "play_music spotify: lofi".
fn brief(tool: &str, args: &str) -> String {
    let Ok(n) = serde_json::from_str::<Value>(args) else { return tool.to_string() };
    if !n.is_object() && !n.is_null() {
        return tool.to_string();
    }
    let get = |k: &str| field(&n, k);
    match tool {
        // (what was typed is never kept: it could be a message or a password)
        "use_app" if get("action") == "type" => format!("use_app {}: type {}", get("app"), get("target")).trim().to_string(),
        "use_app" => format!("use_app {}: {} {}", get("app"), get("action"), format!("{} {}", get("target"), get("text")).trim()).trim().to_string(),
        "play_music" => format!("play_music {}: {}", get("where"), get("query")).trim().to_string(),
        "do_on_pc" => format!("do_on_pc: {}", get("command")),
        "run_powershell" => format!("run_powershell: {}", cut_with(&get("command"), 120, "…")),
        "open" => format!("open: {}{}", get("target"), get("path")),
        "find_files" => format!("find_files: {}", get("query")),
        "manage_window" => format!("manage_window {}: {}", get("app"), get("action")),
        _ if len(args) > 2 => format!("{tool}: {}", cut_with(&args.replace(['{', '}', '"'], ""), 80, "…")),
        _ => tool.to_string(),
    }
}

/// The recipes for requests most like this one (at most three).
pub fn like(ask: &str) -> Vec<Recipe> {
    let w = words(ask);
    with(|s| {
        let mut close: Vec<(f64, &Recipe)> = s.recipes.iter().map(|r| (similarity(&words(&r.ask), &w), r)).filter(|(sim, _)| *sim >= 0.34).collect();
        close.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.uses.cmp(&a.1.uses)));
        close.into_iter().take(3).map(|(_, r)| r.clone()).collect()
    })
}

/// A lesson the model saved itself (a newer lesson on the same thing replaces the old one). Returns what to tell it.
pub fn lesson(text: &str) -> String {
    let text = rx!(r"\s+").replace(text.trim(), " ");
    if len(&text) < 8 {
        return "Error: say the lesson in a sentence.".into();
    }
    let text = cut(&text, 240).to_string();
    with(|s| {
        let w = words(&text);
        s.lessons.retain(|l| similarity(&words(l), &w) < 0.6);
        s.lessons.push(text.clone());
        if s.lessons.len() > 40 {
            s.lessons.remove(0);
        }
        save(s);
    });
    format!("Learned: {text}")
}

pub fn lessons() -> Vec<String> {
    with(|s| s.lessons.clone())
}

fn note_habits(s: &mut Store, tool: &str, args: &str) {
    let Ok(n) = serde_json::from_str::<Value>(args) else { return };
    if !n.is_object() {
        return;
    }
    let mut add = |kind: &str, value: String| {
        if len(&value) <= 1 {
            return;
        }
        let v = value.trim().to_lowercase();
        if len(&v) > 40 {
            return;
        }
        *s.habits.entry(kind.to_string()).or_default().entry(v).or_default() += 1;
    };
    if tool == "play_music" {
        add("music app", field(&n, "where"));
    }
    if tool == "use_app" {
        add("apps used", field(&n, "app"));
        // only what looks like a name: never digits or symbols (a code or a password typed for the user)
        let text = field(&n, "text");
        if field(&n, "action") == "type" && len(&text) <= 24 && text.chars().all(|c| c.is_alphabetic() || matches!(c, ' ' | '\'' | '-' | '.')) {
            add("names typed in apps", field(&n, "text"));
        }
    }
    if tool == "do_on_pc" {
        if let Some(m) = rx!(r"^(?:open|lance|ouvre)\s+(.+)$").find(&field(&n, "command")) {
            add("apps opened", m.get(1).to_string());
        }
    }
}

/// One line per habit: the top few of each.
pub fn habits() -> Vec<String> {
    with(|s| {
        s.habits
            .iter()
            .filter(|(_, values)| !values.is_empty())
            .map(|(kind, values)| {
                let mut top: Vec<(&String, &i32)> = values.iter().collect();
                top.sort_by(|a, b| b.1.cmp(a.1));
                let top: Vec<String> = top.iter().take(4).map(|(k, n)| if **n > 1 { format!("{k} ({n}×)") } else { (*k).clone() }).collect();
                format!("{kind}: {}", top.join(", "))
            })
            .collect()
    })
}

/// Recipes and lessons kept.
pub fn count() -> usize {
    with(|s| s.recipes.len() + s.lessons.len())
}

pub fn clear() {
    let mut guard = lock(&STORE);
    *guard = Some(Store::default());
    let path = paths::data(FILE);
    let _ = std::fs::remove_file(&path);
    store::delete_backup(&path);
}

#[cfg(test)]
pub(crate) fn reset() {
    *lock(&STORE) = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(tool: &str, args: &str, ok: bool) -> Step {
        Step { tool: tool.into(), args: args.into(), ok }
    }

    #[test]
    fn briefs() {
        assert_eq!(brief("use_app", r#"{"app":"discord","action":"keys","text":"ctrl+k"}"#), "use_app discord: keys ctrl+k");
        assert_eq!(brief("use_app", r#"{"app":"discord","action":"look"}"#), "use_app discord: look");
        assert_eq!(brief("play_music", r#"{"query":"lofi","where":"spotify"}"#), "play_music spotify: lofi");
        assert_eq!(brief("open", r#"{"path":"C:\\a.txt"}"#), r"open: C:\a.txt");
        assert_eq!(brief("web_search", r#"{"query":"rust"}"#), "web_search: query:rust");
        assert_eq!(brief("see_screen", "{}"), "see_screen");
        assert_eq!(brief("open", "not json"), "open");
        assert_eq!(brief("run_powershell", &format!(r#"{{"command":"{}"}}"#, "x".repeat(200))).chars().count(), "run_powershell: ".len() + 121);
    }

    #[test]
    fn recipes_lessons_and_habits() {
        let (_guard, dir) = crate::util::testing::data();
        // a file as Pixo 2 wrote it
        std::fs::write(
            dir.join(FILE),
            r#"{"Recipes":[{"Ask":"call sam on discord","Steps":"use_app discord: keys ctrl+k","At":"2026-11-22T17:47:00.1234567+01:00","Uses":2,"Seconds":4.5}],"Lessons":["Spotify search needs the app focused first"],"Habits":{"music app":{"spotify":3,"youtube":1}}}"#,
        )
        .expect("write");
        reset();
        assert_eq!(count(), 2);
        assert_eq!(habits(), ["music app: spotify (3×), youtube"]);
        assert_eq!(like("please call Sam on Discord").len(), 1);
        assert!(like("what is the weather").is_empty());

        record("call sam on discord now", &[step("use_app", r#"{"app":"Discord","action":"type","text":"sam"}"#, true), step("use_app", r#"{"app":"discord","action":"click","target":"Call"}"#, false)], 3.0);
        let got = like("call sam on discord");
        assert_eq!(got.len(), 1, "the same kind of request updates its recipe");
        assert_eq!((got[0].uses, got[0].steps.as_str(), got[0].seconds), (3, "use_app Discord: type → (failed) use_app discord: click Call", 3.0));
        assert_eq!(habits(), ["apps used: discord", "music app: spotify (3×), youtube", "names typed in apps: sam"], "only steps that worked count");
        record("hi", &[step("open", "{}", true)], 1.0);
        record("open my notes", &[], 1.0);
        assert_eq!(count(), 2);

        assert_eq!(lesson("too short"), "Learned: too short");
        assert_eq!(lesson(" short "), "Error: say the lesson in a sentence.");
        assert_eq!(lesson("Spotify search needs   the app focused first, always"), "Learned: Spotify search needs the app focused first, always");
        assert_eq!(lessons(), ["too short", "Spotify search needs the app focused first, always"], "a newer lesson on the same thing replaces the old one");

        // it round-trips through the file
        reset();
        assert_eq!(count(), 3);
        for i in 0..70 {
            record(&format!("unique request alpha{i} beta{i} gamma{i}"), &[step("open", r#"{"target":"x"}"#, true)], 1.0);
        }
        assert_eq!(count() - lessons().len(), 60);
        clear();
        reset();
        assert_eq!((count(), habits().len()), (0, 0));
        record("log in to the bank", &[step("use_app", r#"{"app":"bank","action":"type","text":"Hunter2!"}"#, true)], 1.0);
        assert!(!habits().iter().any(|h| h.contains("Hunter2")), "a password-like text is never kept");
    }
}
