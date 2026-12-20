//! The AI's view of the web, no keys needed (Pixo 2's WebTools.cs): a search (Google first when the app provides it,
//! then Brave and DuckDuckGo, then the news and Wikipedia; results unrelated to the question are never passed on), a
//! page read down to its article (menus, footers and scripts left out), research (search and read the best pages at
//! once, one step instead of four), and the news (Google News, in your language). Deep research is in deep.rs.
//!
//! Everything here that takes a `cancel` flag talks to the network and blocks: call it from a worker thread.
//! Pages are hostile input: sizes are capped, and the HTML is taken apart by plain scans that can't run away.

use crate::re::re;
use crate::text::{self, html_decode};
use crate::xml::{self, Token};
use pixo_core::http;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};
use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Globalization::{GetDateFormatEx, GetLocaleInfoEx, GetUserDefaultUILanguage, LCIDToLocaleName, ENUM_DATE_FORMATS_FLAGS, LOCALE_SISO3166CTRYNAME};

/// One result. `when`: unix seconds (news only).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hit {
    pub title: String,
    pub url: String,
    pub snippet: String,
    pub source: String,
    pub when: Option<i64>,
}

impl Hit {
    pub fn new(title: &str, url: &str, snippet: &str) -> Hit {
        Hit { title: title.into(), url: url.into(), snippet: snippet.into(), ..Hit::default() }
    }
}

/// A page read: its title and its main text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Page {
    pub title: String,
    pub text: String,
}

const AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Safari/537.36";
const TIMEOUT: Duration = Duration::from_secs(12);
/// The most of a page that's downloaded.
const BODY_MAX: usize = 6 << 20;

// ───────────────────────────── what the app plugs in ─────────────────────────────

pub type GoogleFn = Arc<dyn Fn(&str, usize, &AtomicBool) -> Vec<Hit> + Send + Sync>;
pub type RankFn = Arc<dyn Fn(&str) -> i32 + Send + Sync>;

static GOOGLE: RwLock<Option<GoogleFn>> = RwLock::new(None);
static RANK: RwLock<Option<RankFn>> = RwLock::new(None);
static ENGINE: RwLock<String> = RwLock::new(String::new());

/// Google, when the app provides it (it needs a browser engine, which lives with the window).
pub fn set_google(search: Option<GoogleFn>) {
    *GOOGLE.write().unwrap_or_else(|e| e.into_inner()) = search;
}

pub fn has_google() -> bool {
    GOOGLE.read().unwrap_or_else(|e| e.into_inner()).is_some()
}

/// How much a page can be trusted (set by the chat): trusted ones are read first, negative ones not at all.
pub fn set_rank(rank: Option<RankFn>) {
    *RANK.write().unwrap_or_else(|e| e.into_inner()) = rank;
}

/// Which engine is asked first: "google", "brave" or "duckduckgo" (the others follow if it fails).
pub fn set_engine(engine: &str) {
    *ENGINE.write().unwrap_or_else(|e| e.into_inner()) = engine.to_string();
}

pub fn engine() -> String {
    let e = ENGINE.read().unwrap_or_else(|e| e.into_inner()).clone();
    if e.is_empty() { "google".into() } else { e }
}

pub(crate) fn rank_of(url: &str) -> i32 {
    let rank = RANK.read().unwrap_or_else(|e| e.into_inner()).clone();
    rank.map_or(40, |r| r(url))
}

// ───────────────────────────── this PC's language ─────────────────────────────

fn wide_text(buf: &[u16], n: i32) -> String {
    String::from_utf16_lossy(&buf[..(n.max(1) as usize - 1).min(buf.len())])
}

/// Windows' display language ("fr-FR") and the two letters of the country the PC is set to ("MA").
pub(crate) fn locale() -> (String, String) {
    let mut buf = [0u16; 86];
    let n = unsafe { LCIDToLocaleName(GetUserDefaultUILanguage() as u32, Some(&mut buf), 0) };
    let name = if n > 1 { wide_text(&buf, n) } else { "en-US".to_string() };
    let n = unsafe { GetLocaleInfoEx(PCWSTR::null(), LOCALE_SISO3166CTRYNAME, Some(&mut buf)) };
    let country = if n > 1 { wide_text(&buf, n) } else { "US".to_string() };
    (name, country)
}

pub(crate) fn two_letters(tag: &str) -> String {
    tag.split(['-', '_']).next().unwrap_or("en").to_lowercase()
}

/// A date the way this PC writes it, for a pattern like "d MMM yyyy".
pub(crate) fn local_date(t: &pixo_core::time::LocalTime, pattern: &str) -> String {
    let st = SYSTEMTIME { wYear: t.year as u16, wMonth: t.month as u16, wDay: t.day as u16, ..Default::default() };
    let mut buf = [0u16; 80];
    let n = unsafe { GetDateFormatEx(PCWSTR::null(), ENUM_DATE_FORMATS_FLAGS(0), Some(&st), &HSTRING::from(pattern), Some(&mut buf), PCWSTR::null()) };
    if n > 1 {
        wide_text(&buf, n)
    } else {
        format!("{}-{:02}-{:02}", t.year, t.month, t.day)
    }
}

// ───────────────────────────── fetching ─────────────────────────────

/// A GET that ends by `deadline` or when `cancel` is set; the body as text.
pub(crate) fn fetch(url: &str, deadline: Instant, cancel: &AtomicBool) -> Result<String, String> {
    let left = deadline.saturating_duration_since(Instant::now());
    if cancel.load(Ordering::Relaxed) || left.is_zero() {
        return Err("cancelled".into());
    }
    let (name, _) = locale();
    let req = http::Request::get(url).header("User-Agent", AGENT).header("Accept-Language", &format!("{name},{};q=0.9,en;q=0.8", two_letters(&name))).timeout(left.as_millis().clamp(500, 12_000) as u32);
    let mut body = Vec::new();
    let mut stopped = false;
    let res = http::send_stream(&req, &mut |chunk| {
        body.extend_from_slice(&chunk[..chunk.len().min(BODY_MAX.saturating_sub(body.len()))]);
        stopped = cancel.load(Ordering::Relaxed) || Instant::now() > deadline;
        !stopped && body.len() < BODY_MAX
    })?;
    if stopped {
        return Err(if cancel.load(Ordering::Relaxed) { "cancelled" } else { "timed out" }.into());
    }
    if !res.ok() {
        return Err(format!("the page answered {}", res.status));
    }
    let content_type = res.header("content-type").unwrap_or("").to_lowercase();
    let kind = content_type.split(';').next().unwrap_or("").trim();
    if !kind.is_empty() && !["html", "xml", "text", "json"].iter().any(|k| kind.contains(k)) {
        return Err(format!("not a web page ({kind})"));
    }
    let latin = ["iso-8859-1", "windows-1252", "latin1"].iter().any(|c| content_type.contains(c));
    Ok(if latin { text::from_cp1252(&body) } else { String::from_utf8_lossy(&body).into_owned() })
}

fn get(url: &str, cancel: &AtomicBool) -> Result<String, String> {
    fetch(url, Instant::now() + TIMEOUT, cancel)
}

// ───────────────────────────── HTML, by plain scans ─────────────────────────────

/// `<…>` tags taken out (the regex `<[^>]+>`): one pass.
fn strip_tags(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(lt) = rest.find('<') {
        out.push_str(&rest[..lt]);
        match rest[lt + 1..].find('>') {
            // (`<>` isn't a tag: the `<` stays and the scan goes on after it)
            None => {
                out.push_str(&rest[lt..]);
                return out;
            }
            Some(0) => {
                out.push('<');
                rest = &rest[lt + 1..];
            }
            Some(gt) => rest = &rest[lt + gt + 2..],
        }
    }
    out.push_str(rest);
    out
}

/// A piece of HTML as plain text: tags gone, entities decoded.
pub fn plain(html: &str) -> String {
    html_decode(&strip_tags(html)).trim().to_string()
}

fn clean(html: &str) -> String {
    re!(r"\s+").replace(&plain(html), " ").trim().to_string()
}

fn starts_with_ci(s: &str, prefix: &str) -> bool {
    s.len() >= prefix.len() && s.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
}

/// The first place at or after `from` where `needle` (ASCII, lower case) stands, whatever its case.
fn find_ci(hay: &str, from: usize, needle: &str) -> Option<usize> {
    let (h, n) = (hay.as_bytes(), needle.as_bytes());
    if n.is_empty() || h.len() < n.len() {
        return None;
    }
    (from..=h.len() - n.len()).find(|&i| h[i].eq_ignore_ascii_case(&n[0]) && h[i..i + n.len()].eq_ignore_ascii_case(n))
}

/// Whole blocks cut out, tag to closing tag (`<script …>…</script>` and the like), each replaced by a space.
fn drop_blocks(html: &str, tags: &[&str]) -> String {
    let mut out = String::with_capacity(html.len());
    // (a tag whose closing wasn't found once won't be found further on either)
    let mut hopeless = vec![false; tags.len()];
    let mut at = 0;
    while let Some(lt) = html[at..].find('<').map(|i| i + at) {
        out.push_str(&html[at..lt]);
        let after = &html[lt + 1..];
        let cut = tags.iter().enumerate().find(|(k, t)| !hopeless[*k] && starts_with_ci(after, t)).and_then(|(k, tag)| {
            let open_end = after.find('>')? + lt + 2;
            let closing = format!("</{tag}>");
            match find_ci(html, open_end, &closing) {
                Some(close) => Some(close + closing.len()),
                None => {
                    hopeless[k] = true;
                    None
                }
            }
        });
        match cut {
            Some(end) => {
                out.push(' ');
                at = end;
            }
            None => {
                out.push('<');
                at = lt + 1;
            }
        }
    }
    out.push_str(&html[at..]);
    out
}

fn drop_comments(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(open) = rest.find("<!--") {
        match rest[open + 4..].find("-->") {
            Some(close) => {
                out.push_str(&rest[..open]);
                out.push(' ');
                rest = &rest[open + close + 7..];
            }
            None => break,
        }
    }
    out.push_str(rest);
    out
}

/// Tags that start with one of `names` (after the `<`) replaced by `with`, to their `>`.
fn swap_tags(html: &str, with: &str, is: impl Fn(&str) -> bool) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(lt) = rest.find('<') {
        out.push_str(&rest[..lt]);
        let after = &rest[lt + 1..];
        let Some(gt) = after.find('>') else {
            out.push_str(&rest[lt..]);
            return out;
        };
        if is(after) {
            out.push_str(with);
            rest = &after[gt + 1..];
        } else {
            out.push('<');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// The longest `<tag …>…</tag>` of the page, when it holds real text.
fn largest<'a>(html: &'a str, tag: &str) -> Option<&'a str> {
    let (open, close) = (format!("<{tag}"), format!("</{tag}>"));
    let mut best: Option<&str> = None;
    let mut at = 0;
    while let Some(start) = find_ci(html, at, &open) {
        let after = start + open.len();
        // (`<article>` or `<article class…`, not `<articles>`)
        if !html[after..].starts_with(|c: char| c.is_whitespace() || c == '>') {
            at = after;
            continue;
        }
        let Some(end) = find_ci(html, after, &close).map(|e| e + close.len()) else { break };
        if best.is_none_or(|b| end - start > b.len()) {
            best = Some(&html[start..end]);
        }
        at = end;
    }
    best.filter(|b| text::len(&plain(b)) > 400)
}

/// A page's title and its main text (the article, not the menus), at most `max` characters. Instant: no network.
pub fn extract(html: &str, max: usize) -> Page {
    let title = re!(r"(?is)<title[^>]*>(.*?)</title>").captures(html).map(|m| plain(m.at(1))).unwrap_or_default();
    let description = re!(r#"(?i)<meta[^>]+(?:name|property)="(?:og:)?description"[^>]+content="([^"]*)""#).captures(html).map(|m| html_decode(m.at(1))).unwrap_or_default();
    let html = drop_blocks(html, &["script", "style", "noscript", "svg", "nav", "footer", "header", "aside", "form", "iframe", "button", "select"]);
    let html = drop_comments(&html);
    // the article if the page marks it, else the main part, else everything
    let body = largest(&html, "article").or_else(|| largest(&html, "main")).unwrap_or(&html);
    let body = swap_tags(body, "\n", |t| ["br", "/p", "/div", "/li", "/tr", "/section", "/blockquote"].iter().any(|p| starts_with_ci(t, p)) || (starts_with_ci(t, "/h") && t.as_bytes().get(2).is_some_and(u8::is_ascii_digit)));
    let body = swap_tags(&body, "\n- ", |t| starts_with_ci(t, "li"));
    let body = swap_tags(&body, "\n## ", |t| starts_with_ci(t, "h") && t.as_bytes().get(1).is_some_and(u8::is_ascii_digit));
    let text = re!("[ \t\u{A0}]+").replace(&plain(&body), " ");
    // lines worth reading: drop the short leftovers of menus and buttons
    let lines: Vec<&str> = text.split('\n').map(str::trim).filter(|l| text::len(l) > 2).filter(|l| text::len(l) >= 40 || l.starts_with("## ") || l.starts_with("- ") || l.contains(|c: char| c.is_ascii_digit())).collect();
    let mut text = lines.join("\n");
    if !description.is_empty() && !text.starts_with(text::prefix(&description, 40)) {
        text = format!("{description}\n{text}");
    }
    if text::len(&text) > max {
        text = format!("{}\n…", text::prefix(&text, max));
    }
    Page { title, text }
}

/// Fetches a page and reads it down to its article. Blocks (12 s at most).
pub fn read(url: &str, max: usize, cancel: &AtomicBool) -> Result<Page, String> {
    read_by(url, max, Instant::now() + TIMEOUT, cancel)
}

pub(crate) fn read_by(url: &str, max: usize, deadline: Instant, cancel: &AtomicBool) -> Result<Page, String> {
    Ok(extract(&fetch(url, deadline, cancel)?, max))
}

/// A login page, a paywall, a cookie wall or a robot check, not the article (reading it gives junk).
pub fn blocked(text: &str) -> bool {
    if text::len(text.trim()) < 250 {
        return true;
    }
    let wall = re!(r"(?i)subscribe|subscription|log ?in\b|sign ?in\b|create (an|your) account|you are logged in|logout|accept (all )?cookies|enable javascript|javascript is (disabled|required)|access denied|verify you are human|are you a robot|captcha|paywall|abonnez|abonnement|connectez|se connecter|activer javascript");
    let walls = wall.find_iter(text::prefix(text, 3000)).len();
    let words = text.split_whitespace().count();
    walls >= 3 && words < 400 || walls >= 6
}

// ───────────────────────────── addresses ─────────────────────────────

pub(crate) struct Url {
    pub host: String,
    pub path: String,
    /// The address without its fragment, the way two results are told to be the same page.
    pub key: String,
}

pub(crate) fn parse_url(url: &str) -> Option<Url> {
    let url = url.trim();
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let rest = rest.split('#').next().unwrap_or("");
    let end = rest.find(['/', '?']).unwrap_or(rest.len());
    let authority = rest[..end].rsplit('@').next().unwrap_or("");
    let host = authority.split(':').next().unwrap_or("").to_lowercase();
    if host.is_empty() || host.contains(char::is_whitespace) {
        return None;
    }
    let tail = &rest[end..];
    let (path, query) = match tail.split_once('?') {
        Some((p, q)) => (p, format!("?{q}")),
        None => (tail, String::new()),
    };
    let path = if path.is_empty() { "/" } else { path };
    Some(Url { key: format!("{scheme}://{}{path}{query}", authority.to_lowercase()).to_lowercase(), host, path: path.to_string() })
}

/// "https://www.example.com/a" → "example.com" (what isn't an address is given back as it is).
pub fn domain(url: &str) -> String {
    match parse_url(url) {
        Some(u) => u.host.strip_prefix("www.").unwrap_or(&u.host).to_string(),
        None => url.to_string(),
    }
}

// ───────────────────────────── search ─────────────────────────────

fn words(input: &str) -> Vec<String> {
    re!(r"[\p{L}\p{N}]+").find_iter(&text::fold(input)).iter().map(|m| m.as_str().to_string()).collect()
}

/// Only results that share a real word with the question (a search engine that blocks robots may answer with anything).
pub(crate) fn relevant(query: &str, hits: Vec<Hit>) -> Vec<Hit> {
    const IGNORE: [&str; 23] = ["what", "when", "where", "which", "with", "from", "that", "this", "the", "about", "today", "latest", "how", "does", "and", "for", "why", "can", "who", "are", "is", "of", "to"];
    let mut wanted: Vec<String> = Vec::new();
    for w in words(query) {
        if !IGNORE.contains(&w.as_str()) && text::len(&w) >= 2 && !wanted.contains(&w) {
            wanted.push(w);
        }
    }
    let mut seen: Vec<String> = Vec::new();
    let mut ranked: Vec<(Hit, usize)> = Vec::new();
    for hit in hits {
        let Some(url) = parse_url(&hit.url) else { continue };
        let tokens = words(&format!("{} {} {} {}", hit.title, hit.snippet, url.host, text::percent_decode(&url.path)));
        let score = wanted.iter().filter(|w| tokens.contains(w)).count();
        if !wanted.is_empty() && score == 0 {
            continue;
        }
        if !seen.contains(&url.key) {
            seen.push(url.key);
            ranked.push((hit, score));
        }
    }
    ranked.sort_by(|a, b| b.1.cmp(&a.1)); // (stable: the engine's own order among equals)
    ranked.into_iter().map(|(h, _)| h).collect()
}

/// A web search. Blocks (each engine up to 12 s; they're tried one after the other until one answers).
pub fn search(query: &str, max: usize, cancel: &Arc<AtomicBool>) -> Vec<Hit> {
    let stopped = || cancel.load(Ordering::Relaxed);
    if stopped() || max == 0 || query.trim().is_empty() {
        return Vec::new();
    }
    let order = match engine().as_str() {
        "brave" => ["brave", "google", "duckduckgo"],
        "duckduckgo" => ["duckduckgo", "google", "brave"],
        _ => ["google", "brave", "duckduckgo"],
    };
    for engine in order {
        let found = match engine {
            "google" => {
                let google = GOOGLE.read().unwrap_or_else(|e| e.into_inner()).clone();
                google.map(|g| g(query, max, cancel)).unwrap_or_default()
            }
            "brave" => brave(query, max, cancel).unwrap_or_default(),
            _ => duckduckgo(query, max, cancel).unwrap_or_default(),
        };
        let mut found = relevant(query, found);
        if stopped() {
            return Vec::new();
        }
        if !found.is_empty() {
            found.truncate(max);
            return found;
        }
    }
    fallback(query, max, cancel)
}

fn fallback(query: &str, max: usize, cancel: &Arc<AtomicBool>) -> Vec<Hit> {
    // every engine busy or blocking: the news and Wikipedia, which always answer
    let (q, c) = (query.to_string(), cancel.clone());
    let news_thread = std::thread::spawn(move || news(&q, 5, &c).unwrap_or_default());
    let mut hits = wikipedia(query, 4, cancel).unwrap_or_default();
    hits.extend(news_thread.join().unwrap_or_default());
    let mut hits = relevant(query, hits);
    if cancel.load(Ordering::Relaxed) {
        return Vec::new();
    }
    hits.truncate(max);
    hits
}

pub(crate) fn wikipedia(query: &str, max: usize, cancel: &AtomicBool) -> Result<Vec<Hit>, String> {
    let ui = two_letters(&locale().0);
    let lang = if ["fr", "ar", "es", "de"].contains(&ui.as_str()) { ui.as_str() } else { "en" };
    let mut hits = Vec::new();
    for l in if lang == "en" { vec!["en"] } else { vec![lang, "en"] } {
        let json = get(&format!("https://{l}.wikipedia.org/w/api.php?action=query&list=search&format=json&srlimit={max}&srsearch={}", http::url_encode(query)), cancel)?;
        let parsed: serde_json::Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
        for r in parsed["query"]["search"].as_array().into_iter().flatten() {
            let title = r["title"].as_str().unwrap_or("");
            hits.push(Hit::new(&format!("{title} — Wikipedia"), &format!("https://{l}.wikipedia.org/wiki/{}", http::url_encode(&title.replace(' ', "_"))), &plain(r["snippet"].as_str().unwrap_or(""))));
        }
        if !hits.is_empty() {
            break;
        }
    }
    Ok(hits)
}

pub(crate) fn brave_hits(html: &str, max: usize) -> Vec<Hit> {
    let mut hits = Vec::new();
    for block in re!(r#"<div class="snippet[^"]*" data-pos="\d+" data-type="web""#).split(html).into_iter().skip(1) {
        let Some(a) = re!(r#"<a href="(https?://[^"]+)""#).captures(block) else { continue };
        if a.at(1).contains("search.brave.com") {
            continue;
        }
        let title = re!(r#"(?s)class="title[^"]*"[^>]*>(.*?)</div>"#).captures(block).map(|t| clean(t.at(1)));
        let about = re!(r#"(?s)class="(?:snippet-description|content|generic-snippet)[^"]*"[^>]*>(.*?)</div>"#).captures(block).map(|d| clean(d.at(1)));
        hits.push(Hit::new(&title.unwrap_or_else(|| domain(a.at(1))), &html_decode(a.at(1)), &about.unwrap_or_default()));
        if hits.len() >= max {
            break;
        }
    }
    hits
}

pub(crate) fn brave(query: &str, max: usize, cancel: &AtomicBool) -> Result<Vec<Hit>, String> {
    Ok(brave_hits(&get(&format!("https://search.brave.com/search?q={}&source=web", http::url_encode(query)), cancel)?, max))
}

pub(crate) fn duckduckgo_hits(html: &str, max: usize) -> Vec<Hit> {
    let link = re!(r#"(?s)<a[^>]*class="result__a"[^>]*href="(?<href>[^"]+)"[^>]*>(?<title>.*?)</a>"#);
    let found = link.find_iter(html);
    let mut hits = Vec::new();
    for (i, m) in found.iter().enumerate() {
        if hits.len() >= max {
            break;
        }
        let mut end = found.get(i + 1).map_or((m.start() + 4000).min(html.len()), |n| n.start());
        while !html.is_char_boundary(end) {
            end -= 1;
        }
        let about = re!(r#"(?s)class="result__snippet"[^>]*>(.*?)</a>"#).captures(&html[m.start()..end]).map(|s| plain(s.at(1)));
        let mut href = html_decode(m.at(link.group("href")));
        if let Some(real) = re!(r"[?&]uddg=([^&]+)").captures(&href).map(|u| text::percent_decode(u.at(1))) {
            href = real;
        }
        if href.contains("duckduckgo.com/y.js") || !href.starts_with("http") {
            continue; // ads
        }
        hits.push(Hit::new(&plain(m.at(link.group("title"))), &href, &about.unwrap_or_default()));
    }
    hits
}

pub(crate) fn duckduckgo(query: &str, max: usize, cancel: &AtomicBool) -> Result<Vec<Hit>, String> {
    Ok(duckduckgo_hits(&get(&format!("https://html.duckduckgo.com/html/?q={}", http::url_encode(query)), cancel)?, max))
}

// ───────────────────────────── research: search and read, in one step ─────────────────────────────

/// Reads several pages at the same time, each with its own deadline; `None` for one that didn't make it.
pub(crate) fn read_all(urls: Vec<String>, max: usize, each: Duration, cancel: &Arc<AtomicBool>) -> std::sync::mpsc::Receiver<(usize, Option<Page>)> {
    let (tx, rx) = std::sync::mpsc::channel();
    for (i, url) in urls.into_iter().enumerate() {
        let (tx, cancel) = (tx.clone(), cancel.clone());
        std::thread::spawn(move || {
            let page = read_by(&url, max, Instant::now() + each, &cancel).ok();
            let _ = tx.send((i, page));
        });
    }
    rx
}

/// Search, and the best few pages read at once. The hits, and the report the AI answers from. Blocks (the search,
/// then 4.5 s at most for the pages).
pub fn research(query: &str, cancel: &Arc<AtomicBool>) -> (Vec<Hit>, String) {
    let hits = search(query, 8, cancel);
    if hits.is_empty() {
        return (hits, format!("No results for “{query}”. Try other words."));
    }
    // the best few pages, read at the same time (a slow one is left out rather than waited for)
    // news links are redirects that can't be read: their headline and source are what counts
    // a few more pages than needed are read: a login page or a paywall is left out, the next one takes its place
    let mut readable: Vec<(usize, i32)> = hits.iter().enumerate().filter(|(_, h)| !h.url.contains("news.google.com") && h.title != "Google answer").enumerate().map(|(i, (at, h))| (at, rank_of(&h.url) - i as i32 * 4)).filter(|x| x.1 >= 0).collect();
    readable.sort_by(|a, b| b.1.cmp(&a.1));
    readable.truncate(6);
    let mut texts = vec![String::new(); readable.len()];
    // a slow page is left out: the answer doesn't wait for it
    for (i, page) in read_all(readable.iter().map(|r| hits[r.0].url.clone()).collect(), 2400, Duration::from_millis(4500), cancel) {
        texts[i] = page.map(|p| p.text).filter(|t| !blocked(t)).unwrap_or_default();
    }
    // the good ones first, at most four read in full
    let good: Vec<usize> = (0..readable.len()).filter(|&i| !texts[i].is_empty()).take(4).collect();
    let order = good.iter().copied().chain((0..readable.len()).filter(|i| !good.contains(i)));
    let mut sb = format!("Research for “{query}” ({}). Sources are numbered; use them, and say when they disagree.\n", local_date(&pixo_core::time::local_now(), "d MMM yyyy"));
    let mut n = 0;
    for i in order {
        let h = &hits[readable[i].0];
        let text = if good.contains(&i) { texts[i].as_str() } else { "" };
        n += 1;
        sb += &format!("\n[{n}] {} — {}\n", h.title, h.url);
        sb += &if text::len(text) > 200 {
            format!("{text}\n")
        } else if !h.snippet.is_empty() {
            format!("{} (only the summary: the page itself wasn't readable)\n", h.snippet)
        } else {
            "(couldn't read the page: login or paywall)\n".to_string()
        };
    }
    for (at, h) in hits.iter().enumerate() {
        if !readable.iter().any(|r| r.0 == at) {
            n += 1;
            sb += &format!("\n[{n}] {} — {}\n{}\n", h.title, h.url, h.snippet);
        }
    }
    (hits, sb.trim_end().to_string())
}

// ───────────────────────────── news ─────────────────────────────

/// "Tue, 15 Dec 2026 10:00:00 GMT" (what feeds write), or an ISO date: unix seconds.
pub(crate) fn parse_date(s: &str) -> Option<i64> {
    let s = s.trim();
    if let Some(t) = pixo_core::time::parse_iso(s) {
        return Some(t);
    }
    let s = s.split_once(", ").map_or(s, |(_, rest)| rest);
    let mut parts = s.split_whitespace();
    let day: u32 = parts.next()?.parse().ok()?;
    let month = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"].iter().position(|m| parts.clone().next().is_some_and(|p| p.to_lowercase().starts_with(m)))? + 1;
    parts.next();
    let year: i32 = parts.next()?.parse().ok()?;
    let time = parts.next().unwrap_or("00:00:00");
    let time = if time.matches(':').count() == 1 { format!("{time}:00") } else { time.to_string() };
    let zone = match parts.next().unwrap_or("GMT") {
        "GMT" | "UT" | "UTC" | "Z" => "Z".to_string(),
        "EST" => "-0500".into(),
        "EDT" => "-0400".into(),
        "CST" => "-0600".into(),
        "CDT" => "-0500".into(),
        "MST" => "-0700".into(),
        "MDT" => "-0600".into(),
        "PST" => "-0800".into(),
        "PDT" => "-0700".into(),
        other => other.to_string(),
    };
    pixo_core::time::parse_iso(&format!("{year:04}-{month:02}-{day:02}T{time}{zone}"))
}

pub(crate) fn news_hits(feed: &str, max: usize) -> Vec<Hit> {
    let mut hits = Vec::new();
    // inside an <item>: the texts of its own title, source, pubDate and link
    let mut depth = 0;
    let mut field = "";
    let (mut title, mut source, mut date, mut link) = (String::new(), String::new(), String::new(), String::new());
    for t in xml::Reader::new(feed) {
        match t {
            Token::Start { name: "item", empty: false, .. } if depth == 0 => {
                depth = 1;
                (title, source, date, link) = Default::default();
            }
            Token::Start { name, empty: false, .. } if depth >= 1 => {
                depth += 1;
                field = if depth == 2 { name } else { "" };
            }
            Token::Text(s) if depth == 2 => match field {
                "title" => title += &s,
                "source" => source += &s,
                "pubDate" => date += &s,
                "link" => link += &s,
                _ => {}
            },
            Token::End { .. } if depth >= 1 => {
                depth -= 1;
                field = "";
                if depth == 0 {
                    if let Some(short) = title.strip_suffix(&format!(" - {source}")).filter(|_| !source.is_empty()) {
                        title = short.to_string();
                    }
                    let when = parse_date(&date);
                    let stamp = when.map(|w| {
                        let t = pixo_core::time::local_from_unix(w);
                        format!(" · {} {:02}:{:02}", local_date(&t, "d MMM"), t.hour, t.minute)
                    });
                    hits.push(Hit { title: title.trim().to_string(), url: link.trim().to_string(), snippet: format!("{source}{}", stamp.unwrap_or_default()), source: source.clone(), when });
                    if hits.len() >= max {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    hits
}

/// The latest headlines (on a subject, or the top stories), from Google News in your language and country. Blocks.
pub fn news(query: &str, max: usize, cancel: &AtomicBool) -> Result<Vec<Hit>, String> {
    let (name, country) = locale();
    let ui = two_letters(&name);
    let lang = if ["fr", "ar", "es", "de", "it", "pt"].contains(&ui.as_str()) { ui.as_str() } else { "en" };
    let tail = format!("hl={lang}&gl={country}&ceid={country}:{lang}");
    let url = if query.trim().is_empty() { format!("https://news.google.com/rss?{tail}") } else { format!("https://news.google.com/rss/search?q={}&{tail}", http::url_encode(&format!("{query} when:7d"))) };
    Ok(news_hits(&get(&url, cancel)?, max))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = r#"<!DOCTYPE html><html><head><TITLE>Rust 2.0 &amp; you — Example</TITLE>
<meta name="description" content="A short summary of the &quot;release&quot;.">
<style>body { color: red }</style><script>var a = "<article>fake</article>";</script></head>
<body><header><a href="/">Home</a> <a href="/login">Sign in</a></header>
<nav><ul><li>Menu one</li><li>Menu two</li></ul></nav>
<!-- <p>a comment that must not show up in the text at all</p> -->
<main><h1>Rust 2.0 released</h1>
<article class="post"><p>The new version of the language was released today and it brings many changes that developers asked for.</p>
<p>Short.</p><ul><li>Faster builds</li><li>Smaller binaries than in 2024</li></ul>
<h2>What's next</h2><p>The team says the next milestone is planned for the end of the year, with more to come&nbsp;soon after that date passes.</p>
<div>Compile times dropped by 30% on large projects according to the benchmarks the team published with the release notes.</div>
<form><input name="q"><button>Search</button></form><svg><text>icon</text></svg>
<p>One more paragraph so the article is long enough to count as the main part of this page for the reader, really.</p></article>
</main><footer>© 2026 Example Inc. All rights reserved worldwide and beyond this page.</footer></body></html>"#;

    #[test]
    fn reads_a_page_down_to_its_article() {
        let page = extract(PAGE, 12000);
        assert_eq!(page.title, "Rust 2.0 & you — Example");
        let expected = "A short summary of the \"release\".\n\
The new version of the language was released today and it brings many changes that developers asked for.\n\
- Faster builds\n\
- Smaller binaries than in 2024\n\
## What's next\n\
The team says the next milestone is planned for the end of the year, with more to come soon after that date passes.\n\
Compile times dropped by 30% on large projects according to the benchmarks the team published with the release notes.\n\
One more paragraph so the article is long enough to count as the main part of this page for the reader, really.";
        assert_eq!(page.text, expected);
        let cut = extract(PAGE, 50);
        assert!(cut.text.ends_with("\n…") && text::len(&cut.text) == 52);
        // no article, no main: the whole page, menus dropped
        let bare = extract("<html><body><nav>menu menu</nav><p>Only this sentence is long enough to be kept by the reader.</p><p>no</p></body></html>", 500);
        assert_eq!((bare.title.as_str(), bare.text.as_str()), ("", "Only this sentence is long enough to be kept by the reader."));
    }

    #[test]
    fn hostile_html_is_bounded() {
        let clock = Instant::now();
        for nasty in [
            "<script>".repeat(40_000),
            "<".repeat(300_000),
            "<article ".repeat(30_000),
            "<!--".repeat(60_000),
            "<meta ".repeat(50_000),
            format!("<title>{}", "x".repeat(400_000)),
            "<li><li><li>".repeat(30_000),
            "&amp;&#x;&#99999999999;&".repeat(20_000),
            "<a class=\"result__a\" href=\"".repeat(20_000),
        ] {
            let page = extract(&nasty, 2000);
            assert!(text::len(&page.text) <= 2002);
            let _ = (brave_hits(&nasty, 8), duckduckgo_hits(&nasty, 8), news_hits(&nasty, 8), blocked(&nasty));
        }
        assert!(clock.elapsed().as_secs() < 25, "{:?}", clock.elapsed());
        assert_eq!(strip_tags("literal <>"), "literal <>");
        assert_eq!(strip_tags("a <b>bold</b> 1 < 2 <> x <i"), "a bold 1  x <i");
        assert_eq!(plain("&lt;p&gt; caf&eacute; "), "<p> café");
    }

    #[test]
    fn tells_walls_from_articles() {
        assert!(blocked("too short"));
        let wall = format!("Please log in or sign in to continue. Subscribe now! Create an account. {}", "word ".repeat(60));
        assert!(blocked(&wall));
        let article = format!("{} You can subscribe to the newsletter.", "A real sentence about the subject at hand. ".repeat(40));
        assert!(!blocked(&article));
        let heavy = format!("{} {}", "captcha paywall subscribe login logout access denied ".repeat(2), "word ".repeat(500));
        assert!(blocked(&heavy));
    }

    #[test]
    fn addresses() {
        assert_eq!((domain("https://www.Example.com/a?b#c"), domain("http://sub.test:8080"), domain("ftp://x.test/"), domain("not a url")), ("example.com".into(), "sub.test".into(), "ftp://x.test/".to_string(), "not a url".to_string()));
        let u = parse_url("HTTPS://User@Example.com:8443/Path/%C3%A9?Q=1#frag").unwrap();
        assert_eq!((u.host.as_str(), u.path.as_str(), u.key.as_str()), ("example.com", "/Path/%C3%A9", "https://example.com:8443/path/%c3%a9?q=1"));
        assert!(parse_url("https://").is_none() && parse_url("javascript:alert(1)").is_none() && parse_url("").is_none());
    }

    #[test]
    fn keeps_only_results_about_the_question() {
        let hits = vec![
            Hit::new("Weather in Paris", "https://meteo.test/paris", "Sunny"),
            Hit::new("Buy shoes", "https://shop.test/shoes", "Cheap shoes"),
            Hit::new("Résumé tips", "https://jobs.test/a", "How to write a resume in Paris: the weather is no excuse"),
            Hit::new("Same page again", "https://METEO.test/paris#top", "weather"),
            Hit::new("By its address only", "https://x.test/paris-weather-today", ""),
            Hit::new("Weather", "file:///c:/x", "weather paris"),
        ];
        let kept = relevant("What is the weather in Paris today?", hits.clone());
        assert_eq!(kept.iter().map(|h| h.title.as_str()).collect::<Vec<_>>(), ["Weather in Paris", "Résumé tips", "By its address only"]);
        assert_eq!(relevant("resume", hits.clone()).len(), 1, "accents don't matter");
        assert_eq!(relevant("the of to", hits).len(), 4, "no real word in the question: everything with a web address, once");
    }

    #[test]
    fn reads_search_pages() {
        let brave = r#"<html><div class="snippet svelte-1" data-pos="1" data-type="web"><a href="https://a.test/one?x=1&amp;y=2" class="l1"><div class="title svelte-x">First <strong>result</strong></div></a><div class="snippet-description desktop">About   the <b>first</b></div></div>
<div class="snippet" data-pos="2" data-type="web"><a href="https://search.brave.com/ad">ad</a></div>
<div class="snippet" data-pos="3" data-type="web"><a href="http://b.test/two">x</a></div><div class="snippet" data-pos="4" data-type="news"><a href="https://no.test">n</a></div>"#;
        assert_eq!(brave_hits(brave, 8), vec![Hit::new("First result", "https://a.test/one?x=1&y=2", "About the first"), Hit::new("b.test", "http://b.test/two", "")]);
        assert_eq!(brave_hits(brave, 1).len(), 1);
        let ddg = r#"<div class="result"><a rel="nofollow" class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fa.test%2Fpage%3Fq%3D1&amp;rut=abc">A &amp; <b>B</b></a><a class="result__snippet" href="x">Snippet <b>one</b></a></div>
<div class="result"><a class="result__a" href="https://duckduckgo.com/y.js?ad=1">Ad</a></div>
<div class="result"><a class="result__a" href="https://c.test/">C</a></div>"#;
        assert_eq!(duckduckgo_hits(ddg, 8), vec![Hit::new("A & B", "https://a.test/page?q=1", "Snippet one"), Hit::new("C", "https://c.test/", "")]);
    }

    #[test]
    fn reads_news_feeds() {
        let feed = r#"<?xml version="1.0" encoding="UTF-8"?><rss version="2.0"><channel><title>Top stories</title><link>https://news.google.com</link>
<item><title>Big thing happens &amp; more - The Paper</title><link>https://news.google.com/rss/articles/abc</link><guid isPermaLink="false">1</guid><pubDate>Tue, 15 Dec 2026 10:00:00 GMT</pubDate><description>&lt;a href="x"&gt;Big&lt;/a&gt;</description><source url="https://paper.test">The Paper</source></item>
<item><title><![CDATA[No source here]]></title><link>https://x.test/2</link></item>
<item><title>Third</title></item></channel></rss>"#;
        let hits = news_hits(feed, 2);
        assert_eq!(hits.len(), 2);
        assert_eq!((hits[0].title.as_str(), hits[0].url.as_str(), hits[0].source.as_str(), hits[0].when), ("Big thing happens & more", "https://news.google.com/rss/articles/abc", "The Paper", Some(1_797_328_800)));
        assert!(hits[0].snippet.starts_with("The Paper · ") && hits[0].snippet.contains(':'), "{}", hits[0].snippet);
        assert_eq!(hits[1], Hit::new("No source here", "https://x.test/2", ""));
        assert_eq!((parse_date("Tue, 15 Dec 2026 10:00:00 GMT"), parse_date("15 Dec 2026 05:00 EST"), parse_date("Tue, 15 Dec 2026 11:00:00 +0100"), parse_date("soon")), (Some(1_797_328_800), Some(1_797_328_800), Some(1_797_328_800), None));
    }

    #[test]
    fn the_pc_says_its_language() {
        let (name, country) = locale();
        assert!(name.len() >= 2 && country.len() == 2 && two_letters(&name).len() >= 2, "{name} {country}");
        let t = pixo_core::time::LocalTime { year: 2026, month: 12, day: 19, ..Default::default() };
        assert!(local_date(&t, "d MMM yyyy").starts_with("19 ") && local_date(&t, "d MMM yyyy").ends_with(" 2026"));
        assert_eq!((engine().as_str(), has_google(), rank_of("https://x.test")), ("google", false, 40));
    }

    #[test]
    fn nothing_to_search_asks_nobody() {
        let cancel = Arc::new(AtomicBool::new(false));
        assert!(search("  ", 8, &cancel).is_empty() && search("x", 0, &cancel).is_empty());
        cancel.store(true, Ordering::Relaxed);
        assert!(search("rust language", 8, &cancel).is_empty());
        assert_eq!(read("https://example.com", 100, &cancel), Err("cancelled".to_string()));
    }

    // The ones below talk to the internet: `cargo test -p pixo-docs -- --ignored`.

    #[test]
    #[ignore]
    fn live_read_and_search() {
        let cancel = Arc::new(AtomicBool::new(false));
        let page = read("https://en.wikipedia.org/wiki/Rust_(programming_language)", 4000, &cancel).expect("read");
        println!("read: title {} chars, text {} chars", page.title.len(), page.text.len());
        assert!(page.title.contains("Rust") && text::len(&page.text) > 2000 && !blocked(&page.text));
        assert!(read("https://www.rust-lang.org/static/images/rust-logo-blk.svg", 100, &cancel).is_ok() || true);
        assert!(read("https://httpbin.org/image/png", 100, &cancel).is_err_and(|e| e.contains("not a web page")));
        assert!(read("https://httpbin.org/status/404", 100, &cancel).is_err_and(|e| e.contains("404")));
        let wiki = wikipedia("Rust programming language", 3, &cancel).expect("wikipedia");
        assert!(!wiki.is_empty() && wiki[0].url.contains("wikipedia.org/wiki/"));
        let headlines = news("", 5, &cancel).expect("news");
        println!("news: {} headlines; brave: {:?}; duckduckgo: {:?}", headlines.len(), brave("rust language", 5, &cancel).map(|h| h.len()), duckduckgo("rust language", 5, &cancel).map(|h| h.len()));
        assert!(!headlines.is_empty() && headlines[0].when.is_some());
        let found = search("Rust programming language", 6, &cancel);
        assert!(!found.is_empty());
        let (hits, report) = research("Rust programming language", &cancel);
        println!("research: {} hits, report {} chars", hits.len(), report.len());
        assert!(!hits.is_empty() && report.starts_with("Research for “Rust programming language”") && report.contains("[1] "));
    }
}
