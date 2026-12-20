//! Groq, the AI's second engine: a free key (gsk_…) from console.groq.com, very fast (an answer in well under a
//! second), about 1,000 requests a day per model, but only 8,000 tokens a minute and no pictures. So it gets a
//! slimmer version of each request (short instructions, the recent messages, the tools this question needs), and
//! it's only asked when that fits what it has left this minute (it says, with every answer). Google takes
//! everything else. See `gemini::stream_smart` for how the two share the work.

use crate::gemini::{self, TierUsage};
use crate::keys;
use crate::models::{self, GroqModel};
use crate::openrouter::{self, Ask, Kind, Turn};
use crate::usage;
use crate::util::{cut, len, lock, rx, text_of};
use pixo_core::{http, time};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

const ENDPOINT: &str = "https://api.groq.com/openai/v1/chat/completions";
const MODELS_URL: &str = "https://api.groq.com/openai/v1/models";
const AUDIO_URL: &str = "https://api.groq.com/openai/v1/audio/transcriptions";

fn bearer(key: &str) -> String {
    format!("Bearer {key}")
}

pub(crate) fn parse_models(json: &Value) -> Vec<GroqModel> {
    let mut list = Vec::new();
    for m in json.get("data").and_then(Value::as_array).into_iter().flatten() {
        let id = text_of(m.get("id"));
        let context = m.get("context_window").and_then(Value::as_i64).unwrap_or(0);
        let active = m.get("active").and_then(Value::as_bool).unwrap_or(true);
        // chat models only: not speech, voice, safety filters or tiny-context ones
        if !active || context < 16000 || id.is_empty() || rx!(r"whisper|orpheus|tts|guard|safeguard|distil|playai|allam").is_match(&id) {
            continue;
        }
        list.push(GroqModel { name: pretty(&id), rank: rank(&id), id });
    }
    list
}

/// Groq's chat models for this key (read from Groq, so retired or new ones are followed), best first. Read every
/// 6 hours: then it BLOCKS up to 8 s per step; else it's the list in memory.
pub fn models() -> Vec<GroqModel> {
    let now = time::now_unix();
    if let Some((list, _)) = lock(&models::GROQ).as_ref().filter(|(_, at)| now - at < 6 * 3600) {
        return list.clone();
    }
    let mut list = Vec::new();
    if let Some(key) = keys::load_groq_key() {
        if let Ok(res) = http::send(&http::Request::get(MODELS_URL).header("Authorization", &bearer(&key)).timeout(8000)) {
            if res.status == 401 {
                usage::refuse_key(Some(&key));
            }
            if res.ok() {
                list = res.json::<Value>().map(|json| parse_models(&json)).unwrap_or_default();
            }
        }
    }
    let fetched = !list.is_empty();
    if !fetched {
        list = models::stored_groq(); // the last list Groq gave
    }
    if list.is_empty() {
        list = models::default_groq();
    }
    list.sort_by(|a, b| b.rank.cmp(&a.rank));
    *lock(&models::GROQ) = Some((list.clone(), if fetched { now } else { now - 6 * 3600 + 120 }));
    if fetched {
        models::store_models(None, Some(&list));
    }
    list
}

/// The strongest first (it's fast either way): GPT-OSS 120B, then Qwen and Kimi, Llama, then the small ones.
fn rank(id: &str) -> i32 {
    let s = id.to_lowercase();
    let size = rx!(r"(\d+)b\b", "").find(&s).map_or(30, |m| m.get(1).parse::<i32>().unwrap_or(i32::MAX));
    // a newer mid-size Qwen or Kimi beats GPT-OSS 20B; GPT-OSS 120B stays on top by its size
    let family = [("gpt-oss", 200), ("kimi", 210), ("qwen", 205), ("llama", 150), ("deepseek", 140)].iter().find(|(name, _)| s.contains(name)).map_or(100, |(_, points)| *points);
    family + (size / 2).min(99)
}

fn pretty(id: &str) -> String {
    let s = id.rsplit('/').next().unwrap_or(id);
    let s = rx!(r"^gpt-oss").replace(s, "GPT-OSS");
    let s = rx!(r"^qwen(\d)").replace(&s, "Qwen $1");
    let s = rx!(r"(\d+)b\b", "").replace(&s, "$1B");
    let s = s.replace('-', " ").replace("GPT OSS", "GPT-OSS");
    let mut c = s.trim().chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// A model's name for the chat: "Groq · GPT-OSS 120B" for "groq:openai/gpt-oss-120b" (anything else as it is).
pub fn name(id: &str) -> String {
    match id.strip_prefix("groq:") {
        Some(model) => format!("Groq · {}", lock(&models::GROQ).as_ref().and_then(|(list, _)| list.iter().find(|m| m.id == model)).map(|m| m.name.clone()).unwrap_or_else(|| pretty(model))),
        None => id.to_string(),
    }
}

/// The Groq models to try, the chosen one first, without those used up or retired. May BLOCK like `models`.
pub(crate) fn chain(chosen: Option<&str>) -> Vec<String> {
    let key = keys::load_groq_key();
    let mut order: Vec<String> = chosen.filter(|c| !c.is_empty()).map(str::to_string).into_iter().collect();
    for m in models() {
        if !order.contains(&m.id) {
            order.push(m.id);
        }
    }
    order.retain(|id| !gemini::spent(&format!("groq:{id}")) && !usage::retired(&format!("groq:{id}"), key.as_deref()));
    order
}

// ───────────────────────────── a request, made to fit ─────────────────────────────

const CORE_TOOLS: [&str; 11] = ["read_here", "do_on_pc", "play_music", "use_app", "notch_data", "open", "find_files", "research", "run_powershell", "manage_window", "learn"];

/// The tools a question needs beyond the core ones, by its words.
const BY_WORDS: [(&str, &[&str]); 18] = [
    (r"price|prix|stock|share|crypto|coin|bitcoin|btc|eth|sol|market|chart|graph|nasdaq|s&p|dow|forex|gold|oil|bourse|cours", &["price_history"]),
    (r"file|folder|document|word|excel|pdf|docx|xlsx|pptx|powerpoint|ppt|slides|presentation|deck|workbook|diapo|spreadsheet|report|budget|invoice|\.ics|csv|save|write|create a|make a|txt", &["write_file", "read_file", "list_folder"]),
    (r"picture|image|photo|draw|wallpaper|logo|dessin|illustrat|poster|affiche|png|jpeg|jpg|paint", &["create_image"]),
    (r"news|headline|actu", &["news"]),
    (r"calendar|agenda|meeting|schedule|my day|appointment|rendez|r[ée]union|brief|free (today|tomorrow|at)|busy", &["calendar"]),
    (r"video|youtube|stream|watch|clip|live|vidéo|regarde", &["youtube"]),
    (r"screen|écran|ecran|see|vois|look", &["see_screen"]),
    (r"remember|forget|souviens|oublie", &["remember", "forget"]),
    // where a choice can matter
    (r"send|message|dm|delete|remove|move|overwrite|replace|buy|post|which|envoie|supprime|d[ée]place|lequel|laquelle", &["ask_user"]),
    // a note for the Notes page (and a reminder when it has a time)
    (r"\bnotes?\b|\bnota\b|jot", &["add_note", "do_on_pc"]),
    (r"notification|missed|miss|alert", &["recent_notifications"]),
    (r"download|visited|history|historique|website i", &["browser_history"]),
    (r"http|www\.|\.com|link|page|article|site", &["read_webpage", "web_search"]),
    (r"undo|take back|annule", &["undo_last"]),
    (r"tell me when|notify|let me know", &["notify"]),
    (r"clipboard|copied|copie", &["clipboard"]),
    (r"battery|cpu|ram|memory|disk|pc status|slow", &["pc_status"]),
    (r"show me the|open the .* page|notch page", &["notch_page"]),
];

fn role(m: &Value) -> &str {
    m.get("role").and_then(Value::as_str).unwrap_or("")
}

fn is_auto(m: &Value) -> bool {
    m.get("auto").is_some_and(|a| !a.is_null())
}

/// The conversation as Groq gets it: the short instructions, the recent messages (from a question on, so no step
/// loses its question), long step results cut, pictures as a word, and only the tools this question needs.
fn for_groq(ask: &Ask, keep: usize) -> (Vec<Value>, Vec<Value>) {
    let rest: Vec<&Value> = ask.messages.iter().filter(|m| role(m) != "system").collect();
    let mut start = rest.len().saturating_sub(keep);
    // from a real question on (an automatic "check before finishing" message isn't one)
    while start < rest.len() && (role(rest[start]) != "user" || is_auto(rest[start])) {
        start += 1;
    }
    if start >= rest.len() {
        start = rest.iter().rposition(|m| role(m) == "user" && !is_auto(m)).unwrap_or(0);
    }
    let own = text_of(ask.messages.iter().find(|m| role(m) == "system").and_then(|m| m.get("content")));
    let system = ask.compact_system.clone().unwrap_or_else(|| crate::util::cut_with(&own, 12000, "\n…(cut)"));
    let mut list = vec![json!({ "role": "system", "content": system })];
    let mut used: Vec<String> = Vec::new();
    let mut question = String::new();
    for m in rest.iter().skip(start).filter(|m| m.is_object()) {
        let mut copy = (*m).clone();
        if let Some(parts) = copy.get("content").and_then(Value::as_array) {
            let words: Vec<String> = parts.iter().filter(|p| p.get("type").and_then(Value::as_str) == Some("text")).map(|p| text_of(p.get("text"))).collect();
            copy["content"] = json!(format!("{} [a picture was attached]", words.join(" ")));
        }
        let content = copy.get("content").filter(|c| !c.is_null()).map(|c| text_of(Some(c)));
        match (role(&copy), content) {
            ("user", Some(text)) => question = text,
            ("tool", Some(big)) if len(&big) > 1500 => copy["content"] = json!(format!("{}\n…(cut)", cut(&big, 1500))),
            _ => {}
        }
        for call in copy.get_mut("tool_calls").and_then(Value::as_array_mut).into_iter().flatten() {
            if let Some(o) = call.as_object_mut() {
                o.remove("extra_content"); // Google's signature: not Groq's business
                used.extend(o.get("function").and_then(|f| f.get("name")).filter(|n| !n.is_null()).map(|n| text_of(Some(n))));
            }
        }
        list.push(copy);
    }
    if ask.tools.is_empty() {
        return (list, Vec::new());
    }
    let mut want: Vec<&str> = CORE_TOOLS.to_vec();
    want.extend(used.iter().map(String::as_str));
    let a = question.to_lowercase();
    for (i, (pattern, names)) in BY_WORDS.iter().enumerate() {
        if by_words(i, pattern).is_match(&a) {
            want.extend(names.iter());
        }
    }
    let slim = ask.tools.iter().filter(|t| t.get("function").and_then(|f| f.get("name")).and_then(Value::as_str).is_some_and(|n| want.contains(&n))).cloned().collect();
    (list, slim)
}

fn by_words(i: usize, pattern: &str) -> &'static crate::rx::Rx {
    static ALL: std::sync::LazyLock<Vec<crate::rx::Rx>> = std::sync::LazyLock::new(|| BY_WORDS.iter().map(|(p, _)| crate::rx::Rx::cs(p)).collect());
    debug_assert_eq!(BY_WORDS[i].0, pattern);
    &ALL[i]
}

/// About how many tokens a request is (Groq counts what's sent plus what comes back): its JSON's length, counted
/// the way Pixo 2 wrote it (every non-English character as six), over 3.4.
fn tokens_in(messages: &[Value], tools: &[Value]) -> i64 {
    let size = |v: &[Value]| serde_json::to_string(v).map_or(0, |s| s.chars().map(|c| if c.is_ascii() { 1 } else { 6 * c.len_utf16() }).sum::<usize>());
    ((size(messages) + if tools.is_empty() { 0 } else { size(tools) }) as f64 / 3.4) as i64
}

/// The request for this model, made to fit (fewer messages until it does), or `None`: not Groq's size.
fn fitted(id: &str, ask: &Ask, smart: bool) -> Option<(Value, i64)> {
    let (mut messages, mut tools) = for_groq(ask, 10);
    let mut need = tokens_in(&messages, &tools) + 900;
    if need > 7000 {
        (messages, tools) = for_groq(ask, 4);
        need = tokens_in(&messages, &tools) + 900;
    }
    if need > 7400 {
        return None;
    }
    let mut body = json!({
        "model": id, "messages": messages, "stream": true, "stream_options": { "include_usage": true },
        "max_completion_tokens": if smart { 4096 } else { 1500 },
    });
    if let Some(t) = ask.temperature {
        body["temperature"] = json!(t.min(1.0));
    }
    if id.contains("gpt-oss") {
        body["reasoning_effort"] = json!(if smart { "medium" } else { "low" }); // it thinks before it answers: briefly for quick ones
    }
    if !tools.is_empty() {
        body["tools"] = json!(tools);
    }
    Some((body, need))
}

/// One request to one Groq model. Blocks.
pub(crate) fn ask(key: &str, id: &str, ask: &Ask, smart: bool, on_text: &dyn Fn(&str), on_thinking: &dyn Fn(), stop: &dyn Fn() -> bool) -> Turn {
    const TOO_BIG: &str = "too-big Groq can't take this one right now";
    let Some((body, need)) = fitted(id, ask, smart) else { return Turn::failed(TOO_BIG) };
    let now = time::now_unix();
    if usage::groq_now(Some(key), id).is_some_and(|s| ((s.minute_left as i64) < need && now < s.minute_back) || (s.day_left <= 0 && now < s.day_back)) {
        return Turn::failed(TOO_BIG);
    }
    let clock = Instant::now();
    let first_word = std::cell::Cell::new(0.0);
    let text = |piece: &str| {
        if first_word.get() == 0.0 {
            first_word.set(clock.elapsed().as_secs_f64() * 1000.0);
        }
        on_text(piece);
    };
    let turn = openrouter::send(ENDPOINT, key, &body, &text, on_thinking, stop, Kind::Groq);
    if !turn.headers.is_empty() {
        usage::groq_says(Some(key), id, &turn.headers);
    }
    let mark = format!("groq:{id}");
    match turn.error.as_deref() {
        None if !stop() => usage::took(&mark, if first_word.get() > 0.0 { first_word.get() } else { clock.elapsed().as_secs_f64() * 1000.0 }),
        Some(e) if e.starts_with("groq-key") => usage::refuse_key(Some(key)),
        _ => {}
    }
    // (never reached Groq, or turned away: not counted)
    if turn.error.as_deref().is_none_or(|e| !["quota", "too-big", "unsupported", "groq-key"].iter().any(|p| e.starts_with(p)) && !gemini::not_used(e)) {
        usage::count(&mark, Some(key), turn.tokens);
    }
    turn
}

/// Groq's errors, as the shared markers (see `gemini::explain`) and a few of its own.
pub(crate) fn explain(code: i32, body: &str) -> String {
    let e = serde_json::from_str::<Value>(body).ok().and_then(|j| j.get("error").cloned());
    let message = e.as_ref().and_then(|e| e.get("message")).filter(|m| !m.is_null()).map(|m| text_of(Some(m))).unwrap_or_else(|| body.to_string());
    let field = |name: &str| e.as_ref().and_then(|e| e.get(name)).filter(|v| !v.is_null()).map(|v| text_of(Some(v)));
    let kind = field("code").or_else(|| field("type")).unwrap_or_default();
    if code == 401 || kind == "invalid_api_key" {
        return "groq-key Groq didn't accept its key".into();
    }
    if code == 404 || kind == "model_not_found" || rx!(r"decommissioned|no longer supported|does not exist").is_match(&message) {
        return format!("unsupported retired {message}");
    }
    if code == 413 || rx!(r"Request too large|reduce your message size|context_length").is_match(&message) {
        return format!("too-big {message}");
    }
    if code == 429 || kind == "rate_limit_exceeded" {
        return format!("{}{message}", if rx!(r"per day|\(RPD\)|\(TPD\)").is_match(&message) { "quota-day " } else { "quota-minute " });
    }
    if code >= 500 {
        return format!("quota-minute Groq had a hiccup ({code})");
    }
    if kind == "tool_use_failed" || rx!(r"Failed to call a function|failed_generation|tool call validation").is_match(&message) {
        return "quota-minute its tool call didn't come out right".into();
    }
    if code == 400 && rx!(r"does not support|not supported|image|vision").is_match(&message) {
        return format!("unsupported {message}");
    }
    cut(&message, 300).to_string()
}

/// Groq's requests left, all its chat models together (each has its own ~1,000 a day). The numbers are Groq's
/// own, from its last answer; its day refills a little every minute, so what's left grows back as time passes.
/// `quick`: with the list already known (instant); else it may BLOCK like `models`.
pub fn usage_today(quick: bool) -> Vec<TierUsage> {
    usage_from(|| if quick { models::groq_now() } else { models() })
}

// Interpolate between the provider's reading and its reported refill time.
// If no reset was supplied, estimate from the nominal refill rate.
fn refill(limit: i32, left: i32, at: i64, back: i64, now: i64, period: i64) -> i32 {
    let left = left.clamp(0, limit);
    let elapsed = now.saturating_sub(at).max(0) as f64;
    let restored = if back > at {
        elapsed * (limit - left) as f64 / (back - at) as f64
    } else {
        elapsed * limit as f64 / period as f64
    };
    (left as f64 + restored).min(limit as f64) as i32
}

/// For drawing a usage view without starting a provider request.
pub fn usage_cached() -> Vec<TierUsage> {
    usage_from(|| Some(models::stored_groq()).filter(|list| !list.is_empty()).unwrap_or_else(models::default_groq))
}

fn usage_from(load: impl FnOnce() -> Vec<GroqModel>) -> Vec<TierUsage> {
    let Some(key) = keys::groq_key_if_usable() else { return Vec::new() };
    let key = Some(key.as_str());
    let models: Vec<GroqModel> = load().into_iter().filter(|m| !usage::retired(&format!("groq:{}", m.id), key)).collect();
    if models.is_empty() {
        return Vec::new();
    }
    let now = time::now_unix();
    let (mut limit, mut left, mut minute_left, mut minute_limit, mut tokens, mut exact) = (0, 0, 0, 0, 0, true);
    for m in &models {
        let st = usage::groq_now(key, &m.id);
        let day = st.map(|s| s.day_limit).filter(|d| *d > 0).unwrap_or(1000);
        let mark = format!("groq:{}", m.id);
        let have = if let Some(s) = st.filter(|s| s.day_left >= 0 && s.day_limit > 0) {
            refill(day, s.day_left, s.at, s.day_back, now, 86400)
        } else {
            exact = false;
            (day - usage::of(&mark, key).0).max(0)
        };
        limit += day;
        left += have;
        if let Some(s) = st.filter(|s| s.minute_limit > 0 && s.minute_left >= 0) {
            minute_limit += s.minute_limit;
            minute_left += refill(s.minute_limit, s.minute_left, s.at, s.minute_back, now, 60);
        }
        tokens += usage::tokens_of(&format!("groq:{}", m.id), key);
    }
    vec![TierUsage { tier: "groq".into(), name: "Groq".into(), used: limit - left, limit, versions: models.len() as i32, minute_used: minute_limit - minute_left, minute_limit, tokens, exact, paid: false }]
}

/// Does Groq accept this key: `Some(true)` yes, `Some(false)` no, `None` couldn't tell. BLOCKS up to 10 s per step.
pub(crate) fn check_key(key: &str) -> Option<bool> {
    let res = http::send(&http::Request::get(MODELS_URL).header("Authorization", &bearer(key)).timeout(10_000)).ok()?;
    match res.status {
        s if (200..300).contains(&s) => Some(true),
        401 | 403 => Some(false),
        _ => None,
    }
}

/// The recording as a web form: the file, the model, a plain JSON answer.
fn audio_form(wav: &[u8], boundary: &str) -> Vec<u8> {
    let mut body = Vec::with_capacity(wav.len() + 600);
    body.extend(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\n").as_bytes());
    body.extend(wav);
    for (name, value) in [("model", "whisper-large-v3-turbo"), ("response_format", "json"), ("temperature", "0")] {
        body.extend(format!("\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}").as_bytes());
    }
    body.extend(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

/// Speech to text with Groq's Whisper: fast, many languages, written as it was said. Blocks up to 30 s per step.
pub(crate) fn transcribe(key: &str, wav: &[u8], cancel: &AtomicBool) -> Result<String, String> {
    let boundary = format!("pixo{:016x}{:08x}", time::tick_ms(), wav.len());
    let request = http::Request::post(AUDIO_URL, audio_form(wav, &boundary)).header("Authorization", &bearer(key)).header("Content-Type", &format!("multipart/form-data; boundary={boundary}")).timeout(30_000);
    let res = http::send(&request).map_err(|err| format!("Groq couldn't write it down: {err}"))?;
    if cancel.load(Ordering::Relaxed) {
        return Err("Cancelled".into());
    }
    let text = res.text();
    if !res.ok() {
        let err = explain(res.status as i32, &text);
        if err.starts_with("groq-key") {
            usage::refuse_key(Some(key));
        }
        return Err(err);
    }
    usage::count("groq:whisper-large-v3-turbo", Some(key), 0);
    let json: Value = serde_json::from_str(&text).map_err(|_| "Groq couldn't write it down: the answer couldn't be read".to_string())?;
    Ok(text_of(json.get("text")).trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refill_respects_reported_reset_and_never_goes_negative() {
        assert_eq!(refill(1000, 950, 100, 130, 115, 86400), 975);
        assert_eq!(refill(8000, 0, 100, 160, 160, 60), 8000);
        assert_eq!(refill(8000, 0, 100, 100, 130, 60), 4000);
        assert_eq!(refill(1000, -5, 100, 130, 90, 86400), 0);
    }

    #[test]
    fn model_list_names_and_ranks() {
        let json = json!({"data": [
            {"id": "llama-3.3-70b-versatile", "context_window": 131072, "active": true},
            {"id": "openai/gpt-oss-120b", "context_window": 131072},
            {"id": "openai/gpt-oss-20b", "context_window": 131072},
            {"id": "qwen/qwen3-32b", "context_window": 131072},
            {"id": "moonshotai/kimi-k2-instruct", "context_window": 131072},
            {"id": "whisper-large-v3", "context_window": 448000},
            {"id": "meta-llama/llama-guard-4-12b", "context_window": 131072},
            {"id": "tiny-model", "context_window": 8192},
            {"id": "retired-model-70b", "context_window": 131072, "active": false},
        ]});
        let mut list = parse_models(&json);
        list.sort_by(|a, b| b.rank.cmp(&a.rank));
        assert_eq!(
            list.iter().map(|m| (m.id.as_str(), m.name.as_str(), m.rank)).collect::<Vec<_>>(),
            [("openai/gpt-oss-120b", "GPT-OSS 120B", 260), ("moonshotai/kimi-k2-instruct", "Kimi k2 instruct", 225), ("qwen/qwen3-32b", "Qwen 3 32B", 221), ("openai/gpt-oss-20b", "GPT-OSS 20B", 210), ("llama-3.3-70b-versatile", "Llama 3.3 70B versatile", 185)]
        );
        assert!(parse_models(&json!({"error": {"message": "x"}})).is_empty());
        assert_eq!(rank("mystery-99999999999999999999b"), 199);
        assert_eq!((name("groq:qwen/qwen3-32b"), name("gemini-3-flash")), ("Groq · Qwen 3 32B".to_string(), "gemini-3-flash".to_string()));
    }

    fn tool(name: &str) -> Value {
        json!({"type": "function", "function": {"name": name, "parameters": {"type": "object", "properties": {}}}})
    }

    #[test]
    fn a_request_is_made_to_fit() {
        let all_tools: Vec<Value> = ["read_here", "do_on_pc", "open", "write_file", "read_file", "create_image", "news", "calendar", "see_screen", "ask_user", "pc_status", "web_search"].iter().map(|n| tool(n)).collect();
        let mut messages = vec![json!({"role": "system", "content": "The long instructions"})];
        messages.push(json!({"role": "user", "content": "an old question", "shown": "an old question"}));
        messages.push(json!({"role": "assistant", "content": "an old answer"}));
        messages.push(json!({"role": "user", "content": [{"type": "text", "text": "what's in this"}, {"type": "image_url", "image_url": {"url": "data:image/png;base64,AAAA"}}, {"type": "text", "text": "photo?"}]}));
        messages.push(json!({"role": "assistant", "content": "", "tool_calls": [{"id": "c1", "type": "function", "function": {"name": "news", "arguments": "{}"}, "extra_content": {"google": {"thought_signature": "s"}}}]}));
        messages.push(json!({"role": "tool", "tool_call_id": "c1", "content": "r".repeat(2000)}));
        messages.push(json!({"role": "user", "content": "[Check before finishing] done?", "auto": true}));
        let ask = Ask { messages, tools: all_tools, compact_system: Some("Short instructions".into()), ..Default::default() };

        let (list, tools) = for_groq(&ask, 3);
        assert_eq!(list[0], json!({"role": "system", "content": "Short instructions"}));
        assert_eq!(list.len(), 5, "three kept would start on a step: it starts from its question (the picture one), not the automatic message");
        assert_eq!(list[1]["content"], "what's in this photo? [a picture was attached]");
        assert_eq!(list[2]["tool_calls"][0].get("extra_content"), None);
        assert_eq!(list[3]["content"].as_str().map(|c| c.chars().count()), Some(1500 + "\n…(cut)".chars().count()));
        let names: Vec<&str> = tools.iter().filter_map(|t| t["function"]["name"].as_str()).collect();
        assert_eq!(names, ["read_here", "do_on_pc", "open", "news"], "the core tools and the one a step used: the last real words are the automatic check's");

        // the tools follow the question's words
        let about = |question: &str| {
            let a = Ask { messages: vec![json!({"role": "user", "content": question})], tools: ask.tools.clone(), ..Default::default() };
            for_groq(&a, 10).1.iter().filter_map(|t| t["function"]["name"].as_str().map(str::to_string)).filter(|n| !CORE_TOOLS.contains(&n.as_str())).collect::<Vec<_>>()
        };
        assert_eq!(about("Save this as a PDF"), ["write_file", "read_file"]);
        assert_eq!(about("what's on my calendar and how is my battery"), ["calendar", "pc_status"]);
        assert_eq!(about("draw a logo then delete the old one"), ["create_image", "ask_user"]);
        assert!(about("hello").is_empty());
        // no compact instructions: the conversation's own, cut
        let own = Ask { messages: vec![json!({"role": "system", "content": "s".repeat(13000)}), json!({"role": "user", "content": "hi"})], ..Default::default() };
        let (list, tools) = for_groq(&own, 10);
        assert_eq!((list[0]["content"].as_str().map(|c| c.chars().count()), tools.len()), (Some(12000 + "\n…(cut)".chars().count()), 0));
        // only automatic messages: from the start, never past the end
        let auto = Ask { messages: vec![json!({"role": "assistant", "content": "x"}), json!({"role": "user", "content": "y", "auto": true})], ..Default::default() };
        assert_eq!(for_groq(&auto, 1).0.len(), 3);
    }

    #[test]
    fn body_and_size() {
        let small = Ask { messages: vec![json!({"role": "system", "content": "S"}), json!({"role": "user", "content": "hi"})], tools: vec![tool("open")], temperature: Some(1.4), ..Default::default() };
        let (body, need) = fitted("openai/gpt-oss-120b", &small, false).expect("fits");
        assert_eq!((&body["model"], &body["stream"], &body["stream_options"], &body["max_completion_tokens"], &body["temperature"], &body["reasoning_effort"]), (&json!("openai/gpt-oss-120b"), &json!(true), &json!({"include_usage": true}), &json!(1500), &json!(1.0), &json!("low")));
        assert_eq!(body["tools"][0]["function"]["name"], "open");
        assert!(need > 900 && need < 1100);
        let (smart, _) = fitted("qwen/qwen3-32b", &Ask { tools: Vec::new(), temperature: None, ..small.clone() }, true).expect("fits");
        assert_eq!((&smart["max_completion_tokens"], smart.get("reasoning_effort"), smart.get("temperature"), smart.get("tools")), (&json!(4096), None, None, None));

        // too long for ten messages, fine with four; too long either way: not Groq's
        let mut long = small.clone();
        for i in 0..6 {
            long.messages.push(json!({"role": "user", "content": format!("{i} {}", "word ".repeat(950))}));
            long.messages.push(json!({"role": "assistant", "content": "ok"}));
        }
        let (body, need) = fitted("m", &long, false).expect("fits with fewer messages");
        assert!(body["messages"].as_array().map_or(0, Vec::len) <= 5 && need <= 7400);
        long.messages.push(json!({"role": "user", "content": "word ".repeat(6000)}));
        assert!(fitted("m", &long, false).is_none());
        // Pixo 2 counted every non-English character as six
        assert_eq!(tokens_in(&[json!("é")], &[]), (4 + 6) * 10 / 34);
        let turn = ask("gsk_never_sent_0000000000000", "m", &long, false, &|_| {}, &|| {}, &|| false);
        assert_eq!(turn.error.as_deref(), Some("too-big Groq can't take this one right now"));
    }

    #[test]
    fn groqs_errors_become_markers() {
        assert_eq!(explain(401, r#"{"error":{"message":"Invalid API Key","type":"invalid_request_error","code":"invalid_api_key"}}"#), "groq-key Groq didn't accept its key");
        assert!(explain(400, r#"{"error":{"message":"The model `x` has been decommissioned","code":"model_decommissioned"}}"#).starts_with("unsupported retired The model"));
        assert!(explain(413, r#"{"error":{"message":"Request too large for model"}}"#).starts_with("too-big Request too large"));
        assert!(explain(429, r#"{"error":{"message":"Rate limit reached on requests per day (RPD): Limit 1000","code":"rate_limit_exceeded"}}"#).starts_with("quota-day Rate limit"));
        assert!(explain(429, r#"{"error":{"message":"Rate limit reached on tokens per minute (TPM)"}}"#).starts_with("quota-minute Rate limit"));
        assert_eq!(explain(502, "<html>"), "quota-minute Groq had a hiccup (502)");
        assert_eq!(explain(400, r#"{"error":{"message":"Failed to call a function. Please adjust your prompt.","code":"tool_use_failed"}}"#), "quota-minute its tool call didn't come out right");
        assert!(explain(400, r#"{"error":{"message":"This model does not support image input"}}"#).starts_with("unsupported This model"));
        assert_eq!(explain(400, r#"{"error":{"message":"Something odd"}}"#), "Something odd");
        assert_eq!(explain(0, r#"{"error":{"type":"rate_limit_exceeded","message":"slow down"}}"#), "quota-minute slow down", "an error sent mid-stream");
        assert_eq!(explain(400, "garbage"), "garbage");
    }

    #[test]
    fn the_recording_is_a_proper_form() {
        let form = String::from_utf8_lossy(&audio_form(b"RIFFdata", "B0")).into_owned();
        assert_eq!(
            form,
            "--B0\r\nContent-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\nRIFFdata\r\n--B0\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nwhisper-large-v3-turbo\r\n--B0\r\nContent-Disposition: form-data; name=\"response_format\"\r\n\r\njson\r\n--B0\r\nContent-Disposition: form-data; name=\"temperature\"\r\n\r\n0\r\n--B0--\r\n"
        );
    }

    /// One real request to Groq with the key of the Pixo 2 installed on this PC (read only, never shown).
    #[test]
    #[ignore = "live: spends one free Groq request"]
    fn live_groq_ping() {
        let sealed = std::fs::read(pixo_core::paths::legacy_data_dir().join(keys::GROQ_FILE)).expect("no Groq key in Pixo 2's folder");
        let key = pixo_core::secret::unprotect(&sealed).expect("the key doesn't open");
        let _data = crate::util::testing::data();
        let body = json!({"model": "openai/gpt-oss-20b", "messages": [{"role": "user", "content": "Reply with the single word: pong"}], "stream": true, "max_completion_tokens": 5, "reasoning_effort": "low"});
        let started = Instant::now();
        let turn = openrouter::send(ENDPOINT, &key, &body, &|_| {}, &|| {}, &|| false, Kind::Groq);
        println!("groq: {} ms, error: {:?}", started.elapsed().as_millis(), turn.error);
        assert!(turn.error.is_none() && (!turn.text.trim().is_empty() || turn.tokens > 0));
    }
}
