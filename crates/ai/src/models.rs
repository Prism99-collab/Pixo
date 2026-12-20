//! The AI's model lists (Google's, Groq's), kept on disk (`ai-models.json`, Pixo 2's file) so nothing ever waits
//! for them: the usage card and the first answer use the last known lists at once, and fresh ones are read from
//! the internet in the background (at start, then every 6 hours). A list that couldn't be read is asked for again a
//! couple of minutes later.

use crate::keys;
use crate::util::lock;
use pixo_core::{store, time};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct GeminiModel {
    pub id: String,
    pub name: String,
    pub tools: bool,
    /// It can hear speech.
    pub audio: bool,
    /// Its place: the tier, then the newer the higher.
    pub rank: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct GroqModel {
    pub id: String,
    pub name: String,
    pub rank: i32,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct ModelStore {
    gemini: Vec<GeminiModel>,
    groq: Vec<GroqModel>,
}

const FILE: &str = "ai-models.json";
const SIX_HOURS: i64 = 6 * 3600;

static STORED: Mutex<Option<ModelStore>> = Mutex::new(None);
/// The lists in memory, each with when it was read (unix seconds).
pub(crate) static GEMINI: Mutex<Option<(Vec<GeminiModel>, i64)>> = Mutex::new(None);
pub(crate) static GROQ: Mutex<Option<(Vec<GroqModel>, i64)>> = Mutex::new(None);
static GEMINI_REFRESH: AtomicBool = AtomicBool::new(false);
static GROQ_REFRESH: AtomicBool = AtomicBool::new(false);

pub(crate) fn forget() {
    *lock(&GEMINI) = None;
    *lock(&GROQ) = None;
}

fn stored() -> ModelStore {
    lock(&STORED).get_or_insert_with(|| store::load(FILE).unwrap_or_default()).clone()
}

pub(crate) fn stored_gemini() -> Vec<GeminiModel> {
    stored().gemini
}

pub(crate) fn stored_groq() -> Vec<GroqModel> {
    stored().groq
}

pub(crate) fn store_models(gemini: Option<&[GeminiModel]>, groq: Option<&[GroqModel]>) {
    let mut guard = lock(&STORED);
    let s = guard.get_or_insert_with(|| store::load(FILE).unwrap_or_default());
    if let Some(list) = gemini {
        s.gemini = list.to_vec();
    }
    if let Some(list) = groq {
        s.groq = list.to_vec();
    }
    store::save(FILE, s);
}

/// The known names, in case no list was ever read.
pub(crate) fn default_gemini() -> Vec<GeminiModel> {
    let m = |id: &str, name: &str, audio: bool, rank: i32| GeminiModel { id: id.into(), name: name.into(), tools: true, audio, rank };
    vec![m("gemini-flash-lite-latest", "Gemini Flash-Lite", true, 3000), m("gemini-flash-latest", "Gemini Flash", true, 2000), m("gemma-4-31b-it", "Gemma 4 31B", false, 1031), m("gemma-4-26b-a4b-it", "Gemma 4 26B", false, 1026)]
}

pub(crate) fn default_groq() -> Vec<GroqModel> {
    vec![GroqModel { id: "openai/gpt-oss-120b".into(), name: "GPT-OSS 120B".into(), rank: 300 }, GroqModel { id: "openai/gpt-oss-20b".into(), name: "GPT-OSS 20B".into(), rank: 240 }]
}

fn fresh<T>(list: &Mutex<Option<(Vec<T>, i64)>>) -> bool {
    lock(list).as_ref().is_some_and(|(_, at)| time::now_unix() - at < SIX_HOURS)
}

fn refresh_behind(busy: &'static AtomicBool, read: fn()) {
    if busy.swap(true, Ordering::AcqRel) {
        return;
    }
    let spawned = std::thread::Builder::new().name("ai models".into()).spawn(move || {
        read();
        busy.store(false, Ordering::Release);
    });
    if spawned.is_err() {
        busy.store(false, Ordering::Release);
    }
}

/// Google's models now, without waiting: the list in memory, else the one saved, else the known names (a fresh
/// read starts behind when the list is old). Instant.
pub fn gemini_now() -> Vec<GeminiModel> {
    if !fresh(&GEMINI) && keys::has_gemini_key() {
        refresh_behind(&GEMINI_REFRESH, || drop(crate::gemini::models()));
    }
    if let Some((list, _)) = lock(&GEMINI).as_ref() {
        return list.clone();
    }
    Some(stored_gemini()).filter(|l| !l.is_empty()).unwrap_or_else(default_gemini)
}

/// Groq's models now, without waiting (same as Google's). Instant.
pub fn groq_now() -> Vec<GroqModel> {
    if !fresh(&GROQ) && keys::has_groq_key() {
        refresh_behind(&GROQ_REFRESH, || drop(crate::groq::models()));
    }
    if let Some((list, _)) = lock(&GROQ).as_ref() {
        return list.clone();
    }
    Some(stored_groq()).filter(|l| !l.is_empty()).unwrap_or_else(default_groq)
}

/// Both lists read fresh (or already fresh): what the usage card waits for in the background, never in front.
/// BLOCKS for the two requests.
pub fn refresh() {
    if keys::has_gemini_key() {
        crate::gemini::models();
    }
    if keys::has_groq_key() {
        crate::groq::models();
    }
}

/// Are the lists in memory fresh (read from the internet in the last 6 hours)? Instant.
pub fn lists_fresh() -> bool {
    (!keys::has_gemini_key() || fresh(&GEMINI)) && (!keys::has_groq_key() || fresh(&GROQ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_lists_load_and_defaults_stand_in() {
        let (_guard, dir) = crate::util::testing::data();
        for file in [keys::GEMINI_FILE, keys::GROQ_FILE] {
            let _ = std::fs::remove_file(dir.join(file));
        }
        let _ = std::fs::remove_file(dir.join(FILE));
        *lock(&STORED) = None;
        forget();
        assert_eq!(gemini_now(), default_gemini());
        assert_eq!(groq_now().iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["openai/gpt-oss-120b", "openai/gpt-oss-20b"]);
        assert!(lists_fresh(), "no key: nothing to be stale");

        // a file as Pixo 2 wrote it
        std::fs::write(dir.join(FILE), r#"{"Gemini":[{"Id":"gemini-3.5-flash-lite","Name":"Gemini 3.5 Flash-Lite","Tools":true,"Audio":true,"Rank":3035}],"Groq":[{"Id":"qwen/qwen3-32b","Name":"Qwen 3 32B","Rank":221}]}"#).expect("write");
        *lock(&STORED) = None;
        assert_eq!(gemini_now(), [GeminiModel { id: "gemini-3.5-flash-lite".into(), name: "Gemini 3.5 Flash-Lite".into(), tools: true, audio: true, rank: 3035 }]);
        assert_eq!(groq_now(), [GroqModel { id: "qwen/qwen3-32b".into(), name: "Qwen 3 32B".into(), rank: 221 }]);
        store_models(None, Some(&default_groq()));
        *lock(&STORED) = None;
        assert_eq!((stored_gemini().len(), stored_groq().len()), (1, 2), "one list saved, the other kept");
        let _ = std::fs::remove_file(dir.join(FILE));
        *lock(&STORED) = None;
    }
}
