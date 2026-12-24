//! Google's Gemini API as the AI's provider: a free key from Google AI Studio gives thousands of requests a day,
//! spread over several models (Gemini Flash-Lite, Gemma 4, Gemini Flash). "Auto" uses the best one that still has
//! requests left today and moves to the next when one runs out (Google resets them at midnight, Pacific time).
//! It speaks the same language as the rest of the chat (chat completions, streamed, with tools, pictures and
//! audio), through Google's OpenAI-compatible endpoint.
//!
//! And the smart router: Google and Groq working as one (`stream_smart`).
//!
//! Functions that ask Google BLOCK (noted on each); the rest read what's known and are instant.

use crate::keys;
use crate::models::{self, GeminiModel};
use crate::openrouter::{self, Ask, Kind, OnText, OnThinking, Turn, DEFAULT_MODEL};
use crate::usage;
use crate::util::{cut, hhmm, len, lock, pacific_midnight_after, rx, text_of};
use pixo_core::{http, time};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub(crate) const ENDPOINT: &str = "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions";
const MODELS_URL: &str = "https://generativelanguage.googleapis.com/v1beta/models?pageSize=200";

/// model (or "groq:model") → when its requests come back (unix seconds)
static EXHAUSTED: Mutex<BTreeMap<String, i64>> = Mutex::new(BTreeMap::new());

pub(crate) fn forget_spent() {
    lock(&EXHAUSTED).clear();
}

// ───────────────────────────── the models, and which still have requests today ─────────────────────────────

/// (the key goes in a header, never in the address: addresses end up in logs and error texts)
fn list_request(key: &str, timeout_ms: u32) -> http::Request {
    http::Request::get(MODELS_URL).header("x-goog-api-key", key).timeout(timeout_ms)
}

pub(crate) fn parse_models(json: &Value) -> Vec<GeminiModel> {
    let mut list = Vec::new();
    for m in json.get("models").and_then(Value::as_array).into_iter().flatten() {
        let id = text_of(m.get("name")).replace("models/", "");
        let generates = m.get("supportedGenerationMethods").and_then(Value::as_array).is_some_and(|l| l.iter().any(|x| x == "generateContent"));
        if !generates || rx!(r"embedding|aqa|imagen|veo|tts|live|image|banana|native-audio|robotics|computer-use|learnlm|transcribe|omni|lyria|antigravity|deep-research|customtools|thinking|exp-\d|-001$", "").is_match(&id) {
            continue;
        }
        let (rank, name) = rank_of(&id);
        if rank > 0 {
            list.push(GeminiModel { audio: id.starts_with("gemini"), id, name, tools: true, rank });
        }
    }
    list
}

/// "-latest" names point at a numbered version (same requests): left out when that family has numbered ones.
/// Then best first.
fn ordered(list: Vec<GeminiModel>) -> Vec<GeminiModel> {
    let families: Vec<&str> = list.iter().filter(|m| !m.id.contains("latest")).map(|m| tier(&m.id)).collect();
    let mut kept: Vec<GeminiModel> = list.iter().filter(|m| !m.id.contains("latest") || !families.contains(&tier(&m.id))).cloned().collect();
    kept.sort_by(|a, b| b.rank.cmp(&a.rank).then(a.id.contains("preview").cmp(&b.id.contains("preview"))));
    kept
}

/// Google's models for this key, every version kept (each version has its own free requests a day, so using them
/// all goes much further than one): the fast tier (Flash-Lite), the smart tier (Flash), then Gemma 4 (many
/// requests, slower) and Pro. Newest first in each tier. Read from Google every 6 hours: then it BLOCKS up to 10 s
/// per step; else it's the list in memory.
pub fn models() -> Vec<GeminiModel> {
    let now = time::now_unix();
    if let Some((list, _)) = lock(&models::GEMINI).as_ref().filter(|(_, at)| now - at < 6 * 3600) {
        return list.clone();
    }
    let mut list = keys::load_gemini_key().and_then(|key| http::send(&list_request(&key, 10_000)).ok()).filter(|r| r.ok()).and_then(|r| r.json::<Value>().ok()).map(|json| parse_models(&json)).unwrap_or_default();
    let fetched = !list.is_empty();
    if !fetched {
        list = models::stored_gemini(); // the last list Google gave
    }
    if list.is_empty() {
        list = models::default_gemini();
    }
    let list = ordered(list);
    // read from Google: kept for 6 hours (and on disk); couldn't be read: asked again in 2 minutes
    *lock(&models::GEMINI) = Some((list.clone(), if fetched { now } else { now - 6 * 3600 + 120 }));
    if fetched {
        models::store_models(Some(&list), None);
    }
    list
}

/// "lite", "flash", "gemma", "pro" or "".
pub fn tier(id: &str) -> &'static str {
    if id.contains("flash-lite") {
        "lite"
    } else if id.contains("flash") {
        "flash"
    } else if id.starts_with("gemma") {
        "gemma"
    } else if id.contains("-pro") {
        "pro"
    } else {
        ""
    }
}

fn version(id: &str) -> f64 {
    match rx!(r"-(\d+(?:\.\d+)?)", "").find(id).and_then(|m| m.get(1).parse::<f64>().ok()) {
        Some(v) => v,
        None if id.contains("latest") => 100.0,
        None => 0.0,
    }
}

/// A model's place (tier, then the newer the higher) and its readable name ("Gemini 3.5 Flash-Lite").
fn rank_of(id: &str) -> (i32, String) {
    let v = version(id);
    let ver = if v > 0.0 && v < 100.0 { format!(" {}", (v * 10.0).round() / 10.0) } else { String::new() };
    let pre = if id.contains("preview") { " preview" } else { "" };
    let step = (v * 10.0) as i32;
    match tier(id) {
        "lite" => (3000 + step, format!("Gemini{ver} Flash-Lite{pre}")),
        "flash" => (2000 + step, format!("Gemini{ver} Flash{pre}")),
        "gemma" => match rx!(r"gemma-(\d+)-(\d+)b", "").find(id) {
            Some(g) => {
                let (major, size) = (g.get(1).parse::<i32>().unwrap_or(0), g.get(2).parse::<i32>().unwrap_or(0));
                (1000 + major.saturating_mul(10).saturating_add((size / 4).min(9)), format!("Gemma {} {}B", g.get(1), g.get(2)))
            }
            None => (0, id.to_string()),
        },
        "pro" => (500 + step, format!("Gemini{ver} Pro{pre}")),
        _ => (0, id.to_string()),
    }
}

fn last_user_text(messages: &[Value]) -> String {
    let Some(last) = messages.iter().rev().find(|m| m.get("role").and_then(Value::as_str) == Some("user")) else { return String::new() };
    match last.get("content") {
        Some(Value::Array(parts)) => parts.iter().map(|p| text_of(p.get("text"))).collect::<Vec<_>>().join(" "),
        other => text_of(other),
    }
}

/// Does this question need the smart tier? Long or demanding work (writing, code, analysis, planning, comparing,
/// explaining, maths, a document to work on) does; quick questions, commands and lookups go to the fast tier,
/// which answers in a second or two and has many more free requests. Instant.
pub fn needs_smart(messages: &[Value]) -> bool {
    let text = last_user_text(messages);
    if text.contains("[Attached file:") || rx!(r"\b(and then|followed by|after that|puis|ensuite|ثم|بعد ذلك|حلل|اشرح|قارن)\b").is_match(&text) || len(&text) > 350 || wants_chart(&text) || wants_document(&text) {
        return true;
    }
    rx!(r"\b(write|draft|rewrite|essay|letter|report|code|script|program|debug|fix (this|my) code|function|analy[sz]e|analysis|compare|comparison|pros and cons|plan|strategy|design|architect|optimi[sz]e|explain (why|how|in detail)|step by step|calculate|solve|prove|equation|math|translate (this|the following)|summari[sz]e (this|the) (document|file|pdf|article|text)|r[ée]dige|[ée]cris|explique|analyse|compare|plan)\b").is_match(&text)
}

/// Does this message ask for a chart (drawn in the chat from real numbers, never a picture)? Pixo 2's ChartWords. Instant.
pub fn wants_chart(text: &str) -> bool {
    rx!(r"\b(make|draw|create|show|give|plot|generate|build|put|turn|display|visuali[sz]e|fais|dessine|trace|montre|affiche)\b.{0,50}\b(graphs?|charts?|plot|diagram|histogram|pie|graphique|courbe|diagramme|camembert)\b|\b(as|in|into|with) a (bar |line |pie |)(graph|chart|plot|diagram)\b|\b(graph|chart|plot) (of|for|showing|comparing)\b|\b(plot|graph|chart) (the|my|a|an|these|this|it|them|how)\b|\bvisuali[sz]e\b").is_match(text)
}

/// Does this message ask for a document, spreadsheet, presentation or PDF to be made? Instant.
pub fn wants_document(text: &str) -> bool {
    rx!(r"\b(make|create|build|write|generate|prepare|draft|give me|export|save|fais|cr[ée]e|g[ée]n[èe]re|pr[ée]pare)\b.{0,60}\b(excel|xlsx|spreadsheet|workbook|sheet|word|docx|document|powerpoint|pptx|presentation|slides?|deck|pdf|report|tableur|classeur|diaporama|rapport)\b|\.(docx|xlsx|pptx|pdf)\b").is_match(text)
}

/// When Google's daily requests come back: midnight in California, as unix seconds. Instant.
pub fn reset_at() -> i64 {
    pacific_midnight_after(time::now_unix())
}

fn reset_clock() -> String {
    hhmm(&time::local_from_unix(reset_at()))
}

pub(crate) fn spent(mark: &str) -> bool {
    lock(&EXHAUSTED).get(mark).is_some_and(|until| time::now_unix() < *until)
}

pub(crate) fn spend(mark: &str, for_the_day: bool) {
    lock(&EXHAUSTED).insert(mark.to_string(), if for_the_day { reset_at() } else { time::now_unix() + 65 });
}

/// The models to try for a request, best first, skipping those that ran out: the one you picked (or the one this
/// answer started with), then the tier the question needs (fast or smart), then the other tier, then Gemma and
/// Pro. May BLOCK like `models`.
pub(crate) fn chain(chosen: &str, audio: bool, smart: bool) -> Vec<String> {
    let key = keys::load_gemini_key();
    let key = key.as_deref();
    for attempt in 0..2 {
        let order = chain_order(&models(), chosen, audio, smart);
        let live: Vec<String> = order.iter().filter(|id| !spent(id) && !usage::retired(id, key)).cloned().collect();
        if !live.is_empty() {
            return live;
        }
        let read_at = lock(&models::GEMINI).as_ref().map_or(0, |(_, at)| *at);
        if attempt == 0 && order.iter().all(|id| usage::retired(id, key)) && time::now_unix() - read_at > 60 {
            *lock(&models::GEMINI) = None; // every one it knew was retired: Google's list again
            continue;
        }
        // all out for now: the ones only resting for the minute, so the error says the right thing
        return order.into_iter().filter(|id| !usage::retired(id, key)).take(1).collect();
    }
    Vec::new()
}

fn chain_order(all: &[GeminiModel], chosen: &str, audio: bool, smart: bool) -> Vec<String> {
    let mut order: Vec<String> = Vec::new();
    if chosen != DEFAULT_MODEL && !chosen.contains('/') {
        order.push(chosen.to_string());
    }
    let usable: Vec<&GeminiModel> = all.iter().filter(|m| !audio || m.audio).collect();
    let tiers = if smart { ["flash", "lite", "gemma", "pro"] } else { ["lite", "flash", "gemma", "pro"] };
    // in each tier the newest (the best answers) goes first, also before it has been measured; only one that proved
    // much slower than the tier's fastest (over 2.5 times, and 2 s more) steps back behind the others
    for t in tiers {
        let in_tier: Vec<&GeminiModel> = usable.iter().copied().filter(|m| tier(&m.id) == t).collect(); // newest first already
        let fastest = in_tier.iter().filter_map(|m| usage::speed_of(&m.id)).min_by(f64::total_cmp);
        let slow = |m: &GeminiModel| fastest.zip(usage::speed_of(&m.id)).is_some_and(|(f, v)| v > (f * 2.5).max(f + 2000.0));
        order.extend(in_tier.iter().filter(|m| !slow(m)).map(|m| m.id.clone()));
        let mut behind: Vec<&GeminiModel> = in_tier.iter().copied().filter(|m| slow(m)).collect();
        behind.sort_by(|a, b| usage::speed_of(&a.id).unwrap_or(0.0).total_cmp(&usage::speed_of(&b.id).unwrap_or(0.0)));
        order.extend(behind.iter().map(|m| m.id.clone()));
    }
    order.extend(usable.iter().map(|m| m.id.clone()));
    let mut seen = Vec::new();
    order.retain(|id| !seen.contains(id) && {
        seen.push(id.clone());
        true
    });
    order
}

/// One kind of model's free requests today: how many, out of how many, and this minute.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TierUsage {
    pub tier: String,
    pub name: String,
    pub used: i32,
    pub limit: i32,
    pub versions: i32,
    pub minute_used: i32,
    pub minute_limit: i32,
    pub tokens: i64,
    /// The numbers are the provider's own (else the published free allowance).
    pub exact: bool,
    pub paid: bool,
}

impl TierUsage {
    pub fn left(&self) -> i32 {
        (self.limit - self.used).max(0)
    }

    pub fn left_share(&self) -> f64 {
        if self.limit <= 0 {
            0.0
        } else {
            (self.left() as f64 / self.limit as f64).clamp(0.0, 1.0)
        }
    }
}

/// Google's free allowance by kind of model (requests a day and a minute, per model version, as AI Studio lists
/// them for the free tier). Every version has its own.
fn google_free_limit(tier: &str) -> (i32, i32) {
    match tier {
        "lite" => (500, 10),
        "flash" => (20, 5),
        "gemma" => (14400, 30),
        _ => (0, 0),
    }
}

/// Today's use of the Google key, by kind of model, from what this PC sent and what Google answered. A version
/// Google turned away before any request went through isn't on the free tier for this key: it doesn't count.
/// `quick`: with the lists already known (instant); else it may BLOCK like `models`.
pub fn usage_today(quick: bool) -> Vec<TierUsage> {
    usage_from(|| if quick { models::gemini_now() } else { models() })
}

/// For drawing a usage view without starting a provider request.
pub fn usage_cached() -> Vec<TierUsage> {
    usage_from(|| Some(models::stored_gemini()).filter(|list| !list.is_empty()).unwrap_or_else(models::default_gemini))
}

fn usage_from(load: impl FnOnce() -> Vec<GeminiModel>) -> Vec<TierUsage> {
    if !keys::has_gemini_key() {
        return Vec::new();
    }
    let models = load();
    let key = keys::load_gemini_key();
    let key = key.as_deref();
    let paid = usage::plan_of(key).as_deref() == Some("paid");
    let mut list = Vec::new();
    for (t, name) in [("lite", "Fast"), ("flash", "Smart"), ("gemma", "Backup")] {
        let (tier_day, tier_minute) = google_free_limit(t);
        let mut u = TierUsage { tier: t.into(), name: name.into(), exact: true, paid, ..Default::default() };
        let mut sent = 0;
        for m in models.iter().filter(|m| tier(&m.id) == t && !usage::retired(&m.id, key)) {
            let (count, full) = usage::of(&m.id, key);
            if full && count == 0 {
                continue; // not free for this key
            }
            let (day, minute) = usage::limit_of(&m.id, key);
            let per_day = day.unwrap_or(tier_day);
            u.exact &= day.is_some();
            u.versions += 1;
            u.limit += per_day;
            u.used += if full { per_day } else { count.min(per_day) };
            sent += count;
            u.minute_used += usage::last_minute_for(&m.id, key) as i32;
            u.minute_limit += minute.unwrap_or(tier_minute);
            u.tokens += usage::tokens_of(&m.id, key);
        }
        if paid {
            u.used = sent;
        }
        if u.versions > 0 {
            list.push(u);
        }
    }
    list
}

/// Has Google retired this model (or does it not offer it to the key in use)? Instant.
pub fn is_retired(id: &str) -> bool {
    usage::retired(id, keys::load_gemini_key().as_deref())
}

/// The plan of the Google key in use: "free", "paid", or `None` until Google says. Instant.
pub fn plan() -> Option<String> {
    usage::plan_of(keys::load_gemini_key().as_deref())
}

pub fn name(id: &str) -> String {
    lock(&models::GEMINI).as_ref().and_then(|(list, _)| list.iter().find(|m| m.id == id)).map(|m| m.name.clone()).unwrap_or_else(|| rank_of(id).1)
}

/// A summary for the model's name in the chat: which models still answer today. Instant.
pub fn today_summary() -> String {
    let all = lock(&models::GEMINI).as_ref().map(|(list, _)| list.clone()).unwrap_or_default();
    let left = all.iter().filter(|m| !spent(&m.id)).count();
    if left == all.len() {
        "All Google models have requests left today".into()
    } else if left == 0 {
        format!("Every Google model is used up until {}", reset_clock())
    } else {
        format!("{left} of {} Google models still answering today", all.len())
    }
}

// ───────────────────────────── a turn through Google and Groq ─────────────────────────────

/// One engine and model to ask: Google's (gemini-…, gemma-…) or Groq's (groq:…).
#[derive(Clone, Debug, PartialEq)]
struct Cand {
    groq: bool,
    id: String,
}

impl Cand {
    fn mark(&self) -> String {
        if self.groq {
            format!("groq:{}", self.id)
        } else {
            self.id.clone()
        }
    }

    fn cheap(&self) -> bool {
        self.groq || matches!(tier(&self.id), "lite" | "gemma")
    }

    /// How long it usually takes to start answering, until this PC has measured it (ms).
    fn usual_ms(&self) -> f64 {
        if self.groq {
            return 600.0;
        }
        match tier(&self.id) {
            "lite" => 1500.0,
            "flash" => 6000.0,
            "gemma" => 9000.0,
            _ => 20000.0,
        }
    }

    /// Less reliable at carrying out tasks (tool calls, exact steps): asked only after the reliable ones.
    /// Small Groq models and Gemma always; Flash-Lite when the question is demanding.
    fn weak(&self, smart: bool) -> bool {
        if self.groq {
            return rx!(r"(\d+)b\b", "").find(&self.id.to_lowercase()).and_then(|m| m.get(1).parse::<u32>().ok()).is_some_and(|size| size < 25);
        }
        match tier(&self.id) {
            "gemma" => true,
            "lite" => smart,
            _ => false,
        }
    }
}

/// Speeds within one band count as equal, so the stronger model stays ahead of one a few ms faster.
fn band(ms: f64) -> usize {
    [1000.0, 3000.0, 8000.0, 20000.0].iter().position(|b| ms < *b).unwrap_or(4)
}

/// Is there a picture in what's being asked now (Groq can't see them: Google answers)?
fn needs_vision(messages: &[Value]) -> bool {
    let Some(last_user) = messages.iter().rposition(|m| m.get("role").and_then(Value::as_str) == Some("user")) else { return false };
    messages[last_user..].iter().any(|m| m.get("content").and_then(Value::as_array).is_some_and(|parts| parts.iter().any(|p| p.get("type").and_then(Value::as_str) == Some("image_url"))))
}

/// Who is asked, in which order (see `stream_smart`): a model you picked first; then the ones that carry out tasks
/// reliably, fastest first (`speed`: measured on this PC, ms to the first word); then the weaker ones, fastest
/// first. Within one speed band the stronger keeps its place. A model that runs out is no longer in `google` or
/// `groq`, so the next fastest takes over.
fn order_of(google: &[Cand], groq: &[Cand], smart: bool, picked_groq: bool, picked_google: bool, speed: &dyn Fn(&Cand) -> Option<f64>) -> Vec<Cand> {
    let mut order: Vec<Cand> = Vec::new();
    if picked_groq {
        order.extend(groq.first().cloned());
    }
    if picked_google {
        order.extend(google.first().cloned());
    }
    let mut rest: Vec<Cand> = groq.iter().chain(google).cloned().collect();
    // Break ties for quick requests using the local text rate card. Keep the
    // explicit selection and reliability tier ahead of estimated savings.
    rest.sort_by_cached_key(|c| {
        let latency = band(speed(c).unwrap_or_else(|| c.usual_ms()));
        let price = if smart { 0 } else {
            crate::rates::lookup(if c.groq { "groq" } else { "gemini" }, &c.id, 1000)
                .map_or(u64::MAX, |rate| (rate.price(1000, 250, 0, 0, 0) * 1e9) as u64)
        };
        (c.weak(smart), latency, price)
    });
    order.extend(rest);
    let mut chain: Vec<Cand> = Vec::new();
    for c in order {
        if !chain.contains(&c) {
            chain.push(c);
        }
    }
    chain
}

/// What every request of one answer shares.
struct Ctx {
    g_key: Option<String>,
    q_key: Option<String>,
    ask: Ask,
    smart: bool,
    on_text: OnText,
    on_thinking: OnThinking,
    cancel: Arc<AtomicBool>,
}

/// Google and Groq, working as one. The fastest model that carries out tasks reliably answers first (speeds measured
/// on this PC), and when it runs out the next fastest takes over (`order_of`):
///  • demanding ones (writing, code, analysis, a document): Flash-Lite counts among the weaker models;
///  • a picture or the screen: Google (Groq can't see);
///  • a model you picked: that one first.
///
/// Then each hands over to the other the moment something goes wrong: a slow start (the other is asked alongside,
/// the first to write wins), used up for the minute or the day, a hiccup, a retired model, a request too big for
/// Groq's minute, even a key that stopped working. Mid-task too: the conversation is made to suit whoever's next.
///
/// BLOCKS until the answer is whole, failed everywhere, or `cancel` is set.
pub fn stream_smart(ask: &Ask, on_text: OnText, on_thinking: OnThinking, cancel: &Arc<AtomicBool>) -> Turn {
    let model = ask.model.as_str();
    // (Google already said this key is wrong: Groq alone)
    let g_key = keys::load_gemini_key().filter(|k| !usage::key_refused(Some(k)));
    let q_key = keys::groq_key_if_usable();
    let vision = needs_vision(&ask.messages);
    let smart = ask.smart || needs_smart(&ask.messages);
    let picked_groq = model.starts_with("groq:");
    let google: Vec<Cand> = if g_key.is_some() { chain(if picked_groq { DEFAULT_MODEL } else { model }, false, smart).into_iter().map(|id| Cand { groq: false, id }).collect() } else { Vec::new() };
    let groq: Vec<Cand> = if q_key.is_some() && !vision { crate::groq::chain(model.strip_prefix("groq:")).into_iter().map(|id| Cand { groq: true, id }).collect() } else { Vec::new() };
    let picked_google = !picked_groq && model != DEFAULT_MODEL && !model.contains('/') && google.first().is_some_and(|c| c.id == model);
    let chain = order_of(&google, &groq, smart, picked_groq && !groq.is_empty(), picked_google, &|c| usage::speed_of(&c.mark()));
    if chain.is_empty() {
        return Turn::failed(if g_key.is_none() && q_key.is_none() { "No AI key works right now. Type /key to enter one again." } else { "No AI model is available right now. Try again in a minute." });
    }

    let auto = !picked_groq && !picked_google;
    let has_groq_key = q_key.is_some();
    let mut ctx = Arc::new(Ctx { g_key, q_key, ask: ask.clone(), smart, on_text, on_thinking, cancel: cancel.clone() });
    let key_of = |ctx: &Ctx, groq: bool| if groq { ctx.q_key.clone() } else { ctx.g_key.clone() };
    let mut last: Option<Turn> = None;
    let mut tried: Vec<String> = Vec::new();
    let (mut any_minute, mut mended, mut skip_groq, mut skip_google) = (false, false, false, false);
    let mut google_key_problem: Option<String> = None;
    let started = Instant::now();
    let mut i = 0;
    while i < chain.len() {
        let c = chain[i].clone();
        i += 1;
        let skipped = |c: &Cand| if c.groq { skip_groq } else { skip_google };
        if skipped(&c) || tried.contains(&c.mark()) {
            continue;
        }
        tried.push(c.mark());
        if spent(&c.mark()) || usage::retired(&c.mark(), key_of(&ctx, c.groq).as_deref()) {
            continue;
        }
        // a slow start: someone else is asked alongside, the other engine first (it fails for other reasons)
        let backup = if auto {
            let able = |x: &&Cand| x.cheap() && !tried.contains(&x.mark()) && !spent(&x.mark()) && !skipped(x);
            chain[i..].iter().filter(able).find(|x| x.groq != c.groq).or_else(|| chain[i..].iter().find(able)).cloned()
        } else {
            None
        };
        let (turn, by) = race(&c, backup.as_ref(), &ctx, &mut tried);
        if turn.error.is_none() || cancel.load(Ordering::Relaxed) || !turn.text.is_empty() {
            return Turn { model: Some(by.mark()), ..turn };
        }
        let err = turn.error.clone().unwrap_or_default();
        last = Some(turn.clone());
        // Google refused the tool steps' signatures (another model made them): told to skip that check, asked again once
        if !by.groq && err.starts_with("signature") && !mended {
            mended = true;
            let mut again = ctx.ask.clone();
            again.messages = without_signature_check(&again.messages);
            ctx = Arc::new(Ctx { g_key: ctx.g_key.clone(), q_key: ctx.q_key.clone(), ask: again, smart, on_text: ctx.on_text.clone(), on_thinking: ctx.on_thinking.clone(), cancel: cancel.clone() });
            tried.retain(|m| *m != by.mark());
            i = chain.iter().position(|x| *x == by).unwrap_or(i);
            continue;
        }
        if by.groq && (err.starts_with("groq-key") || err.starts_with("too-big")) {
            skip_groq = true; // Groq's key, or not Groq's size this minute: Google carries on
        } else if !by.groq && err.starts_with("Google didn't accept the key") {
            google_key_problem = Some(err);
            skip_google = true;
        } else if !by.groq && err.starts_with("region ") {
            google_key_problem = Some(err[7..].to_string());
            skip_google = true;
        } else if err.starts_with("quota-day") {
            spend(&by.mark(), true);
        } else if err.starts_with("quota-minute") {
            spend(&by.mark(), false);
            any_minute = true;
        } else if err.starts_with("unsupported") {
            if err.starts_with("unsupported retired") || err.starts_with("unsupported denied") || rx!(r"not found|no longer").is_match(&err) {
                spend(&by.mark(), true);
                usage::retire(&by.mark(), key_of(&ctx, by.groq).as_deref());
            }
        } else if err.starts_with("No answer from") && started.elapsed().as_secs() < 60 {
            spend(&by.mark(), false);
            any_minute = true;
        } else if err.starts_with("Can't reach") {
            // can't reach this engine: the other one may still be reachable
            if by.groq {
                skip_groq = true;
            } else {
                skip_google = true;
            }
        } else {
            return turn;
        }
    }
    // nobody could: the most useful reason
    if let Some(problem) = google_key_problem.filter(|_| !has_groq_key || skip_groq) {
        return Turn::failed(problem);
    }
    Turn::failed(final_reason(last.and_then(|t| t.error).as_deref().unwrap_or(""), any_minute, has_groq_key))
}

fn final_reason(reason: &str, any_minute: bool, has_groq_key: bool) -> String {
    if reason.starts_with("Can't reach") {
        "Can't reach the AI. Check your internet connection.".into()
    } else if any_minute && !reason.starts_with("quota-day") {
        "The AI models are all busy right now (too many requests this minute). Try again in a minute.".into()
    } else if reason.starts_with("quota") || reason.starts_with("too-big") {
        format!("Today's free AI requests are used up on every model. Google's come back at {}.{}", reset_clock(), if has_groq_key { "" } else { " A free Groq key adds a second allowance: type /groq." })
    } else if reason.starts_with("signature") {
        "The AI refused to continue this conversation's steps. Start a new chat (Ctrl+N) and ask again.".into()
    } else if reason.starts_with("groq-key") {
        "Groq didn't accept its key. Type /groq to enter it again.".into()
    } else if let Some(why) = reason.strip_prefix("unsupported") {
        format!("None of the AI models could take this request: {}", why.trim_start().replace("retired ", "").replace("denied ", ""))
    } else {
        reason.to_string()
    }
}

struct Racer {
    done: Receiver<Turn>,
    stop: Arc<AtomicBool>,
}

/// One request to one engine and model, on a thread of its own. `who`: 1 or 2; only the first of the two to write
/// is heard.
fn start(c: &Cand, ctx: &Arc<Ctx>, who: usize, owner: &Arc<AtomicUsize>, said: &Arc<Mutex<String>>) -> Racer {
    let (tx, done) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let (c, ctx, owner, said, own_stop) = (c.clone(), ctx.clone(), owner.clone(), said.clone(), stop.clone());
    let _ = std::thread::Builder::new().name("ai request".into()).spawn(move || {
        let stopped = || own_stop.load(Ordering::Relaxed) || ctx.cancel.load(Ordering::Relaxed);
        let text = |piece: &str| {
            let was = owner.compare_exchange(0, who, Ordering::AcqRel, Ordering::Acquire).unwrap_or_else(|was| was);
            if (was == 0 || was == who) && !stopped() {
                lock(&said).push_str(piece);
                (ctx.on_text)(piece);
            }
        };
        let thinking = || (ctx.on_thinking)();
        let turn = match (c.groq, &ctx.q_key, &ctx.g_key) {
            (true, Some(key), _) => crate::groq::ask(key, &c.id, &ctx.ask, ctx.smart, &text, &thinking, &stopped),
            (false, _, Some(key)) => ask_model(key, &c.id, &ctx.ask, &text, &thinking, &stopped),
            _ => Turn::failed("No AI key works right now. Type /key to enter one again."),
        };
        let _ = tx.send(turn);
    });
    Racer { done, stop }
}

/// The first one, and if it's slow to start, a second one alongside: the first to write is the one you see (the
/// other stops at once); if one fails before writing, the other's answer counts.
fn race(first: &Cand, backup: Option<&Cand>, ctx: &Arc<Ctx>, tried: &mut Vec<String>) -> (Turn, Cand) {
    let owner = Arc::new(AtomicUsize::new(0));
    let said = Arc::new(Mutex::new(String::new()));
    let cancelled = || ctx.cancel.load(Ordering::Relaxed);
    let stopped_turn = || Turn { text: lock(&said).clone(), ..Default::default() };
    let gone = || Turn::failed("Something went wrong: the request stopped");
    const TICK: Duration = Duration::from_millis(15);
    // waits for one racer (a cancel is obeyed at once: its request ends on its own, unheard)
    let wait = |r: &Racer| loop {
        match r.done.recv_timeout(TICK) {
            Ok(turn) => return turn,
            Err(mpsc::RecvTimeoutError::Disconnected) => return gone(),
            Err(_) if cancelled() => return stopped_turn(),
            Err(_) => {}
        }
    };
    let r1 = start(first, ctx, 1, &owner, &said);
    let Some(backup) = backup else { return (wait(&r1), first.clone()) };
    // Groq starts in well under a second: a shorter wait before asking someone else
    // a slower model (Flash thinks before it writes) gets a little longer, but never the whole 40 s on its own
    let hedge = Duration::from_secs(if first.groq { 3 } else if first.cheap() { 5 } else { 8 });
    let since = Instant::now();
    while since.elapsed() < hedge && owner.load(Ordering::Acquire) == 0 && !cancelled() {
        match r1.done.recv_timeout(TICK) {
            Ok(turn) => return (turn, first.clone()),
            Err(mpsc::RecvTimeoutError::Disconnected) => return (gone(), first.clone()),
            Err(_) => {}
        }
    }
    if owner.load(Ordering::Acquire) != 0 || cancelled() {
        return (wait(&r1), first.clone());
    }

    tried.push(backup.mark());
    let r2 = start(backup, ctx, 2, &owner, &said);
    let (who, result) = loop {
        if let Ok(turn) = r1.done.recv_timeout(TICK) {
            break (1, turn);
        }
        if let Ok(turn) = r2.done.try_recv() {
            break (2, turn);
        }
        if cancelled() {
            return (stopped_turn(), first.clone());
        }
    };
    let (mine, other, other_racer) = if who == 1 { (first, backup, &r2) } else { (backup, first, &r1) };
    let writer = owner.load(Ordering::Acquire);
    if writer == who || (writer == 0 && result.error.is_none()) {
        owner.store(who, Ordering::Release); // (the other is never heard now)
        other_racer.stop.store(true, Ordering::Relaxed);
        return (result, mine.clone());
    }
    let second = wait(other_racer);
    if second.error.is_none() || !second.text.is_empty() || writer != 0 {
        (second, other.clone())
    } else {
        (result, mine.clone())
    }
}

/// The conversation with every tool call's signature set to Google's documented "skip the check" value.
fn without_signature_check(messages: &[Value]) -> Vec<Value> {
    let mut copy = messages.to_vec();
    for m in &mut copy {
        for call in m.get_mut("tool_calls").and_then(Value::as_array_mut).into_iter().flatten().filter(|c| c.is_object()) {
            call["extra_content"] = json!({ "google": { "thought_signature": "skip_thought_signature_validator" } });
        }
    }
    copy
}

pub(crate) fn body_for(id: &str, ask: &Ask) -> Value {
    let mut body = json!({ "model": id, "messages": adapted(&ask.messages, id), "stream": true, "stream_options": { "include_usage": true } });
    if let Some(t) = ask.temperature {
        body["temperature"] = json!(t);
    }
    if let Some(effort) = ask.effort.as_ref().filter(|_| id.starts_with("gemini") && !id.contains("flash-lite")) {
        body["reasoning_effort"] = json!(effort);
    }
    if !ask.tools.is_empty() {
        body["tools"] = json!(tools_for(&ask.tools));
    }
    body
}

/// One request to one model, counted the way Google counts it (requests, tokens, used up). Blocks.
pub(crate) fn ask_model(key: &str, id: &str, ask: &Ask, on_text: &dyn Fn(&str), on_thinking: &dyn Fn(), stop: &dyn Fn() -> bool) -> Turn {
    let body = body_for(id, ask);
    let clock = Instant::now();
    let first_word = std::cell::Cell::new(0.0);
    let text = |piece: &str| {
        if first_word.get() == 0.0 {
            first_word.set(clock.elapsed().as_secs_f64() * 1000.0);
        }
        on_text(piece);
    };
    let turn = openrouter::send(ENDPOINT, key, &body, &text, on_thinking, stop, Kind::Google);
    let key = Some(key);
    if let Some(said) = &turn.error_body {
        learn_limits(said, key);
    }
    // how fast it was (to the first word, or the whole thing when it only called tools): the faster ones go first
    if turn.error.is_none() && !stop() {
        usage::took(id, if first_word.get() > 0.0 { first_word.get() } else { clock.elapsed().as_secs_f64() * 1000.0 });
    }
    // a free key can't go past the free allowance: past it without being stopped, it's a paid one
    let free_day = usage::limit_of(id, key).0.unwrap_or(google_free_limit(tier(id)).0);
    if turn.error.is_none() && usage::plan_of(key).is_none() && free_day > 0 && usage::of(id, key).0 + 1 > free_day {
        usage::set_plan(key, "paid");
    }
    // what Google counted: a request that reached the model (one it turned away doesn't count, but says it's used up)
    match turn.error.as_deref() {
        Some(e) if e.starts_with("quota-day") => usage::mark_full(id, key),
        // (never reached Google, or Google refused the key or the region: nothing of the allowance was used)
        Some(e) if e.starts_with("quota-minute") || e.starts_with("unsupported") || not_used(e) => {}
        _ => usage::count(id, key, turn.tokens),
    }
    turn
}

/// A failure that used none of the allowance: the request never got there, or the key or region was refused.
pub(crate) fn not_used(error: &str) -> bool {
    error.starts_with("Can't reach") || error.starts_with("Google didn't accept the key") || error.starts_with("region ")
}

/// The conversation as a Gemma / Gemini model takes it (Gemma has no system role: it goes first, as the user).
fn adapted(messages: &[Value], id: &str) -> Vec<Value> {
    let mut copy = messages.to_vec();
    if id.starts_with("gemma") {
        if let Some(first) = copy.first_mut().filter(|m| m.get("role").and_then(Value::as_str) == Some("system")) {
            first["role"] = json!("user");
        }
    }
    if id.starts_with("gemini") {
        for m in &mut copy {
            for call in m.get_mut("tool_calls").and_then(Value::as_array_mut).into_iter().flatten() {
                if call.is_object() && call.get("extra_content").is_none_or(Value::is_null) {
                    call["extra_content"] = json!({ "google": { "thought_signature": "skip_thought_signature_validator" } });
                }
            }
        }
    }
    copy
}

/// (Google refuses a tool whose parameters are an empty list: such a tool goes without)
fn tools_for(tools: &[Value]) -> Vec<Value> {
    let mut copy = tools.to_vec();
    for t in &mut copy {
        let empty = t.get("function").and_then(|f| f.get("parameters")).and_then(|p| p.get("properties")).and_then(Value::as_object).is_some_and(|p| p.is_empty());
        if let Some(function) = t.get_mut("function").and_then(Value::as_object_mut).filter(|_| empty) {
            function.remove("parameters");
        }
    }
    copy
}

fn error_of(body: &str) -> Option<Value> {
    let node = serde_json::from_str::<Value>(body).ok()?;
    let holder = if node.is_array() { node.get(0) } else { Some(&node) };
    holder.and_then(|n| n.get("error")).cloned()
}

/// Google's errors in plain words, or a marker the chain acts on:
///  • quota-day / quota-minute: this model ran out, for the day or the minute (read from the allowance Google names
///    and how long it says to wait, not guessed: a minute's limit must never shut a model for the day);
///  • unsupported: this model can't take it (retired, not offered to this key, can't do tools...): the next one;
///  • transient: Google had a hiccup (500s, overloaded): the next one, this one rests a minute;
///  • signature: a model refused the conversation's tool-call signatures (they came from another model);
///  • region: Google's AI isn't offered where the user is; the key is wrong only when Google says so about the key.
pub(crate) fn explain(code: i32, body: &str) -> String {
    let error = error_of(body);
    let message = error.as_ref().and_then(|e| e.get("message")).map(|m| text_of(Some(m))).unwrap_or_else(|| body.to_string());
    let status = text_of(error.as_ref().and_then(|e| e.get("status")));
    if code == 429 || status == "RESOURCE_EXHAUSTED" {
        return format!("{}{message}", if quota_is_daily(error.as_ref(), &message) { "quota-day " } else { "quota-minute " });
    }
    if rx!(r"API key not valid|API_KEY_INVALID|API key expired|API key was reported as leaked|API key not found|invalid api key|Please pass a valid API key").is_match(&message) {
        return "Google didn't accept the key. Type /key to enter it again.".into();
    }
    if rx!(r"User location is not supported|not available in your (?:country|region)").is_match(&message) {
        return "region Google's AI isn't offered in your region for this key. Switch to OpenRouter in Settings → AI chat.".into();
    }
    if rx!(r"thought.?signature").is_match(&message) {
        return format!("signature {message}");
    }
    if matches!(code, 400 | 403 | 404 | 410) && rx!(r"no longer available|not available to new users|has been (?:deprecated|retired|shut down|discontinued)|is deprecated|update your code to use").is_match(&message) {
        return format!("unsupported retired {message}");
    }
    if matches!(code, 400 | 404) && rx!(r"not supported|isn't supported|is not found|not found for API|does not support|Function calling is not enabled|Developer instruction|reasoning|modality|audio input|image input|not enabled for this model").is_match(&message) {
        return format!("unsupported {message}");
    }
    if code == 403 || status == "PERMISSION_DENIED" {
        return format!("unsupported denied {message}"); // this model, not the key (the key itself is checked before anything is forgotten)
    }
    if code >= 500 || matches!(status.as_str(), "UNAVAILABLE" | "INTERNAL" | "DEADLINE_EXCEEDED") || message.to_lowercase().contains("overloaded") {
        return format!("quota-minute Google had a hiccup ({code})");
    }
    cut(&message, 300).to_string()
}

fn details(error: Option<&Value>) -> impl Iterator<Item = &Value> {
    error.and_then(|e| e.get("details")).and_then(Value::as_array).into_iter().flatten()
}

fn violations(detail: &Value) -> impl Iterator<Item = &Value> {
    detail.get("violations").and_then(Value::as_array).into_iter().flatten()
}

/// A day's allowance, or only this minute's? Google's details say which (and how long to wait).
fn quota_is_daily(error: Option<&Value>, message: &str) -> bool {
    let (mut day, mut minute) = (false, false);
    for d in details(error) {
        let kind = text_of(d.get("@type"));
        if kind.ends_with("QuotaFailure") {
            for v in violations(d) {
                let q = format!("{} {}", text_of(v.get("quotaId")), text_of(v.get("quotaMetric")));
                day |= rx!(r"PerDay|per_day|daily").is_match(&q);
                minute |= rx!(r"PerMinute|per_minute").is_match(&q);
            }
        }
        // "retry in 37s": a short wait is a minute's limit
        if kind.ends_with("RetryInfo") {
            let delay = text_of(d.get("retryDelay"));
            minute |= rx!(r"^(\d+(?:\.\d+)?)s$", "").find(&delay).and_then(|r| r.get(1).parse::<f64>().ok()).is_some_and(|secs| secs <= 120.0);
        }
    }
    // not said: a minute (wrongly shutting a model for the day would cost far more)
    day || (!minute && rx!(r"per ?day|PerDay|daily").is_match(message))
}

/// A "used up" answer from Google lists the allowance it hit, per model ("GenerateRequestsPerDayPerProjectPerModel-
/// FreeTier", 500): written down, so the usage card shows Google's own numbers from then on.
fn learn_limits(body: &str, key: Option<&str>) {
    let error = error_of(body);
    for d in details(error.as_ref()).filter(|d| text_of(d.get("@type")).ends_with("QuotaFailure")) {
        for v in violations(d) {
            let quota = Some(text_of(v.get("quotaId"))).filter(|q| !q.is_empty() || v.get("quotaId").is_some_and(|q| !q.is_null())).unwrap_or_else(|| text_of(v.get("quotaMetric"))).to_lowercase();
            let Some(model) = v.get("quotaDimensions").and_then(|q| q.get("model")).filter(|m| !m.is_null()) else { continue };
            let Some(value) = text_of(v.get("quotaValue")).trim().parse::<i32>().ok().filter(|n| *n > 0) else { continue };
            if quota.contains("token") {
                continue;
            }
            let (per_day, per_minute) = (quota.contains("perday"), quota.contains("perminute"));
            if per_day || per_minute {
                usage::learn_limit(&text_of(Some(model)), per_day, value, key);
            }
            // Google names the plan in the allowance it hit: "...-FreeTier", or a paid one
            usage::set_plan(key, if quota.contains("freetier") { "free" } else { "paid" });
        }
    }
}

/// Does Google accept this key: `Some(true)` yes, `Some(false)` no, `None` couldn't tell. BLOCKS up to 12 s per step.
pub(crate) fn check_key(key: &str) -> Option<bool> {
    let res = http::send(&list_request(key, 12_000)).ok()?;
    match res.status {
        s if (200..300).contains(&s) => Some(true),
        400 | 401 | 403 => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(groq: bool, id: &str) -> Cand {
        Cand { groq, id: id.into() }
    }

    #[test]
    fn model_list_tiers_and_names() {
        let gen = |name: &str| json!({"name": format!("models/{name}"), "supportedGenerationMethods": ["generateContent", "countTokens"]});
        let json = json!({"models": [
            gen("gemini-2.5-flash"), gen("gemini-3.5-flash-lite"), gen("gemini-flash-latest"), gen("gemini-3.5-flash-preview-09"), gen("gemini-3.5-flash"),
            gen("gemma-4-31b-it"), gen("gemini-2.5-pro"), gen("gemini-2.5-flash-image"), gen("gemini-2.5-flash-preview-tts"), gen("gemini-2.0-flash-001"), gen("mystery-model"),
            {"name": "models/text-embedding-004", "supportedGenerationMethods": ["embedContent"]},
            {"name": "models/gemini-3-flash"},
        ]});
        let list = ordered(parse_models(&json));
        assert_eq!(
            list.iter().map(|m| (m.id.as_str(), m.name.as_str(), m.rank, m.audio)).collect::<Vec<_>>(),
            [
                ("gemini-3.5-flash-lite", "Gemini 3.5 Flash-Lite", 3035, true),
                ("gemini-3.5-flash", "Gemini 3.5 Flash", 2035, true),
                ("gemini-3.5-flash-preview-09", "Gemini 3.5 Flash preview", 2035, true),
                ("gemini-2.5-flash", "Gemini 2.5 Flash", 2025, true),
                ("gemma-4-31b-it", "Gemma 4 31B", 1047, false),
                ("gemini-2.5-pro", "Gemini 2.5 Pro", 525, true),
            ],
            "numbered versions push the '-latest' name out; a preview goes after its release"
        );
        assert!(parse_models(&json!({"error": {"message": "x"}})).is_empty());
        // only "-latest" names: they stay
        assert_eq!(ordered(models::default_gemini()).iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["gemini-flash-lite-latest", "gemini-flash-latest", "gemma-4-31b-it", "gemma-4-26b-a4b-it"]);
        assert_eq!((tier("gemini-3-flash-lite"), tier("gemini-3-flash"), tier("gemma-4-31b-it"), tier("gemini-3-pro"), tier("x")), ("lite", "flash", "gemma", "pro", ""));
        assert_eq!(rank_of("gemini-flash-latest"), (3000, "Gemini Flash".to_string()));
        assert_eq!(rank_of("gemma-9999999999-9999999999b").1, "Gemma 9999999999 9999999999B", "absurd numbers don't crash");
    }

    #[test]
    fn the_question_picks_the_tier_and_the_order() {
        let user = |text: &str| vec![json!({"role": "system", "content": "write code plan"}), json!({"role": "user", "content": text})];
        assert!(!needs_smart(&user("what time is it in Tokyo")) && !needs_smart(&user("open notepad")));
        assert!(needs_smart(&user("write a letter to my landlord")) && needs_smart(&user("explique pourquoi le ciel est bleu")) && needs_smart(&user(&"long ".repeat(80))) && needs_smart(&user("x\n\n[Attached file: a.txt]\nhello")));
        assert!(needs_smart(&[json!({"role": "user", "content": [{"type": "text", "text": "compare"}, {"type": "text", "text": "these"}]})]));
        assert!(!needs_smart(&[]));

        let google = [cand(false, "gemini-3-flash-lite"), cand(false, "gemini-3-flash"), cand(false, "gemma-4-31b-it")];
        let groq = [cand(true, "openai/gpt-oss-120b"), cand(true, "openai/gpt-oss-20b")];
        let marks = |chain: Vec<Cand>| chain.iter().map(Cand::mark).collect::<Vec<_>>();
        let unmeasured = |_: &Cand| None;
        assert_eq!(marks(order_of(&google, &groq, false, false, false, &unmeasured)), ["groq:openai/gpt-oss-120b", "gemini-3-flash-lite", "gemini-3-flash", "groq:openai/gpt-oss-20b", "gemma-4-31b-it"], "a quick one: reliable ones fastest first, then the weak ones");
        assert_eq!(marks(order_of(&google, &groq, true, false, false, &unmeasured)), ["groq:openai/gpt-oss-120b", "gemini-3-flash", "groq:openai/gpt-oss-20b", "gemini-3-flash-lite", "gemma-4-31b-it"], "a demanding one: Flash-Lite waits with the weak ones");
        let measured = |c: &Cand| match c.mark().as_str() { "gemini-3-flash-lite" => Some(9500.0), "groq:openai/gpt-oss-120b" => Some(21000.0), "gemini-3-flash" => Some(700.0), _ => None };
        assert_eq!(marks(order_of(&google, &groq, false, false, false, &measured))[..3], ["gemini-3-flash", "gemini-3-flash-lite", "groq:openai/gpt-oss-120b"], "measured speed decides");
        // the fastest one ran out (it's no longer listed): the next fastest answers
        assert_eq!(marks(order_of(&google[1..], &groq, false, false, false, &measured))[0], "gemini-3-flash");
        assert_eq!(marks(order_of(&google, &[], false, false, true, &unmeasured))[0], "gemini-3-flash-lite");
        assert_eq!(marks(order_of(&google[1..], &groq, true, true, false, &unmeasured))[0], "groq:openai/gpt-oss-120b", "a picked model goes first");
        assert!(order_of(&[], &[], true, false, false, &unmeasured).is_empty());
        assert!(cand(true, "openai/gpt-oss-20b").weak(false) && !cand(true, "qwen/qwen3.8-27b").weak(false) && cand(false, "gemini-3-flash-lite").weak(true) && !cand(false, "gemini-3-flash-lite").weak(false));
        assert!(cand(true, "x").cheap() && cand(false, "gemma-4-31b-it").cheap() && !cand(false, "gemini-3-flash").cheap());

        let all: Vec<GeminiModel> = ["gemini-3-flash-lite", "gemini-2-flash-lite", "gemini-3-flash", "gemma-4-31b-it"].iter().map(|id| GeminiModel { id: id.to_string(), audio: id.starts_with("gemini"), ..Default::default() }).collect();
        assert_eq!(chain_order(&all, DEFAULT_MODEL, false, false), ["gemini-3-flash-lite", "gemini-2-flash-lite", "gemini-3-flash", "gemma-4-31b-it"]);
        assert_eq!(chain_order(&all, "gemma-4-31b-it", false, true), ["gemma-4-31b-it", "gemini-3-flash", "gemini-3-flash-lite", "gemini-2-flash-lite"]);
        assert_eq!(chain_order(&all, "some/openrouter-model", true, false), ["gemini-3-flash-lite", "gemini-2-flash-lite", "gemini-3-flash"], "only those that hear");

        let seen = |messages: Vec<Value>| needs_vision(&messages);
        let picture = json!({"role": "user", "content": [{"type": "image_url", "image_url": {"url": "data:x"}}]});
        assert!(seen(vec![picture.clone()]) && !seen(vec![picture.clone(), json!({"role": "assistant", "content": "a cat"}), json!({"role": "user", "content": "thanks"})]) && !seen(vec![]));
    }

    #[test]
    fn quick_requests_break_speed_ties_by_known_cost() {
        let models = [cand(false, "gemini-2.5-flash"), cand(false, "gemini-2.5-flash-lite")];
        let order = |smart, manual| order_of(&models, &[], smart, false, manual, &|_|Some(550.));
        assert_eq!(order(false, false)[0], models[1]);
        assert_eq!(order(false, true)[0], models[0]);
        assert_eq!(order(true, false)[0], models[0]);
    }

    #[test]
    fn request_body_per_model() {
        let ask = Ask {
            messages: vec![json!({"role": "system", "content": "S"}), json!({"role": "user", "content": "hi"}), json!({"role": "assistant", "content": "", "tool_calls": [{"id": "a", "type": "function", "function": {"name": "open", "arguments": "{}"}}, {"id": "b", "function": {"name": "x"}, "extra_content": {"google": {"thought_signature": "real"}}}]})],
            tools: vec![json!({"type": "function", "function": {"name": "see_screen", "parameters": {"type": "object", "properties": {}}}}), json!({"type": "function", "function": {"name": "open", "parameters": {"type": "object", "properties": {"target": {"type": "string"}}}}})],
            temperature: Some(0.2),
            effort: Some("low".into()),
            ..Default::default()
        };
        let flash = body_for("gemini-3-flash", &ask);
        assert_eq!((&flash["model"], &flash["stream"], &flash["stream_options"], &flash["temperature"], &flash["reasoning_effort"]), (&json!("gemini-3-flash"), &json!(true), &json!({"include_usage": true}), &json!(0.2), &json!("low")));
        assert_eq!(flash["messages"][0]["role"], "system");
        assert_eq!(flash["messages"][2]["tool_calls"][0]["extra_content"], json!({"google": {"thought_signature": "skip_thought_signature_validator"}}), "a step another model made: Google is told to skip its check");
        assert_eq!(flash["messages"][2]["tool_calls"][1]["extra_content"]["google"]["thought_signature"], "real");
        assert_eq!(flash["tools"][0]["function"].get("parameters"), None, "no empty parameter list for Google");
        assert!(flash["tools"][1]["function"]["parameters"]["properties"]["target"].is_object());
        assert_eq!(body_for("gemini-3-flash-lite", &ask).get("reasoning_effort"), None);
        let gemma = body_for("gemma-4-31b-it", &ask);
        assert_eq!((gemma["messages"][0]["role"].as_str(), gemma.get("reasoning_effort"), gemma["messages"][2]["tool_calls"][0].get("extra_content")), (Some("user"), None, None), "Gemma has no system role");
        assert_eq!(body_for("gemini-3-flash", &Ask::default()).get("tools"), None);
        let mended = without_signature_check(&ask.messages);
        assert_eq!(mended[2]["tool_calls"][1]["extra_content"]["google"]["thought_signature"], "skip_thought_signature_validator");
    }

    #[test]
    fn googles_errors_become_markers() {
        let quota = |id: &str, delay: &str| json!({"error": {"code": 429, "status": "RESOURCE_EXHAUSTED", "message": "You exceeded your current quota.", "details": [
            {"@type": "type.googleapis.com/google.rpc.QuotaFailure", "violations": [{"quotaMetric": "generativelanguage.googleapis.com/generate_content_free_tier_requests", "quotaId": id, "quotaDimensions": {"model": "gemini-3-flash", "location": "global"}, "quotaValue": "20"}]},
            {"@type": "type.googleapis.com/google.rpc.RetryInfo", "retryDelay": delay}]}}).to_string();
        assert_eq!(explain(429, &quota("GenerateRequestsPerDayPerProjectPerModel-FreeTier", "37s")), "quota-day You exceeded your current quota.", "the allowance named wins over a short wait");
        assert_eq!(explain(429, &quota("GenerateRequestsPerMinutePerProjectPerModel-FreeTier", "37s")), "quota-minute You exceeded your current quota.");
        assert_eq!(explain(429, &quota("Unknown", "3600s")), "quota-minute You exceeded your current quota.", "not said: a minute");
        assert_eq!(explain(429, r#"{"error":{"message":"Quota exceeded for requests per day"}}"#), "quota-day Quota exceeded for requests per day");
        assert_eq!(explain(429, "<html>busy</html>"), "quota-minute <html>busy</html>");
        // Google sometimes wraps the error in a list
        assert_eq!(explain(400, r#"[{"error":{"code":400,"message":"API key not valid. Please pass a valid API key.","status":"INVALID_ARGUMENT"}}]"#), "Google didn't accept the key. Type /key to enter it again.");
        assert_eq!(explain(400, r#"{"error":{"message":"User location is not supported for the API use."}}"#), "region Google's AI isn't offered in your region for this key. Switch to OpenRouter in Settings → AI chat.");
        assert!(explain(400, r#"{"error":{"message":"Function call is missing a thought_signature in functionCall parts."}}"#).starts_with("signature Function call"));
        assert!(explain(404, r#"{"error":{"message":"models/gemini-1.0 is no longer available to new users."}}"#).starts_with("unsupported retired models/"));
        assert!(explain(400, r#"{"error":{"message":"Function calling is not enabled for models/gemma-3"}}"#).starts_with("unsupported Function calling"));
        assert!(explain(403, r#"{"error":{"message":"Nope","status":"PERMISSION_DENIED"}}"#).starts_with("unsupported denied Nope"));
        assert_eq!(explain(503, r#"{"error":{"message":"The model is overloaded."}}"#), "quota-minute Google had a hiccup (503)");
        assert_eq!(explain(200, r#"{"error":{"message":"odd","status":"INTERNAL"}}"#), "quota-minute Google had a hiccup (200)", "an error object sent mid-stream");
        assert_eq!(explain(400, &format!(r#"{{"error":{{"message":"{}"}}}}"#, "y".repeat(400))).len(), 300);
        assert_eq!(explain(418, "not json"), "not json");
        assert!(not_used("Can't reach Google. Check your internet connection.") && not_used("region x") && !not_used("quota-day x"));

        assert_eq!(final_reason("Can't reach Groq. Check your internet connection.", true, true), "Can't reach the AI. Check your internet connection.");
        assert_eq!(final_reason("quota-minute x", true, true), "The AI models are all busy right now (too many requests this minute). Try again in a minute.");
        let used_up = final_reason("quota-day x", true, false);
        assert!(used_up.starts_with("Today's free AI requests are used up on every model. Google's come back at ") && used_up.ends_with(". A free Groq key adds a second allowance: type /groq."), "{used_up}");
        assert!(final_reason("too-big x", false, true).ends_with(|c: char| c == '.') && !final_reason("too-big x", false, true).contains("/groq"));
        assert_eq!(final_reason("signature x", false, true), "The AI refused to continue this conversation's steps. Start a new chat (Ctrl+N) and ask again.");
        assert_eq!(final_reason("groq-key x", false, true), "Groq didn't accept its key. Type /groq to enter it again.");
        assert_eq!(final_reason("unsupported retired gone for good", false, true), "None of the AI models could take this request: gone for good");
        assert_eq!(final_reason("Something else", false, true), "Something else");
    }

    #[test]
    fn learns_googles_own_numbers() {
        let (_guard, _dir) = crate::util::testing::data();
        usage::reset();
        let key = Some("AIzaLearnLimitsTestKey0000000000000000");
        let body = json!({"error": {"details": [{"@type": "type.googleapis.com/google.rpc.QuotaFailure", "violations": [
            {"quotaId": "GenerateRequestsPerDayPerProjectPerModel-FreeTier", "quotaDimensions": {"model": "gemini-3-flash"}, "quotaValue": "20"},
            {"quotaId": "GenerateRequestsPerMinutePerProjectPerModel-FreeTier", "quotaDimensions": {"model": "gemini-3-flash"}, "quotaValue": "5"},
            {"quotaId": "GenerateContentInputTokensPerModelPerMinute-FreeTier", "quotaDimensions": {"model": "gemini-3-flash"}, "quotaValue": "250000"},
            {"quotaId": "GenerateRequestsPerDayPerProjectPerModel-FreeTier", "quotaDimensions": {}, "quotaValue": "9"},
            {"quotaId": "GenerateRequestsPerDayPerProjectPerModel-FreeTier", "quotaDimensions": {"model": "x"}, "quotaValue": "many"}]}]}}).to_string();
        learn_limits(&body, key);
        assert_eq!(usage::limit_of("gemini-3-flash", key), (Some(20), Some(5)));
        assert_eq!(usage::limit_of("x", key), (None, None));
        assert_eq!(usage::plan_of(key).as_deref(), Some("free"));
        learn_limits("not json", key);
        learn_limits(&json!([{"error": {"details": [{"@type": "x.QuotaFailure", "violations": [{"quotaId": "GenerateRequestsPerDayPerProjectPerModel", "quotaDimensions": {"model": "gemini-3-pro"}, "quotaValue": 1000}]}]}}]).to_string(), key);
        assert_eq!((usage::limit_of("gemini-3-pro", key).0, usage::plan_of(key).as_deref()), (Some(1000), Some("paid")));

        spend("test-model-a", false);
        spend("test-model-b", true);
        assert!(spent("test-model-a") && spent("test-model-b") && !spent("test-model-c"));
        forget_spent();
        assert!(!spent("test-model-a"));
        assert!(reset_at() > time::now_unix() && reset_at() - time::now_unix() <= 25 * 3600);
        let u = TierUsage { used: 30, limit: 20, ..Default::default() };
        assert_eq!((u.left(), u.left_share(), TierUsage { used: 5, limit: 20, ..Default::default() }.left_share(), TierUsage::default().left_share()), (0, 0.0, 0.75, 0.0));
    }

    /// One real request to Google with the key of the Pixo 2 installed on this PC (read only, never shown).
    #[test]
    #[ignore = "live: spends one free Google request"]
    fn live_gemini_ping() {
        let sealed = std::fs::read(pixo_core::paths::legacy_data_dir().join(keys::GEMINI_FILE)).expect("no Google key in Pixo 2's folder");
        let key = pixo_core::secret::unprotect(&sealed).expect("the key doesn't open");
        let _data = crate::util::testing::data();
        let body = json!({"model": "gemini-flash-lite-latest", "messages": [{"role": "user", "content": "Reply with the single word: pong"}], "stream": true, "max_tokens": 5});
        let started = Instant::now();
        let turn = openrouter::send(ENDPOINT, &key, &body, &|_| {}, &|| {}, &|| false, Kind::Google);
        println!("gemini: {} ms, error: {:?}", started.elapsed().as_millis(), turn.error);
        assert!(turn.error.is_none() && !turn.text.trim().is_empty());
    }
}
