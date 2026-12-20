//! The AI chat's connection, to Google's Gemini with Groq (the default: free keys, thousands of requests a day; see
//! `gemini` and `groq`) or OpenRouter (one key, hundreds of models): chat completions streamed word by word, with
//! tool calls (the AI asking the notch to do something).
//!
//! Every function that talks to a provider BLOCKS until the answer is in (or the cancel flag is set): call them on
//! a worker thread. They never panic and never return a raw provider error: what went wrong comes back as a
//! sentence for the user. Keys are read inside (see `keys`), never passed around, logged or shown.

use crate::keys;
use crate::ledger;
use crate::sse::Assembler;
pub use crate::sse::ToolCall;
use crate::usage;
use crate::util::{base64, base64_decode, cut, hhmm, len, local_day, lock, today};
use pixo_core::{http, store, time};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub(crate) const ENDPOINT: &str = "https://openrouter.ai/api/v1/chat/completions";
pub const DEFAULT_MODEL: &str = "openrouter/free";

/// Gets each new piece of the reply as it arrives (on the thread doing the request).
pub type OnText = Arc<dyn Fn(&str) + Send + Sync>;
/// Fires while the model reasons before writing.
pub type OnThinking = Arc<dyn Fn() + Send + Sync>;

/// What one turn of the AI came back with.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Turn {
    pub text: String,
    pub calls: Vec<ToolCall>,
    /// What went wrong, in plain words (`None`: nothing).
    pub error: Option<String>,
    /// The model that answered.
    pub model: Option<String>,
    /// The tokens the provider counted for this turn (what was sent plus what came back), when it said.
    pub tokens: i64,
    /// The provider's own error, word for word (Google says which allowance ran out in it).
    pub error_body: Option<String>,
    /// The provider's rate headers (Groq: requests left today, tokens left this minute, when they refill).
    pub headers: Vec<(String, String)>,
}

impl Turn {
    pub(crate) fn failed(error: impl Into<String>) -> Turn {
        Turn { error: Some(error.into()), ..Default::default() }
    }
}

/// One question for the AI.
#[derive(Clone, Debug, Default)]
pub struct Ask {
    /// The model picked ("openrouter/free", a Google id, "groq:…", an OpenRouter id).
    pub model: String,
    /// The conversation, system prompt first.
    pub messages: Vec<Value>,
    /// The tools it may call (empty: none).
    pub tools: Vec<Value>,
    pub temperature: Option<f64>,
    /// "low", "medium" or "high": how long a reasoning model thinks first.
    pub effort: Option<String>,
    /// This turn needs the smart model whatever its length (a correction, the screen).
    pub smart: bool,
    /// The short version of the instructions, for Groq (it only takes 8,000 tokens a minute). `None`: the
    /// conversation's own system prompt, cut to fit.
    pub compact_system: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    OpenRouter,
    Google,
    Groq,
}

impl Kind {
    fn who(self) -> &'static str {
        match self {
            Kind::OpenRouter => "OpenRouter",
            Kind::Google => "Google",
            Kind::Groq => "Groq",
        }
    }

    fn ledger(self) -> &'static str {
        match self {
            Kind::OpenRouter => "openrouter",
            Kind::Google => "gemini",
            Kind::Groq => "groq",
        }
    }
}

fn bearer(key: &str) -> String {
    format!("Bearer {key}")
}

/// A network failure, in the user's words.
fn unreachable(err: &str) -> bool {
    ["server not found", "couldn't connect", "connection lost", "can't connect", "no connection"].iter().any(|sign| err.contains(sign))
}

/// Sends the conversation and streams the answer. BLOCKS until it's whole, failed, or `cancel` is set (then what
/// came so far is returned, without an error). With Google or Groq as the provider this is the smart router.
pub fn stream(ask: &Ask, on_text: OnText, on_thinking: OnThinking, cancel: &Arc<AtomicBool>) -> Turn {
    stream_for_provider(keys::provider(), ask, on_text, on_thinking, cancel)
}

/// Use the route shown in the consent prompt even if the active chat provider changes.
pub fn stream_for_provider(provider: &str, ask: &Ask, on_text: OnText, on_thinking: OnThinking, cancel: &Arc<AtomicBool>) -> Turn {
    if cancel.load(std::sync::atomic::Ordering::Acquire) {
        return Turn::failed("Cancelled");
    }
    match provider {
        "gemini" => return crate::gemini::stream_smart(ask, on_text, on_thinking, cancel),
        "openrouter" => {}
        _ => return Turn::failed("Unsupported AI provider"),
    }
    let Some(key) = keys::load_openrouter_key() else { return Turn::failed(friendly(401, "")) };
    stream_openrouter(&key, ask, false, on_text, on_thinking, cancel)
}

/// `plain`: the fallback, OpenRouter's own free pick, no list.
fn stream_openrouter(key: &str, ask: &Ask, plain: bool, on_text: OnText, on_thinking: OnThinking, cancel: &Arc<AtomicBool>) -> Turn {
    let body = openrouter_body(ask, plain, known_models().as_deref());
    let turn = send_detached(ENDPOINT, key, body, on_text.clone(), on_thinking.clone(), cancel, Kind::OpenRouter);
    // the list of free models wasn't accepted (one was retired): OpenRouter's own free pick instead
    if turn.error.as_deref() == Some("retry-plain") {
        return stream_openrouter(key, ask, true, on_text, on_thinking, cancel);
    }
    turn
}

fn openrouter_body(ask: &Ask, plain: bool, known: Option<&[String]>) -> Value {
    let mut body = json!({ "model": ask.model, "messages": ask.messages, "stream": true, "stream_options": { "include_usage": true } });
    if ask.model == DEFAULT_MODEL && !plain {
        let chain = free_chain(&ask.messages, known);
        body["model"] = json!(chain[0]);
        body["models"] = json!(chain);
    }
    if let Some(t) = ask.temperature {
        body["temperature"] = json!(t);
    }
    // reasoning models think less before answering a quick question (the free router often picks one)
    if let Some(effort) = &ask.effort {
        body["reasoning"] = json!({ "effort": effort });
    }
    if !ask.tools.is_empty() {
        body["tools"] = json!(ask.tools);
    }
    body
}

/// `send` on a thread of its own, so a cancel is obeyed at once (the request itself may sit waiting for the
/// server for a while longer: it ends on its own, unheard).
pub(crate) fn send_detached(endpoint: &'static str, key: &str, body: Value, on_text: OnText, on_thinking: OnThinking, cancel: &Arc<AtomicBool>, kind: Kind) -> Turn {
    let said = Arc::new(Mutex::new(String::new()));
    let (tx, rx) = mpsc::channel();
    let (key, flag, heard) = (key.to_string(), cancel.clone(), said.clone());
    let spawned = std::thread::Builder::new().name("ai request".into()).spawn(move || {
        let stop = || flag.load(Ordering::Relaxed);
        let text = |piece: &str| {
            if !stop() {
                lock(&heard).push_str(piece);
                on_text(piece);
            }
        };
        let _ = tx.send(send(endpoint, &key, &body, &text, &|| on_thinking(), &stop, kind));
    });
    if spawned.is_err() {
        return Turn::failed("Something went wrong: no thread for the request");
    }
    loop {
        match rx.recv_timeout(Duration::from_millis(40)) {
            Ok(turn) => return turn,
            Err(mpsc::RecvTimeoutError::Timeout) if !cancel.load(Ordering::Relaxed) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => return Turn { text: lock(&said).clone(), ..Default::default() },
            Err(mpsc::RecvTimeoutError::Disconnected) => return Turn::failed("Something went wrong: the request stopped"),
        }
    }
}

/// One request, its answer streamed: shared by the three providers (they speak the same chat format). Blocks.
/// At most 40 s of silence at any point (before the answer starts, or in the middle of it).
pub(crate) fn send(endpoint: &str, key: &str, body: &Value, on_text: &dyn Fn(&str), on_thinking: &dyn Fn(), stop: &dyn Fn() -> bool, kind: Kind) -> Turn {
    let who = kind.who();
    let mut a = Assembler::new(kind == Kind::Google);
    let request = http::Request::post(endpoint, Vec::new()).json(body).header("Authorization", &bearer(key)).timeout(40_000);
    let sent = http::send_stream(&request, &mut |chunk| !stop() && a.feed(chunk, on_text, on_thinking));
    let asked = || body.get("model").and_then(Value::as_str).unwrap_or("").to_string();
    if let Some(usage) = &a.usage {
        ledger::record(kind.ledger(), &a.model.clone().unwrap_or_else(asked), Some(usage));
    }
    if stop() {
        return Turn { text: a.text, model: a.model, tokens: a.tokens, ..Default::default() };
    }
    let res = match sent {
        Ok(res) => res,
        Err(err) => {
            let error = if err.contains("timed out") && a.saw_data {
                "The answer stopped coming (no data for over a minute). Try again, or another model.".to_string()
            } else if err.contains("timed out") {
                format!("No answer from {who} in time. Check your connection and try again.")
            } else if unreachable(&err) {
                format!("Can't reach {who}. Check your internet connection.")
            } else {
                pixo_core::log!("ai: {err}");
                format!("Something went wrong: {err}")
            };
            return Turn { text: a.text, error: Some(error), model: a.model, ..Default::default() };
        }
    };
    let headers: Vec<(String, String)> = res.headers.iter().filter(|(k, _)| k.to_ascii_lowercase().starts_with("x-ratelimit")).map(|(k, v)| (k.to_ascii_lowercase(), v.clone())).collect();
    if !res.ok() {
        let err = String::from_utf8_lossy(&a.raw).into_owned();
        return match kind {
            Kind::Groq => Turn { error: Some(crate::groq::explain(res.status as i32, &err)), error_body: Some(err), headers, ..Default::default() },
            Kind::Google => Turn { error: Some(crate::gemini::explain(res.status as i32, &err)), error_body: Some(err), ..Default::default() },
            Kind::OpenRouter if res.status == 400 && body.get("models").is_some() => Turn::failed("retry-plain"),
            Kind::OpenRouter => Turn::failed(explain(res.status as i32, &err)),
        };
    }
    if let Some(e) = a.error.take() {
        let code = e.get("code").and_then(Value::as_i64).unwrap_or(0) as i32;
        let error = match kind {
            Kind::Groq => crate::groq::explain(code, &json!({ "error": e }).to_string()),
            // (wrapped like a refusal's body, so its message and status are read: Pixo 2 passed it bare and lost both)
            Kind::Google => crate::gemini::explain(code, &json!({ "error": e }).to_string()),
            Kind::OpenRouter => friendly(code, e.get("message").and_then(Value::as_str).unwrap_or("Something went wrong")),
        };
        return Turn { text: a.text, error: Some(error), model: a.model, error_body: Some(e.to_string()), headers, ..Default::default() };
    }
    if kind == Kind::OpenRouter && a.saw_data {
        let model = asked();
        count_free(&model);
        usage::count(&format!("openrouter:{model}"), Some(key), a.tokens);
    }
    Turn { calls: a.calls(), text: a.text, error: None, model: a.model, tokens: a.tokens, error_body: None, headers }
}

/// One request, one answer (no streaming), with the same plain-words errors. Blocks up to `limit_ms` per step.
pub(crate) fn post(endpoint: &str, key: &str, body: &Value, limit_ms: u32, cancel: &AtomicBool) -> Result<Value, String> {
    let gemini = endpoint == crate::gemini::ENDPOINT;
    let request = http::Request::post(endpoint, Vec::new()).json(body).header("Authorization", &bearer(key)).timeout(limit_ms);
    let sent = http::send(&request);
    if cancel.load(Ordering::Relaxed) {
        return Err("Cancelled".into());
    }
    let res = sent.map_err(|err| {
        if err.contains("timed out") {
            "No answer in time.".to_string()
        } else if unreachable(&err) {
            "Can't reach the AI. Check your internet connection.".to_string()
        } else {
            format!("Something went wrong: {err}")
        }
    })?;
    let text = res.text();
    if !res.ok() {
        return Err(if gemini { crate::gemini::explain(res.status as i32, &text) } else { explain(res.status as i32, &text) });
    }
    let json: Value = serde_json::from_str(&text).map_err(|_| "Something went wrong: the answer couldn't be read".to_string())?;
    if let Some(e) = json.get("error").filter(|e| e.is_object()) {
        return Err(friendly(e.get("code").and_then(Value::as_i64).unwrap_or(0) as i32, e.get("message").and_then(Value::as_str).unwrap_or("Something went wrong")));
    }
    let model = json.get("model").and_then(Value::as_str).or_else(|| body.get("model").and_then(Value::as_str)).unwrap_or("");
    ledger::record(if gemini { "gemini" } else { "openrouter" }, model, json.get("usage"));
    let asked = body.get("model").and_then(Value::as_str).unwrap_or(model);
    let tokens = json.get("usage").and_then(crate::sse::total_tokens).unwrap_or(0);
    if gemini {
        usage::count(asked, Some(key), tokens);
    } else {
        count_free(asked);
        usage::count(&format!("openrouter:{asked}"), Some(key), tokens);
    }
    Ok(json)
}

// ───────────────────────────── the account ─────────────────────────────

/// What OpenRouter says about the key: its plan, credits left (`None`: no limit set), daily free requests.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeyAccount {
    pub free_tier: bool,
    pub credits_left: Option<f64>,
    pub used: f64,
    pub free_per_day: i32,
}

static ACCOUNT: Mutex<Option<(KeyAccount, i64)>> = Mutex::new(None);

pub(crate) fn forget_account() {
    *lock(&ACCOUNT) = None;
}

fn parse_account(json: &Value) -> KeyAccount {
    let d = json.get("data");
    let free = d.and_then(|d| d.get("is_free_tier")).and_then(Value::as_bool).unwrap_or(true);
    // OpenRouter: 50 free-model requests a day, 1000 once credit was bought
    KeyAccount { free_tier: free, credits_left: d.and_then(|d| d.get("limit_remaining")).and_then(Value::as_f64), used: d.and_then(|d| d.get("usage")).and_then(Value::as_f64).unwrap_or(0.0), free_per_day: if free { 50 } else { 1000 } }
}

/// The OpenRouter key's account (asked at most every 5 minutes). Blocks up to 8 s per step. `None`: no key, or no answer.
pub fn openrouter_account() -> Option<KeyAccount> {
    let now = time::now_unix();
    if let Some((info, _)) = lock(&ACCOUNT).as_ref().filter(|(_, at)| now - at < 300) {
        return Some(info.clone());
    }
    let key = keys::load_openrouter_key()?;
    let res = http::send(&http::Request::get("https://openrouter.ai/api/v1/key").header("Authorization", &bearer(&key)).timeout(8000)).ok().filter(|r| r.ok())?;
    let info = parse_account(&res.json::<Value>().ok()?);
    *lock(&ACCOUNT) = Some((info.clone(), now));
    Some(info)
}

static WARMED: AtomicI64 = AtomicI64::new(0);

/// Opens the connection to the AI ahead of the first message (the secure handshake takes a moment): call it on a
/// worker thread when the chat opens. Once a minute at most; nothing is asked, nothing counts. Blocks up to 6 s.
pub fn warm() {
    let now = time::now_unix();
    if now - WARMED.load(Ordering::Relaxed) < 60 || !keys::has_key() {
        return;
    }
    WARMED.store(now, Ordering::Relaxed);
    let host = if keys::is_gemini() { "https://generativelanguage.googleapis.com/" } else { "https://openrouter.ai/" };
    let _ = http::send(&http::Request { method: "HEAD".into(), ..http::Request::get(host) }.timeout(6000));
    if keys::is_gemini() {
        crate::gemini::models();
    }
}

// ───────────────────────────── OpenRouter's models ─────────────────────────────

/// One model from OpenRouter's list: what it takes in, what it gives back, whether it's free, its price per output token.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelInfo {
    pub id: String,
    pub input: Vec<String>,
    pub output: Vec<String>,
    pub free: bool,
    pub price: f64,
}

static MODELS: Mutex<Option<(Vec<ModelInfo>, i64)>> = Mutex::new(None);

fn known_models() -> Option<Vec<String>> {
    lock(&MODELS).as_ref().map(|(list, _)| list.iter().map(|m| m.id.clone()).collect())
}

pub(crate) fn parse_models(json: &Value) -> Vec<ModelInfo> {
    let mut list = Vec::new();
    for m in json.get("data").and_then(Value::as_array).into_iter().flatten() {
        let Some(id) = m.get("id").and_then(Value::as_str) else { continue };
        let kinds = |name: &str| m.get("architecture").and_then(|a| a.get(name)).and_then(Value::as_array).map(|l| l.iter().map(|x| crate::util::text_of(Some(x))).collect::<Vec<_>>()).unwrap_or_default();
        let price_of = |name: &str| crate::util::text_of(m.get("pricing").and_then(|p| p.get(name))).trim().parse::<f64>().unwrap_or(0.0);
        let (price, prompt) = (price_of("completion"), price_of("prompt"));
        let free = id.ends_with(":free") || price == 0.0 && prompt == 0.0 && !id.starts_with("openrouter/auto");
        list.push(ModelInfo { id: id.to_string(), input: kinds("input_modalities"), output: kinds("output_modalities"), free, price });
    }
    list
}

/// OpenRouter's list of models (read twice a day). Blocks up to 10 s per step when it's read. `None`: it can't be read.
pub fn models() -> Option<Vec<ModelInfo>> {
    let now = time::now_unix();
    if let Some((list, _)) = lock(&MODELS).as_ref().filter(|(_, at)| now - at < 12 * 3600) {
        return Some(list.clone());
    }
    let fresh = http::send(&http::Request::get("https://openrouter.ai/api/v1/models").timeout(10_000)).ok().filter(|r| r.ok()).and_then(|r| r.json::<Value>().ok()).map(|json| parse_models(&json));
    let mut cache = lock(&MODELS);
    match fresh {
        Some(list) => {
            *cache = Some((list.clone(), now));
            Some(list)
        }
        None => cache.as_ref().map(|(list, _)| list.clone()),
    }
}

/// The models that can look at pictures (ids in lower case). Blocks like `models`. `None`: the list can't be read.
pub fn vision_models() -> Option<Vec<String>> {
    models().map(|all| all.iter().filter(|m| m.input.iter().any(|k| k == "image")).map(|m| m.id.to_lowercase()).collect())
}

fn by_free_then_price(list: &mut [ModelInfo]) {
    list.sort_by(|a, b| b.free.cmp(&a.free).then(a.price.total_cmp(&b.price)));
}

/// The model to hear speech: yours if it can, else a free one that can, else the cheapest that can. Blocks like `models`.
pub fn audio_model(current: &str) -> Option<String> {
    if keys::is_gemini() {
        return crate::gemini::chain(current, true, false).into_iter().next();
    }
    let Some(all) = models() else { return Some("nvidia/nemotron-3-nano-omni-30b-a3b-reasoning:free".into()) };
    let hears = |m: &ModelInfo| m.input.iter().any(|k| k == "audio");
    if all.iter().any(|m| m.id == current && hears(m)) {
        return Some(current.to_string());
    }
    let mut able: Vec<ModelInfo> = all.into_iter().filter(|m| hears(m) && m.output.iter().any(|k| k == "text")).collect();
    by_free_then_price(&mut able);
    able.first().map(|m| m.id.clone())
}

/// The models that make pictures: free ones first, then the cheapest. Blocks like `models`.
pub fn image_models() -> Vec<ModelInfo> {
    let mut able: Vec<ModelInfo> = models().unwrap_or_default().into_iter().filter(|m| m.output.iter().any(|k| k == "image") && !m.id.starts_with("openrouter/")).collect();
    by_free_then_price(&mut able);
    able
}

// ───────────────────────────── speech and pictures ─────────────────────────────

pub(crate) fn transcribe_body(model: &str, wav: &[u8], gemini: bool) -> Value {
    let mut body = json!({
        "model": model,
        "temperature": 0,
        "messages": [
            { "role": "system", "content": "You transcribe speech. Reply with exactly what was said, in the language it was said, with normal punctuation. No comments, no quotes, no translation. If nothing intelligible was said, reply with nothing." },
            { "role": "user", "content": [
                { "type": "text", "text": "Transcribe this." },
                { "type": "input_audio", "input_audio": { "data": base64(wav), "format": "wav" } },
            ] },
        ],
    });
    if !gemini {
        body["reasoning"] = json!({ "effort": "low", "exclude": true });
    }
    body
}

/// Speech to text: the recording (a WAV file's bytes), written down word for word in the language it was spoken.
/// BLOCKS (up to 40 s per try). `Err`: why not, in plain words.
pub fn transcribe(model: &str, wav: &[u8], cancel: &AtomicBool) -> Result<String, String> {
    let stopped = || cancel.load(Ordering::Relaxed);
    if !keys::is_gemini() {
        let key = keys::load_openrouter_key().ok_or_else(|| friendly(401, ""))?;
        return transcribe_with(&key, model, wav, false, cancel);
    }
    // Groq's Whisper first (fast); then Google: the model asked first, then the next ones that can hear, until one writes it down
    if let Some(groq_key) = keys::groq_key_if_usable() {
        let heard = crate::groq::transcribe(&groq_key, wav, cancel);
        if heard.is_ok() || !keys::has_gemini_key() || stopped() {
            return heard;
        }
    }
    let key = keys::load_gemini_key().ok_or_else(|| "Google didn't accept the key. Type /key to enter it again.".to_string())?;
    let mut last = Err("No Google model can hear speech right now.".to_string());
    for id in crate::gemini::chain(model, true, false).into_iter().take(5) {
        last = transcribe_with(&key, &id, wav, true, cancel);
        match &last {
            Ok(_) => return last,
            Err(e) if stopped() || (e.to_lowercase().contains("key") && e.to_lowercase().contains("accept")) => return last,
            Err(_) => {}
        }
    }
    last
}

fn transcribe_with(key: &str, model: &str, wav: &[u8], gemini: bool, cancel: &AtomicBool) -> Result<String, String> {
    let body = transcribe_body(model, wav, gemini);
    match post(if gemini { crate::gemini::ENDPOINT } else { ENDPOINT }, key, &body, 40_000, cancel) {
        Err(error) if gemini && error.starts_with("quota-day") => {
            usage::mark_full(model, Some(key));
            crate::gemini::spend(model, true);
            Err("That model's free requests are used up for now: try again (another one will listen).".into())
        }
        Err(error) if gemini && error.starts_with("unsupported") => {
            if error.starts_with("unsupported retired") || error.starts_with("unsupported denied") {
                usage::retire(model, Some(key));
            }
            Err("That model can't hear speech.".into())
        }
        Err(error) if gemini && error.starts_with("quota") => {
            crate::gemini::spend(model, false);
            Err("That model's free requests are used up for now: try again (another one will listen).".into())
        }
        Err(error) => Err(error),
        Ok(json) => {
            let text = crate::util::text_of(json.get("choices").and_then(|c| c.get(0)).and_then(|c| c.get("message")).and_then(|m| m.get("content")));
            Ok(text.trim().trim_matches(['"', '“', '”']).to_string())
        }
    }
}

/// What `make_image` got back.
#[derive(Clone, Debug, Default)]
pub struct MadeImage {
    /// PNG / JPEG bytes, one per picture.
    pub images: Vec<Vec<u8>>,
    pub text: String,
}

pub(crate) fn image_body(model: &str, prompt: &str, from: Option<&str>) -> Value {
    let content = match from {
        Some(from) => json!([{ "type": "text", "text": prompt }, { "type": "image_url", "image_url": { "url": from } }]),
        None => json!(prompt),
    };
    json!({ "model": model, "modalities": ["image", "text"], "messages": [{ "role": "user", "content": content }] })
}

/// A picture made from a description (and, optionally, a picture to start from: a `data:` link). Pictures are
/// OpenRouter's models. BLOCKS (up to two minutes per step).
pub fn make_image(model: &str, prompt: &str, from: Option<&str>, cancel: &AtomicBool) -> Result<MadeImage, String> {
    let key = keys::load_openrouter_key().ok_or_else(|| friendly(401, ""))?;
    let json = post(ENDPOINT, &key, &image_body(model, prompt, from), 120_000, cancel)?;
    let msg = json.get("choices").and_then(|c| c.get(0)).and_then(|c| c.get("message"));
    let mut images = Vec::new();
    for img in msg.and_then(|m| m.get("images")).and_then(Value::as_array).into_iter().flatten() {
        let url = img.get("image_url").and_then(|u| u.get("url")).and_then(Value::as_str).unwrap_or("");
        if let Some((_, data)) = url.split_once(',').filter(|_| url.starts_with("data:")) {
            images.extend(base64_decode(data).filter(|b| !b.is_empty()));
        } else if url.starts_with("http") && !cancel.load(Ordering::Relaxed) {
            images.extend(http::send(&http::Request::get(url).timeout(60_000)).ok().filter(|r| r.ok() && r.body.len() <= crate::picture::MAX_BYTES).map(|r| r.body));
        }
    }
    if images.is_empty() {
        return Err("The model didn't return a picture.".into());
    }
    Ok(MadeImage { images, text: crate::util::text_of(msg.and_then(|m| m.get("content"))) })
}

// ───────────────────────────── the free models ─────────────────────────────

/// "Free": capable free models that use tools well, best first, then OpenRouter's own pick, instead of a random
/// free model (some are tiny). With pictures, only ones that can see them. `known`: the ids OpenRouter still lists.
fn free_chain(messages: &[Value], known: Option<&[String]>) -> Vec<String> {
    let pictures = messages.iter().any(|m| m.get("content").and_then(Value::as_array).is_some_and(|parts| parts.iter().any(|p| p.get("type").and_then(Value::as_str) == Some("image_url"))));
    let best: &[&str] = if pictures {
        &["google/gemma-4-31b-it:free", "nvidia/nemotron-3.5-super-vl:free", DEFAULT_MODEL]
    } else {
        &["google/gemma-4-31b-it:free", "nvidia/nemotron-3-ultra-550b-a55b:free", "inclusionai/ling-3.2-flash:free", DEFAULT_MODEL]
    };
    // only those OpenRouter still lists (free models come and go)
    let mut chain: Vec<String> = best.iter().filter(|id| **id == DEFAULT_MODEL || known.is_none_or(|k| k.iter().any(|m| m == *id))).take(3).map(|id| id.to_string()).collect();
    if chain.is_empty() {
        chain.push(DEFAULT_MODEL.into());
    }
    chain
}

// what was sent to free models today (the allowance is per day, UTC)
const COUNT_FILE: &str = "ai-free-count.txt";

fn count_free(model: &str) {
    if keys::is_gemini() || !(model == DEFAULT_MODEL || model.ends_with(":free")) {
        return;
    }
    let (day, n) = free_used_today();
    store::write_text(COUNT_FILE, &format!("{day} {}", n + 1));
}

/// (the UTC day, requests sent to free models that day). Instant.
pub fn free_used_today() -> (String, i32) {
    let today = time::iso_utc(time::now_unix())[..10].to_string();
    let text = store::read_text(COUNT_FILE).unwrap_or_default();
    let used = match text.trim().split_once(' ') {
        Some((day, n)) if day == today => n.parse().unwrap_or(0),
        _ => 0,
    };
    (today, used)
}

/// Asks the key's provider whether it works: `Some(true)` yes, `Some(false)` no, `None` couldn't tell (no
/// connection). BLOCKS up to 12 s per step. The key is only sent to its own provider.
pub fn check_key(key: &str) -> Option<bool> {
    match keys::kind_of(key) {
        Some("gemini") => crate::gemini::check_key(key),
        Some("groq") => crate::groq::check_key(key),
        Some("openrouter") => {
            let res = http::send(&http::Request::get("https://openrouter.ai/api/v1/key").header("Authorization", &bearer(key)).timeout(12_000)).ok()?;
            match res.status {
                s if (200..300).contains(&s) => Some(true),
                401 | 403 => Some(false),
                _ => None,
            }
        }
        _ => Some(false),
    }
}

// The free daily allowance: what's known of it (from OpenRouter's own answers).
static FREE_LIMIT: AtomicI32 = AtomicI32::new(50);
static FREE_RESETS_AT: AtomicI64 = AtomicI64::new(0);

pub fn free_limit() -> i32 {
    FREE_LIMIT.load(Ordering::Relaxed)
}

/// When the free requests come back (unix seconds), when OpenRouter said.
pub fn free_resets_at() -> Option<i64> {
    Some(FREE_RESETS_AT.load(Ordering::Relaxed)).filter(|at| *at > 0)
}

/// An error in plain words; the daily free limit says when it comes back and how to raise it.
pub(crate) fn explain(code: i32, body: &str) -> String {
    let parsed = serde_json::from_str::<Value>(body).ok();
    let message = match &parsed {
        Some(json) => json.get("error").and_then(|e| e.get("message")).map(|m| crate::util::text_of(Some(m))).unwrap_or_else(|| body.to_string()),
        None => cut(body, 200).to_string(),
    };
    let meta = parsed.as_ref().and_then(|j| j.get("error")).and_then(|e| e.get("metadata"));
    if message.to_lowercase().contains("free-models-per-day") {
        let header = |name: &str| crate::util::text_of(meta.and_then(|m| m.get("headers")).and_then(|h| h.get(name)));
        if let Ok(limit) = header("X-RateLimit-Limit").parse::<i32>() {
            FREE_LIMIT.store(limit, Ordering::Relaxed);
        }
        if let Ok(ms) = header("X-RateLimit-Reset").parse::<i64>() {
            FREE_RESETS_AT.store(ms / 1000, Ordering::Relaxed);
        }
        let back = match free_resets_at() {
            Some(at) if local_day(at) == today() => format!("at {}", hhmm(&time::local_from_unix(at))),
            Some(at) => format!("tomorrow at {}", hhmm(&time::local_from_unix(at))),
            None => "tomorrow".into(),
        };
        return format!("Today's {} free AI requests are used up (each step, like a search, is one). They come back {back}. $10 of credit on OpenRouter raises it to 1000 a day, or pick a paid model.", free_limit());
    }
    let provider = crate::util::text_of(meta.and_then(|m| m.get("provider_name")));
    if code == 429 && !provider.is_empty() {
        return format!("The free model is busy at {provider} right now. Try again in a moment, or pick another model.");
    }
    friendly(code, &message)
}

pub(crate) fn friendly(code: i32, message: &str) -> String {
    match code {
        401 => "OpenRouter didn't accept the key. Type /key to enter it again.".into(),
        402 => "Your OpenRouter credits ran out. Add credits, or switch to the free model with /model free.".into(),
        429 => "Too many requests right now (free models are busy). Wait a moment, or pick another model with /model.".into(),
        404 => format!("That model isn't available: {message}. Pick another with /model."),
        _ if len(message) > 0 => message.to_string(),
        _ => format!("OpenRouter answered with an error ({code})."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(model: &str) -> Ask {
        Ask { model: model.into(), messages: vec![json!({"role": "system", "content": "S"}), json!({"role": "user", "content": "hi"})], ..Default::default() }
    }

    #[test]
    fn request_bodies_have_the_c_sharp_shape() {
        // the free router: a list of capable free models, best first
        let body = openrouter_body(&ask(DEFAULT_MODEL), false, None);
        assert_eq!(
            body,
            json!({
                "model": "google/gemma-4-31b-it:free",
                "models": ["google/gemma-4-31b-it:free", "nvidia/nemotron-3-ultra-550b-a55b:free", "inclusionai/ling-3.2-flash:free"],
                "messages": [{"role": "system", "content": "S"}, {"role": "user", "content": "hi"}],
                "stream": true,
                "stream_options": {"include_usage": true},
            })
        );
        // only those OpenRouter still lists, then its own pick; the plain fallback has no list
        let known = ["nvidia/nemotron-3-ultra-550b-a55b:free".to_string()];
        assert_eq!(openrouter_body(&ask(DEFAULT_MODEL), false, Some(&known))["models"], json!(["nvidia/nemotron-3-ultra-550b-a55b:free", DEFAULT_MODEL]));
        let plain = openrouter_body(&ask(DEFAULT_MODEL), true, None);
        assert_eq!((plain["model"].as_str(), plain.get("models")), (Some(DEFAULT_MODEL), None));
        // with a picture: only models that see
        let mut seeing = ask(DEFAULT_MODEL);
        seeing.messages.push(json!({"role": "user", "content": [{"type": "text", "text": "what's this"}, {"type": "image_url", "image_url": {"url": "data:image/png;base64,AAAA"}}]}));
        assert_eq!(openrouter_body(&seeing, false, None)["models"], json!(["google/gemma-4-31b-it:free", "nvidia/nemotron-3.5-super-vl:free", DEFAULT_MODEL]));
        // a picked model, with everything set
        let full = Ask { temperature: Some(0.6), effort: Some("low".into()), tools: vec![json!({"type": "function", "function": {"name": "open"}})], ..ask("anthropic/claude-sonnet-5") };
        let body = openrouter_body(&full, false, None);
        assert_eq!((body["model"].as_str(), body.get("models"), &body["temperature"], &body["reasoning"], body["tools"][0]["function"]["name"].as_str()), (Some("anthropic/claude-sonnet-5"), None, &json!(0.6), &json!({"effort": "low"}), Some("open")));

        let t = transcribe_body("m", b"RIFF", false);
        assert_eq!(t["messages"][1]["content"][1], json!({"type": "input_audio", "input_audio": {"data": "UklGRg==", "format": "wav"}}));
        assert_eq!((&t["temperature"], &t["reasoning"], transcribe_body("m", b"", true).get("reasoning")), (&json!(0), &json!({"effort": "low", "exclude": true}), None));
        assert_eq!(image_body("m", "a cat", None), json!({"model": "m", "modalities": ["image", "text"], "messages": [{"role": "user", "content": "a cat"}]}));
        assert_eq!(image_body("m", "a cat", Some("data:x"))["messages"][0]["content"][1]["image_url"]["url"], "data:x");
    }

    #[test]
    fn model_list_and_account() {
        let json = json!({"data": [
            {"id": "a/vision:free", "architecture": {"input_modalities": ["text", "image"], "output_modalities": ["text"]}, "pricing": {"prompt": "0", "completion": "0"}},
            {"id": "b/paid", "architecture": {"input_modalities": ["text", "audio"], "output_modalities": ["text", "image"]}, "pricing": {"prompt": "0.000001", "completion": "0.000002"}},
            {"id": "openrouter/auto", "pricing": {"prompt": "0", "completion": "0"}},
            {"id": "c/zero", "pricing": {"prompt": 0, "completion": "0"}},
            {"name": "no id"},
        ]});
        let list = parse_models(&json);
        assert_eq!(list.iter().map(|m| (m.id.as_str(), m.free, m.price)).collect::<Vec<_>>(), [("a/vision:free", true, 0.0), ("b/paid", false, 0.000002), ("openrouter/auto", false, 0.0), ("c/zero", true, 0.0)]);
        assert_eq!((list[0].input.clone(), list[1].output.clone(), list[2].input.len()), (vec!["text".to_string(), "image".into()], vec!["text".to_string(), "image".into()], 0));
        assert!(parse_models(&json!({"error": "x"})).is_empty() && parse_models(&json!([1, 2])).is_empty());

        assert_eq!(parse_account(&json!({"data": {"is_free_tier": false, "limit_remaining": 7.5, "usage": 2.5}})), KeyAccount { free_tier: false, credits_left: Some(7.5), used: 2.5, free_per_day: 1000 });
        assert_eq!(parse_account(&json!({"data": {"limit_remaining": null}})), KeyAccount { free_tier: true, credits_left: None, used: 0.0, free_per_day: 50 });
        assert_eq!(parse_account(&json!("garbage")).free_per_day, 50);
    }

    #[test]
    fn errors_in_plain_words() {
        assert_eq!(explain(401, r#"{"error":{"message":"No auth credentials found","code":401}}"#), "OpenRouter didn't accept the key. Type /key to enter it again.");
        assert_eq!(explain(402, "{}"), "Your OpenRouter credits ran out. Add credits, or switch to the free model with /model free.");
        assert_eq!(explain(404, r#"{"error":{"message":"No endpoints found for x/y"}}"#), "That model isn't available: No endpoints found for x/y. Pick another with /model.");
        assert_eq!(explain(429, r#"{"error":{"message":"Rate limited","metadata":{"provider_name":"Chutes"}}}"#), "The free model is busy at Chutes right now. Try again in a moment, or pick another model.");
        assert_eq!(explain(429, r#"{"error":{"message":"Rate limited"}}"#), "Too many requests right now (free models are busy). Wait a moment, or pick another model with /model.");
        assert_eq!(explain(500, r#"{"error":{"message":"Upstream broke"}}"#), "Upstream broke");
        assert_eq!(explain(503, r#"{"error":{"message":""}}"#), "OpenRouter answered with an error (503).");
        // not JSON at all: its start, never a crash
        assert_eq!(explain(502, &format!("<html>{}", "x".repeat(500))).chars().count(), 200);
        assert_eq!(explain(500, r#"{"error":"just text"}"#), r#"{"error":"just text"}"#);
        let day = explain(429, r#"{"error":{"message":"Rate limit exceeded: free-models-per-day. Add 10 credits","metadata":{"headers":{"X-RateLimit-Limit":"1000","X-RateLimit-Reset":"4102444800000"}}}}"#);
        assert!(day.starts_with("Today's 1000 free AI requests are used up (each step, like a search, is one). They come back tomorrow at ") && day.ends_with("$10 of credit on OpenRouter raises it to 1000 a day, or pick a paid model."), "{day}");
        assert_eq!((free_limit(), free_resets_at()), (1000, Some(4_102_444_800)));
        FREE_LIMIT.store(50, Ordering::Relaxed);
        FREE_RESETS_AT.store(0, Ordering::Relaxed);
    }

    #[test]
    fn free_requests_are_counted_per_utc_day() {
        let (_guard, dir) = crate::util::testing::data();
        let today = time::iso_utc(time::now_unix())[..10].to_string();
        std::fs::write(dir.join(COUNT_FILE), "2020-01-01 44").expect("write");
        assert_eq!(free_used_today(), (today.clone(), 0));
        // Pixo 2's file
        std::fs::write(dir.join(COUNT_FILE), format!("{today} 7")).expect("write");
        assert_eq!(free_used_today().1, 7);
        std::fs::write(dir.join(COUNT_FILE), "garbage").expect("write");
        assert_eq!(free_used_today().1, 0);
    }

    /// One real request to OpenRouter with the key of the Pixo 2 installed on this PC (read only, never shown).
    #[test]
    #[ignore = "live: spends one free OpenRouter request"]
    fn live_openrouter_ping() {
        let sealed = std::fs::read(pixo_core::paths::legacy_data_dir().join(keys::OPENROUTER_FILE)).expect("no OpenRouter key in Pixo 2's folder");
        let key = pixo_core::secret::unprotect(&sealed).expect("the key doesn't open");
        let body = json!({"model": DEFAULT_MODEL, "messages": [{"role": "user", "content": "Reply with the single word: pong"}], "stream": true, "max_tokens": 5});
        let started = std::time::Instant::now();
        // (no data folder is written: the meter only records when the provider reports usage, into PIXO_DATA)
        let _data = crate::util::testing::data();
        let turn = send(ENDPOINT, &key, &body, &|_| {}, &|| {}, &|| false, Kind::OpenRouter);
        println!("openrouter: {} ms, error: {:?}", started.elapsed().as_millis(), turn.error);
        assert!(turn.error.is_none() && !turn.text.trim().is_empty());
    }
}
