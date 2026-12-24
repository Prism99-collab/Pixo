//! The notes (Search page → Notes), kept on this PC only, in `notes.json` (Pixo 2's format, read as it is).
//! Saved whole through `pixo_core::store` (a save cut short never loses what was there), off the caller's thread,
//! half a second after the last edit. A file that's there but can't be read is never saved over.
//! Note text is never logged.

use crate::lock;
use pixo_core::{loc, log_err, store, time, Wake};
use serde::{Deserialize, Deserializer, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

// ───────────────────────────── shared by the stores of this group ─────────────────────────────

/// A list saved by Pixo. `(items, unreadable)`: `unreadable` means the file is there but couldn't be understood
/// (and has no good backup): it's kept as it is and must not be saved over this session. Blocks (a short read).
pub(crate) fn load_list<T: serde::de::DeserializeOwned>(name: &str) -> (Vec<T>, bool) {
    load_list_at(&pixo_core::paths::data(name))
}

fn load_list_at<T: serde::de::DeserializeOwned>(path: &std::path::Path) -> (Vec<T>, bool) {
    match store::load_path::<Vec<T>>(path) {
        Some(items) => (items, false),
        None => {
            let blank = |b: Vec<u8>| b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&b).iter().all(u8::is_ascii_whitespace);
            (Vec::new(), path.exists() && !std::fs::read(path).is_ok_and(blank))
        }
    }
}

/// A date as C# wrote it (`2026-11-22T17:47:00.1234567+01:00`) ↔ unix seconds; written back as `…Z`.
pub(crate) mod iso {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(unix: &i64, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&pixo_core::time::iso_utc(*unix))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
        let text = String::deserialize(d)?;
        pixo_core::time::parse_iso(&text).ok_or_else(|| serde::de::Error::custom("not a date"))
    }
}

/// `null` where a text or a flag is expected: its default (C# wrote `null` for an unset string).
pub(crate) fn null_default<'de, D: Deserializer<'de>, T: Default + Deserialize<'de>>(d: D) -> Result<T, D::Error> {
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

// ───────────────────────────── a note ─────────────────────────────

/// One note: a title, its text, pinned or not, and when it was written and last changed (unix seconds).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Note {
    #[serde(deserialize_with = "null_default")]
    pub id: String,
    #[serde(deserialize_with = "null_default")]
    pub title: String,
    #[serde(deserialize_with = "null_default")]
    pub body: String,
    pub pinned: bool,
    /// Keep the first tag in the original C# field.
    #[serde(deserialize_with = "null_default")]
    pub tag: String,
    #[serde(skip_serializing_if = "Vec::is_empty", deserialize_with = "null_default")]
    pub extra_tags: Vec<String>,
    #[serde(skip_serializing_if = "normal_priority", deserialize_with = "null_default")]
    pub priority: u8,
    /// The AI already named it once (it doesn't again, even if the title is cleared).
    pub auto_titled: bool,
    #[serde(with = "iso")]
    pub created: i64,
    #[serde(with = "iso")]
    pub updated: i64,
}

impl Default for Note {
    /// A fresh, empty note written now, with an id of its own.
    fn default() -> Self {
        Note::new(time::now_unix())
    }
}

fn normal_priority(p: &u8) -> bool { *p == 0 }

impl Note {
    pub fn tags(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.tag.as_str()).chain(self.extra_tags.iter().map(String::as_str))
            .filter(|tag| !tag.is_empty())
    }

    pub fn matches_words(&self, words: &[&str]) -> bool {
        if words.is_empty() { return true; }
        let title = self.title.to_lowercase();
        let tags: Vec<_> = self.tags().map(str::to_lowercase).collect();
        let mut body = None;
        words.iter().all(|word| {
            if let Some(tag) = word.strip_prefix('#') {
                return tags.iter().any(|s| s.starts_with(tag));
            }
            title.contains(*word) || tags.iter().any(|s| s.contains(*word))
                || body.get_or_insert_with(|| self.body.to_lowercase()).contains(*word)
        })
    }

    /// Instant.
    pub fn new(now: i64) -> Note {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let seed = format!("{nanos}-{}-{}", COUNT.fetch_add(1, Ordering::Relaxed), std::process::id());
        let id = crate::hash::hex(&crate::hash::sha256(seed.as_bytes()))[..10].to_string();
        Note { id, title: String::new(), body: String::new(), pinned: false, tag: String::new(), extra_tags: Vec::new(), priority: 0, auto_titled: false, created: now, updated: now }
    }
}

/// The colour tags, in the order a click on the dot goes through them (then none again).
pub const TAGS: [&str; 3] = ["work", "personal", "ideas"];

/// The tag after `tag` ("" after the last). Instant.
pub fn next_tag(tag: &str) -> &'static str {
    match TAGS.iter().position(|t| *t == tag) {
        Some(i) => TAGS.get(i + 1).copied().unwrap_or(""),
        None => TAGS[0],
    }
}

/// What a note's second line says in the list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Snippet {
    /// Words to show as they are (a line of the note, or "2/5 done").
    Text(String),
    /// Nothing to quote: show how long ago it changed (unix seconds; the screen words the date).
    Updated(i64),
    #[default]
    None,
}

/// The note's name: its title, else its first line, else "New note" (in the notch's language). Instant.
pub fn title_of(n: &Note) -> String {
    if !n.title.trim().is_empty() {
        return n.title.trim().to_string();
    }
    note_line(&n.body, 0).map_or_else(|| loc::t("New note"), str::to_string)
}

fn note_line(body: &str, skip: usize) -> Option<&str> {
    body.lines().map(str::trim).filter(|l| !l.is_empty()).nth(skip)
}

/// Instant.
pub fn snippet_of(n: &Note) -> Snippet {
    let (done, all) = checks(&n.body);
    if all > 0 {
        return Snippet::Text(if done == all { format!("{} · {all}/{all}", loc::tr("All done")) } else { format!("{done}/{all} {}", loc::tr("done")) });
    }
    match note_line(&n.body, usize::from(n.title.trim().is_empty())) {
        Some(line) => Snippet::Text(line.to_string()),
        None => Snippet::Updated(n.updated),
    }
}

/// Words in a text (runs of anything but spaces). Instant.
pub fn word_count(text: &str) -> usize {
    text.split_whitespace().count()
}

// ───────────────────────────── checklists ─────────────────────────────

/// A checklist line (`[ ] milk`, `[x] milk`, `[] milk`): (the spaces before it, ticked, its words). Instant.
pub fn check_line(line: &str) -> Option<(&str, bool, &str)> {
    let line = line.trim_end_matches('\r');
    let rest = line.trim_start();
    let indent = &line[..line.len() - rest.len()];
    let (done, after) = if let Some(a) = rest.strip_prefix("[]") {
        (false, a)
    } else if let Some(a) = rest.strip_prefix("[ ]") {
        (false, a)
    } else if let Some(a) = rest.strip_prefix("[x]").or_else(|| rest.strip_prefix("[X]")) {
        (true, a)
    } else {
        return None;
    };
    // (one space after the box belongs to the box)
    let words = after.strip_prefix(|c: char| c.is_whitespace()).unwrap_or(after);
    Some((indent, done, words))
}

/// (ticked, all) checklist lines of a note. Instant.
pub fn checks(body: &str) -> (usize, usize) {
    body.lines().filter_map(check_line).fold((0, 0), |(done, all), (_, ticked, _)| (done + usize::from(ticked), all + 1))
}

/// Flips the box on line `line_index` (lines split at `\n`). `(the new text, ticked now)`; `None` when that line
/// isn't a checklist line. Instant.
pub fn toggle_check(body: &str, line_index: usize) -> Option<(String, bool)> {
    let mut lines: Vec<String> = body.split('\n').map(str::to_string).collect();
    let (indent, done, words) = check_line(lines.get(line_index)?)?;
    let flipped = format!("{indent}{}{words}", if done { "[ ] " } else { "[x] " });
    lines[line_index] = flipped;
    Some((lines.join("\n"), !done))
}

/// Enter at byte `caret` (a char boundary) of `text`, at the end of a list line ("- ", "• ", "1.", "[ ]"): the next
/// item starts (numbers count up, boxes come empty); on an empty item the list ends and its marker goes.
/// `(the new text, the new caret)`; `None`: not a list line, an ordinary Enter. Instant.
pub fn continue_list(text: &str, caret: usize) -> Option<(String, usize)> {
    if caret > text.len() || !text.is_char_boundary(caret) {
        return None;
    }
    let start = text[..caret].rfind('\n').map_or(0, |i| i + 1);
    let end = text[caret..].find('\n').map_or(text.len(), |i| caret + i);
    if caret != end {
        return None; // only at the end of the line
    }
    let line = &text[start..end];
    let body = line.trim_start();
    let indent = &line[..line.len() - body.len()];
    let first = body.chars().next()?;
    let digits = body.bytes().take_while(u8::is_ascii_digit).count();
    let (marker, next): (&str, String) = if matches!(first, '-' | '*' | '•') {
        (&body[..first.len_utf8()], first.to_string())
    } else if digits > 0 && matches!(body.as_bytes().get(digits), Some(b'.' | b')')) {
        let n = body[..digits].parse::<u64>().ok()?;
        (&body[..digits + 1], format!("{}{}", n.saturating_add(1), &body[digits..digits + 1]))
    } else if let Some(m) = ["[ ]", "[x]", "[X]", "[]"].iter().find(|m| body.starts_with(**m)) {
        (m, "[ ]".to_string())
    } else {
        return None;
    };
    let after = &body[marker.len()..];
    let item = after.trim_start();
    if item.len() == after.len() {
        return None; // (a marker needs a space after it: "-5" or "1.5" is not a list)
    }
    if item.trim().is_empty() {
        return Some((format!("{}{}", &text[..start], &text[end..]), start));
    }
    let add = format!("\n{indent}{next} ");
    Some((format!("{}{add}{}", &text[..caret], &text[caret..]), caret + add.len()))
}

// ───────────────────────────── links, mails, phone numbers ─────────────────────────────

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LinkKind {
    #[default]
    Url,
    Mail,
    Phone,
}

/// A clickable piece of a note: bytes `start..end` of the text, and what a click opens.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LinkSpan {
    pub start: usize,
    pub end: usize,
    pub kind: LinkKind,
    /// `https://…`, `mailto:…` or `tel:…`.
    pub target: String,
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn is_digit(c: char) -> bool {
    c.is_ascii_digit() || matches!(c, '\u{0660}'..='\u{0669}' | '\u{06F0}'..='\u{06F9}')
}

fn starts_with_ci(text: &str, prefix: &str) -> bool {
    text.len() >= prefix.len() && text.is_char_boundary(prefix.len()) && text[..prefix.len()].eq_ignore_ascii_case(prefix)
}

/// The links, e-mail addresses and phone numbers (8 digits or more) in a text, in order. Instant.
pub fn link_spans(text: &str) -> Vec<LinkSpan> {
    let mut out = Vec::new();
    let mut i = 0;
    let mut prev: Option<char> = None;
    let mut no_mail_before = 0; // (a run of name characters without an @ after it: no address starts inside it)
    while i < text.len() {
        let rest = &text[i..];
        let c = rest.chars().next().unwrap_or(' ');
        let found = url_at(rest).map(|n| (n, LinkKind::Url)).or_else(|| if i >= no_mail_before { mail_at(rest, &mut no_mail_before, i).map(|n| (n, LinkKind::Mail)) } else { None }).or_else(|| {
            if prev.is_some_and(|p| is_word(p) || p == '+') {
                None
            } else {
                phone_at(rest).map(|n| (n, LinkKind::Phone))
            }
        });
        match found {
            Some((len, kind)) => {
                let piece = &rest[..len];
                let target = match kind {
                    LinkKind::Url if starts_with_ci(piece, "www.") => format!("https://{piece}"),
                    LinkKind::Url => piece.to_string(),
                    LinkKind::Mail => format!("mailto:{piece}"),
                    LinkKind::Phone => format!("tel:{}", piece.chars().filter(|c| is_digit(*c) || *c == '+').collect::<String>()),
                };
                if kind != LinkKind::Phone || piece.chars().filter(|c| is_digit(*c)).count() >= 8 {
                    out.push(LinkSpan { start: i, end: i + len, kind, target });
                }
                prev = piece.chars().next_back();
                i += len;
            }
            None => {
                prev = Some(c);
                i += c.len_utf8();
            }
        }
    }
    out
}

/// Instant.
pub fn has_links(text: &str) -> bool {
    !link_spans(text).is_empty()
}

fn url_at(rest: &str) -> Option<usize> {
    let prefix = ["https://", "http://", "www."].iter().find(|p| starts_with_ci(rest, p))?.len();
    let run: usize = rest[prefix..].chars().take_while(|c| !c.is_whitespace() && !matches!(c, '<' | '>' | '"')).map(char::len_utf8).sum();
    // (punctuation that ends the sentence isn't part of the address)
    let body = rest[prefix..prefix + run].trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']']);
    (body.chars().count() >= 2).then_some(prefix + body.len())
}

fn mail_at(rest: &str, no_mail_before: &mut usize, at: usize) -> Option<usize> {
    let name = |c: char| is_word(c) || matches!(c, '.' | '+' | '-');
    let local: usize = rest.chars().take_while(|c| name(*c)).map(char::len_utf8).sum();
    if local == 0 {
        return None;
    }
    if !rest[local..].starts_with('@') {
        *no_mail_before = at + local;
        return None;
    }
    let label = |s: &str| -> usize { s.chars().take_while(|c| is_word(*c) || *c == '-').map(char::len_utf8).sum() };
    let mut end = local + 1;
    let first = label(&rest[end..]);
    if first == 0 {
        return None;
    }
    end += first;
    let mut dots = 0;
    while rest[end..].starts_with('.') {
        let next = label(&rest[end + 1..]);
        if next == 0 {
            break;
        }
        end += 1 + next;
        dots += 1;
    }
    (dots > 0).then_some(end)
}

fn phone_at(rest: &str) -> Option<usize> {
    let plus = usize::from(rest.starts_with('+'));
    let mut chars = rest[plus..].char_indices();
    let (_, first) = chars.next()?;
    if !is_digit(first) {
        return None;
    }
    // the longest run of digits and separators that ends on a digit not followed by a letter
    let mut best = None;
    let mut middle = 0usize;
    let mut run = rest[plus + first.len_utf8()..].char_indices().peekable();
    let base = plus + first.len_utf8();
    while let Some((at, c)) = run.next() {
        if !(is_digit(c) || matches!(c, ' ' | '-' | '(' | ')' | '.')) {
            break;
        }
        if is_digit(c) && middle >= 6 && !run.peek().is_some_and(|(_, n)| is_word(*n)) {
            best = Some(base + at + c.len_utf8());
        }
        middle += 1;
    }
    best
}

// ───────────────────────────── "remind me": a day or a time in the note ─────────────────────────────

/// The pieces of a text that read like a day or a time ("tomorrow 5pm", "Friday at 10", "at 17:30", "9am"), in
/// order. Instant.
pub fn when_candidates(text: &str) -> Vec<&str> {
    let lower = text.to_ascii_lowercase(); // (ASCII only: byte offsets stay the same)
    let mut out = Vec::new();
    let mut i = 0;
    let mut prev_word = false;
    while i < lower.len() {
        let c = lower[i..].chars().next().unwrap_or(' ');
        let len = if prev_word || !is_word(c) { None } else { when_at(&lower[i..]) };
        match len {
            Some(len) => {
                out.push(&text[i..i + len]);
                prev_word = true;
                i += len;
            }
            None => {
                prev_word = is_word(c);
                i += c.len_utf8();
            }
        }
    }
    out
}

/// How many bytes at the start of `s` (lower case) read like a day or a time, ending at a word's end.
fn when_at(s: &str) -> Option<usize> {
    let boundary = |n: usize| !s[n..].chars().next().is_some_and(is_word);
    let spaces = |n: usize| -> usize { s[n..].chars().take_while(|c| c.is_whitespace()).map(char::len_utf8).sum() };
    let digits = |n: usize, max: usize| s.as_bytes()[n..].iter().take(max).take_while(|b| b.is_ascii_digit()).count();
    // a clock time at `n`: (end, had minutes, had am/pm); the longest reading that ends a word
    let clock = |n: usize, seps: &[u8]| -> Option<(usize, bool, bool)> {
        let d = digits(n, 2);
        if d == 0 {
            return None;
        }
        let mut ends = vec![(n + d, false, false)];
        if s.as_bytes().get(n + d).is_some_and(|b| seps.contains(b)) && digits(n + d + 1, 2) == 2 {
            ends.push((n + d + 3, true, false));
        }
        for (end, minutes, _) in ends.clone() {
            let after = end + spaces(end);
            if s[after..].starts_with("am") || s[after..].starts_with("pm") {
                ends.push((after + 2, minutes, true));
            }
        }
        ends.into_iter().filter(|e| boundary(e.0)).max_by_key(|e| e.0)
    };

    // a day, then maybe a part of it, then maybe a time
    let day = ["today", "tonight", "tomorrow"].iter().find(|w| s.starts_with(**w)).map(|w| w.len()).or_else(|| {
        let lead = ["on ", "next ", ""].iter().find(|p| s.starts_with(**p)).map_or(0, |p| p.len());
        let name = ["mon", "tues", "wednes", "thurs", "fri", "satur", "sun"].iter().find(|d| s[lead..].starts_with(**d) && s[lead + d.len()..].starts_with("day"))?;
        Some(lead + name.len() + 3)
    });
    if let Some(mut end) = day {
        let mut best = boundary(end).then_some(end);
        let gap = spaces(end);
        if gap > 0 {
            if let Some(part) = ["morning", "afternoon", "evening", "night"].iter().find(|p| s[end + gap..].starts_with(**p)) {
                end += gap + part.len();
                if boundary(end) {
                    best = Some(end);
                }
            }
        }
        let gap = spaces(end);
        if gap > 0 {
            let mut at = end + gap;
            if s[at..].starts_with("at") && spaces(at + 2) > 0 {
                at += 2 + spaces(at + 2);
            }
            if let Some((e, _, _)) = clock(at, b":.h") {
                best = Some(e);
            }
        }
        if best.is_some() {
            return best;
        }
    }
    if s.starts_with("at") && spaces(2) > 0 {
        if let Some((e, _, _)) = clock(2 + spaces(2), b":.h") {
            return Some(e);
        }
    }
    // a bare time needs its minutes or am/pm ("17:30", "5 pm"; not "5")
    clock(0, b":h").filter(|(_, minutes, ampm)| *minutes || *ampm).map(|e| e.0)
}

/// The first day or time in the note that's still ahead (more than a minute, less than 60 days), as unix seconds.
/// `parse` turns a phrase into a moment (the launcher's "when" reader); a day alone ("tomorrow") comes back from it
/// as that day's midnight and is taken as 9 in the morning. Instant.
pub fn note_when(n: &Note, now: i64, parse: &dyn Fn(&str) -> Option<i64>) -> Option<i64> {
    let text = format!("{}\n{}", n.title, n.body);
    when_candidates(&text).into_iter().filter_map(parse).find_map(|at| {
        let local = time::local_from_unix(at);
        let at = if local.hour == 0 && local.minute == 0 && local.second == 0 { at + 9 * 3600 } else { at };
        (at > now + 60 && at < now + 60 * 86400).then_some(at)
    })
}

/// The reminder a note's chip sets: "Note: <its title>". Instant.
pub fn reminder_text(n: &Note) -> String {
    format!("{}: {}", loc::tr("Note"), title_of(n))
}

/// "note: buy milk" (or "n: …") typed in the search: the words to save as a note. Instant.
pub fn quick_note_text(query: &str) -> Option<&str> {
    let q = query.trim_start();
    let word = q.split(':').next()?.trim_end();
    if !(word.eq_ignore_ascii_case("note") || word.eq_ignore_ascii_case("n")) || !q.contains(':') {
        return None;
    }
    let text = q[q.find(':')? + 1..].trim();
    (!text.is_empty()).then_some(text)
}

// ───────────────────────────── the AI helpers' words ─────────────────────────────

/// What the AI is asked for a note: `kind` is "tidy", "sum", "list" or "title". Instant.
pub fn ai_system_prompt(kind: &str) -> String {
    let ask = match kind {
        "tidy" => "Rewrite this note so it reads clearly: fix spelling, grammar and punctuation, smooth awkward wording, and organise it a little (short paragraphs, lists kept as lists). Keep its language, its meaning and every detail (names, numbers, dates, links); don't add anything. Return only the note's text.",
        "sum" => "Summarize this note in one or two short sentences, in its language, keeping the key facts (names, numbers, dates). Return only the summary.",
        "list" => "Turn this note into a clean list: one item per line, each starting with \"- \", in its language, keeping every detail; short items, no heading, no extra words. Return only the list.",
        _ => "Give this note a short title (2 to 5 words) in its language, the way a person would name it. No quotes, no period at the end. Return only the title.",
    };
    format!("You help with a personal note. {ask}")
}

/// The note as the AI is given it. Instant.
pub fn ai_user_prompt(title: &str, body: &str) -> String {
    if title.trim().is_empty() {
        body.to_string()
    } else {
        format!("Title: {}\n\n{body}", title.trim())
    }
}

/// The AI's answer for a title, tidied (first line, no quotes or marks); `None` when it's empty or over 60 letters.
pub fn clean_ai_title(answer: &str) -> Option<String> {
    let marks = ['"', '“', '”', '.', '#', '*'];
    let title = answer.trim().lines().next()?.trim().trim_matches(marks).trim();
    (!title.is_empty() && title.chars().count() <= 60).then(|| title.to_string())
}

/// True for a note with words (six or more) but no title that the AI hasn't named yet. Instant.
pub fn wants_auto_title(n: &Note) -> bool {
    n.title.trim().is_empty() && !n.auto_titled && word_count(&n.body) >= 6
}

// ───────────────────────────── the store ─────────────────────────────

/// A note found by the search.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NoteHit {
    pub id: String,
    pub title: String,
    pub snippet: Snippet,
    pub score: i32,
}

#[derive(Clone, Debug, Default)]
pub struct NotesSnapshot {
    /// Pinned ones first, then the newest.
    pub notes: Vec<Note>,
    /// notes.json was there but couldn't be read: nothing is saved over it this session (say so on screen).
    pub unreadable: bool,
}

#[derive(Default)]
struct State {
    notes: Vec<Note>,
    unreadable: bool,
    /// The note open in the editor: kept even while it's empty.
    open: Option<String>,
    edits: u64,
    saved_edits: u64,
    saver_running: bool,
}

pub struct Notes {
    state: Mutex<State>,
    /// One write at a time; the day the daily copy was last made.
    io: Mutex<Option<(i32, u32, u32)>>,
    wake: Wake,
    file: PathBuf,
}

impl Notes {
    /// Reads notes.json. BLOCKS for the read (milliseconds; up to half a second when another program holds the file).
    pub fn load(wake: Wake) -> Arc<Notes> {
        Self::load_at(pixo_core::paths::data("notes.json"), wake)
    }

    fn load_at(file: PathBuf, wake: Wake) -> Arc<Notes> {
        let (notes, unreadable) = load_list_at::<Note>(&file);
        Arc::new(Notes { state: Mutex::new(State { notes, unreadable, ..Default::default() }), io: Mutex::new(None), wake, file })
    }

    pub fn unreadable(&self) -> bool { lock(&self.state).unreadable }

    pub fn revision(&self) -> u64 { lock(&self.state).edits }

    /// Instant (a copy of the notes).
    pub fn snapshot(&self) -> NotesSnapshot {
        let s = lock(&self.state);
        let mut notes = s.notes.clone();
        notes.sort_by(|a, b| b.pinned.cmp(&a.pinned).then(b.updated.cmp(&a.updated)));
        NotesSnapshot { notes, unreadable: s.unreadable }
    }

    /// Build small list rows without copying every note body on each keystroke.
    /// Callers must not re-enter the store from the projection.
    pub fn project<R>(&self, mut row: impl FnMut(&Note) -> Option<R>) -> Vec<R> {
        lock(&self.state).notes.iter().filter_map(&mut row).collect()
    }

    /// One note by its id. Instant.
    pub fn get(&self, id: &str) -> Option<Note> {
        lock(&self.state).notes.iter().find(|n| n.id == id).cloned()
    }

    /// Changes one note and saves soon. Instant.
    fn change<R>(self: &Arc<Self>, id: &str, f: impl FnOnce(&mut Note) -> Option<R>) -> Option<R> {
        let result = {
            let mut s = lock(&self.state);
            let done = f(s.notes.iter_mut().find(|n| n.id == id)?)?;
            s.edits += 1;
            done
        };
        self.changed();
        Some(result)
    }

    fn changed(self: &Arc<Self>) {
        self.save_soon();
        (self.wake)();
    }

    /// Which note the editor shows (it's kept even while empty; the others are dropped when left empty). Instant.
    pub fn set_open(self: &Arc<Self>, id: Option<&str>) {
        let mut s = lock(&self.state);
        if s.open.as_deref() == id { return; }
        let old = std::mem::replace(&mut s.open, id.map(str::to_string));
        // A blank draft may already have autosaved. Leaving it must advance
        // the revision even if the user never types another character.
        if let Some(i) = old.and_then(|key| s.notes.iter().position(|n|
            n.id == key && n.title.trim().is_empty() && n.body.trim().is_empty())) {
            s.notes.remove(i);
            s.edits += 1;
            drop(s);
            self.changed();
        }
    }

    /// A new, empty note, open. Returns its id. Instant.
    pub fn new_note(self: &Arc<Self>, now: i64) -> String {
        let note = Note::new(now);
        let id = note.id.clone();
        {
            let mut s = lock(&self.state);
            s.notes.push(note);
            s.open = Some(id.clone());
            s.edits += 1;
        }
        self.changed();
        id
    }

    /// "note: buy milk" from the search: saved without opening anything. Returns its id. Instant.
    pub fn quick_note(self: &Arc<Self>, text: &str, now: i64) -> String {
        let note = Note { body: text.to_string(), ..Note::new(now) };
        let id = note.id.clone();
        {
            let mut s = lock(&self.state);
            s.notes.push(note);
            s.edits += 1;
        }
        self.changed();
        id
    }

    /// Typed into: the note follows at once and is saved half a second after the last edit. Instant.
    pub fn edit(self: &Arc<Self>, id: &str, title: &str, body: &str, now: i64) -> bool {
        self.change(id, |n| {
            // Reuse the allocations during live edits, especially for long bodies.
            if n.title != title { title.clone_into(&mut n.title); }
            if n.body != body { body.clone_into(&mut n.body); }
            n.updated = now;
            Some(())
        })
        .is_some()
    }

    /// Pins or unpins; the new state. Instant.
    pub fn toggle_pin(self: &Arc<Self>, id: &str) -> Option<bool> {
        self.change(id, |n| {
            n.pinned = !n.pinned;
            Some(n.pinned)
        })
    }

    /// Update metadata together, without touching another edit's text or timestamp.
    pub fn organize(self: &Arc<Self>, id: &str, tags: &[String], priority: u8) -> Option<Note> {
        self.change(id, |note| {
            note.tag = tags.first().cloned().unwrap_or_default();
            note.extra_tags = tags.iter().skip(1).cloned().collect();
            note.priority = priority.min(2);
            Some(note.clone())
        })
    }

    /// Moves to the next colour tag; the new tag. Instant.
    pub fn cycle_tag(self: &Arc<Self>, id: &str) -> Option<String> {
        self.change(id, |n| {
            n.tag = next_tag(&n.tag).to_string();
            Some(n.tag.clone())
        })
    }

    /// Ticks or unticks the box on a line of the note; ticked now. Instant.
    pub fn toggle_check(self: &Arc<Self>, id: &str, line_index: usize, now: i64) -> Option<bool> {
        self.change(id, |n| {
            let (body, ticked) = toggle_check(&n.body, line_index)?;
            (n.body, n.updated) = (body, now);
            Some(ticked)
        })
    }

    /// Atomically apply a reviewed edit or undo it, retaining unrelated pin and tag changes.
    pub fn replace_reviewed(self: &Arc<Self>, expected: &Note, replacement: &Note, now: i64) -> Option<Note> {
        if expected.id != replacement.id { return None; }
        self.change(&expected.id, |n| {
            if n.title != expected.title || n.body != expected.body || n.auto_titled != expected.auto_titled {
                return None;
            }
            n.title.clone_from(&replacement.title);
            n.body.clone_from(&replacement.body);
            n.auto_titled = replacement.auto_titled;
            n.updated = now;
            Some(n.clone())
        })
    }

    /// The AI's answer put into the note ("tidy", "list": it becomes the text; "sum": a line on top), unless the
    /// note changed since `before` was read (the user's words win). Returns `before` to keep for an undo. Instant.
    pub fn apply_ai(self: &Arc<Self>, id: &str, kind: &str, before: &str, answer: &str, now: i64) -> Option<String> {
        self.change(id, |n| {
            if n.body != before || answer.trim().is_empty() {
                return None;
            }
            n.body = if kind == "sum" { format!("✦ {}\n\n{before}", answer.trim().replace('\n', " ")) } else { answer.trim().to_string() };
            n.updated = now;
            Some(before.to_string())
        })
    }

    /// Puts a note's text back (undo of an AI change). Instant.
    pub fn set_body(self: &Arc<Self>, id: &str, body: &str, now: i64) -> bool {
        self.change(id, |n| {
            (n.body, n.updated) = (body.to_string(), now);
            Some(())
        })
        .is_some()
    }

    /// A note about to be named by the AI: marked so it's only ever asked once. False: it has a title, or was
    /// named before. Instant.
    pub fn begin_auto_title(self: &Arc<Self>, id: &str) -> bool {
        self.change(id, |n| {
            if !n.title.trim().is_empty() || n.auto_titled {
                return None;
            }
            n.auto_titled = true;
            Some(())
        })
        .is_some()
    }

    /// The AI's title, if the note still has none; the title as kept. Instant.
    pub fn finish_auto_title(self: &Arc<Self>, id: &str, answer: &str) -> Option<String> {
        let title = clean_ai_title(answer)?;
        self.change(id, |n| {
            if !n.title.trim().is_empty() {
                return None;
            }
            n.title = title.clone();
            Some(title.clone())
        })
    }

    /// Deletes a note and hands it back (keep it a few seconds for "Undo": see `restore`). Instant.
    pub fn delete(self: &Arc<Self>, id: &str) -> Option<Note> {
        let note = {
            let mut s = lock(&self.state);
            let at = s.notes.iter().position(|n| n.id == id)?;
            if s.open.as_deref() == Some(id) {
                s.open = None;
            }
            s.edits += 1;
            s.notes.remove(at)
        };
        self.changed();
        Some(note)
    }

    /// A deleted note comes back, open. Instant.
    pub fn restore(self: &Arc<Self>, note: Note) {
        {
            let mut s = lock(&self.state);
            s.open = Some(note.id.clone());
            if !s.notes.iter().any(|n| n.id == note.id) {
                s.notes.push(note);
            }
            s.edits += 1;
        }
        self.changed();
    }

    /// The notes holding every word of `find` in their title or text, best first (a word in the title counts
    /// more, a pinned note a little more). Instant.
    pub fn search(&self, find: &str) -> Vec<NoteHit> {
        let find = find.to_lowercase();
        let words: Vec<&str> = find.split(' ').filter(|w| !w.is_empty()).collect();
        if words.is_empty() {
            return Vec::new();
        }
        let s = lock(&self.state);
        // shortcut: every note is lower-cased on each call, fine for hundreds of notes; cache per note if it shows in a profile
        let mut hits: Vec<NoteHit> = s
            .notes
            .iter()
            .filter_map(|n| {
                n.matches_words(&words).then(|| NoteHit {
                    id: n.id.clone(),
                    title: title_of(n),
                    snippet: snippet_of(n),
                    score: if n.title.to_lowercase().contains(words[0]) { 320 } else { 270 } + if n.pinned { 20 } else { 0 },
                })
            })
            .collect();
        hits.sort_by(|a, b| b.score.cmp(&a.score));
        hits
    }

    /// Saves half a second after the last change, on a short-lived thread (one at a time). Instant.
    fn save_soon(self: &Arc<Self>) {
        if std::mem::replace(&mut lock(&self.state).saver_running, true) {
            return;
        }
        let this = self.clone();
        let spawned = std::thread::Builder::new().name("pixo notes save".into()).spawn(move || loop {
            let seen = lock(&this.state).edits;
            std::thread::sleep(std::time::Duration::from_millis(500));
            let mut s = lock(&this.state);
            if s.edits != seen {
                continue; // (still typing)
            }
            s.saver_running = false;
            drop(s);
            this.flush();
            break;
        });
        if spawned.is_err() {
            lock(&self.state).saver_running = false;
            self.flush();
        }
    }

    /// Anything changed and not yet saved is written now (leaving the note, the page or the notch; Pixo closing).
    /// BLOCKS for the write (milliseconds).
    pub fn flush(&self) {
        self.flush_confirmed();
    }

    /// Only call from a worker when the caller needs an acknowledgement.
    pub fn flush_confirmed(&self) -> bool {
        let mut day = lock(&self.io);
        // a note left completely empty isn't kept (the open one may still be written into)
        let (copy, edits) = {
            let mut s = lock(&self.state);
            if s.edits == s.saved_edits {
                return !s.unreadable;
            }
            if s.unreadable {
                s.saved_edits = s.edits;
                log_err!("notes: not saved (the file couldn't be read; it's kept as it is)");
                return false;
            }
            let open = s.open.clone();
            s.notes.retain(|n| open.as_deref() == Some(n.id.as_str()) || !n.title.trim().is_empty() || !n.body.trim().is_empty());
            (s.notes.clone(), s.edits)
        };
        // once a day, and before a write that would leave no notes at all, the file as it stands is also kept as
        // notes.json.daily (a mistake found tomorrow can still be undone)
        let t = time::local_now();
        let today = (t.year, t.month, t.day);
        let mut daily = self.file.clone().into_os_string();
        daily.push(".daily");
        if std::fs::metadata(&self.file).is_ok_and(|m| m.len() > 2) && (copy.is_empty() || *day != Some(today)) && std::fs::copy(&self.file, daily).is_ok() {
            *day = Some(today);
        }
        match serde_json::to_string_pretty(&copy) {
            Ok(json) if store::write_text_path(&self.file, &json) => {
                lock(&self.state).saved_edits = edits;
                true
            }
            _ => { log_err!("notes: couldn't be saved"); false }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(title: &str, body: &str) -> Note {
        Note { title: title.into(), body: body.into(), ..Note::new(1_795_369_620) }
    }

    #[test]
    fn reads_what_pixo_2_wrote() {
        let json = r#"[
  { "Id": "a1b2c3d4e5", "Title": "Groceries", "Body": "[x] Milk\n[ ] Eggs", "Pinned": true, "Tag": "personal", "AutoTitled": false,
    "Created": "2026-11-22T18:47:00.1234567+01:00", "Updated": "2026-11-22T17:47:00Z" },
  { "Id": "ffff000011", "Title": null, "Body": "héllo ünïcode ☕", "Created": "2026-11-20T10:00:00", "Updated": "2026-11-20T10:00:00" }
]"#;
        let notes: Vec<Note> = serde_json::from_str(json).unwrap();
        assert_eq!((notes[0].id.as_str(), notes[0].pinned, notes[0].tag.as_str(), notes[0].created, notes[0].updated), ("a1b2c3d4e5", true, "personal", 1_795_369_620, 1_795_369_620));
        assert_eq!((notes[1].title.as_str(), notes[1].body.as_str(), notes[1].pinned), ("", "héllo ünïcode ☕", false));
        // written back under the same names, and read again the same
        let out = serde_json::to_string_pretty(&notes).unwrap();
        assert!(out.contains("\"Id\": \"a1b2c3d4e5\"") && out.contains("\"AutoTitled\": false") && out.contains("\"Updated\": \"2026-11-22T17:47:00Z\""));
        assert_eq!(serde_json::from_str::<Vec<Note>>(&out).unwrap(), notes);
        // a list with a hole or a bad date is not a readable file
        assert!(serde_json::from_str::<Vec<Note>>("[null]").is_err());
        assert!(serde_json::from_str::<Vec<Note>>(r#"[{"Updated":"soon"}]"#).is_err());
        // a note with nothing but a text gets an id and dates of its own
        let bare: Vec<Note> = serde_json::from_str(r#"[{"Body":"x"},{"Body":"y"}]"#).unwrap();
        assert!(bare[0].id.len() == 10 && bare[0].id != bare[1].id && bare[0].created > 1_700_000_000);
    }

    #[test]
    fn store_round_trip() {
        let dir = crate::test_dir("notes-store");
        let file = dir.join("notes.json");
        let _ = std::fs::remove_file(&file);
        let woke = Arc::new(AtomicU64::new(0));
        let w = woke.clone();
        let notes = Notes::load_at(file.clone(), Arc::new(move || {
            w.fetch_add(1, Ordering::Relaxed);
        }));
        assert!(notes.snapshot().notes.is_empty() && !notes.snapshot().unreadable);
        let a = notes.new_note(100);
        assert!(notes.edit(&a, "Plan", "first line\nsecond", 200));
        let b = notes.quick_note("buy milk ☕", 300);
        let c = notes.quick_note("old", 50);
        assert_eq!(notes.toggle_pin(&c), Some(true));
        assert_eq!(notes.snapshot().notes.iter().map(|n| n.id.clone()).collect::<Vec<_>>(), [c.clone(), b.clone(), a.clone()], "pinned first, then the newest");
        assert_eq!(notes.cycle_tag(&a).as_deref(), Some("work"));
        assert!(woke.load(Ordering::Relaxed) >= 5);
        let empty = notes.new_note(400); // open and empty: kept
        notes.flush();
        let read = || Notes::load_at(file.clone(), pixo_core::no_wake()).snapshot().notes;
        assert_eq!(read().len(), 4);
        notes.set_open(None);
        notes.flush();
        assert_eq!(read().len(), 3, "autosaved empty draft was removed on close");
        assert!(notes.set_body(&a, "first line\nsecond!", 500));
        assert!(notes.flush_confirmed());
        let saved = read();
        assert!(!saved.iter().any(|n| n.id == empty), "a note left empty isn't kept");
        assert_eq!(saved.iter().find(|n| n.id == a).map(|n| (n.title.as_str(), n.body.as_str(), n.tag.as_str(), n.updated)), Some(("Plan", "first line\nsecond!", "work", 500)));
        assert!(std::fs::read_to_string(&file).unwrap().contains("\n  {"), "indented, readable");
        // delete, undo
        let gone = notes.delete(&b).unwrap();
        assert!(notes.get(&b).is_none());
        notes.restore(gone);
        assert_eq!(notes.get(&b).map(|n| n.body), Some("buy milk ☕".to_string()));
        // deleting everything keeps yesterday's file beside it
        for id in [&a, &b, &c] {
            notes.delete(id);
        }
        notes.flush();
        assert!(read().is_empty());
        assert!(std::fs::read_to_string(dir.join("notes.json.daily")).unwrap().contains("buy milk"));
        // the background save lands by itself
        let d = notes.quick_note("later", 600);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while std::time::Instant::now() < until {
            let s = lock(&notes.state);
            if s.edits == s.saved_edits { break; }
            drop(s);
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert!(read().iter().any(|n| n.id == d));

        // a file that can't be read is never saved over
        std::fs::write(&file, "[{\"Title\": 5").unwrap();
        let _ = std::fs::remove_file(dir.join("notes.json.bak"));
        let broken = Notes::load_at(file.clone(), pixo_core::no_wake());
        assert!(broken.snapshot().unreadable);
        broken.quick_note("typed anyway", 700);
        assert!(!broken.flush_confirmed());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "[{\"Title\": 5");
        let _ = pixo_core::store::take_troubles();
    }

    #[test]
    fn titles_snippets_and_search() {
        assert_eq!(title_of(&note("  Trip ", "x")), "Trip");
        assert_eq!(title_of(&note("", "\n  first\nsecond")), "first");
        assert_eq!(title_of(&note(" ", " \n")), "New note");
        assert_eq!(snippet_of(&note("", "first\n\nsecond")), Snippet::Text("second".into()));
        assert_eq!(snippet_of(&note("T", "first")), Snippet::Text("first".into()));
        assert_eq!(snippet_of(&note("T", "[x] a\n[ ] b\n[] c")), Snippet::Text("1/3 done".into()));
        assert_eq!(snippet_of(&note("T", "[x] a\n[X] b")), Snippet::Text("All done · 2/2".into()));
        assert_eq!(snippet_of(&note("T", "")), Snippet::Updated(1_795_369_620));
        assert_eq!(word_count(" one  two\nthree "), 3);

        let file = crate::test_dir("notes-search").join("notes.json");
        let notes = Notes::load_at(file, pixo_core::no_wake());
        let a = notes.new_note(1);
        notes.edit(&a, "Lisbon trip", "Book the FLIGHT", 1);
        let b = notes.quick_note("flight numbers for lisbon", 2);
        notes.toggle_pin(&b);
        notes.quick_note("unrelated", 3);
        let hits = notes.search("Lisbon  flight");
        assert_eq!(hits.iter().map(|h| (h.id.as_str(), h.score)).collect::<Vec<_>>(), [(a.as_str(), 320), (b.as_str(), 290)]);
        assert!(notes.search("  ").is_empty() && notes.search("nothing here").is_empty());
        assert_eq!(notes.search("ÉTÉ").len(), 0);
        notes.quick_note("Un été à Paris", 4);
        assert_eq!(notes.search("ÉTÉ").len(), 1);
    }

    #[test]
    fn checklists() {
        assert_eq!(check_line("  [ ] eggs"), Some(("  ", false, "eggs")));
        assert_eq!(check_line("[x]done\r"), Some(("", true, "done")));
        assert_eq!(check_line("[]  two spaces"), Some(("", false, " two spaces")));
        assert_eq!(check_line("[y] no"), None);
        assert_eq!(check_line("text [ ] no"), None);
        assert_eq!(checks("[x] a\n [ ] b\n[]\nplain\n[X] c\n[ x] no"), (2, 4));
        assert_eq!(toggle_check("a\n  [ ] b\n[x] c", 1), Some(("a\n  [x] b\n[x] c".into(), true)));
        assert_eq!(toggle_check("a\n[X] c\r\nz", 1), Some(("a\n[ ] c\nz".into(), false)));
        assert_eq!(toggle_check("a\nb", 0), None);
        assert_eq!(toggle_check("a", 7), None);
    }

    #[test]
    fn enter_continues_a_list() {
        let at_end = |t: &str| continue_list(t, t.len());
        assert_eq!(at_end("- milk"), Some(("- milk\n- ".into(), 9)));
        assert_eq!(at_end("x\n  • café"), Some(("x\n  • café\n  • ".into(), "x\n  • café\n  • ".len())));
        assert_eq!(at_end("9. nine"), Some(("9. nine\n10. ".into(), 12)));
        assert_eq!(at_end("3) c"), Some(("3) c\n4) ".into(), 8)));
        assert_eq!(at_end("[x] done"), Some(("[x] done\n[ ] ".into(), 13)));
        // an empty item ends the list
        assert_eq!(at_end("- a\n- "), Some(("- a\n".into(), 4)));
        assert_eq!(continue_list("- a\n[ ] \nnext", 8), Some(("- a\n\nnext".into(), 4)));
        // not a list, or not at the end of the line
        assert_eq!(at_end("plain"), None);
        assert_eq!(at_end("-5 degrees"), None);
        assert_eq!(at_end("1.5 litres"), None);
        assert_eq!(continue_list("- milk", 3), None);
        assert_eq!(continue_list("- é", 3), None, "inside a letter");
        assert_eq!(at_end(""), None);
    }

    #[test]
    fn finds_links_mails_and_numbers() {
        let text = "See https://example.com/a?b=1). Or www.pixo.app, mail sam.lee+x@mail.example.org! Call +33 6 12 34 56 78 or 555-1234. v1.2.3.4.5.6.7.8x";
        let spans = link_spans(text);
        let got: Vec<(&str, LinkKind, &str)> = spans.iter().map(|s| (&text[s.start..s.end], s.kind, s.target.as_str())).collect();
        assert_eq!(
            got,
            [
                ("https://example.com/a?b=1", LinkKind::Url, "https://example.com/a?b=1"),
                ("www.pixo.app", LinkKind::Url, "https://www.pixo.app"),
                ("sam.lee+x@mail.example.org", LinkKind::Mail, "mailto:sam.lee+x@mail.example.org"),
                ("+33 6 12 34 56 78", LinkKind::Phone, "tel:+33612345678"),
            ]
        );
        assert!(!has_links("no links here: a@b, www.x, 12345, 22-11, version 10.0.263"));
        assert!(has_links("HTTP://EXAMPLE.COM/É"));
        assert_eq!(link_spans("été sam@example.com").first().map(|s| s.start), Some(6));
        assert_eq!(link_spans("(0612 345 678)").first().map(|s| s.target.clone()), Some("tel:0612345678".into()));
    }

    #[test]
    fn finds_days_and_times() {
        assert_eq!(when_candidates("Shop Tomorrow at 6pm, then call Sam on Friday morning. Lunch at 12.30; gym 7 am; code 17:45 or 9h15."), ["Tomorrow at 6pm", "on Friday morning", "at 12.30", "7 am", "17:45", "9h15"]);
        assert_eq!(when_candidates("next tuesday 10:00 / tonight / today evening at 8"), ["next tuesday 10:00", "tonight", "today evening at 8"]);
        assert!(when_candidates("5 apples, room 12, attend 3 talks, sunday2, 12:3, amount 7pmx").is_empty());
        assert_eq!(when_candidates("at 5"), ["at 5"]);
        assert_eq!(when_candidates("été à 17:30"), ["17:30"]);

        // the first one still ahead; a day alone is 9 in the morning
        let now = time::parse_iso("2026-11-22T12:00:00").unwrap();
        let parse = |s: &str| match s {
            "at 10" => time::parse_iso("2026-11-22T10:00:00"),
            "tomorrow" => time::parse_iso("2026-11-23T00:00:00"),
            "Friday at 10" => time::parse_iso("2026-11-27T10:00:00"),
            _ => None,
        };
        assert_eq!(note_when(&note("x at 10", "then tomorrow, Friday at 10"), now, &parse), time::parse_iso("2026-11-23T09:00:00"));
        assert_eq!(note_when(&note("", "Friday at 10"), now, &parse), time::parse_iso("2026-11-27T10:00:00"));
        assert_eq!(note_when(&note("", "at 10"), now, &parse), None);
        assert_eq!(reminder_text(&note("Trip", "")), "Note: Trip");
    }

    #[test]
    fn quick_notes_and_ai_words() {
        assert_eq!(quick_note_text("note: buy milk "), Some("buy milk"));
        assert_eq!(quick_note_text("  N :x: y"), Some("x: y"));
        for no in ["note:", "note:   ", "notes: x", "note x", "a note: x", ""] {
            assert_eq!(quick_note_text(no), None, "{no}");
        }
        assert!(ai_system_prompt("sum").starts_with("You help with a personal note. Summarize") && ai_system_prompt("title").contains("2 to 5 words"));
        assert_eq!(ai_user_prompt(" T ", "body"), "Title: T\n\nbody");
        assert_eq!(ai_user_prompt("", "body"), "body");
        assert_eq!(clean_ai_title("\n \"**Lisbon trip.**\"\nmore"), Some("Lisbon trip".into()));
        assert_eq!(clean_ai_title(&"x".repeat(61)), None);
        assert_eq!(clean_ai_title(" \"\" "), None);
        assert!(wants_auto_title(&note("", "one two three four five six")) && !wants_auto_title(&note("", "one two")) && !wants_auto_title(&note("T", "one two three four five six")));
        assert_eq!((next_tag(""), next_tag("work"), next_tag("ideas"), next_tag("odd")), ("work", "personal", "", "work"));

        let file = crate::test_dir("notes-ai").join("notes.json");
        let notes = Notes::load_at(file, pixo_core::no_wake());
        let id = notes.quick_note("one two three four five six", 1);
        assert!(notes.begin_auto_title(&id) && !notes.begin_auto_title(&id), "asked once");
        assert_eq!(notes.finish_auto_title(&id, "\"Counting\""), Some("Counting".into()));
        assert_eq!(notes.finish_auto_title(&id, "Again"), None);
        assert_eq!(notes.apply_ai(&id, "sum", "one two three four five six", "Six\nnumbers", 2), Some("one two three four five six".into()));
        assert_eq!(notes.get(&id).unwrap().body, "✦ Six numbers\n\none two three four five six");
        assert_eq!(notes.apply_ai(&id, "tidy", "stale text", "x", 3), None, "edited meanwhile: the user's words win");
        assert_eq!(notes.toggle_check(&id, 0, 4), None);
    }
}
