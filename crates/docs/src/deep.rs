//! Deep search, still fast (Pixo 2's WebDeep.cs): several searches at the same time (the question as asked, its key
//! words with the year or "official", and Wikipedia), the results merged and ranked by trust (a page found by two
//! searches counts more), up to eight pages read at once (a slow one is dropped at 4.5 s), and from each page only the
//! passages that answer the question, not its first paragraphs. Five to seven seconds in all, and the AI gets 5-7
//! solid sources instead of 4 page openings.

use crate::re::re;
use crate::text;
use crate::web::{self, blocked, domain, Hit};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

const FILLER: &[&str] = &[
    "what", "whats", "what's", "who", "whos", "when", "where", "which", "why", "how", "is", "are", "was", "were", "the", "a", "an", "of", "to", "in", "on", "for", "and", "or", "do", "does", "did", "can", "could", "you", "u",
    "me", "my", "i", "tell", "please", "pls", "give", "show", "find", "search", "about", "that", "this", "it", "its", "it's", "be", "been", "there", "with", "from", "by", "at", "as", "much", "many", "used", "use", "know",
    "explain", "le", "la", "les", "de", "des", "du", "un", "une", "est", "quel", "quelle", "quels", "quelles", "qui", "quand", "comment", "pourquoi", "combien", "et", "en",
];

/// The words that carry the question ("price tesla model"), for searching and for finding the passages. Instant.
pub fn key_words(question: &str) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for m in re!(r"[\p{L}\p{N}][\p{L}\p{N}'\-\.]*").find_iter(&question.to_lowercase()) {
        let w = m.as_str().trim_matches(['.', '\'', '-']);
        if text::len(w) > 1 && !FILLER.contains(&w) && !keys.iter().any(|k| k == w) {
            keys.push(w.to_string());
        }
    }
    keys
}

const GOOGLE_ANSWER: &str = "Google answer";

/// Runs a search on a thread of its own; its hits arrive on the channel (none if it failed).
fn start(search: impl FnOnce() -> Vec<Hit> + Send + 'static) -> mpsc::Receiver<Vec<Hit>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(search());
    });
    rx
}

/// The deep research for a question: sources found, and the report the AI answers from. Blocks (the searches, then
/// 4.5 s at most for the pages; five to seven seconds in all).
pub fn deep(question: &str, cancel: &Arc<AtomicBool>, pages: usize) -> (Vec<Hit>, String) {
    let keys = key_words(question);
    let core = if keys.is_empty() { question.to_string() } else { keys.join(" ") };
    let now = pixo_core::time::local_now();
    let timely = re!(r"(?i)\b(latest|current|currently|now|today|this year|newest|recent|price|cost|costs|release|released|record|ranking|best|top|actuel|dernier|prix|sortie)\b").is_match(question) && !re!(r"\b(19|20)\d\d\b").is_match(question);
    let second = if timely { format!("{core} {}", now.year) } else { format!("{core} official") };

    // the searches, at the same time: Google (one at a time, it's a browser) for the question, the others for the rest
    let (q, c) = (question.to_string(), cancel.clone());
    let first = start(move || web::search(&q, 8, &c));
    let c = cancel.clone();
    let other = start(move || match web::brave(&second, 8, &c) {
        Ok(b) if !b.is_empty() => b,
        _ => web::duckduckgo(&second, 8, &c).unwrap_or_default(),
    });
    let (q, c) = (core.clone(), cancel.clone());
    let wiki = start(move || web::wikipedia(&q, 2, &c).unwrap_or_default());
    // the main search is needed; the extra ones join only if they're in by then (or shortly after): never waited long for
    let first = first.recv().unwrap_or_default();
    let mut other_hits = None;
    if first.iter().filter(|h| h.title != GOOGLE_ANSWER).count() < 3 {
        other_hits = Some(other.recv().unwrap_or_default()); // the main search came back thin: the second one is needed
    }
    let until = Instant::now() + Duration::from_millis(700);
    let other_hits = other_hits.unwrap_or_else(|| other.recv_timeout(until.saturating_duration_since(Instant::now())).unwrap_or_default());
    let wiki_hits = wiki.recv_timeout(until.saturating_duration_since(Instant::now())).unwrap_or_default();

    // merged: a page found by two searches is surer; trusted sites first; one page per site
    let mut seen: Vec<(String, Hit, i32)> = Vec::new();
    let mut add = |list: Vec<Hit>, bonus: i32| {
        for (i, h) in list.into_iter().enumerate() {
            if h.url.is_empty() || h.url.contains("news.google.com") {
                continue;
            }
            let key = h.url.split(['#', '?']).next().unwrap_or("").trim_end_matches('/').to_lowercase();
            let score = web::rank_of(&h.url) + bonus - i as i32 * 3;
            match seen.iter_mut().find(|s| s.0 == key) {
                Some(was) => was.2 = was.2.max(score) + 15,
                None => seen.push((key, h, score)),
            }
        }
    };
    let answer = first.iter().find(|h| h.title == GOOGLE_ANSWER).cloned();
    add(first.into_iter().filter(|h| h.title != GOOGLE_ANSWER).collect(), 4);
    add(other_hits, 0);
    add(wiki_hits, 6);
    seen.retain(|s| s.2 >= 0);
    seen.sort_by(|a, b| b.2.cmp(&a.2));
    let mut ranked: Vec<Hit> = Vec::new();
    for (_, h, _) in seen {
        if !ranked.iter().any(|r| domain(&r.url) == domain(&h.url)) {
            ranked.push(h);
        }
    }
    if ranked.is_empty() && answer.is_none() {
        return (Vec::new(), format!("No results for “{question}”."));
    }

    // read at the same time; the passages that answer the question kept from each
    let count = ranked.len().min(pages);
    let reading = web::read_all(ranked.iter().take(count).map(|h| h.url.clone()).collect(), 16000, Duration::from_millis(4500), cancel);
    // enough good pages after 2.5 s: the slow ones aren't waited for (each still stops at 4.5 s)
    let clock = Instant::now();
    let mut texts: Vec<Option<String>> = vec![None; count];
    let mut done = 0;
    let enough = |texts: &[Option<String>]| clock.elapsed() >= Duration::from_millis(2500) && texts.iter().flatten().filter(|t| text::len(t) > 150).count() >= 5;
    while done < count && !enough(&texts) {
        let wait = Duration::from_millis(2500u64.saturating_sub(clock.elapsed().as_millis() as u64).max(50));
        match reading.recv_timeout(wait) {
            Ok((i, page)) => {
                done += 1;
                texts[i] = Some(page.map(|p| p.text).filter(|t| !blocked(t)).map(|t| passages(&t, &keys, 1700)).unwrap_or_default());
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    // in the order they were ranked, not the order they arrived
    let good: Vec<(usize, &String)> = texts.iter().enumerate().filter_map(|(i, t)| t.as_ref().filter(|t| text::len(t) > 150).map(|t| (i, t))).take(7).collect();
    let is_good = |i: usize| good.iter().any(|g| g.0 == i);

    let mut sb = format!("DEEP RESEARCH for “{question}” ({} {} {}): {} pages read, the passages that answer it.\n", now.day, MONTHS[(now.month as usize).clamp(1, 12) - 1], now.year, good.len());
    sb += "Rules: a figure is solid when an official source gives it or two sources agree; one ordinary source: say \"according to …\". Sources disagree: give both. Newest first when things changed. Name only these sources.\n";
    if let Some(a) = &answer {
        sb += &format!("\n[Google's own answer box] {}\n", a.snippet);
    }
    let mut n = 0;
    for &(i, text) in &good {
        n += 1;
        sb += &format!("\n[{n}] {}: {}\n{text}\n", domain(&ranked[i].url), ranked[i].title);
    }
    for (_, h) in ranked.iter().enumerate().filter(|(i, _)| !is_good(*i)).take(4) {
        if !h.snippet.is_empty() {
            n += 1;
            sb += &format!("\n[{n}] {}: {} (summary only)\n{}\n", domain(&h.url), h.title, h.snippet);
        }
    }
    let mut hits: Vec<Hit> = good.iter().map(|g| ranked[g.0].clone()).chain(ranked.iter().enumerate().filter(|(i, _)| !is_good(*i)).map(|(_, h)| h.clone())).collect();
    // the search engines gave little (busy, blocking): the news on it, which always answers
    if good.len() < 3 && !cancel.load(Ordering::Relaxed) {
        let news = web::news(&core, 8, cancel).unwrap_or_default();
        if !news.is_empty() {
            sb += "\nRecent news on it (headlines only):\n";
            for h in &news {
                n += 1;
                sb += &format!("[{n}] {} ({})\n", h.title, h.snippet);
            }
            hits.extend(news);
        }
    }
    if let Some(a) = answer {
        hits.insert(0, a);
    }
    (hits, sb.trim_end().to_string())
}

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

fn join(parts: &[&str], max: usize) -> String {
    let s = parts.join("\n");
    if text::len(&s) > max {
        format!("{}…", text::prefix(&s, max))
    } else {
        s
    }
}

/// The parts of a page that answer the question: its paragraphs scored by the question's words they hold (numbers,
/// years and rare words count more), the best ones kept in page order, up to `max` characters. Instant.
pub fn passages(text: &str, keys: &[String], max: usize) -> String {
    let squeeze = |p: &str| re!(r"\s+").replace(p, " ").trim().to_string();
    let first: Vec<String> = re!(r"\n\s*\n|\n(?=[A-Z0-9•\-–])").split(text).into_iter().map(squeeze).filter(|p| text::len(p) >= 40).collect();
    if first.is_empty() {
        return text::prefix(text, max).to_string();
    }
    // long blocks are cut into sentences' worth so one huge paragraph doesn't take all the room
    let mut paras: Vec<String> = Vec::new();
    for p in first {
        if text::len(&p) <= 700 {
            paras.push(p);
            continue;
        }
        let mut acc = vec![String::new()];
        for s in re!(r"(?<=[.!?])\s+(?=[A-Z0-9])").split(&p) {
            let last = acc.len() - 1;
            if text::len(&acc[last]) + text::len(s) > 600 {
                acc.push(s.to_string());
            } else {
                acc[last] = format!("{} {s}", acc[last]).trim().to_string();
            }
        }
        paras.extend(acc);
    }
    paras.retain(|p| text::len(p) >= 40);
    let refs = |count| paras.iter().take(count).map(String::as_str).collect::<Vec<_>>();
    if keys.is_empty() {
        return join(&refs(4), max);
    }
    let has_digit = |s: &str| s.contains(|c: char| c.is_ascii_digit());
    let mut scored: Vec<(usize, f64)> = paras
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let low = p.to_lowercase();
            let mut s = 0.0;
            for k in keys {
                if low.contains(k.as_str()) {
                    s += if has_digit(k) { 3.0 } else if text::len(k) >= 6 { 2.0 } else { 1.0 };
                }
            }
            if has_digit(p) {
                s += 0.5; // facts tend to have numbers
            }
            if i < 3 {
                s += 0.3; // a page's opening usually says what it's about
            }
            if re!(r"cookie|subscribe|sign up|newsletter|all rights reserved|privacy policy").is_match(&low) {
                s -= 3.0;
            }
            (i, s)
        })
        .filter(|x| x.1 > 0.6)
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut keep: Vec<usize> = Vec::new();
    let mut used = 0;
    for (i, _) in scored {
        let len = text::len(&paras[i]);
        if used + len > max && !keep.is_empty() {
            continue;
        }
        keep.push(i);
        used += len + 1;
        if used >= max {
            break;
        }
    }
    if keep.is_empty() {
        return join(&refs(3), max);
    }
    keep.sort_unstable();
    join(&keep.iter().map(|&i| paras[i].as_str()).collect::<Vec<_>>(), max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_words_that_matter() {
        assert_eq!(key_words("What's the price of a Tesla Model-3 in the U.S. today?"), ["price", "tesla", "model-3", "u.s", "today"]);
        assert_eq!(key_words("Quel est le prix de l'iPhone 16 ?"), ["prix", "l'iphone", "16"]);
        assert_eq!(key_words("the the of"), Vec::<String>::new());
        assert_eq!(key_words("rust Rust RUST"), ["rust"]);
    }

    #[test]
    fn keeps_the_passages_that_answer() {
        let page = "Welcome to our site where we talk about many things in general terms.\n\n\
The Model 3 starts at $38,990 in the United States as of this year's price list.\n\n\
Subscribe to our newsletter to get the price of everything in your inbox daily.\n\n\
Our history goes back a long way, to a garage and two founders with an idea.\n\n\
Tesla also sells the Model Y, which costs more than the sedan in most markets.\n\
Tiny";
        let keys = key_words("price tesla model 3");
        let got = passages(page, &keys, 1700);
        assert_eq!(got, "The Model 3 starts at $38,990 in the United States as of this year's price list.\nTesla also sells the Model Y, which costs more than the sedan in most markets.");
        assert_eq!(text::len(&passages(page, &keys, 60)), 61, "cut at the limit, with its mark");
        assert!(passages(page, &[], 1700).starts_with("Welcome to our site") && passages(page, &[], 1700).lines().count() == 4);
        assert_eq!(passages("short", &keys, 100), "short");
        // nothing scores: the opening
        assert!(passages(&page.replace(|c: char| c.is_ascii_digit(), ""), &["zebra".to_string()], 1700).starts_with("Welcome to our site"));
        // one huge paragraph is cut into sentences' worth
        let huge = "Tesla makes cars and this sentence says so plainly. ".repeat(40);
        let got = passages(&huge, &keys, 500);
        assert!(text::len(&got) <= 601 && got.starts_with("Tesla makes cars"), "{}", text::len(&got));
    }

    #[test]
    #[ignore]
    fn live_deep() {
        let cancel = Arc::new(AtomicBool::new(false));
        let clock = Instant::now();
        let (hits, report) = deep("What is the latest stable version of the Rust programming language?", &cancel, 8);
        println!("deep: {} hits, report {} chars, {:?}", hits.len(), report.len(), clock.elapsed());
        assert!(!hits.is_empty() && report.starts_with("DEEP RESEARCH for “") && clock.elapsed().as_secs() < 40);
    }
}
