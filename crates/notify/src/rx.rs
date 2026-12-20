//! A small backtracking regular expression matcher: just enough of the .NET syntax Pixo 2's notification rules were
//! written in (groups, named groups, alternation, greedy and lazy repeats, classes, `\b`, look-ahead and look-behind),
//! so those rules are ported word for word instead of rewritten by hand. Texts here are short (a notification, one
//! typed line); a match gives up after a fixed number of steps, so no pattern can hang.

#[derive(Debug)]
enum Item {
    Ch(char),
    Range(char, char),
    Digit(bool),
    Space(bool),
    Word(bool),
    Letter,
    Number,
}

#[derive(Debug)]
enum Node {
    Lit(char),
    Any,
    Set(Vec<Item>, bool),
    Bol,
    Eol,
    StartAbs,
    EndAbs,
    WordB(bool),
    Cat(Vec<Node>),
    Alt(Vec<Node>),
    Cap(Box<Node>, usize),
    Rep(Box<Node>, u32, u32, bool),
    Look(Box<Node>, bool, bool), // (ahead, negated)
    Never,
}

/// A compiled pattern. A pattern that can't be read matches nothing (and fails the `patterns_compile` tests).
pub(crate) struct Rx {
    root: Node,
    ncaps: usize,
    names: Vec<(String, usize)>,
    icase: bool,
    pub(crate) ok: bool,
}

/// One match: byte positions in the text it was found in.
pub(crate) struct M<'t, 'r> {
    text: &'t str,
    spans: Vec<Option<(usize, usize)>>,
    names: &'r [(String, usize)],
}

impl<'t> M<'t, '_> {
    pub(crate) fn start(&self) -> usize {
        self.spans[0].map_or(0, |s| s.0)
    }
    pub(crate) fn end(&self) -> usize {
        self.spans[0].map_or(0, |s| s.1)
    }
    /// The whole match.
    pub(crate) fn text(&self) -> &'t str {
        self.get(0).unwrap_or("")
    }
    pub(crate) fn span(&self, i: usize) -> Option<(usize, usize)> {
        self.spans.get(i).copied().flatten()
    }
    pub(crate) fn get(&self, i: usize) -> Option<&'t str> {
        self.span(i).map(|(a, b)| &self.text[a..b])
    }
    pub(crate) fn name_span(&self, name: &str) -> Option<(usize, usize)> {
        self.names.iter().filter(|(n, _)| n == name).find_map(|(_, i)| self.span(*i))
    }
    /// A named group's text ("" when it took no part in the match, as `Groups["x"].Value` in .NET).
    pub(crate) fn name(&self, name: &str) -> &'t str {
        self.name_span(name).map_or("", |(a, b)| &self.text[a..b])
    }
    pub(crate) fn has(&self, name: &str) -> bool {
        self.name_span(name).is_some()
    }
}

struct St<'a> {
    t: &'a [char],
    caps: Vec<Option<(usize, usize)>>,
    steps: u32,
}

const MAX_STEPS: u32 = 400_000;
const MAX_CHARS: usize = 6000;

fn fold(c: char) -> char {
    if c.is_ascii() {
        c.to_ascii_lowercase()
    } else {
        c.to_lowercase().next().unwrap_or(c)
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

type Next<'k> = &'k mut dyn FnMut(usize, &mut St) -> bool;

impl Rx {
    /// Case-insensitive, like nearly every rule here.
    pub(crate) fn new(pattern: &str) -> Rx {
        Rx::with(pattern, true)
    }

    pub(crate) fn with(pattern: &str, icase: bool) -> Rx {
        let mut p = Parser { s: pattern.chars().collect(), i: 0, ncaps: 1, names: Vec::new(), icase };
        match p.alt() {
            Some(root) if p.i == p.s.len() => Rx { root, ncaps: p.ncaps, names: p.names, icase, ok: true },
            _ => Rx { root: Node::Never, ncaps: 1, names: Vec::new(), icase, ok: false },
        }
    }

    pub(crate) fn is_match(&self, text: &str) -> bool {
        self.find(text).is_some()
    }

    pub(crate) fn find<'t>(&self, text: &'t str) -> Option<M<'t, '_>> {
        self.find_at(text, 0)
    }

    /// The first match starting at or after byte `from`.
    pub(crate) fn find_at<'t>(&self, text: &'t str, from: usize) -> Option<M<'t, '_>> {
        let mut bytes: Vec<usize> = text.char_indices().map(|(b, _)| b).take(MAX_CHARS).collect();
        let chars: Vec<char> = text.chars().take(MAX_CHARS).map(|c| if self.icase { fold(c) } else { c }).collect();
        bytes.push(if chars.len() < MAX_CHARS { text.len() } else { text.char_indices().nth(MAX_CHARS).map_or(text.len(), |(b, _)| b) });
        let first = bytes.iter().position(|&b| b >= from)?;
        let mut st = St { t: &chars, caps: vec![None; self.ncaps], steps: 0 };
        for start in first..=chars.len() {
            st.caps.iter_mut().for_each(|c| *c = None);
            let mut end = None;
            if self.m(&self.root, start, &mut st, &mut |j, _| {
                end = Some(j);
                true
            }) {
                st.caps[0] = Some((start, end.unwrap_or(start)));
                let spans = st.caps.iter().map(|c| c.map(|(a, b)| (bytes[a], bytes[b]))).collect();
                return Some(M { text, spans, names: &self.names });
            }
            if st.steps > MAX_STEPS {
                return None;
            }
        }
        None
    }

    /// Every match replaced by what `with` gives for it.
    pub(crate) fn replace_all(&self, text: &str, with: impl Fn(&M) -> String) -> String {
        let mut out = String::with_capacity(text.len());
        let mut at = 0;
        while at <= text.len() {
            let Some(m) = self.find_at(text, at) else { break };
            out.push_str(&text[at..m.start()]);
            out.push_str(&with(&m));
            if m.end() > m.start() {
                at = m.end();
            } else {
                // an empty match: step over one character
                let Some(c) = text[m.end()..].chars().next() else {
                    at = text.len() + 1;
                    break;
                };
                out.push(c);
                at = m.end() + c.len_utf8();
            }
        }
        if at <= text.len() {
            out.push_str(&text[at..]);
        }
        out
    }

    /// The text cut at every match (like `Regex.Split` without groups).
    pub(crate) fn split<'t>(&self, text: &'t str) -> Vec<&'t str> {
        let mut out = Vec::new();
        let mut at = 0;
        while let Some(m) = self.find_at(text, at) {
            if m.end() == m.start() {
                break;
            }
            out.push(&text[at..m.start()]);
            at = m.end();
        }
        out.push(&text[at..]);
        out
    }

    fn one(&self, n: &Node, c: char) -> Option<bool> {
        Some(match n {
            Node::Lit(l) => *l == c,
            Node::Any => c != '\n',
            Node::Set(items, neg) => {
                let hit = items.iter().any(|it| match it {
                    Item::Ch(x) => *x == c,
                    Item::Range(a, b) => (*a <= c && c <= *b) || (self.icase && c.to_uppercase().next().is_some_and(|u| *a <= u && u <= *b)),
                    Item::Digit(yes) => c.is_ascii_digit() == *yes,
                    Item::Space(yes) => c.is_whitespace() == *yes,
                    Item::Word(yes) => is_word(c) == *yes,
                    Item::Letter => c.is_alphabetic(),
                    Item::Number => c.is_numeric(),
                });
                hit != *neg
            }
            _ => return None,
        })
    }

    fn cat(&self, v: &[Node], i: usize, st: &mut St, k: Next) -> bool {
        match v.split_first() {
            None => k(i, st),
            Some((n, rest)) => self.m(n, i, st, &mut |j, st| self.cat(rest, j, st, k)),
        }
    }

    fn rep(&self, n: &Node, min: u32, max: u32, greedy: bool, count: u32, i: usize, st: &mut St, k: Next) -> bool {
        if count < min {
            return self.m(n, i, st, &mut |j, st| self.rep(n, min, max, greedy, count + 1, j, st, k));
        }
        if !greedy && k(i, st) {
            return true;
        }
        // (a repeat that matched nothing new stops there: no endless loop on an empty match)
        if count < max && self.m(n, i, st, &mut |j, st| j != i && self.rep(n, min, max, greedy, count + 1, j, st, k)) {
            return true;
        }
        greedy && k(i, st)
    }

    fn m(&self, n: &Node, i: usize, st: &mut St, k: Next) -> bool {
        st.steps += 1;
        if st.steps > MAX_STEPS {
            return false;
        }
        match n {
            Node::Never => false,
            Node::Lit(_) | Node::Any | Node::Set(..) => i < st.t.len() && self.one(n, st.t[i]) == Some(true) && k(i + 1, st),
            Node::Bol => i == 0 && k(i, st),
            Node::StartAbs => i == 0 && k(i, st),
            Node::Eol => (i == st.t.len() || (i + 1 == st.t.len() && st.t[i] == '\n')) && k(i, st),
            Node::EndAbs => i == st.t.len() && k(i, st),
            Node::WordB(want) => {
                let before = i > 0 && is_word(st.t[i - 1]);
                let after = i < st.t.len() && is_word(st.t[i]);
                ((before != after) == *want) && k(i, st)
            }
            Node::Cat(v) => self.cat(v, i, st, k),
            Node::Alt(v) => v.iter().any(|a| self.m(a, i, st, k)),
            Node::Cap(inner, idx) => self.m(inner, i, st, &mut |j, st| {
                let before = st.caps[*idx];
                st.caps[*idx] = Some((i, j));
                if k(j, st) {
                    return true;
                }
                st.caps[*idx] = before;
                false
            }),
            Node::Rep(inner, min, max, greedy) => {
                // one character at a time (`.*`, `\s+`, `[^:]{1,100}?`): counted in a loop, so a long text never
                // becomes a deep recursion
                if self.one(inner, 'a').is_some() {
                    let mut most = 0usize;
                    while (most as u32) < *max && i + most < st.t.len() && self.one(inner, st.t[i + most]) == Some(true) {
                        most += 1;
                    }
                    if (most as u32) < *min {
                        return false;
                    }
                    let least = *min as usize;
                    if *greedy {
                        (least..=most).rev().any(|c| k(i + c, st))
                    } else {
                        (least..=most).any(|c| k(i + c, st))
                    }
                } else {
                    self.rep(inner, *min, *max, *greedy, 0, i, st, k)
                }
            }
            Node::Look(inner, ahead, neg) => {
                let found = if *ahead { self.m(inner, i, st, &mut |_, _| true) } else { (0..=i).rev().any(|s| self.m(inner, s, st, &mut |j, _| j == i)) };
                (found != *neg) && k(i, st)
            }
        }
    }
}

struct Parser {
    s: Vec<char>,
    i: usize,
    ncaps: usize,
    names: Vec<(String, usize)>,
    icase: bool,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }
    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn looking(&self, w: &str) -> bool {
        w.chars().enumerate().all(|(k, c)| self.s.get(self.i + k) == Some(&c))
    }
    fn lit(&self, c: char) -> char {
        if self.icase {
            fold(c)
        } else {
            c
        }
    }

    fn alt(&mut self) -> Option<Node> {
        let mut options = vec![self.cat()?];
        while self.eat('|') {
            options.push(self.cat()?);
        }
        Some(if options.len() == 1 { options.pop()? } else { Node::Alt(options) })
    }

    fn cat(&mut self) -> Option<Node> {
        let mut parts = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            let atom = self.atom()?;
            parts.push(self.quantified(atom)?);
        }
        Some(if parts.len() == 1 { parts.pop()? } else { Node::Cat(parts) })
    }

    fn quantified(&mut self, atom: Node) -> Option<Node> {
        let (min, max) = match self.peek() {
            Some('*') => (0, u32::MAX),
            Some('+') => (1, u32::MAX),
            Some('?') => (0, 1),
            Some('{') => {
                // {m}, {m,}, {m,n}; anything else is a plain brace
                let save = self.i;
                self.i += 1;
                let num = |p: &mut Parser| {
                    let from = p.i;
                    while p.peek().is_some_and(|c| c.is_ascii_digit()) {
                        p.i += 1;
                    }
                    p.s[from..p.i].iter().collect::<String>().parse::<u32>().ok()
                };
                let min = num(self);
                let (min, max) = match (min, self.peek()) {
                    (Some(m), Some('}')) => (m, m),
                    (Some(m), Some(',')) => {
                        self.i += 1;
                        (m, num(self).unwrap_or(u32::MAX))
                    }
                    _ => {
                        self.i = save;
                        return Some(atom);
                    }
                };
                if self.peek() != Some('}') {
                    self.i = save;
                    return Some(atom);
                }
                self.i += 1;
                let lazy = self.eat('?');
                return Some(Node::Rep(Box::new(atom), min, max, !lazy));
            }
            _ => return Some(atom),
        };
        self.i += 1;
        let lazy = self.eat('?');
        Some(Node::Rep(Box::new(atom), min, max, !lazy))
    }

    fn atom(&mut self) -> Option<Node> {
        let c = self.peek()?;
        self.i += 1;
        Some(match c {
            '(' => {
                let node = if self.looking("?:") {
                    self.i += 2;
                    self.alt()?
                } else if self.looking("?=") || self.looking("?!") {
                    let neg = self.s[self.i + 1] == '!';
                    self.i += 2;
                    Node::Look(Box::new(self.alt()?), true, neg)
                } else if self.looking("?<=") || self.looking("?<!") {
                    let neg = self.s[self.i + 2] == '!';
                    self.i += 3;
                    Node::Look(Box::new(self.alt()?), false, neg)
                } else if self.looking("?<") {
                    self.i += 2;
                    let from = self.i;
                    while self.peek().is_some_and(|c| c != '>') {
                        self.i += 1;
                    }
                    let name: String = self.s[from..self.i].iter().collect();
                    self.i += 1;
                    let idx = self.ncaps;
                    self.ncaps += 1;
                    self.names.push((name, idx));
                    Node::Cap(Box::new(self.alt()?), idx)
                } else {
                    let idx = self.ncaps;
                    self.ncaps += 1;
                    Node::Cap(Box::new(self.alt()?), idx)
                };
                if !self.eat(')') {
                    return None;
                }
                node
            }
            '[' => self.set()?,
            '.' => Node::Any,
            '^' => Node::Bol,
            '$' => Node::Eol,
            '\\' => {
                let e = self.peek()?;
                self.i += 1;
                match e {
                    'b' => Node::WordB(true),
                    'B' => Node::WordB(false),
                    'A' => Node::StartAbs,
                    'z' => Node::EndAbs,
                    _ => match self.class_escape(e)? {
                        Item::Ch(c) => Node::Lit(self.lit(c)),
                        item => Node::Set(vec![item], false),
                    },
                }
            }
            '*' | '+' | '?' | ')' => return None,
            c => Node::Lit(self.lit(c)),
        })
    }

    /// `\d`, `\s`, `\w`, `\p{L}`, `\n`… or the character itself (`\.`, `\(`).
    fn class_escape(&mut self, e: char) -> Option<Item> {
        Some(match e {
            'd' => Item::Digit(true),
            'D' => Item::Digit(false),
            's' => Item::Space(true),
            'S' => Item::Space(false),
            'w' => Item::Word(true),
            'W' => Item::Word(false),
            'n' => Item::Ch('\n'),
            'r' => Item::Ch('\r'),
            't' => Item::Ch('\t'),
            'p' => {
                let from = self.i;
                while self.peek().is_some_and(|c| c != '}') {
                    self.i += 1;
                }
                let name: String = self.s.get(from..self.i)?.iter().collect();
                self.i += 1;
                match name.as_str() {
                    "{L" => Item::Letter,
                    "{N" => Item::Number,
                    _ => return None,
                }
            }
            c => Item::Ch(c),
        })
    }

    fn set(&mut self) -> Option<Node> {
        let neg = self.eat('^');
        let mut items = Vec::new();
        let mut first = true;
        loop {
            let c = self.peek()?;
            self.i += 1;
            if c == ']' && !first {
                break;
            }
            first = false;
            let item = if c == '\\' {
                let e = self.peek()?;
                self.i += 1;
                self.class_escape(e)?
            } else {
                Item::Ch(c)
            };
            // a range (a-z), unless the dash is the last thing in the class
            if let Item::Ch(a) = item {
                if self.peek() == Some('-') && self.s.get(self.i + 1).is_some_and(|n| *n != ']') {
                    self.i += 1;
                    let mut b = self.peek()?;
                    self.i += 1;
                    if b == '\\' {
                        b = self.peek()?;
                        self.i += 1;
                    }
                    items.push(Item::Range(self.lit(a), self.lit(b)));
                    continue;
                }
                items.push(Item::Ch(self.lit(a)));
            } else {
                items.push(item);
            }
        }
        Some(Node::Set(items, neg))
    }
}

/// A pattern compiled once, where it's used: `rx!(r"\bcode\b")`.
macro_rules! rx {
    ($p:expr) => {{
        static R: std::sync::OnceLock<$crate::rx::Rx> = std::sync::OnceLock::new();
        R.get_or_init(|| $crate::rx::checked($crate::rx::Rx::new($p), $p))
    }};
}
pub(crate) use rx;

/// The same, upper and lower case told apart.
macro_rules! rxs {
    ($p:expr) => {{
        static R: std::sync::OnceLock<$crate::rx::Rx> = std::sync::OnceLock::new();
        R.get_or_init(|| $crate::rx::checked($crate::rx::Rx::with($p, false), $p))
    }};
}
pub(crate) use rxs;

/// A pattern that can't be read matches nothing: said once in the log (and a failed test, so it never ships).
pub(crate) fn checked(r: Rx, pattern: &str) -> Rx {
    if !r.ok {
        pixo_core::log_err!("notifications: a rule can't be read: {pattern}");
        #[cfg(test)]
        panic!("pattern didn't compile: {pattern}");
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caps(p: &str, t: &str) -> Option<Vec<String>> {
        let r = Rx::new(p);
        assert!(r.ok, "pattern didn't compile: {p}");
        r.find(t).map(|m| (0..r.ncaps).map(|i| m.get(i).unwrap_or("").to_string()).collect())
    }

    #[test]
    fn basics() {
        assert_eq!(caps("b+", "aabbbc").unwrap()[0], "bbb");
        assert_eq!(caps("a.c", "xxABCxx").unwrap()[0], "ABC");
        assert!(caps("a.c", "a\nc").is_none());
        assert_eq!(caps(r"(\d{3})[ -](\d{3})", "code 482 913 ok").unwrap(), ["482 913", "482", "913"]);
        assert_eq!(caps("^(?:no|yes)$", "YES").unwrap()[0], "YES");
        assert!(caps("^(?:no|yes)$", "yes please").is_none());
        assert_eq!(caps(r"colou?r", "the COLOR").unwrap()[0], "COLOR");
        assert_eq!(caps(r"x{2,3}", "xxxx").unwrap()[0], "xxx");
        assert_eq!(caps(r"x{2}", "xxxx").unwrap()[0], "xx");
        assert_eq!(caps(r"a{b", "a{b").unwrap()[0], "a{b");
    }

    #[test]
    fn lazy_and_greedy() {
        assert_eq!(caps(r"<(.+)>", "<a><b>").unwrap()[1], "a><b");
        assert_eq!(caps(r"<(.+?)>", "<a><b>").unwrap()[1], "a");
        assert_eq!(caps(r"^(?<who>.{1,40}?)\s+(?:in|on)\s+(?<where>.+)$", "Sam in #general").unwrap(), ["Sam in #general", "Sam", "#general"]);
        assert_eq!(caps(r"(?:ab)*c", "ababc").unwrap()[0], "ababc");
        assert_eq!(caps(r"(a|ab)(c|bcd)(d*)", "abcd").unwrap(), ["abcd", "a", "bcd", ""]);
    }

    #[test]
    fn classes_and_unicode() {
        assert_eq!(caps(r"[^\p{L}\p{N}\s]+", "héllo, wörld!").unwrap()[0], ",");
        assert_eq!(caps(r"[a-c\-x]+", "zzab-xq").unwrap()[0], "ab-x");
        assert_eq!(caps(r"r[ée]duction", "RÉDUCTION").unwrap()[0], "RÉDUCTION");
        assert_eq!(caps(r"[\s\S]+", "a\nb").unwrap()[0], "a\nb");
        assert_eq!(caps(r"[A-Z]{1,3}-(\d{4,8})", "g-482913").unwrap()[1], "482913");
        assert_eq!(caps(r"[)\]]", "x]").unwrap()[0], "]");
        assert_eq!(caps("مكالمة", "… مكالمة واردة").unwrap()[0], "مكالمة");
    }

    #[test]
    fn boundaries_and_looks() {
        assert!(caps(r"\bsale\b", "wholesale price").is_none());
        assert!(caps(r"\bsale\b", "big sale!").is_some());
        assert_eq!(caps(r"(?<![\d#$])(\d{4,8})(?![\d\-/:.,%])", "order #12345 code 9876 ").unwrap()[1], "9876");
        assert!(caps(r"(?<![\w@])@(here|everyone)\b", "mail me@here").is_none());
        assert_eq!(caps(r"(?<![\w@])@(here|everyone)\b", "hey @everyone").unwrap()[1], "everyone");
        assert_eq!(caps(r"\s+(?=[x])", "a  x").unwrap()[0], "  ");
        assert!(caps(r"send(?!\s+me\b)", "send me").is_none());
        assert_eq!(caps(r"(?<=a)b", "ab").unwrap()[0], "b");
    }

    #[test]
    fn replace_split_and_names() {
        let r = Rx::new(r"\s+");
        assert_eq!(r.replace_all("a  b \n c", |_| " ".into()), "a b c");
        let links = Rx::new(r"https?://(?:www\.)?([^/\s]+)\S*");
        assert_eq!(links.replace_all("see https://www.example.com/x?y and http://a.b", |m| m.get(1).unwrap_or("").into()), "see example.com and a.b");
        assert_eq!(Rx::new(r"\s*[,|(]\s*").split("#work (Studio)"), ["#work", "Studio)"]);
        let m = Rx::new(r"(?<app>discord|slack)\b(?<web>\s+web)?");
        let hit = m.find("on Slack").unwrap();
        assert_eq!(hit.name("app"), "Slack");
        assert!(!hit.has("web") && hit.name("web").is_empty());
        assert_eq!((hit.start(), hit.end()), (3, 8));
    }

    #[test]
    fn never_hangs_and_bad_patterns_match_nothing() {
        let r = Rx::new(r"(a+)+$");
        assert!(!r.is_match(&("a".repeat(40) + "b")));
        assert!(!Rx::new("(unclosed").ok && !Rx::new("(unclosed").is_match("unclosed"));
        assert!(Rx::new(r".*x").is_match(&("y".repeat(5000) + "x")));
    }
}
