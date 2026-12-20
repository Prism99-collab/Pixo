//! A small backtracking regular-expression matcher, just enough of the .NET syntax Pixo 2's chat heuristics were
//! written in (groups, named groups, alternation, greedy and lazy repeats, classes, `\b`, look-ahead, look-behind,
//! back-references), so those patterns are ported word for word instead of rewritten by hand. Texts here are short
//! (a message, an answer, a script); a match gives up after a fixed number of steps, so no pattern can hang.

#[derive(Debug, Clone)]
enum Item {
    Ch(char),
    Range(char, char),
    Digit(bool),
    Space(bool),
    Word(bool),
    Letter(bool),
    Number(bool),
    Punct(bool),
    Symbol(bool),
}

#[derive(Debug, Clone)]
enum Node {
    Ch(char),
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
    Back(usize),
    Never,
}

/// A compiled pattern. A pattern that can't be read matches nothing (`ok` is false: the tests check every one).
#[derive(Debug, Clone)]
pub(crate) struct Rx {
    root: Node,
    ncaps: usize,
    names: Vec<(String, usize)>,
    icase: bool,
    multiline: bool,
    dotall: bool,
    pub(crate) ok: bool,
}

/// One match: byte positions in the text it was found in.
#[derive(Debug, Clone)]
pub(crate) struct Caps<'t> {
    text: &'t str,
    spans: Vec<Option<(usize, usize)>>,
    names: Vec<(String, usize)>,
}

impl<'t> Caps<'t> {
    pub(crate) fn start(&self) -> usize {
        self.spans[0].map_or(0, |s| s.0)
    }
    pub(crate) fn end(&self) -> usize {
        self.spans[0].map_or(0, |s| s.1)
    }
    /// The whole match.
    pub(crate) fn as_str(&self) -> &'t str {
        self.get(0)
    }
    /// Group `i`'s text ("" when it took no part, as `Groups[i].Value` in .NET).
    pub(crate) fn get(&self, i: usize) -> &'t str {
        self.spans.get(i).copied().flatten().map_or("", |(a, b)| &self.text[a..b])
    }
    pub(crate) fn span(&self, i: usize) -> Option<(usize, usize)> {
        self.spans.get(i).copied().flatten()
    }
    fn index(&self, name: &str) -> Option<usize> {
        self.names.iter().find(|(n, _)| n == name).map(|(_, i)| *i)
    }
    /// A named group's text ("" when it took no part in the match).
    pub(crate) fn name(&self, name: &str) -> &'t str {
        self.index(name).map_or("", |i| self.get(i))
    }
    /// Did the named group take part in the match (`Groups["x"].Success`)?
    pub(crate) fn has(&self, name: &str) -> bool {
        self.index(name).is_some_and(|i| self.span(i).is_some())
    }
}

struct St<'a> {
    t: &'a [char],
    caps: Vec<Option<(usize, usize)>>,
    steps: u32,
    max_steps: u32,
    depth: u32,
}

/// A repeated group may nest this deep (each round sits on the call stack); past it the match gives up, so a long
/// text can never overflow the stack. Repeats of one character or class don't nest at all.
const MAX_DEPTH: u32 = 200;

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

fn is_digit(c: char) -> bool {
    c.is_ascii_digit() || (!c.is_ascii() && c.is_numeric() && c.to_digit(10).is_none() && ('\u{0660}'..='\u{0669}').contains(&c))
}

fn is_punct(c: char) -> bool {
    matches!(c, '!'..='#' | '%'..='*' | ','..='/' | ':' | ';' | '?' | '@' | '['..=']' | '_' | '{' | '}' | '¡' | '§' | '«' | '¶' | '·' | '»' | '¿')
        || ('\u{2010}'..='\u{2027}').contains(&c)
        || ('\u{2030}'..='\u{205E}').contains(&c)
        || ('\u{3001}'..='\u{3003}').contains(&c)
        || ('\u{3008}'..='\u{3011}').contains(&c)
        || matches!(c, '،' | '؛' | '؟' | '٪' | '٫' | '٬' | '٭')
}

fn is_symbol(c: char) -> bool {
    matches!(c, '$' | '+' | '<'..='>' | '^' | '`' | '|' | '~' | '¢'..='¦' | '¨' | '©' | '¬' | '®'..='±' | '´' | '¸' | '×' | '÷')
        || ('\u{20A0}'..='\u{20CF}').contains(&c)
        || ('\u{2100}'..='\u{214F}').contains(&c)
        || ('\u{2190}'..='\u{23FF}').contains(&c)
        || ('\u{2460}'..='\u{27BF}').contains(&c)
        || ('\u{2900}'..='\u{2BFF}').contains(&c)
        || ('\u{1F000}'..='\u{1FAFF}').contains(&c)
}

type Next<'k> = &'k mut dyn FnMut(usize, &mut St) -> bool;

impl Rx {
    /// Case-insensitive, like nearly every pattern here.
    pub(crate) fn new(pattern: &str) -> Rx {
        Rx::with(pattern, "i")
    }

    /// Case-sensitive.
    pub(crate) fn cs(pattern: &str) -> Rx {
        Rx::with(pattern, "")
    }

    /// `flags`: any of `i` (ignore case), `m` (`^` and `$` at every line), `s` (`.` matches a line break too).
    pub(crate) fn with(pattern: &str, flags: &str) -> Rx {
        let icase = flags.contains('i');
        let mut p = Parser { s: pattern.chars().collect(), i: 0, unnamed: 0, names: Vec::new(), icase };
        let (multiline, dotall) = (flags.contains('m'), flags.contains('s'));
        match p.alt() {
            Some(mut root) if p.i == p.s.len() => {
                // .NET numbers the unnamed groups first, the named ones after them
                let unnamed = p.unnamed;
                renumber(&mut root, unnamed);
                let names = p.names.iter().enumerate().map(|(k, n)| (n.clone(), unnamed + k + 1)).collect::<Vec<_>>();
                Rx { root, ncaps: unnamed + names.len() + 1, names, icase, multiline, dotall, ok: true }
            }
            _ => Rx { root: Node::Never, ncaps: 1, names: Vec::new(), icase, multiline, dotall, ok: false },
        }
    }

    pub(crate) fn is_match(&self, text: &str) -> bool {
        self.find(text).is_some()
    }

    pub(crate) fn find<'t>(&self, text: &'t str) -> Option<Caps<'t>> {
        self.find_at(text, 0)
    }

    /// The first match starting at or after byte `from`.
    pub(crate) fn find_at<'t>(&self, text: &'t str, from: usize) -> Option<Caps<'t>> {
        let (chars, bytes) = self.prepare(text);
        self.run(text, &chars, &bytes, from)
    }

    fn prepare(&self, text: &str) -> (Vec<char>, Vec<usize>) {
        let mut bytes: Vec<usize> = text.char_indices().map(|(b, _)| b).collect();
        bytes.push(text.len());
        let chars: Vec<char> = text.chars().map(|c| if self.icase { fold(c) } else { c }).collect();
        (chars, bytes)
    }

    fn run<'t>(&self, text: &'t str, chars: &[char], bytes: &[usize], from: usize) -> Option<Caps<'t>> {
        let first = bytes.partition_point(|&b| b < from);
        let mut st = St { t: chars, caps: vec![None; self.ncaps], steps: 0, max_steps: 2_000_000u32.saturating_add(chars.len() as u32 * 300), depth: 0 };
        for start in first..=chars.len() {
            st.caps.iter_mut().for_each(|c| *c = None);
            let mut end = None;
            if self.m(&self.root, start, &mut st, &mut |j, _| {
                end = Some(j);
                true
            }) {
                st.caps[0] = Some((start, end.unwrap_or(start)));
                let spans = st.caps.iter().map(|c| c.map(|(a, b)| (bytes[a], bytes[b]))).collect();
                return Some(Caps { text, spans, names: self.names.clone() });
            }
            if st.steps > st.max_steps {
                break;
            }
        }
        None
    }

    /// Every match, left to right, none overlapping.
    pub(crate) fn find_all<'t>(&self, text: &'t str) -> Vec<Caps<'t>> {
        let (chars, bytes) = self.prepare(text);
        let mut out = Vec::new();
        let mut from = 0;
        while from <= text.len() {
            let Some(m) = self.run(text, &chars, &bytes, from) else { break };
            // (an empty match moves on by one character, so the search always ends)
            from = if m.end() > m.start() { m.end() } else { text[m.end()..].chars().next().map_or(text.len() + 1, |c| m.end() + c.len_utf8()) };
            out.push(m);
        }
        out
    }

    /// Every match replaced by what `with` gives for it.
    pub(crate) fn replace_with(&self, text: &str, mut with: impl FnMut(&Caps) -> String) -> String {
        let mut out = String::with_capacity(text.len());
        let mut at = 0;
        for m in self.find_all(text) {
            out.push_str(&text[at..m.start()]);
            out.push_str(&with(&m));
            at = m.end();
        }
        out.push_str(&text[at..]);
        out
    }

    /// Every match replaced by `with` (`$1`… and `${name}` are filled in).
    pub(crate) fn replace(&self, text: &str, with: &str) -> String {
        if !with.contains('$') {
            return self.replace_with(text, |_| with.to_string());
        }
        self.replace_with(text, |m| {
            let mut out = String::new();
            let mut rest = with;
            while let Some(d) = rest.find('$') {
                out.push_str(&rest[..d]);
                rest = &rest[d + 1..];
                if let Some(digit) = rest.chars().next().and_then(|c| c.to_digit(10)) {
                    out.push_str(m.get(digit as usize));
                    rest = &rest[1..];
                } else if let Some(close) = rest.strip_prefix('{').and_then(|r| r.find('}')) {
                    out.push_str(m.name(&rest[1..=close]));
                    rest = &rest[close + 2..];
                } else {
                    out.push('$');
                }
            }
            out.push_str(rest);
            out
        })
    }

    /// The pieces between the matches (`Regex.Split` for a pattern without capturing groups).
    pub(crate) fn split<'t>(&self, text: &'t str) -> Vec<&'t str> {
        let mut out = Vec::new();
        let mut at = 0;
        for m in self.find_all(text) {
            out.push(&text[at..m.start()]);
            at = m.end();
        }
        out.push(&text[at..]);
        out
    }

    fn m(&self, node: &Node, i: usize, st: &mut St, k: Next) -> bool {
        st.steps = st.steps.saturating_add(1);
        if st.steps > st.max_steps {
            return false;
        }
        match node {
            Node::Never => false,
            Node::Ch(c) => i < st.t.len() && st.t[i] == *c && k(i + 1, st),
            Node::Any => i < st.t.len() && (self.dotall || st.t[i] != '\n') && k(i + 1, st),
            Node::Set(items, neg) => i < st.t.len() && self.in_set(items, st.t[i]) != *neg && k(i + 1, st),
            Node::Bol => (i == 0 || (self.multiline && st.t[i - 1] == '\n')) && k(i, st),
            Node::Eol => {
                let n = st.t.len();
                (i == n || (i + 1 == n && st.t[i] == '\n') || (self.multiline && st.t[i] == '\n')) && k(i, st)
            }
            Node::StartAbs => i == 0 && k(i, st),
            Node::EndAbs => i == st.t.len() && k(i, st),
            Node::WordB(want) => {
                let before = i > 0 && is_word(st.t[i - 1]);
                let after = i < st.t.len() && is_word(st.t[i]);
                ((before != after) == *want) && k(i, st)
            }
            Node::Cat(nodes) => self.cat(nodes, i, st, k),
            Node::Alt(alts) => {
                for a in alts {
                    if self.m(a, i, st, k) {
                        return true;
                    }
                    if st.steps > st.max_steps {
                        return false;
                    }
                }
                false
            }
            Node::Cap(inner, n) => {
                let old = st.caps[*n];
                if self.m(inner, i, st, &mut |j, st| {
                    let was = st.caps[*n];
                    st.caps[*n] = Some((i, j));
                    if k(j, st) {
                        return true;
                    }
                    st.caps[*n] = was;
                    false
                }) {
                    return true;
                }
                st.caps[*n] = old;
                false
            }
            Node::Rep(inner, min, max, greedy) if matches!(**inner, Node::Ch(_) | Node::Any | Node::Set(..)) => {
                // one character at a time: counted in a loop, nothing nests
                let mut n = 0usize;
                while (n as u32) < *max && i + n < st.t.len() && self.one(inner, st.t[i + n]) {
                    n += 1;
                }
                if (n as u32) < *min {
                    return false;
                }
                st.steps = st.steps.saturating_add(n as u32);
                let min = *min as usize;
                if *greedy {
                    (min..=n).rev().any(|c| st.steps <= st.max_steps && k(i + c, st))
                } else {
                    (min..=n).any(|c| st.steps <= st.max_steps && k(i + c, st))
                }
            }
            Node::Rep(inner, min, max, greedy) => self.rep(inner, *min, *max, *greedy, 0, i, st, k),
            Node::Look(inner, ahead, neg) => {
                let saved = st.caps.clone();
                let found = if *ahead {
                    self.m(inner, i, st, &mut |_, _| true)
                } else {
                    // only as far back as the pattern inside can reach
                    let (least, most) = width(inner);
                    let from = most.map_or(0, |w| i.saturating_sub(w));
                    (from..=i.saturating_sub(least)).rev().any(|start| start + least <= i && self.m(inner, start, st, &mut |end, _| end == i))
                };
                if found == *neg {
                    st.caps = saved;
                    return false;
                }
                if *neg {
                    st.caps = saved; // (nothing matched: nothing to keep)
                }
                k(i, st)
            }
            Node::Back(n) => match st.caps.get(*n).copied().flatten() {
                Some((a, b)) => {
                    let len = b - a;
                    i + len <= st.t.len() && (0..len).all(|x| st.t[a + x] == st.t[i + x]) && k(i + len, st)
                }
                None => false,
            },
        }
    }

    fn cat(&self, nodes: &[Node], i: usize, st: &mut St, k: Next) -> bool {
        match nodes.split_first() {
            None => k(i, st),
            Some((first, rest)) => self.m(first, i, st, &mut |j, st| self.cat(rest, j, st, k)),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rep(&self, inner: &Node, min: u32, max: u32, greedy: bool, count: u32, i: usize, st: &mut St, k: Next) -> bool {
        if st.steps > st.max_steps {
            return false;
        }
        if st.depth > MAX_DEPTH {
            st.steps = u32::MAX; // (gives up the whole match)
            return false;
        }
        let more = |st: &mut St, k: Next| {
            if count >= max {
                return false;
            }
            st.depth += 1;
            let found = self.m(inner, i, st, &mut |j, st| (j != i || count < min) && self.rep(inner, min, max, greedy, count + 1, j, st, k));
            st.depth -= 1;
            found
        };
        if greedy {
            more(st, k) || (count >= min && k(i, st))
        } else {
            (count >= min && k(i, st)) || more(st, k)
        }
    }

    fn one(&self, node: &Node, c: char) -> bool {
        match node {
            Node::Ch(x) => *x == c,
            Node::Any => self.dotall || c != '\n',
            Node::Set(items, neg) => self.in_set(items, c) != *neg,
            _ => false,
        }
    }

    fn in_set(&self, items: &[Item], c: char) -> bool {
        items.iter().any(|it| match it {
            Item::Ch(x) => *x == c,
            Item::Range(a, b) => (*a <= c && c <= *b) || (self.icase && c.to_uppercase().any(|u| *a <= u && u <= *b)),
            Item::Digit(yes) => is_digit(c) == *yes,
            Item::Space(yes) => c.is_whitespace() == *yes,
            Item::Word(yes) => is_word(c) == *yes,
            Item::Letter(yes) => c.is_alphabetic() == *yes,
            Item::Number(yes) => c.is_numeric() == *yes,
            Item::Punct(yes) => is_punct(c) == *yes,
            Item::Symbol(yes) => is_symbol(c) == *yes,
        })
    }
}

/// How many characters a pattern can take: the least, and the most (`None`: no limit, or not known).
fn width(node: &Node) -> (usize, Option<usize>) {
    match node {
        Node::Ch(_) | Node::Any | Node::Set(..) => (1, Some(1)),
        Node::Cat(nodes) => nodes.iter().map(width).fold((0, Some(0)), |(a, b), (c, d)| (a + c, b.zip(d).map(|(x, y)| x + y))),
        Node::Alt(alts) => alts.iter().map(width).fold((usize::MAX, Some(0)), |(a, b), (c, d)| (a.min(c), b.zip(d).map(|(x, y)| x.max(y)))),
        Node::Cap(inner, _) => width(inner),
        Node::Rep(inner, min, max, _) => {
            let (least, most) = width(inner);
            (least * *min as usize, most.filter(|_| *max != u32::MAX).map(|m| m * *max as usize))
        }
        Node::Back(_) => (0, None),
        _ => (0, Some(0)),
    }
}

const NAMED: usize = 1 << 20;

fn renumber(node: &mut Node, unnamed: usize) {
    match node {
        Node::Cap(inner, n) => {
            if *n >= NAMED {
                *n = *n - NAMED + unnamed + 1;
            }
            renumber(inner, unnamed);
        }
        Node::Cat(v) | Node::Alt(v) => v.iter_mut().for_each(|n| renumber(n, unnamed)),
        Node::Rep(inner, ..) | Node::Look(inner, ..) => renumber(inner, unnamed),
        _ => {}
    }
}

struct Parser {
    s: Vec<char>,
    i: usize,
    unnamed: usize,
    names: Vec<String>,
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

    fn starts(&self, text: &str) -> bool {
        text.chars().enumerate().all(|(k, c)| self.s.get(self.i + k) == Some(&c))
    }

    fn lit(&self, c: char) -> char {
        if self.icase {
            fold(c)
        } else {
            c
        }
    }

    fn alt(&mut self) -> Option<Node> {
        let mut alts = vec![self.cat()?];
        while self.eat('|') {
            alts.push(self.cat()?);
        }
        Some(if alts.len() == 1 { alts.pop()? } else { Node::Alt(alts) })
    }

    fn cat(&mut self) -> Option<Node> {
        let mut nodes = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            let atom = self.atom()?;
            nodes.push(self.quantified(atom)?);
        }
        Some(if nodes.len() == 1 { nodes.pop()? } else { Node::Cat(nodes) })
    }

    fn quantified(&mut self, atom: Node) -> Option<Node> {
        let (min, max) = match self.peek() {
            Some('*') => (0, u32::MAX),
            Some('+') => (1, u32::MAX),
            Some('?') => (0, 1),
            Some('{') => match self.braces() {
                Some(range) => range,
                None => return Some(atom), // (not a count: a literal brace, read as the next atom)
            },
            _ => return Some(atom),
        };
        if self.peek() != Some('{') || matches!(self.s.get(self.i), Some('*' | '+' | '?')) {
            self.i += 1;
        }
        let greedy = !self.eat('?');
        self.quantified(Node::Rep(Box::new(atom), min, max, greedy))
    }

    /// `{n}`, `{n,}`, `{n,m}` at the cursor: read and stepped over. `None`: not a count (the cursor stays).
    fn braces(&mut self) -> Option<(u32, u32)> {
        let close = (self.i..self.s.len()).find(|&j| self.s[j] == '}')?;
        let inside: String = self.s[self.i + 1..close].iter().collect();
        let (a, b) = inside.split_once(',').map_or((inside.as_str(), None), |(a, b)| (a, Some(b)));
        let min = a.parse::<u32>().ok()?;
        let max = match b {
            None => min,
            Some("") => u32::MAX,
            Some(b) => b.parse::<u32>().ok()?,
        };
        self.i = close; // (the caller steps over what's under the cursor: here the closing brace)
        Some((min, max))
    }

    fn atom(&mut self) -> Option<Node> {
        let c = self.peek()?;
        self.i += 1;
        Some(match c {
            '.' => Node::Any,
            '^' => Node::Bol,
            '$' => Node::Eol,
            '[' => self.class()?,
            '(' => self.group()?,
            '\\' => self.escape()?,
            '*' | '+' | '?' => return None,
            _ => Node::Ch(self.lit(c)),
        })
    }

    fn group(&mut self) -> Option<Node> {
        let node = if self.starts("?:") {
            self.i += 2;
            self.alt()?
        } else if self.starts("?=") || self.starts("?!") {
            let neg = self.s[self.i + 1] == '!';
            self.i += 2;
            Node::Look(Box::new(self.alt()?), true, neg)
        } else if self.starts("?<=") || self.starts("?<!") {
            let neg = self.s[self.i + 2] == '!';
            self.i += 3;
            Node::Look(Box::new(self.alt()?), false, neg)
        } else if self.starts("?<") {
            self.i += 2;
            let close = (self.i..self.s.len()).find(|&j| self.s[j] == '>')?;
            let name: String = self.s[self.i..close].iter().collect();
            self.i = close + 1;
            let n = match self.names.iter().position(|x| *x == name) {
                Some(k) => k,
                None => {
                    self.names.push(name);
                    self.names.len() - 1
                }
            };
            Node::Cap(Box::new(self.alt()?), NAMED + n)
        } else if self.starts("?") {
            return None;
        } else {
            self.unnamed += 1;
            let n = self.unnamed;
            Node::Cap(Box::new(self.alt()?), n)
        };
        self.eat(')').then_some(node)
    }

    fn hex(&mut self, digits: usize) -> Option<char> {
        let text: String = self.s.get(self.i..self.i + digits)?.iter().collect();
        self.i += digits;
        char::from_u32(u32::from_str_radix(&text, 16).ok()?)
    }

    /// What follows a backslash, as a class item (shared by classes and atoms).
    fn escape_item(&mut self) -> Option<Item> {
        let c = self.peek()?;
        self.i += 1;
        Some(match c {
            'd' => Item::Digit(true),
            'D' => Item::Digit(false),
            's' => Item::Space(true),
            'S' => Item::Space(false),
            'w' => Item::Word(true),
            'W' => Item::Word(false),
            'n' => Item::Ch('\n'),
            'r' => Item::Ch('\r'),
            't' => Item::Ch('\t'),
            'u' => Item::Ch(self.hex(4)?),
            'x' => Item::Ch(self.hex(2)?),
            'p' | 'P' => {
                let yes = c == 'p';
                if !self.eat('{') {
                    return None;
                }
                let close = (self.i..self.s.len()).find(|&j| self.s[j] == '}')?;
                let name: String = self.s[self.i..close].iter().collect();
                self.i = close + 1;
                match name.as_str() {
                    "L" => Item::Letter(yes),
                    "N" => Item::Number(yes),
                    "P" => Item::Punct(yes),
                    "S" => Item::Symbol(yes),
                    _ => return None,
                }
            }
            _ => Item::Ch(c),
        })
    }

    fn escape(&mut self) -> Option<Node> {
        let c = self.peek()?;
        Some(match c {
            'b' | 'B' | 'A' | 'z' | 'Z' => {
                self.i += 1;
                match c {
                    'b' => Node::WordB(true),
                    'B' => Node::WordB(false),
                    'A' => Node::StartAbs,
                    'z' => Node::EndAbs,
                    _ => Node::Eol,
                }
            }
            '1'..='9' => {
                self.i += 1;
                Node::Back(c as usize - '0' as usize)
            }
            _ => match self.escape_item()? {
                Item::Ch(x) => Node::Ch(self.lit(x)),
                item => Node::Set(vec![item], false),
            },
        })
    }

    fn class(&mut self) -> Option<Node> {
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
            let item = if c == '\\' { self.escape_item()? } else { Item::Ch(c) };
            // a range: "a-z" (a "-" last in the class, or after a class like \d, is itself)
            if let (Item::Ch(lo), Some('-'), Some(next)) = (&item, self.peek(), self.s.get(self.i + 1).copied()) {
                if next != ']' {
                    self.i += 1;
                    let hi = match self.peek()? {
                        '\\' => {
                            self.i += 1;
                            match self.escape_item()? {
                                Item::Ch(x) => x,
                                _ => return None,
                            }
                        }
                        x => {
                            self.i += 1;
                            x
                        }
                    };
                    let (lo, hi) = if self.icase && lo.is_ascii_alphabetic() && hi.is_ascii_alphabetic() { (fold(*lo), fold(hi)) } else { (*lo, hi) };
                    items.push(Item::Range(lo, hi));
                    continue;
                }
            }
            items.push(match item {
                Item::Ch(x) => Item::Ch(self.lit(x)),
                other => other,
            });
        }
        Some(Node::Set(items, neg))
    }
}

/// `Regex.Escape`: the text as a pattern that matches exactly it.
#[cfg(test)]
pub(crate) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 4);
    for c in text.chars() {
        if "\\*+?|{}[]()^$.# ".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(p: &str, t: &str) -> Vec<String> {
        let rx = Rx::new(p);
        assert!(rx.ok, "{p}");
        rx.find_all(t).iter().map(|m| m.as_str().to_string()).collect()
    }

    #[test]
    fn basics() {
        assert!(Rx::new(r"^gsk_[A-Za-z0-9]{20,}$").is_match("gsk_abcdefghij0123456789"));
        assert!(!Rx::new(r"^gsk_[A-Za-z0-9]{20,}$").is_match("gsk_short"));
        assert!(Rx::new(r"\b(write|draft)\b").is_match("Please WRITE it"));
        assert!(!Rx::new(r"\b(write|draft)\b").is_match("rewrites"));
        assert!(Rx::cs(r"\bTODO\b").is_match("a TODO here") && !Rx::cs(r"\bTODO\b").is_match("my todo list"));
        assert_eq!(all(r"(\d+(?:\.\d+)?)(ms|h|m|s)", "1m26.4s 7.66ms"), ["1m", "26.4s", "7.66ms"]);
        assert_eq!(all(r"[\p{L}\p{N}][\p{L}\p{N}'\-]*", "Call Sam's é-mail 42!"), ["call sam's é-mail 42"].iter().flat_map(|s| s.split(' ')).zip(["Call", "Sam's", "é-mail", "42"]).map(|(_, o)| o.to_string()).collect::<Vec<_>>());
        assert_eq!(Rx::new(r"\s+").replace("a  b \n c", " "), "a b c");
        assert_eq!(Rx::new(r"^qwen(\d)").replace("qwen3-32b", "Qwen $1"), "Qwen 3-32b");
        assert_eq!(Rx::new(r"\s*[,|(]\s*").split("#general , My Server"), ["#general", "My Server"]);
        assert!(!Rx::new("(").ok && !Rx::new(r"\p{Zz}").ok);
    }

    #[test]
    fn groups_names_and_dotnet_numbering() {
        let rx = Rx::new(r"(?<app>discord|slack)\s+(to)\s+(?<to>\w+)");
        let m = rx.find("Discord to Sam").expect("match");
        assert_eq!((m.name("app"), m.name("to"), m.get(1), m.get(2), m.get(3)), ("Discord", "Sam", "to", "Discord", "Sam"));
        assert!(m.has("app") && !m.has("nope"));
        let rx = Rx::new(r"(?<a>x)?y");
        let m = rx.find("y").expect("match");
        assert!(!m.has("a") && m.name("a").is_empty());
        assert_eq!(Rx::new(r"\[(?<text>[^\]]+)\]\((?<url>https?://[^)\s]+)\)").replace("see [the site](https://a.b/c).", "${text}"), "see the site.");
    }

    #[test]
    fn repeats_looks_and_backrefs() {
        assert_eq!(all(r"a.*?c", "abcabc"), ["abc", "abc"]);
        assert_eq!(all(r"a.*c", "abcabc"), ["abcabc"]);
        assert_eq!(all(r"\ba{2,3}\b", "a aa aaa aaaa"), ["aa", "aaa"]);
        assert_eq!(all(r"x{2}", "xxxxx"), ["xx", "xx"]);
        assert_eq!(all(r"a{,2}", "a{,2}"), ["a{,2}"], "not a count: literal");
        assert_eq!(all(r"send(?!\s+me\b)", "send me, send it"), ["send"]);
        assert_eq!(Rx::new(r"send(?!\s+me\b)").find("send me, send it").map(|m| m.start()), Some(9));
        assert_eq!(all(r"(?<=to )word", "a word, to word"), ["word"]);
        assert_eq!(all(r"(?<![\(\w])https?://\S+", "(https://a.b) https://c.d"), ["https://c.d"]);
        let think = Rx::with(r"<(think|thinking|thought)>.*?</\1>", "is");
        assert_eq!(think.replace("<think>a\nb</think>Hi<thought>x</thought>!", ""), "Hi!");
        assert_eq!(think.replace("<think>a</thought>", ""), "<think>a</thought>");
        assert_eq!(all(r"(?:^|[;|&({]|\n)\s*(del|rm)(?=[\s.]|$)", "x; rm -r\nformat-del"), ["; rm"]);
    }

    #[test]
    fn anchors_classes_and_case() {
        let m = Rx::with(r"^\s*\[\[card:[a-z]+\]\]\s*$\n?", "mi");
        assert_eq!(m.replace("a\n[[card:PC]]\nb", ""), "a\nb");
        assert!(Rx::new(r"done[.!]$").is_match("Done!\n") && !Rx::new(r"done\z").is_match("done\n"));
        assert!(Rx::new(r"\A[a-zA-Z0-9_.]{2,32}\z").is_match("sam_92") && !Rx::new(r"\A[a-zA-Z0-9_.]{2,32}\z").is_match("sam 92"));
        assert!(Rx::new(r"[É]COLE").is_match("école") && Rx::new(r"r[ée]sum[ée]").is_match("RÉSUMÉ"));
        assert!(Rx::new(r"[A-Z]{3}").is_match("abc") && !Rx::cs(r"[A-Z]{3}").is_match("abc"));
        assert!(Rx::new(r"[^\u0000-ɏḀ-ỿ\s\p{P}\p{S}\p{N}]").is_match("salam مرحبا") && !Rx::new(r"[^\u0000-ɏḀ-ỿ\s\p{P}\p{S}\p{N}]").is_match("ça va ? 100% €"));
        assert!(Rx::new(r"[\d\s.,%+\-*/x×÷()]+").is_match("12 x 4") && Rx::new(r"[a\-z]").is_match("-") && Rx::new(r"[]a]").is_match("]"));
        assert_eq!(all(r"[\s\S]+", "a\nb"), ["a\nb"]);
        assert_eq!(escape("a.b (c)"), r"a\.b\ \(c\)");
    }

    #[test]
    fn never_hangs_or_overflows() {
        let text = "a".repeat(60) + "!";
        assert!(!Rx::new(r"^(a+)+$").is_match(&text));
        // a long text: single-character repeats run in a loop, look-behind only looks as far back as it can reach
        let long = "word ".repeat(40_000);
        assert_eq!(Rx::new(r"^[\s\S]+$").find(&long).map(|m| m.end()), Some(long.len()));
        assert_eq!(Rx::new(r"(?<![\(\w])https?://\S+").find_all(&(long.clone() + "https://a.b")).len(), 1);
        assert!(!Rx::new(r"^(?:\w+\s)*$x").is_match(&long), "a group repeated too deep gives up instead of crashing");
        assert_eq!(Rx::new(r"\bword\b").find_all(&long).len(), 40_000);
    }
}
