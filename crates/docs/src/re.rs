//! A small regular-expression engine, so the patterns Pixo 2 used (.NET's) are kept as they were written instead of
//! being re-typed as hand-made scanners. Backtracking, on an explicit stack (no recursion per character), with a
//! step budget: a hostile text can make a search give up (no match), never hang or overflow.
//!
//! What it knows: literals, `.`, classes (`[a-z\d]`, negated), `\d \w \s \b \B \A \z \p{L} \p{N} \p{IsArabic}`,
//! groups (capturing, `(?:…)`, `(?<name>…)`), `|`, `* + ? {n,m}` and their lazy forms, `^ $`, look-ahead and (short)
//! look-behind, back-references, and the flags `(?i)`, `(?s)`, `(?m)` at the very start.
//! `\d` is the ten ASCII digits (in .NET it's every script's digits): what follows is always parsed as a number.

/// `re!(r"pattern")`: the pattern compiled once, the first time it's used.
macro_rules! re {
    ($p:expr) => {{
        static R: std::sync::OnceLock<$crate::re::Regex> = std::sync::OnceLock::new();
        R.get_or_init(|| $crate::re::Regex::new($p))
    }};
}
pub(crate) use re;

const BUDGET: usize = 30_000_000;
const STACK_MAX: usize = 1_000_000;

#[derive(Clone, Copy, Debug)]
enum Item {
    Range(char, char),
    Digit(bool),
    Word(bool),
    Space(bool),
    Letter,
    Number,
    Arabic,
}

#[derive(Clone, Debug)]
struct Class {
    items: Vec<Item>,
    neg: bool,
}

#[derive(Debug)]
enum Node {
    Char(char),
    Any,
    Class(Class),
    Bol,
    Eol,
    Start,
    End,
    WordB(bool),
    Backref(usize),
    Group(Box<Node>, Option<usize>),
    Cat(Vec<Node>),
    Alt(Vec<Node>),
    Repeat { node: Box<Node>, min: u32, max: Option<u32>, greedy: bool },
    Look { node: Box<Node>, ahead: bool, neg: bool },
}

#[derive(Debug)]
enum Inst {
    Char(char),
    Any,
    AnyNl,
    Class(usize),
    Split(usize, usize),
    Jmp(usize),
    Save(usize),
    Bol,
    BolM,
    Eol,
    EolM,
    End,
    WordB(bool),
    Backref(usize),
    Look { ahead: bool, neg: bool, end: usize },
    /// A loop went round without taking anything (the place it started from is in this slot): not again.
    Progress(usize),
    Match,
}

enum Frame {
    Branch(usize, usize),
    Cap(usize, Option<usize>),
}

#[derive(Debug)]
pub struct Regex {
    prog: Vec<Inst>,
    classes: Vec<Class>,
    ncap: usize,
    nslots: usize,
    names: Vec<(String, usize)>,
    icase: bool,
    anchored: bool,
    first: Option<char>,
}

/// One match: the whole of it (group 0) and its groups.
#[derive(Clone, Debug)]
pub struct Caps<'t> {
    text: &'t str,
    slots: Vec<Option<usize>>,
}

impl<'t> Caps<'t> {
    pub fn start(&self) -> usize {
        self.slots[0].unwrap_or(0)
    }

    pub fn end(&self) -> usize {
        self.slots[1].unwrap_or(0)
    }

    pub fn as_str(&self) -> &'t str {
        &self.text[self.start()..self.end()]
    }

    /// Group `i`'s text; `None` when it took no part in the match.
    pub fn get(&self, i: usize) -> Option<&'t str> {
        match (self.slots.get(i * 2).copied().flatten(), self.slots.get(i * 2 + 1).copied().flatten()) {
            (Some(a), Some(b)) if a <= b => Some(&self.text[a..b]),
            _ => None,
        }
    }

    /// Group `i`'s text, empty when it took no part (.NET's `Groups[i].Value`).
    pub fn at(&self, i: usize) -> &'t str {
        self.get(i).unwrap_or("")
    }
}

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

fn next_char(text: &str, pos: usize) -> Option<char> {
    text.get(pos..).and_then(|t| t.chars().next())
}

fn prev_char(text: &str, pos: usize) -> Option<char> {
    text.get(..pos).and_then(|t| t.chars().next_back())
}

impl Class {
    fn has(&self, c: char, icase: bool) -> bool {
        let hit = |c: char| {
            self.items.iter().any(|it| match *it {
                Item::Range(a, b) => a <= c && c <= b,
                Item::Digit(not) => c.is_ascii_digit() != not,
                Item::Word(not) => is_word(c) != not,
                Item::Space(not) => c.is_whitespace() != not,
                Item::Letter => c.is_alphabetic(),
                Item::Number => c.is_numeric(),
                Item::Arabic => ('\u{600}'..='\u{6FF}').contains(&c),
            })
        };
        let found = hit(c) || (icase && (hit(fold(c)) || c.to_uppercase().next().is_some_and(hit)));
        found != self.neg
    }
}

// ───────────────────────────── reading the pattern ─────────────────────────────

struct Parser {
    p: Vec<char>,
    i: usize,
    ncap: usize,
    names: Vec<(String, usize)>,
}

enum Esc {
    Char(char),
    Item(Item),
    Node(Node),
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.p.get(self.i).copied()
    }

    fn eat(&mut self, c: char) -> bool {
        let yes = self.peek() == Some(c);
        if yes {
            self.i += 1;
        }
        yes
    }

    fn eat_str(&mut self, s: &str) -> bool {
        let want: Vec<char> = s.chars().collect();
        let yes = self.p.get(self.i..self.i + want.len()) == Some(&want[..]);
        if yes {
            self.i += want.len();
        }
        yes
    }

    fn alt(&mut self, depth: u32) -> Result<Node, ()> {
        if depth > 60 {
            return Err(());
        }
        let mut alts = vec![self.cat(depth)?];
        while self.eat('|') {
            alts.push(self.cat(depth)?);
        }
        Ok(if alts.len() == 1 { alts.remove(0) } else { Node::Alt(alts) })
    }

    fn cat(&mut self, depth: u32) -> Result<Node, ()> {
        let mut list = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            let atom = self.atom(depth)?;
            list.push(self.quant(atom)?);
        }
        Ok(Node::Cat(list))
    }

    fn quant(&mut self, atom: Node) -> Result<Node, ()> {
        let (min, max) = match self.peek() {
            Some('*') => (0, None),
            Some('+') => (1, None),
            Some('?') => (0, Some(1)),
            Some('{') => match self.braces() {
                Some(mm) => {
                    self.i -= 1; // (taken again just below, like the one-character quantifiers)
                    mm
                }
                None => return Ok(atom),
            },
            _ => return Ok(atom),
        };
        self.i += 1;
        let greedy = !self.eat('?');
        if min > 1000 || max.is_some_and(|m| m > 1000 || m < min) {
            return Err(());
        }
        Ok(Node::Repeat { node: Box::new(atom), min, max, greedy })
    }

    /// `{n}`, `{n,}`, `{n,m}` at the cursor (taken), or nothing (the brace is then a plain character).
    fn braces(&mut self) -> Option<(u32, Option<u32>)> {
        let close = self.p[self.i..].iter().position(|&c| c == '}')? + self.i;
        let inside: String = self.p[self.i + 1..close].iter().collect();
        let (a, b) = match inside.split_once(',') {
            Some((a, b)) => (a, Some(b)),
            None => (inside.as_str(), None),
        };
        let min: u32 = a.parse().ok()?;
        let max = match b {
            None => Some(min),
            Some("") => None,
            Some(b) => Some(b.parse().ok()?),
        };
        self.i = close + 1;
        Some((min, max))
    }

    fn atom(&mut self, depth: u32) -> Result<Node, ()> {
        let c = self.peek().ok_or(())?;
        self.i += 1;
        Ok(match c {
            '(' => {
                let node = if self.eat_str("?:") {
                    Node::Group(Box::new(self.alt(depth + 1)?), None)
                } else if self.eat_str("?=") {
                    Node::Look { node: Box::new(self.alt(depth + 1)?), ahead: true, neg: false }
                } else if self.eat_str("?!") {
                    Node::Look { node: Box::new(self.alt(depth + 1)?), ahead: true, neg: true }
                } else if self.eat_str("?<=") {
                    Node::Look { node: Box::new(self.alt(depth + 1)?), ahead: false, neg: false }
                } else if self.eat_str("?<!") {
                    Node::Look { node: Box::new(self.alt(depth + 1)?), ahead: false, neg: true }
                } else {
                    let index = self.ncap;
                    self.ncap += 1;
                    if self.eat_str("?<") {
                        let close = self.p[self.i..].iter().position(|&c| c == '>').ok_or(())? + self.i;
                        self.names.push((self.p[self.i..close].iter().collect(), index));
                        self.i = close + 1;
                    }
                    Node::Group(Box::new(self.alt(depth + 1)?), Some(index))
                };
                if !self.eat(')') {
                    return Err(());
                }
                node
            }
            '[' => self.class()?,
            '.' => Node::Any,
            '^' => Node::Bol,
            '$' => Node::Eol,
            '\\' => match self.escape(false)? {
                Esc::Char(c) => Node::Char(c),
                Esc::Item(it) => Node::Class(Class { items: vec![it], neg: false }),
                Esc::Node(n) => n,
            },
            c => Node::Char(c),
        })
    }

    fn class(&mut self) -> Result<Node, ()> {
        let neg = self.eat('^');
        let mut items = Vec::new();
        let mut first = true;
        loop {
            let c = self.peek().ok_or(())?;
            self.i += 1;
            if c == ']' && !first {
                break;
            }
            first = false;
            let lo = if c == '\\' {
                match self.escape(true)? {
                    Esc::Char(c) => c,
                    Esc::Item(it) => {
                        items.push(it);
                        continue;
                    }
                    Esc::Node(_) => return Err(()),
                }
            } else {
                c
            };
            if self.peek() == Some('-') && self.p.get(self.i + 1).is_some_and(|&n| n != ']') {
                self.i += 1;
                let h = self.peek().ok_or(())?;
                self.i += 1;
                let hi = if h == '\\' {
                    match self.escape(true)? {
                        Esc::Char(c) => c,
                        _ => return Err(()),
                    }
                } else {
                    h
                };
                items.push(Item::Range(lo, hi));
            } else {
                items.push(Item::Range(lo, lo));
            }
        }
        Ok(Node::Class(Class { items, neg }))
    }

    fn escape(&mut self, in_class: bool) -> Result<Esc, ()> {
        let c = self.peek().ok_or(())?;
        self.i += 1;
        Ok(match c {
            'd' => Esc::Item(Item::Digit(false)),
            'D' => Esc::Item(Item::Digit(true)),
            'w' => Esc::Item(Item::Word(false)),
            'W' => Esc::Item(Item::Word(true)),
            's' => Esc::Item(Item::Space(false)),
            'S' => Esc::Item(Item::Space(true)),
            'n' => Esc::Char('\n'),
            'r' => Esc::Char('\r'),
            't' => Esc::Char('\t'),
            'p' => {
                if !self.eat('{') {
                    return Err(());
                }
                let close = self.p[self.i..].iter().position(|&c| c == '}').ok_or(())? + self.i;
                let name: String = self.p[self.i..close].iter().collect();
                self.i = close + 1;
                Esc::Item(match name.as_str() {
                    "L" => Item::Letter,
                    "N" => Item::Number,
                    "IsArabic" => Item::Arabic,
                    _ => return Err(()),
                })
            }
            'b' if !in_class => Esc::Node(Node::WordB(true)),
            'B' if !in_class => Esc::Node(Node::WordB(false)),
            'A' if !in_class => Esc::Node(Node::Start),
            'z' if !in_class => Esc::Node(Node::End),
            '1'..='9' if !in_class => Esc::Node(Node::Backref(c as usize - '0' as usize)),
            c => Esc::Char(c),
        })
    }
}

// ───────────────────────────── the program ─────────────────────────────

struct Compiler {
    prog: Vec<Inst>,
    classes: Vec<Class>,
    icase: bool,
    dotall: bool,
    multi: bool,
    nslots: usize,
}

impl Compiler {
    fn push(&mut self, i: Inst) -> usize {
        self.prog.push(i);
        self.prog.len() - 1
    }

    fn emit(&mut self, n: &Node) {
        match n {
            Node::Char(c) => {
                self.push(Inst::Char(if self.icase { fold(*c) } else { *c }));
            }
            Node::Any => {
                self.push(if self.dotall { Inst::AnyNl } else { Inst::Any });
            }
            Node::Class(c) => {
                self.classes.push(c.clone());
                self.push(Inst::Class(self.classes.len() - 1));
            }
            Node::Bol => {
                self.push(if self.multi { Inst::BolM } else { Inst::Bol });
            }
            Node::Eol => {
                self.push(if self.multi { Inst::EolM } else { Inst::Eol });
            }
            Node::Start => {
                self.push(Inst::Bol);
            }
            Node::End => {
                self.push(Inst::End);
            }
            Node::WordB(b) => {
                self.push(Inst::WordB(*b));
            }
            Node::Backref(n) => {
                self.push(Inst::Backref(*n));
            }
            Node::Group(inner, cap) => match cap {
                Some(i) => {
                    self.push(Inst::Save(i * 2));
                    self.emit(inner);
                    self.push(Inst::Save(i * 2 + 1));
                }
                None => self.emit(inner),
            },
            Node::Cat(list) => list.iter().for_each(|n| self.emit(n)),
            Node::Alt(list) => {
                let mut jumps = Vec::new();
                for (k, a) in list.iter().enumerate() {
                    if k + 1 < list.len() {
                        let split = self.push(Inst::Split(0, 0));
                        self.emit(a);
                        jumps.push(self.push(Inst::Jmp(0)));
                        self.prog[split] = Inst::Split(split + 1, self.prog.len());
                    } else {
                        self.emit(a);
                    }
                }
                let end = self.prog.len();
                for j in jumps {
                    self.prog[j] = Inst::Jmp(end);
                }
            }
            Node::Repeat { node, min, max, greedy } => {
                for _ in 0..*min {
                    self.emit(node);
                }
                match max {
                    None => {
                        let split = self.push(Inst::Split(0, 0));
                        let mark = self.nslots;
                        self.nslots += 1;
                        self.push(Inst::Save(mark));
                        self.emit(node);
                        self.push(Inst::Progress(mark));
                        self.push(Inst::Jmp(split));
                        let end = self.prog.len();
                        self.prog[split] = if *greedy { Inst::Split(split + 1, end) } else { Inst::Split(end, split + 1) };
                    }
                    Some(m) => {
                        let mut splits = Vec::new();
                        for _ in *min..*m {
                            splits.push(self.push(Inst::Split(0, 0)));
                            self.emit(node);
                        }
                        let end = self.prog.len();
                        for s in splits {
                            self.prog[s] = if *greedy { Inst::Split(s + 1, end) } else { Inst::Split(end, s + 1) };
                        }
                    }
                }
            }
            Node::Look { node, ahead, neg } => {
                let look = self.push(Inst::Look { ahead: *ahead, neg: *neg, end: 0 });
                self.emit(node);
                self.push(Inst::Match);
                self.prog[look] = Inst::Look { ahead: *ahead, neg: *neg, end: self.prog.len() };
            }
        }
    }
}

impl Regex {
    /// Compiles a pattern. One this engine can't read matches nothing (and fails the tests): never a panic.
    pub fn new(pattern: &str) -> Regex {
        let (mut icase, mut dotall, mut multi) = (false, false, false);
        let mut body = pattern;
        if let Some(rest) = pattern.strip_prefix("(?") {
            if let Some((flags, after)) = rest.split_once(')') {
                if !flags.is_empty() && flags.chars().all(|c| matches!(c, 'i' | 's' | 'm')) {
                    (icase, dotall, multi) = (flags.contains('i'), flags.contains('s'), flags.contains('m'));
                    body = after;
                }
            }
        }
        let mut parser = Parser { p: body.chars().collect(), i: 0, ncap: 1, names: Vec::new() };
        let ast = parser.alt(0).ok().filter(|_| parser.i == parser.p.len());
        debug_assert!(ast.is_some(), "bad pattern: {pattern}");
        let mut c = Compiler { prog: Vec::new(), classes: Vec::new(), icase, dotall, multi, nslots: parser.ncap * 2 };
        match &ast {
            Some(ast) => {
                c.emit(ast);
                c.push(Inst::Match);
            }
            None => {
                // matches nothing: a class with no members
                c.classes.push(Class { items: Vec::new(), neg: false });
                c.push(Inst::Class(0));
                c.push(Inst::Match);
            }
        }
        let lead = c.prog.iter().find(|i| !matches!(i, Inst::Save(_)));
        let first = match lead {
            Some(Inst::Char(ch)) => Some(*ch),
            _ => None,
        };
        let anchored = matches!(lead, Some(Inst::Bol));
        Regex { prog: c.prog, classes: c.classes, ncap: parser.ncap, nslots: c.nslots, names: parser.names, icase, anchored, first }
    }

    /// The number of a named group.
    pub fn group(&self, name: &str) -> usize {
        self.names.iter().find(|(n, _)| n == name).map_or(usize::MAX / 4, |(_, i)| *i)
    }

    fn run(&self, text: &str, pc: usize, pos: usize, slots: &mut [Option<usize>], must_end: Option<usize>, steps: &mut usize) -> Option<usize> {
        let bytes = text.as_bytes();
        let mut stack: Vec<Frame> = Vec::new();
        let (mut pc, mut pos) = (pc, pos);
        loop {
            *steps += 1;
            if *steps > BUDGET || stack.len() > STACK_MAX {
                return None;
            }
            let ok = match &self.prog[pc] {
                Inst::Char(c) => match next_char(text, pos) {
                    Some(ch) if (if self.icase { fold(ch) } else { ch }) == *c => {
                        pos += ch.len_utf8();
                        true
                    }
                    _ => false,
                },
                Inst::Any => match next_char(text, pos) {
                    Some(ch) if ch != '\n' => {
                        pos += ch.len_utf8();
                        true
                    }
                    _ => false,
                },
                Inst::AnyNl => match next_char(text, pos) {
                    Some(ch) => {
                        pos += ch.len_utf8();
                        true
                    }
                    None => false,
                },
                Inst::Class(i) => match next_char(text, pos) {
                    Some(ch) if self.classes[*i].has(ch, self.icase) => {
                        pos += ch.len_utf8();
                        true
                    }
                    _ => false,
                },
                Inst::Split(a, b) => {
                    stack.push(Frame::Branch(*b, pos));
                    pc = *a;
                    continue;
                }
                Inst::Jmp(a) => {
                    pc = *a;
                    continue;
                }
                Inst::Save(i) => {
                    stack.push(Frame::Cap(*i, slots[*i]));
                    slots[*i] = Some(pos);
                    true
                }
                Inst::Bol => pos == 0,
                Inst::BolM => pos == 0 || bytes[pos - 1] == b'\n',
                Inst::Eol => pos == bytes.len() || (pos + 1 == bytes.len() && bytes[pos] == b'\n'),
                Inst::EolM => pos == bytes.len() || bytes[pos] == b'\n',
                Inst::End => pos == bytes.len(),
                Inst::WordB(want) => (prev_char(text, pos).is_some_and(is_word) != next_char(text, pos).is_some_and(is_word)) == *want,
                Inst::Backref(n) => match (slots.get(n * 2).copied().flatten(), slots.get(n * 2 + 1).copied().flatten()) {
                    (Some(a), Some(b)) if a <= b => {
                        let part = &text[a..b];
                        let here = text.get(pos..pos + part.len());
                        let same = here.is_some_and(|h| if self.icase { h.chars().map(fold).eq(part.chars().map(fold)) } else { h == part });
                        if same {
                            pos += part.len();
                        }
                        same
                    }
                    _ => false,
                },
                Inst::Look { ahead, neg, end } => {
                    let mut scratch = slots.to_vec();
                    let found = if *ahead {
                        self.run(text, pc + 1, pos, &mut scratch, None, steps).is_some()
                    } else {
                        // what stands just before: tried from here back, a few characters at most
                        let mut from = pos;
                        let mut found = false;
                        for _ in 0..=8 {
                            if self.run(text, pc + 1, from, &mut scratch, Some(pos), steps).is_some() {
                                found = true;
                                break;
                            }
                            match prev_char(text, from) {
                                Some(c) => from -= c.len_utf8(),
                                None => break,
                            }
                        }
                        found
                    };
                    if found != *neg {
                        pc = *end;
                        continue;
                    }
                    false
                }
                Inst::Progress(i) => slots[*i] != Some(pos),
                Inst::Match => {
                    if must_end.is_none_or(|e| e == pos) {
                        return Some(pos);
                    }
                    false
                }
            };
            if ok {
                pc += 1;
                continue;
            }
            loop {
                match stack.pop() {
                    None => return None,
                    Some(Frame::Cap(i, old)) => slots[i] = old,
                    Some(Frame::Branch(to, at)) => {
                        pc = to;
                        pos = at;
                        break;
                    }
                }
            }
        }
    }

    /// The first match at or after byte `start` (a character boundary).
    pub fn find_at<'t>(&self, text: &'t str, start: usize) -> Option<Caps<'t>> {
        if !text.is_char_boundary(start) {
            return None;
        }
        let mut steps = 0;
        let mut pos = start;
        let mut slots = vec![None; self.nslots];
        loop {
            if let Some(c) = self.first {
                let rest = &text[pos..];
                let hop = if self.icase { rest.char_indices().find(|&(_, ch)| fold(ch) == c).map(|(i, _)| i) } else { rest.find(c) };
                pos += hop?;
            }
            slots.fill(None);
            if let Some(end) = self.run(text, 0, pos, &mut slots, None, &mut steps) {
                slots[0] = Some(pos);
                slots[1] = Some(end);
                return Some(Caps { text, slots });
            }
            if self.anchored || steps > BUDGET {
                return None;
            }
            pos += next_char(text, pos)?.len_utf8();
        }
    }

    pub fn captures<'t>(&self, text: &'t str) -> Option<Caps<'t>> {
        self.find_at(text, 0)
    }

    pub fn is_match(&self, text: &str) -> bool {
        self.find_at(text, 0).is_some()
    }

    /// Every match, one after the other (none overlapping).
    pub fn find_iter<'t>(&self, text: &'t str) -> Vec<Caps<'t>> {
        let mut found = Vec::new();
        let mut at = 0;
        while let Some(m) = self.find_at(text, at) {
            at = if m.end() > m.start() {
                m.end()
            } else {
                match next_char(text, m.end()) {
                    Some(c) => m.end() + c.len_utf8(),
                    None => text.len() + 1,
                }
            };
            found.push(m);
            if at > text.len() {
                break;
            }
        }
        found
    }

    /// Every match replaced by what `with` gives for it.
    pub fn replace_with(&self, text: &str, mut with: impl FnMut(&Caps) -> String) -> String {
        let mut out = String::with_capacity(text.len());
        let mut at = 0;
        for m in self.find_iter(text) {
            out.push_str(&text[at..m.start()]);
            out.push_str(&with(&m));
            at = m.end();
        }
        out.push_str(&text[at..]);
        out
    }

    /// Every match replaced by `rep`, where `$1`…`$9` are the groups and `$$` a dollar.
    pub fn replace(&self, text: &str, rep: &str) -> String {
        if !rep.contains('$') {
            return self.replace_with(text, |_| rep.to_string());
        }
        self.replace_with(text, |m| {
            let mut out = String::new();
            let mut chars = rep.chars().peekable();
            while let Some(c) = chars.next() {
                match (c, chars.peek().copied()) {
                    ('$', Some('$')) => {
                        chars.next();
                        out.push('$');
                    }
                    ('$', Some(d)) if d.is_ascii_digit() => {
                        chars.next();
                        out.push_str(m.at(d as usize - '0' as usize));
                    }
                    _ => out.push(c),
                }
            }
            out
        })
    }

    /// The text between the matches; like .NET's `Regex.Split`, each match's groups come after the piece before it.
    pub fn split<'t>(&self, text: &'t str) -> Vec<&'t str> {
        let mut parts = Vec::new();
        let mut at = 0;
        for m in self.find_iter(text) {
            parts.push(&text[at..m.start()]);
            for g in 1..self.ncap {
                if let Some(s) = m.get(g) {
                    parts.push(s);
                }
            }
            at = m.end();
        }
        parts.push(&text[at..]);
        parts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn groups<'t>(pattern: &str, text: &'t str) -> Option<Vec<&'t str>> {
        let r = Regex::new(pattern);
        r.captures(text).map(|m| (0..r.ncap).map(|i| m.at(i)).collect())
    }

    #[test]
    fn literals_classes_and_quantifiers() {
        assert_eq!(groups("a+b", "xaaab"), Some(vec!["aaab"]));
        assert_eq!(groups(r"^\s*(#{1,6})\s+(.*?)\s*#*\s*$", "  ## Title here ##  "), Some(vec!["  ## Title here ##  ", "##", "Title here"]));
        assert_eq!(groups(r"^(\s*)(\d+)[.)]\s+(.*)$", "  12) twelve"), Some(vec!["  12) twelve", "  ", "12", "twelve"]));
        assert_eq!(groups(r"[^\]]+", "ab]c"), Some(vec!["ab"]));
        assert_eq!(groups(r"[-*•+]", "x•"), Some(vec!["•"]));
        assert_eq!(groups(r"\d{4}-\d{2}", "on 2026-12"), Some(vec!["2026-12"]));
        assert_eq!(groups(r"a{2,}", "a aaa"), Some(vec!["aaa"]));
        assert_eq!(groups(r"x{y", "ax{y"), Some(vec!["x{y"]));
        assert!(Regex::new(r"^\d{1,3}(,\d{3})+$").is_match("12,000,000") && !Regex::new(r"^\d{1,3}(,\d{3})+$").is_match("12,00"));
        assert_eq!(groups(r"[\p{L}\p{N}]+", "… café2 !"), Some(vec!["café2"]));
        assert!(Regex::new(r"\p{IsArabic}").is_match("abc شكرا") && !Regex::new(r"\p{IsArabic}").is_match("abc"));
    }

    #[test]
    fn lazy_alternation_groups_and_backrefs() {
        assert_eq!(groups(r"<b>(.*?)</b>", "<b>one</b><b>two</b>"), Some(vec!["<b>one</b>", "one"]));
        assert_eq!(groups(r"(?:ab|a)(c|bc)", "abc"), Some(vec!["abc", "c"]));
        assert_eq!(groups(r"(?i)<(script|style)[^>]*>.*?</\1>", "x<SCRIPT a>1</style>2</script>y"), Some(vec!["<SCRIPT a>1</style>2</script>", "SCRIPT"]));
        let r = Regex::new(r"(?<pre>[$€])?\s*(?<num>\d+)");
        let m = r.captures("€ 42").unwrap();
        assert_eq!((m.at(r.group("pre")), m.at(r.group("num")), m.get(r.group("nope"))), ("€", "42", None));
        assert_eq!(r.captures("42").unwrap().get(r.group("pre")), None);
    }

    #[test]
    fn anchors_boundaries_and_lookarounds() {
        assert!(Regex::new(r"\bcat\b").is_match("a cat.") && !Regex::new(r"\bcat\b").is_match("concat"));
        assert_eq!(groups(r"(?<![\w*])\*([^*\s][^*]*?)\*(?!\w)", "2*3 and *it* x"), Some(vec!["*it*", "it"]));
        assert_eq!(Regex::new(r"(?<!\\)\|").split(r"a\|b|c"), vec![r"a\|b", "c"]);
        assert_eq!(Regex::new(r"(?<=[.!?])\s+(?=[A-Z0-9])").split("One. Two! three. 4"), vec!["One.", "Two! three.", "4"]);
        assert!(Regex::new(r"a$").is_match("a\n") && !Regex::new(r"a\z").is_match("a\n") && !Regex::new(r"a$").is_match("a\nb"));
        assert_eq!(Regex::new(r"(?m)^\s*[-•+]\s+").replace("- a\n• b\nc - d", ""), "a\nb\nc - d");
        assert_eq!(Regex::new(r"(?s)```.*?```").replace("a ```x\ny``` b", "_"), "a _ b");
        assert_eq!(groups(r"\A\s*x", " x"), Some(vec![" x"]));
        assert_eq!(groups(r"^b", "ab"), None);
    }

    #[test]
    fn replace_split_and_iterate() {
        assert_eq!(Regex::new(r"([A-Z]+)(\d+)").replace("A3:D10", "$$$1$$$2"), "$A$3:$D$10");
        assert_eq!(Regex::new("( +)").split("a  b c"), vec!["a", "  ", "b", " ", "c"]);
        assert_eq!(Regex::new(r"\s+").replace("a \n b\t", " "), "a b ");
        assert_eq!(Regex::new(r"\d").find_iter("a1b22").iter().map(|m| m.start()).collect::<Vec<_>>(), [1, 3, 4]);
        assert_eq!(Regex::new("x*").find_iter("axxb").len(), 4, "empty matches move on");
        assert_eq!(Regex::new("(?i)HELLO").replace("say Hello, hello", "hi"), "say hi, hi");
        assert_eq!(Regex::new("é+").replace("créée", "e"), "cree");
    }

    #[test]
    fn hostile_input_gives_up_instead_of_hanging() {
        let text = "a".repeat(40);
        assert!(!Regex::new("(a+)+$x").is_match(&text)); // catastrophic in a naive engine: the budget ends it
        let long = "<".repeat(200_000);
        assert!(!Regex::new("<[^>]+>").is_match(&long));
        assert!(Regex::new("(a*)*b").find_at("aaab", 0).is_some());
    }

    #[test]
    fn a_bad_pattern_matches_nothing() {
        let bad = std::panic::catch_unwind(|| Regex::new("(unclosed"));
        // (debug builds assert so a typo is caught by the tests; release builds get a pattern that never matches)
        if let Ok(r) = bad {
            assert!(!r.is_match("(unclosed"));
        }
    }
}
