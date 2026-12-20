//! Google, for the AI: Google only gives results to a real browser, so the search runs in Windows' own Edge engine
//! (WebView2, already on every Windows 11 PC), in an invisible tab, like you'd search yourself; the results and
//! Google's own answer box (when it shows one) are read from the page.
//!
//! The tab itself is the app's (`Page`): it needs a window and a message loop, which this crate has none of. What's
//! here is everything else: the address to open, the script that reads the page, the checks that the page is the
//! one asked for, and where each result really goes.

use crate::shell::reg_string;
use crate::win_search::unescape;
use pixo_core::http::url_encode;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

/// One result: its title ("Google answer" for Google's own answer box), where it goes, and the text under it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Hit {
    pub title: String,
    pub url: String,
    pub snippet: String,
}

/// The invisible browser tab, kept by the app (which also closes it after two idle minutes, mutes it, and keeps
/// pictures, fonts and videos from loading: they aren't needed to read results).
pub trait Page {
    /// Opens an address; true once that very page has loaded (false: failed, or `timeout_ms` passed).
    fn go(&mut self, url: &str, timeout_ms: u32) -> bool;
    /// The address the tab is on now.
    fn source(&mut self) -> String;
    /// Runs a script that returns text, and gives that text.
    fn run(&mut self, script: &str) -> Option<String>;
    /// Waits (letting the tab work meanwhile).
    fn pause(&mut self, ms: u32);
    /// Where an address sends its visitor on to (its "Location"), without going there; `None` when it can't say.
    fn redirect_of(&mut self, _url: &str) -> Option<String> {
        None
    }
}

/// Is Edge's engine here at all? (Without it, the other search engines answer.) Instant: three registry reads.
pub fn available() -> bool {
    const CLIENT: &str = r"Microsoft\EdgeUpdate\Clients\{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}";
    [(HKEY_LOCAL_MACHINE, "SOFTWARE\\WOW6432Node\\"), (HKEY_LOCAL_MACHINE, "SOFTWARE\\"), (HKEY_CURRENT_USER, "Software\\")].into_iter().any(|(root, start)| reg_string(root, &format!("{start}{CLIENT}"), "pv").is_some_and(|v| !v.is_empty() && v != "0.0.0.0"))
}

/// The address of a search. Instant.
pub fn search_url(query: &str, max: usize) -> String {
    format!("https://www.google.com/search?hl=en&num={}&q={}", (max + 2).clamp(5, 15), url_encode(query))
}

/// "https://www.google.com/search?q=x" → ("https", "www.google.com", "/search", "q=x").
fn parts(url: &str) -> Option<(&str, &str, &str, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    let rest = rest.split('#').next()?;
    let (before_query, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (host, path) = match before_query.find('/') {
        Some(at) => (&before_query[..at], &before_query[at..]),
        None => (before_query, "/"),
    };
    let host = host.rsplit('@').next()?.split(':').next()?;
    (!host.is_empty() && scheme.chars().all(|c| c.is_ascii_alphanumeric())).then_some((scheme, host, path, query))
}

fn is_google(url: &str) -> bool {
    parts(url).is_some_and(|p| p.1.to_lowercase().contains("google."))
}

/// Is the tab on the results for this very question? A consent page, a timeout or the page of an earlier search
/// is not a result. Instant.
pub fn for_query(source: &str, query: &str) -> bool {
    let Some((scheme, host, path, q)) = parts(source) else { return false };
    if !scheme.eq_ignore_ascii_case("https") || !host.eq_ignore_ascii_case("www.google.com") || path != "/search" {
        return false;
    }
    let values: Vec<&str> = q.split('&').filter(|s| s.starts_with("q=")).collect();
    values.len() == 1 && unescape(&values[0][2..].replace('+', " ")) == query
}

/// Read from the page: Google's AI Overview or answer box (when there is one), then each result's title, its link
/// (Google's own redirect, resolved afterwards), the address shown under it, and its snippet.
pub const EXTRACT: &str = r#"(() => {
  const out = [], seen = new Set();
  const text = document.body ? document.body.innerText : '';
  const at = text.indexOf('AI Overview');
  if (at >= 0) {
    let s = text.slice(at + 11, at + 1400);
    for (const stop of ['Show more', 'AI responses may', 'Dive deeper', 'People also ask']) { const k = s.indexOf(stop); if (k > 0) s = s.slice(0, k); }
    s = s.split('\n').filter(l => !/^\s*(Thinking|Searching|Generating)/.test(l)).join('\n').trim();
    if (s.length > 40) out.push({ t: 'Google answer', u: location.href, s: s.slice(0, 900), c: '' });
  }
  if (!out.length) {
    const box = document.querySelector('.hgKElc, .Z0LcW, .IZ6rdc, [data-attrid="wa:/description"], .kno-rdesc span, .LGOjhe');
    if (box && box.innerText.trim().length > 1) out.push({ t: 'Google answer', u: location.href, s: box.innerText.trim().slice(0, 600), c: '' });
  }
  document.querySelectorAll('a h3').forEach(h => {
    const a = h.closest('a');
    if (!a || !a.href || seen.has(a.href)) return;
    seen.add(a.href);
    const card = a.closest('.MjjYud, .g, [data-hveid]') || a.parentElement;
    const sn = card ? card.querySelector('.VwiC3b, [data-sncf], .ITZIwc, .lEBKkf') : null;
    const cite = card ? card.querySelector('cite') : null;
    out.push({ t: h.innerText.trim(), u: a.href, s: sn ? sn.innerText.trim().slice(0, 400) : '', c: cite ? cite.innerText : '' });
  });
  return JSON.stringify(out.slice(0, 14));
})()"#;

/// Google's links go through google.com/goto (or /url): where they really go.
fn real_address(page: &mut dyn Page, href: &str, cite: &str) -> String {
    let Some((_, _, _, query)) = parts(href).filter(|_| is_google(href)) else { return href.to_string() };
    if let Some(direct) = query.split('&').find_map(|s| s.strip_prefix("q=")).map(|v| unescape(&v.replace('+', " "))).filter(|v| v.starts_with("http")) {
        return direct;
    }
    // one quick request says where the link goes
    if let Some(loc) = page.redirect_of(href).filter(|l| parts(l).is_some() && !is_google(l)) {
        return loc;
    }
    // the address shown under the result ("https://site.com › path › page")
    if cite.starts_with("http") {
        return cite.replace(" › ", "/").replace('›', "/").replace(' ', "");
    }
    href.to_string()
}

/// Searches Google in the app's tab: `max` results at most, Google's own answer first when it gave one. Empty when
/// the tab didn't get to the results (leave consent decisions to the user and try the next engine). Blocks 1 to 13
/// seconds, on the thread the tab lives on (it waits through `Page::pause`); `cancel` set from anywhere ends it
/// within a moment.
pub fn search(page: &mut dyn Page, query: &str, max: usize, cancel: &AtomicBool) -> Vec<Hit> {
    let cancelled = || cancel.load(Ordering::Relaxed);
    if cancelled() || !page.go(&search_url(query, max), 9000) || !for_query(&page.source(), query) {
        return Vec::new();
    }
    // the results are drawn by the page: wait for them a moment
    let mut json = String::from("[]");
    for _ in 0..12 {
        if cancelled() {
            break;
        }
        json = page.run(EXTRACT).unwrap_or_else(|| "[]".into());
        if json.len() > 2 {
            break;
        }
        page.pause(250);
    }
    // the AI Overview writes itself for a moment: read once more if it's there but still short
    if !json.contains("\"Google answer\"") && json.len() > 2 && !cancelled() {
        page.pause(900);
        let again = page.run(EXTRACT).unwrap_or_else(|| "[]".into());
        if again.len() >= json.len() {
            json = again;
        }
    }
    if cancelled() || !for_query(&page.source(), query) {
        return Vec::new();
    }
    let rows: Vec<serde_json::Value> = serde_json::from_str(&json).unwrap_or_default();
    let mut hits = Vec::new();
    for row in rows.iter().take(max + 1) {
        let field = |name: &str| row.get(name).and_then(|v| v.as_str()).unwrap_or("");
        let answer = field("t") == "Google answer";
        let address = if answer { field("u").to_string() } else { real_address(page, field("u"), field("c")) };
        if !answer && is_google(&address) {
            continue; // Google's own pages (images, videos tabs)
        }
        hits.push(Hit { title: field("t").to_string(), url: address, snippet: field("s").to_string() });
    }
    hits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_right_page() {
        let url = search_url("best café in paris & rome", 8);
        assert_eq!(url, "https://www.google.com/search?hl=en&num=10&q=best%20caf%C3%A9%20in%20paris%20%26%20rome");
        assert!(search_url("x", 1).contains("num=5") && search_url("x", 50).contains("num=15"));
        assert!(for_query(&url, "best café in paris & rome"));
        assert!(for_query("https://www.google.com/search?q=a+b&hl=en#top", "a b"));
        for other in [
            "https://consent.google.com/m?continue=https://www.google.com/search?q=a+b",
            "http://www.google.com/search?q=a+b",
            "https://www.google.com/sorry/index?q=a+b",
            "https://www.google.com/search?q=a+b&q=c",
            "https://www.google.com/search?hl=en",
            "https://www.google.com.evil.example/search?q=a+b",
            "about:blank",
            "",
        ] {
            assert!(!for_query(other, "a b"), "{other}");
        }
        assert!(!for_query(&url, "another question"));
        assert_eq!(parts("https://user@Example.com:8080/a/b?x=1#frag"), Some(("https", "Example.com", "/a/b", "x=1")));
        assert_eq!(parts("https://example.com"), Some(("https", "example.com", "/", "")));
    }

    struct Fake {
        on: String,
        reads: Vec<&'static str>,
        waited: u32,
        loads: bool,
    }

    impl Page for Fake {
        fn go(&mut self, url: &str, _timeout_ms: u32) -> bool {
            if self.on.is_empty() {
                self.on = url.to_string();
            }
            self.loads
        }
        fn source(&mut self) -> String {
            self.on.clone()
        }
        fn run(&mut self, _script: &str) -> Option<String> {
            Some(if self.reads.len() > 1 { self.reads.remove(0) } else { self.reads[0] }.to_string())
        }
        fn pause(&mut self, ms: u32) {
            self.waited += ms;
        }
        fn redirect_of(&mut self, url: &str) -> Option<String> {
            url.contains("goto?id=1").then(|| "https://moved.example/page".to_string())
        }
    }

    const ROWS: &str = r#"[
        {"t":"Google answer","u":"https://www.google.com/search?q=x","s":"42","c":""},
        {"t":"Direct","u":"https://site.example/a","s":"one","c":""},
        {"t":"Through q","u":"https://www.google.com/url?sa=t&q=https%3A%2F%2Fother.example%2Fb%3Fx%3D1","s":"two","c":""},
        {"t":"Through a redirect","u":"https://www.google.com/goto?id=1","s":"","c":"https://cite.example › x"},
        {"t":"By what's shown under it","u":"https://www.google.com/goto?id=2","s":"","c":"https://cite.example › docs › page"},
        {"t":"Images","u":"https://www.google.com/search?tbm=isch&q=x","s":"","c":""},
        {"t":"One too many","u":"https://late.example/","s":"","c":""}]"#;

    #[test]
    fn reads_the_results() {
        let cancel = AtomicBool::new(false);
        let mut page = Fake { on: String::new(), reads: vec!["[]", "[]", ROWS], waited: 0, loads: true };
        let hits = search(&mut page, "x", 5, &cancel);
        assert_eq!(page.waited, 500); // two empty reads, and no second look: the answer was there
        let urls: Vec<&str> = hits.iter().map(|h| h.url.as_str()).collect();
        assert_eq!(urls, ["https://www.google.com/search?q=x", "https://site.example/a", "https://other.example/b?x=1", "https://moved.example/page", "https://cite.example/docs/page"]);
        assert_eq!((hits[0].title.as_str(), hits[0].snippet.as_str(), hits[1].snippet.as_str()), ("Google answer", "42", "one"));

        // no answer box: read once more a moment later, and keep the longer reading
        let mut page = Fake { on: String::new(), reads: vec![r#"[{"t":"A","u":"https://a.example/","s":"","c":""}]"#, r#"[{"t":"A","u":"https://a.example/","s":"longer","c":""}]"#], waited: 0, loads: true };
        assert_eq!(search(&mut page, "x", 5, &cancel), [Hit { title: "A".into(), url: "https://a.example/".into(), snippet: "longer".into() }]);
        assert_eq!(page.waited, 900);

        // a consent page, a failed load, a broken reading, a cancelled search: nothing
        let mut page = Fake { on: "https://consent.google.com/m".into(), reads: vec![ROWS], waited: 0, loads: true };
        assert!(search(&mut page, "x", 5, &cancel).is_empty());
        let mut page = Fake { on: String::new(), reads: vec![ROWS], waited: 0, loads: false };
        assert!(search(&mut page, "x", 5, &cancel).is_empty());
        let mut page = Fake { on: String::new(), reads: vec!["not json"], waited: 0, loads: true };
        assert!(search(&mut page, "x", 5, &cancel).is_empty());
        cancel.store(true, Ordering::Relaxed);
        let mut page = Fake { on: String::new(), reads: vec![ROWS], waited: 0, loads: true };
        assert!(search(&mut page, "x", 5, &cancel).is_empty() && page.on.is_empty());
    }

    #[test]
    #[ignore]
    fn probe_edge_engine() {
        println!("google: Edge's engine (WebView2) here: {}", available());
    }
}
