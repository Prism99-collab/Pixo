//! A small regular-expression matcher, so the plain-language rules stay written the way Pixo 2 wrote them (the
//! patterns are the specification; rewriting two hundred of them by hand would change what they accept).
//!
//! It backtracks like .NET's: the leftmost match, the first alternative that works, greedy unless marked lazy.
//! What it knows is what those patterns use: `^ $ \b \G . \d \s \S \w \p{L} \p{N}`, classes, groups (plain, named,
//! `(?:…)`), lookahead `(?=…)` `(?!…)`, `? * + {n,m}` and their lazy forms, `|`, and `(?i)` in front for "any case".
//! `\d` is 0-9 only: every number matched is then read as one, and .NET's wider `\d` let Arabic digits through to
//! an `int.Parse` that threw.
//!
//! Every match has a step budget, so no text can make it spin; a pattern that can't be read never matches (and is
//! logged once). Compiled patterns are kept (a few hundred small programs at most, made the first time they're used).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

#[derive(Clone, Debug)]
enum Item {
    Range(char, char),
    Digit(bool), // (true: its opposite, \D)
    Space(bool),
    Word(bool),
    Letter,
    Number,
}

#[derive(Clone, Debug)]
struct Class {
    neg: bool,
    items: Vec<Item>,
}

#[derive(Clone, Debug)]
enum Node {
    Empty,
    Char(char),
    Any,
    Class(Class),
    Start,
    End,
    StartPos,
    WordB(bool),
    Group(Box<Node>, Option<usize>),
    Cat(Vec<Node>),
    Alt(Vec<Node>),
    Repeat(Box<Node>, u32, Option<u32>, bool),
    Look(Box<Node>, bool),
}

#[derive(Clone, Debug)]
enum Inst {
    Char(char),
    Any,
    Class(u32),
    Start,
    End,
    StartPos,
    WordB(bool),
    /// Try the first, come back to the second.
    Split(u32, u32),
    Jmp(u32),
    Save(u32),
    Look(u32, bool),
    Match,
}

pub(crate) struct Regex {
    prog: Vec<Inst>,
    subs: Vec<Vec<Inst>>,
    classes: Vec<Class>,
    names: Vec<(String, usize)>,
    ncap: usize,
    icase: bool,
    anchored: bool,
    broken: bool,
}

// ───────────────────────────── reading a pattern ─────────────────────────────

struct Parser {
    c: Vec<char>,
    i: usize,
    ncap: usize,
    names: Vec<(String, usize)>,
    icase: bool,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }

    fn eat(&mut self, ch: char) -> bool {
        if self.peek() == Some(ch) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn looking_at(&self, s: &str) -> bool {
        s.chars().enumerate().all(|(k, ch)| self.c.get(self.i + k) == Some(&ch))
    }

    fn alt(&mut self) -> Result<Node, ()> {
        let mut arms = vec![self.cat()?];
        while self.eat('|') {
            arms.push(self.cat()?);
        }
        Ok(if arms.len() == 1 { arms.remove(0) } else { Node::Alt(arms) })
    }

    fn cat(&mut self) -> Result<Node, ()> {
        let mut parts = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == '|' || ch == ')' {
                break;
            }
            let atom = self.atom()?;
            parts.push(self.repeat(atom)?);
        }
        Ok(match parts.len() {
            0 => Node::Empty,
            1 => parts.remove(0),
            _ => Node::Cat(parts),
        })
    }

    fn repeat(&mut self, atom: Node) -> Result<Node, ()> {
        let (min, max) = match self.peek() {
            Some('?') => (0, Some(1)),
            Some('*') => (0, None),
            Some('+') => (1, None),
            Some('{') => match self.counted() {
                Some(range) => {
                    self.i -= 1; // (the step below is for the one-character forms)
                    range
                }
                None => return Ok(atom), // a brace that isn't a count is just a brace (the next atom)
            },
            _ => return Ok(atom),
        };
        self.i += 1;
        let greedy = !self.eat('?');
        if max.is_some_and(|m| m < min || m > 1000) {
            return Err(());
        }
        Ok(Node::Repeat(Box::new(atom), min, max, greedy))
    }

    /// `{n}`, `{n,}`, `{n,m}` at the cursor: read past it, or nothing moved.
    fn counted(&mut self) -> Option<(u32, Option<u32>)> {
        let close = self.c[self.i..].iter().position(|&ch| ch == '}')? + self.i;
        let inside: String = self.c[self.i + 1..close].iter().collect();
        let range = match inside.split_once(',') {
            None => {
                let n = inside.parse().ok()?;
                (n, Some(n))
            }
            Some((a, "")) => (a.parse().ok()?, None),
            Some((a, b)) => (a.parse().ok()?, Some(b.parse().ok()?)),
        };
        self.i = close + 1;
        Some(range)
    }

    fn atom(&mut self) -> Result<Node, ()> {
        let ch = self.peek().ok_or(())?;
        self.i += 1;
        Ok(match ch {
            '(' => {
                let node = if self.looking_at("?:") {
                    self.i += 2;
                    Node::Group(Box::new(self.alt()?), None)
                } else if self.looking_at("?=") || self.looking_at("?!") {
                    let neg = self.c[self.i + 1] == '!';
                    self.i += 2;
                    Node::Look(Box::new(self.alt()?), neg)
                } else if self.looking_at("?<") {
                    self.i += 2;
                    let end = self.c[self.i..].iter().position(|&x| x == '>').ok_or(())? + self.i;
                    let name: String = self.c[self.i..end].iter().collect();
                    if name.is_empty() || !name.chars().all(|x| x.is_alphanumeric() || x == '_') {
                        return Err(()); // (a look-behind: not something these patterns use)
                    }
                    self.i = end + 1;
                    self.ncap += 1;
                    let idx = self.ncap;
                    self.names.push((name, idx));
                    Node::Group(Box::new(self.alt()?), Some(idx))
                } else if self.looking_at("?") {
                    return Err(());
                } else {
                    self.ncap += 1;
                    let idx = self.ncap;
                    Node::Group(Box::new(self.alt()?), Some(idx))
                };
                if !self.eat(')') {
                    return Err(());
                }
                node
            }
            '[' => Node::Class(self.class()?),
            '.' => Node::Any,
            '^' => Node::Start,
            '$' => Node::End,
            '\\' => self.escape()?,
            '*' | '+' | '?' => return Err(()),
            _ => self.literal(ch),
        })
    }

    fn literal(&self, ch: char) -> Node {
        Node::Char(if self.icase { lower(ch) } else { ch })
    }

    fn escape(&mut self) -> Result<Node, ()> {
        let ch = self.peek().ok_or(())?;
        self.i += 1;
        let item = |it: Item| Node::Class(Class { neg: false, items: vec![it] });
        Ok(match ch {
            'd' => item(Item::Digit(false)),
            'D' => item(Item::Digit(true)),
            's' => item(Item::Space(false)),
            'S' => item(Item::Space(true)),
            'w' => item(Item::Word(false)),
            'W' => item(Item::Word(true)),
            'p' => item(self.property()?),
            'b' => Node::WordB(false),
            'B' => Node::WordB(true),
            'G' => Node::StartPos,
            'A' => Node::Start,
            'z' => Node::End,
            'n' => Node::Char('\n'),
            'r' => Node::Char('\r'),
            't' => Node::Char('\t'),
            _ if ch.is_alphanumeric() => return Err(()),
            _ => self.literal(ch),
        })
    }

    /// `{L}` or `{N}` after `\p`.
    fn property(&mut self) -> Result<Item, ()> {
        let it = if self.looking_at("{L}") {
            Item::Letter
        } else if self.looking_at("{N}") {
            Item::Number
        } else {
            return Err(());
        };
        self.i += 3;
        Ok(it)
    }

    fn class(&mut self) -> Result<Class, ()> {
        let neg = self.eat('^');
        let mut items = Vec::new();
        let mut first = true;
        loop {
            let ch = self.peek().ok_or(())?;
            self.i += 1;
            if ch == ']' && !first {
                break;
            }
            first = false;
            let lo = if ch == '\\' {
                let e = self.peek().ok_or(())?;
                self.i += 1;
                match e {
                    'd' => {
                        items.push(Item::Digit(false));
                        continue;
                    }
                    'D' => {
                        items.push(Item::Digit(true));
                        continue;
                    }
                    's' => {
                        items.push(Item::Space(false));
                        continue;
                    }
                    'S' => {
                        items.push(Item::Space(true));
                        continue;
                    }
                    'w' => {
                        items.push(Item::Word(false));
                        continue;
                    }
                    'W' => {
                        items.push(Item::Word(true));
                        continue;
                    }
                    'p' => {
                        items.push(self.property()?);
                        continue;
                    }
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    _ => e,
                }
            } else {
                ch
            };
            // a range, unless the dash is the last thing in the class
            if self.peek() == Some('-') && self.c.get(self.i + 1).is_some_and(|&x| x != ']') {
                self.i += 1;
                let mut hi = self.peek().ok_or(())?;
                self.i += 1;
                if hi == '\\' {
                    hi = self.peek().ok_or(())?;
                    self.i += 1;
                }
                if hi < lo {
                    return Err(());
                }
                items.push(Item::Range(lo, hi));
            } else {
                items.push(Item::Range(lo, lo));
            }
        }
        Ok(Class { neg, items })
    }
}

// ───────────────────────────── into a program ─────────────────────────────

struct Compiler {
    classes: Vec<Class>,
    subs: Vec<Vec<Inst>>,
}

impl Compiler {
    fn emit(&mut self, n: &Node, out: &mut Vec<Inst>) {
        match n {
            Node::Empty => {}
            Node::Char(c) => out.push(Inst::Char(*c)),
            Node::Any => out.push(Inst::Any),
            Node::Class(c) => {
                self.classes.push(c.clone());
                out.push(Inst::Class(self.classes.len() as u32 - 1));
            }
            Node::Start => out.push(Inst::Start),
            Node::End => out.push(Inst::End),
            Node::StartPos => out.push(Inst::StartPos),
            Node::WordB(not) => out.push(Inst::WordB(*not)),
            Node::Group(inner, None) => self.emit(inner, out),
            Node::Group(inner, Some(i)) => {
                out.push(Inst::Save(2 * *i as u32));
                self.emit(inner, out);
                out.push(Inst::Save(2 * *i as u32 + 1));
            }
            Node::Cat(parts) => parts.iter().for_each(|p| self.emit(p, out)),
            Node::Alt(arms) => {
                let mut to_end = Vec::new();
                for (k, arm) in arms.iter().enumerate() {
                    if k + 1 < arms.len() {
                        let split = out.len();
                        out.push(Inst::Jmp(0));
                        self.emit(arm, out);
                        to_end.push(out.len());
                        out.push(Inst::Jmp(0));
                        out[split] = Inst::Split(split as u32 + 1, out.len() as u32);
                    } else {
                        self.emit(arm, out);
                    }
                }
                let end = out.len() as u32;
                for j in to_end {
                    out[j] = Inst::Jmp(end);
                }
            }
            Node::Repeat(inner, min, max, greedy) => {
                for _ in 0..*min {
                    self.emit(inner, out);
                }
                let split = |body: u32, after: u32| if *greedy { Inst::Split(body, after) } else { Inst::Split(after, body) };
                match max {
                    None => {
                        let top = out.len();
                        out.push(Inst::Jmp(0));
                        self.emit(inner, out);
                        out.push(Inst::Jmp(top as u32));
                        out[top] = split(top as u32 + 1, out.len() as u32);
                    }
                    Some(max) => {
                        let mut holes = Vec::new();
                        for _ in *min..*max {
                            holes.push(out.len());
                            out.push(Inst::Jmp(0));
                            self.emit(inner, out);
                        }
                        let end = out.len() as u32;
                        for h in holes {
                            out[h] = split(h as u32 + 1, end);
                        }
                    }
                }
            }
            Node::Look(inner, neg) => {
                let mut sub = Vec::new();
                self.emit(inner, &mut sub);
                sub.push(Inst::Match);
                self.subs.push(sub);
                out.push(Inst::Look(self.subs.len() as u32 - 1, *neg));
            }
        }
    }
}

fn lower(c: char) -> char {
    if c.is_ascii() {
        c.to_ascii_lowercase()
    } else {
        c.to_lowercase().next().unwrap_or(c)
    }
}

fn upper(c: char) -> char {
    if c.is_ascii() {
        c.to_ascii_uppercase()
    } else {
        c.to_uppercase().next().unwrap_or(c)
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

const UNSET: usize = usize::MAX;

enum Frame {
    Branch(u32, usize),
    Cap(u32, usize),
}

impl Regex {
    /// `(?i)` in front: any case.
    pub(crate) fn new(pattern: &str) -> Regex {
        let (icase, body) = match pattern.strip_prefix("(?i)") {
            Some(rest) => (true, rest),
            None => (false, pattern),
        };
        let mut p = Parser { c: body.chars().collect(), i: 0, ncap: 0, names: Vec::new(), icase };
        let ast = p.alt().and_then(|n| if p.i == p.c.len() { Ok(n) } else { Err(()) });
        let mut c = Compiler { classes: Vec::new(), subs: Vec::new() };
        let mut prog = Vec::new();
        let broken = ast.is_err();
        if let Ok(ast) = &ast {
            c.emit(ast, &mut prog);
        } else {
            // Malformed patterns are intentional test fixtures. Don't write
            // synthetic failures to a developer's live diagnostics.
            #[cfg(not(test))]
            pixo_core::log_err!("search: a rule couldn't be read ({} characters)", pattern.len());
        }
        prog.push(Inst::Match);
        let anchored = matches!(prog.first(), Some(Inst::Start | Inst::StartPos));
        Regex { prog, subs: c.subs, classes: c.classes, names: p.names, ncap: p.ncap, icase, anchored, broken }
    }

    fn in_class(&self, idx: u32, c: char) -> bool {
        let class = &self.classes[idx as usize];
        let hit = |c: char| {
            class.items.iter().any(|it| match *it {
                Item::Range(a, b) => a <= c && c <= b,
                Item::Digit(not) => c.is_ascii_digit() != not,
                Item::Space(not) => c.is_whitespace() != not,
                Item::Word(not) => is_word(c) != not,
                Item::Letter => c.is_alphabetic(),
                Item::Number => c.is_numeric(),
            })
        };
        let found = hit(c) || self.icase && (hit(lower(c)) || hit(upper(c)));
        found != class.neg
    }

    fn run(&self, prog: &[Inst], t: &[char], from: usize, at: usize, caps: &mut [usize], steps: &mut usize) -> Option<usize> {
        let mut stack: Vec<Frame> = Vec::new();
        let (mut pc, mut pos) = (0usize, at);
        loop {
            if *steps == 0 {
                return None;
            }
            *steps -= 1;
            let ok = match prog[pc] {
                Inst::Char(c) => {
                    let hit = pos < t.len() && (t[pos] == c || self.icase && lower(t[pos]) == c);
                    if hit {
                        pos += 1;
                        pc += 1;
                    }
                    hit
                }
                Inst::Any => {
                    let hit = pos < t.len() && t[pos] != '\n';
                    if hit {
                        pos += 1;
                        pc += 1;
                    }
                    hit
                }
                Inst::Class(i) => {
                    let hit = pos < t.len() && self.in_class(i, t[pos]);
                    if hit {
                        pos += 1;
                        pc += 1;
                    }
                    hit
                }
                Inst::Start => {
                    pc += 1;
                    pos == 0
                }
                // (.NET's `$`: the end, or just before a last line break)
                Inst::End => {
                    pc += 1;
                    pos == t.len() || pos + 1 == t.len() && t[pos] == '\n'
                }
                Inst::StartPos => {
                    pc += 1;
                    pos == from
                }
                Inst::WordB(not) => {
                    let before = pos > 0 && is_word(t[pos - 1]);
                    let after = pos < t.len() && is_word(t[pos]);
                    pc += 1;
                    (before != after) != not
                }
                Inst::Split(a, b) => {
                    stack.push(Frame::Branch(b, pos));
                    pc = a as usize;
                    true
                }
                Inst::Jmp(a) => {
                    pc = a as usize;
                    true
                }
                Inst::Save(i) => {
                    stack.push(Frame::Cap(i, caps[i as usize]));
                    caps[i as usize] = pos;
                    pc += 1;
                    true
                }
                Inst::Look(s, neg) => {
                    let mut scratch = caps.to_vec();
                    let hit = self.run(&self.subs[s as usize], t, from, pos, &mut scratch, steps).is_some();
                    pc += 1;
                    hit != neg
                }
                Inst::Match => return Some(pos),
            };
            if !ok {
                loop {
                    match stack.pop() {
                        None => return None,
                        Some(Frame::Cap(i, old)) => caps[i as usize] = old,
                        Some(Frame::Branch(p, q)) => {
                            pc = p as usize;
                            pos = q;
                            break;
                        }
                    }
                }
            }
        }
    }

    /// The first match at or after `from` (a position in characters): where each group starts and ends.
    fn find(&self, t: &[char], from: usize) -> Option<Vec<usize>> {
        if self.broken {
            return None;
        }
        let mut steps = 200_000 + 4_000 * t.len();
        let mut caps = vec![UNSET; 2 * (self.ncap + 1)];
        let last = if self.anchored { from } else { t.len() };
        for at in from..=last {
            caps.fill(UNSET);
            if let Some(end) = self.run(&self.prog, t, from, at, &mut caps, &mut steps) {
                caps[0] = at;
                caps[1] = end;
                return Some(caps);
            }
        }
        None
    }
}

/// One match: the whole of it is group 0. A group that took no part reads as "" (`has` tells the two apart).
pub(crate) struct Caps<'t> {
    text: &'t str,
    spans: Vec<(usize, usize)>, // in bytes; UNSET: took no part
    re: Arc<Regex>,
}

impl<'t> Caps<'t> {
    pub(crate) fn has(&self, i: usize) -> bool {
        self.spans.get(i).is_some_and(|s| s.0 != UNSET)
    }

    pub(crate) fn get(&self, i: usize) -> &'t str {
        match self.spans.get(i) {
            Some(&(a, b)) if a != UNSET => &self.text[a..b],
            _ => "",
        }
    }

    pub(crate) fn name(&self, name: &str) -> &'t str {
        // (the same name may be written in several alternatives: the one that matched)
        self.re.names.iter().filter(|(n, _)| n == name).map(|&(_, i)| i).find(|&i| self.has(i)).map(|i| self.get(i)).unwrap_or("")
    }

    pub(crate) fn has_name(&self, name: &str) -> bool {
        self.re.names.iter().any(|(n, i)| n == name && self.has(*i))
    }

    /// Where the whole match starts and ends, in bytes.
    pub(crate) fn start(&self) -> usize {
        self.spans[0].0
    }

    pub(crate) fn end(&self) -> usize {
        self.spans[0].1
    }
}

/// The compiled form of a pattern, made once.
pub(crate) fn re(pattern: &str) -> Arc<Regex> {
    static CACHE: OnceLock<Mutex<HashMap<String, Arc<Regex>>>> = OnceLock::new();
    let mut cache = CACHE.get_or_init(Default::default).lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(found) = cache.get(pattern) {
        return found.clone();
    }
    let made = Arc::new(Regex::new(pattern));
    cache.insert(pattern.to_string(), made.clone());
    made
}

/// A text made ready for matching (its characters, and where each one starts in bytes): many patterns can then be
/// tried on it without taking it apart again each time.
pub(crate) struct Hay<'t> {
    pub(crate) text: &'t str,
    chars: Vec<char>,
    offs: Vec<usize>,
}

impl<'t> Hay<'t> {
    pub(crate) fn new(text: &'t str) -> Self {
        let mut chars = Vec::with_capacity(text.len());
        let mut offs = Vec::with_capacity(text.len() + 1);
        for (i, c) in text.char_indices() {
            offs.push(i);
            chars.push(c);
        }
        offs.push(text.len());
        Hay { text, chars, offs }
    }

    /// The first match anywhere (C#'s `Regex.Match`).
    pub(crate) fn m(&self, pattern: &str) -> Option<Caps<'t>> {
        self.find(&re(pattern), 0).map(|m| m.0)
    }

    pub(crate) fn is(&self, pattern: &str) -> bool {
        self.m(pattern).is_some()
    }

    /// The first match at or after character `from`, and the character it ends at.
    fn find(&self, re: &Arc<Regex>, from: usize) -> Option<(Caps<'t>, usize, usize)> {
        let caps = re.find(&self.chars, from)?;
        let spans = caps.chunks(2).map(|c| if c[0] == UNSET || c[1] == UNSET { (UNSET, UNSET) } else { (self.offs[c[0]], self.offs[c[1]]) }).collect();
        Some((Caps { text: self.text, spans, re: re.clone() }, caps[0], caps[1]))
    }

    /// Every match, left to right, none overlapping (an empty one moves on by a character).
    fn each(&self, re: &Arc<Regex>, mut f: impl FnMut(&Caps<'t>)) {
        let mut from = 0;
        while from <= self.chars.len() {
            let Some((caps, start, end)) = self.find(re, from) else { break };
            f(&caps);
            from = if end == start { end + 1 } else { end };
        }
    }
}

/// The first match anywhere in `text` (C#'s `Regex.Match`).
pub(crate) fn captures<'t>(text: &'t str, pattern: &str) -> Option<Caps<'t>> {
    Hay::new(text).find(&re(pattern), 0).map(|m| m.0)
}

/// A match starting at byte `from` or later (`\G` in the pattern: exactly there).
pub(crate) fn captures_at<'t>(text: &'t str, pattern: &str, from: usize) -> Option<Caps<'t>> {
    let hay = Hay::new(text);
    let at = hay.offs.iter().position(|&o| o >= from)?;
    hay.find(&re(pattern), at).map(|m| m.0)
}

pub(crate) fn is_match(text: &str, pattern: &str) -> bool {
    captures(text, pattern).is_some()
}

/// Every match replaced by what `with` makes of it.
pub(crate) fn replace_all(text: &str, pattern: &str, mut with: impl FnMut(&Caps) -> String) -> String {
    let mut out = String::with_capacity(text.len());
    let mut done = 0;
    Hay::new(text).each(&re(pattern), |m| {
        out.push_str(&text[done..m.start()]);
        out.push_str(&with(m));
        done = m.end();
    });
    out.push_str(&text[done..]);
    out
}

/// Every match taken out.
pub(crate) fn remove_all(text: &str, pattern: &str) -> String {
    replace_all(text, pattern, |_| String::new())
}

/// The pieces between the matches (C#'s `Regex.Split` for a pattern without groups).
pub(crate) fn split<'t>(text: &'t str, pattern: &str) -> Vec<&'t str> {
    let mut out = Vec::new();
    let mut done = 0;
    Hay::new(text).each(&re(pattern), |m| {
        if m.end() == m.start() {
            return;
        }
        out.push(&text[done..m.start()]);
        done = m.end();
    });
    out.push(&text[done..]);
    out
}

/// Every match's text.
pub(crate) fn find_all<'t>(text: &'t str, pattern: &str) -> Vec<&'t str> {
    let mut out = Vec::new();
    Hay::new(text).each(&re(pattern), |m| out.push(m.get(0)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn groups(text: &str, pattern: &str) -> Option<Vec<String>> {
        let m = captures(text, pattern)?;
        Some((0..m.spans.len()).map(|i| m.get(i).to_string()).collect())
    }

    #[test]
    fn literals_classes_and_anchors() {
        assert!(is_match("hello", "^hello$"));
        assert!(!is_match("hello!", "^hello$"));
        assert!(is_match("say hello!", "hello"));
        assert!(is_match("a1_", r"^\w\d_$") && is_match("x y", r"^x\sy$") && !is_match("xy", r"^x\sy$"));
        assert!(is_match("#ff2E88", "^#?([0-9a-fA-F]{6}|[0-9a-fA-F]{3})$"));
        assert!(!is_match("#ff2E8", "^#?([0-9a-fA-F]{6}|[0-9a-fA-F]{3})$"));
        assert!(is_match("a-b", "^[a-z-]+$") && is_match("]", "^[]]$") && is_match("x", "^[^a-c]$") && !is_match("b", "^[^a-c]$"));
        assert!(is_match("été", r"^\p{L}+$") && is_match("٣", r"^\p{N}$") && !is_match("٣", r"^\d$"));
        assert!(is_match("a.b", r"^a\.b$") && !is_match("axb", r"^a\.b$"));
        assert!(is_match("line\n", "line$") && !is_match("a\nb", "^a.b$"));
    }

    #[test]
    fn groups_alternatives_and_laziness() {
        assert_eq!(groups("turn wifi off", "^(?:turn |switch )?(wi-?fi|wlan) (on|off)$"), Some(vec!["turn wifi off".into(), "wifi".into(), "off".into()]));
        // lazy: as little as it can, so the optional ending is left to the group after it
        assert_eq!(groups("open the calculator app", r"^(open|launch) (?:the |my )?(.+?)(?: app| program)?$").map(|g| g[2].clone()), Some("calculator".into()));
        assert_eq!(groups("aaa", "^(a+?)(a*)$"), Some(vec!["aaa".into(), "a".into(), "aa".into()]));
        assert_eq!(groups("aaa", "^(a+)(a*)$"), Some(vec!["aaa".into(), "aaa".into(), "".into()]));
        // the first alternative that works, not the longest
        assert_eq!(groups("abc", "(a|ab)(c|bcd)?").map(|g| g[0].clone()), Some("a".into()));
        let m = captures("x", "^(a)?x$").expect("match");
        assert!(!m.has(1) && m.get(1).is_empty());
        let m = captures("tell bob on slack: hi", r"^tell (?<to>.+?) on (?<app>slack|discord): (?<body>.+)$").expect("match");
        assert_eq!((m.name("to"), m.name("app"), m.name("body"), m.has_name("to"), m.has_name("nope")), ("bob", "slack", "hi", true, false));
    }

    #[test]
    fn counts_boundaries_and_lookahead() {
        assert!(is_match("12:30", r"^\d{1,2}:\d{2}$") && !is_match("123:30", r"^\d{1,2}:\d{2}$"));
        assert!(is_match("aaaa", "^a{2,}$") && !is_match("a", "^a{2,}$") && is_match("{x}", r"^\{x}$") && is_match("a{", "^a{$"));
        assert!(is_match("to do", r"\bdo\b") && !is_match("undo", r"\bdo\b") && is_match("a b", r"a\b b"));
        assert!(is_match("do it", r"^do(?! not\b)") && !is_match("do not", r"^do(?! not\b)") && is_match("do nothing", r"^do(?! not\b)"));
        assert!(is_match("say \"x\"", "say\\s+(?=[\"“])") && !is_match("say x", "say\\s+(?=[\"“])"));
        assert_eq!(captures("ab12cd", r"\d+").map(|m| (m.start(), m.end())), Some((2, 4)));
        assert_eq!(captures("é12", r"\d+").map(|m| (m.start(), m.end(), m.get(0).to_string())), Some((2, 4, "12".into())));
    }

    #[test]
    fn any_case() {
        assert!(is_match("WhAt Is 5", r"(?i)^what(?:'s| is)\s+") && !is_match("WhAt Is 5", r"^what(?:'s| is)\s+"));
        assert!(is_match("ABC", "(?i)^[a-c]+$") && is_match("abc", "(?i)^[A-C]+$") && is_match("ÉTÉ", "(?i)^été$"));
    }

    #[test]
    fn replace_split_and_all() {
        assert_eq!(remove_all("  a   b  ", r"^\s+|\s+$"), "a   b");
        assert_eq!(replace_all("a   b \t c", r"\s+", |_| " ".into()), "a b c");
        assert_eq!(replace_all("3 and a half hours", r"\b(\d+) and a half (hours?|minutes?|mins?)\b", |m| format!("{}.5 {}", m.get(1), m.get(2))), "3.5 hours");
        assert_eq!(split("a, b and c", r"\s*,\s*(?:and\s+)?|\s+and\s+"), ["a", "b", "c"]);
        assert_eq!(split("abc", ","), ["abc"]);
        assert_eq!(find_all("my-file v2.final", r"[\p{L}\p{N}][\p{L}\p{N}._+-]*"), ["my-file", "v2.final"]);
        assert_eq!(captures_at("1h30", r"\G\s*(\d+)\s*(h|m)", 0).map(|m| m.end()), Some(2));
        assert!(captures_at("1h30", r"\G\s*(\d+)\s*(h|m)", 2).is_none());
    }

    #[test]
    fn nothing_spins_and_bad_patterns_never_match() {
        let long = "a".repeat(4000);
        assert!(!is_match(&long, "^(a+)+$x")); // (gives up within its budget)
        assert!(!is_match("x", "(?<=a)x") && !is_match("x", "x)") && !is_match("x", "*x") && !is_match("x", "[x"));
    }
}
