//! A small, tolerant PDF reader and writer: enough to take pages out of documents and put them into new ones
//! (join, page by page, rotate) and to make a PDF out of pictures. Classic cross-reference tables, cross-reference
//! streams and object streams are read; a file whose table is broken is searched object by object instead.
//! shortcut: encrypted PDFs are refused (also ones that open without a password); add RC4/AES when users ask.
//! Pure computing on bytes in memory: quick for normal documents, but call it from a worker thread.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Obj {
    Null,
    Bool(bool),
    Int(i64),
    /// A number with a fraction, kept as written.
    Real(Vec<u8>),
    Name(Vec<u8>),
    Str(Vec<u8>),
    Array(Vec<Obj>),
    Dict(Dict),
    /// The dictionary and the data as stored (still packed).
    Stream(Dict, Vec<u8>),
    Ref(u32),
}

pub(super) type Dict = Vec<(Vec<u8>, Obj)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PdfError {
    Password,
    Unreadable,
}

fn dict_get<'a>(d: &'a Dict, key: &str) -> Option<&'a Obj> {
    d.iter().find(|(k, _)| k == key.as_bytes()).map(|(_, v)| v)
}

fn dict_set(d: &mut Dict, key: &str, value: Obj) {
    match d.iter_mut().find(|(k, _)| k == key.as_bytes()) {
        Some(slot) => slot.1 = value,
        None => d.push((key.as_bytes().to_vec(), value)),
    }
}

impl Obj {
    fn dict(&self) -> Option<&Dict> {
        match self {
            Obj::Dict(d) | Obj::Stream(d, _) => Some(d),
            _ => None,
        }
    }

    fn int(&self) -> Option<i64> {
        match self {
            Obj::Int(i) => Some(*i),
            _ => None,
        }
    }

    fn is_name(&self, name: &str) -> bool {
        matches!(self, Obj::Name(n) if n == name.as_bytes())
    }
}

// ───────────────────────────── reading ─────────────────────────────

fn is_ws(b: u8) -> bool {
    matches!(b, 0 | 9 | 10 | 12 | 13 | 32)
}

fn is_delim(b: u8) -> bool {
    matches!(b, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

struct Parser<'a> {
    b: &'a [u8],
    at: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<u8> {
        self.b.get(self.at).copied()
    }

    fn ws(&mut self) {
        while let Some(c) = self.peek() {
            if c == b'%' {
                while self.peek().is_some_and(|c| c != b'\n' && c != b'\r') {
                    self.at += 1;
                }
            } else if is_ws(c) {
                self.at += 1;
            } else {
                break;
            }
        }
    }

    fn starts(&self, word: &[u8]) -> bool {
        self.b[self.at.min(self.b.len())..].starts_with(word)
    }

    /// `word` as a whole word (not the start of a longer one).
    fn keyword(&mut self, word: &[u8]) -> bool {
        let end = self.at + word.len();
        if self.starts(word) && self.b.get(end).is_none_or(|&c| is_ws(c) || is_delim(c)) {
            self.at = end;
            true
        } else {
            false
        }
    }

    fn uint(&mut self) -> Option<u64> {
        self.ws();
        let start = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.at += 1;
        }
        std::str::from_utf8(&self.b[start..self.at]).ok()?.parse().ok()
    }

    fn object(&mut self, depth: u32) -> Option<Obj> {
        if depth > 100 {
            return None;
        }
        self.ws();
        match self.peek()? {
            b'/' => {
                self.at += 1;
                let mut name = Vec::new();
                while let Some(c) = self.peek().filter(|&c| !is_ws(c) && !is_delim(c)) {
                    self.at += 1;
                    let hex = |i: usize| self.b.get(i).and_then(|&h| (h as char).to_digit(16));
                    match (c, hex(self.at), hex(self.at + 1)) {
                        (b'#', Some(hi), Some(lo)) => {
                            name.push((hi * 16 + lo) as u8);
                            self.at += 2;
                        }
                        _ => name.push(c),
                    }
                }
                Some(Obj::Name(name))
            }
            b'(' => self.literal(),
            b'<' if self.starts(b"<<") => {
                self.at += 2;
                let mut dict = Dict::new();
                loop {
                    self.ws();
                    if self.starts(b">>") {
                        self.at += 2;
                        return Some(Obj::Dict(dict));
                    }
                    let Obj::Name(key) = self.object(depth + 1)? else { return None };
                    dict.push((key, self.object(depth + 1)?));
                }
            }
            b'<' => {
                self.at += 1;
                let mut digits = Vec::new();
                loop {
                    let c = self.peek()?;
                    self.at += 1;
                    match c {
                        b'>' => break,
                        c if is_ws(c) => {}
                        c => digits.push((c as char).to_digit(16)? as u8),
                    }
                }
                if digits.len() % 2 == 1 {
                    digits.push(0);
                }
                Some(Obj::Str(digits.chunks(2).map(|p| p[0] * 16 + p[1]).collect()))
            }
            b'[' => {
                self.at += 1;
                let mut items = Vec::new();
                loop {
                    self.ws();
                    if self.peek()? == b']' {
                        self.at += 1;
                        return Some(Obj::Array(items));
                    }
                    items.push(self.object(depth + 1)?);
                }
            }
            c if c.is_ascii_digit() || matches!(c, b'+' | b'-' | b'.') => {
                let start = self.at;
                self.at += 1;
                while self.peek().is_some_and(|c| c.is_ascii_digit() || c == b'.') {
                    self.at += 1;
                }
                let text = &self.b[start..self.at];
                if text.contains(&b'.') {
                    return Some(Obj::Real(text.to_vec()));
                }
                let value: i64 = std::str::from_utf8(text).ok()?.parse().ok()?;
                // "12 0 R": a reference
                let back = self.at;
                if value >= 0 && c.is_ascii_digit() && self.uint().is_some() {
                    self.ws();
                    if self.keyword(b"R") {
                        return Some(Obj::Ref(u32::try_from(value).ok()?));
                    }
                }
                self.at = back;
                Some(Obj::Int(value))
            }
            _ => [(&b"true"[..], Obj::Bool(true)), (b"false", Obj::Bool(false)), (b"null", Obj::Null)].into_iter().find(|(w, _)| self.keyword(w)).map(|(_, o)| o),
        }
    }

    fn literal(&mut self) -> Option<Obj> {
        self.at += 1;
        let (mut out, mut open) = (Vec::new(), 1);
        loop {
            let c = self.peek()?;
            self.at += 1;
            match c {
                b'(' => open += 1,
                b')' => {
                    open -= 1;
                    if open == 0 {
                        return Some(Obj::Str(out));
                    }
                }
                b'\\' => {
                    let e = self.peek()?;
                    self.at += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(9),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'\r' => {
                            if self.peek() == Some(b'\n') {
                                self.at += 1;
                            }
                        }
                        b'\n' => {}
                        b'0'..=b'7' => {
                            let mut v = u32::from(e - b'0');
                            for _ in 0..2 {
                                match self.peek() {
                                    Some(d @ b'0'..=b'7') => {
                                        v = v * 8 + u32::from(d - b'0');
                                        self.at += 1;
                                    }
                                    _ => break,
                                }
                            }
                            out.push(v as u8);
                        }
                        other => out.push(other),
                    }
                    continue;
                }
                _ => {}
            }
            out.push(c);
        }
    }
}

fn find_last(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).rposition(|w| w == needle)
}

fn find_from(hay: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    hay.get(from..)?.windows(needle.len()).position(|w| w == needle).map(|i| i + from)
}

#[derive(Clone, Copy)]
enum Entry {
    Free,
    At(usize),
    /// Inside an object stream: (the stream's number, the place in it).
    In(u32, usize),
}

/// (the unpacked data, where each object starts in it)
type ObjStm = Rc<(Vec<u8>, Vec<(u32, usize)>)>;

pub(super) struct Doc {
    data: Vec<u8>,
    xref: HashMap<u32, Entry>,
    trailer: Dict,
    cache: RefCell<HashMap<u32, Option<Rc<Obj>>>>,
    streams: RefCell<HashMap<u32, Option<ObjStm>>>,
}

/// A page: its object, and what it takes from the nodes above it (its paper size, its turn, its fonts).
#[derive(Clone, Debug)]
pub(super) struct Page {
    num: u32,
    inherited: Dict,
}

const INHERITED: [&str; 4] = ["Resources", "MediaBox", "CropBox", "Rotate"];
const MAX_UNPACKED: usize = 256 * 1024 * 1024;

impl Doc {
    pub(super) fn open(data: Vec<u8>) -> Result<Doc, PdfError> {
        if find_from(&data[..data.len().min(1024)], 0, b"%PDF-").is_none() {
            return Err(PdfError::Unreadable);
        }
        let mut doc = Doc { data, xref: HashMap::new(), trailer: Dict::new(), cache: RefCell::default(), streams: RefCell::default() };
        if doc.read_xref().is_none() || doc.pages().is_err() {
            // the table is broken (a file cut and mended, a bad writer): every object is looked for instead
            doc.xref.clear();
            doc.trailer.clear();
            doc.cache.borrow_mut().clear();
            doc.streams.borrow_mut().clear();
            doc.rebuild();
        }
        if dict_get(&doc.trailer, "Encrypt").is_some_and(|e| *e != Obj::Null) {
            return Err(PdfError::Password);
        }
        doc.pages()?;
        Ok(doc)
    }

    fn merge_trailer(&mut self, dict: &Dict) {
        for (k, v) in dict {
            if !self.trailer.iter().any(|(have, _)| have == k) {
                self.trailer.push((k.clone(), v.clone()));
            }
        }
    }

    fn note(&mut self, num: u32, entry: Entry) {
        self.xref.entry(num).or_insert(entry); // (the newest table is read first: it wins)
    }

    fn read_xref(&mut self) -> Option<()> {
        let tail = self.data.len().saturating_sub(2048);
        let start = find_last(&self.data[tail..], b"startxref")? + tail + 9;
        let mut next = Some(Parser { b: &self.data, at: start }.uint()? as usize);
        let mut seen = HashSet::new();
        while let Some(at) = next.take() {
            if !seen.insert(at) || at >= self.data.len() {
                break;
            }
            let mut p = Parser { b: &self.data, at };
            p.ws();
            let dict = if p.keyword(b"xref") {
                let mut found = Vec::new();
                loop {
                    p.ws();
                    if p.keyword(b"trailer") {
                        break;
                    }
                    let (first, count) = (p.uint()?, p.uint()?);
                    for i in 0..count {
                        let (offset, _generation) = (p.uint()?, p.uint()?);
                        p.ws();
                        let used = p.peek()? == b'n';
                        p.at += 1;
                        found.push((u32::try_from(first + i).ok()?, if used { Entry::At(offset as usize) } else { Entry::Free }));
                    }
                }
                let Obj::Dict(dict) = p.object(0)? else { return None };
                for (num, entry) in found {
                    self.note(num, entry);
                }
                if let Some(extra) = dict_get(&dict, "XRefStm").and_then(Obj::int) {
                    let (_, stream) = self.indirect(extra as usize)?;
                    self.read_xref_stream(&stream)?;
                }
                dict
            } else {
                let (_, stream) = self.indirect(at)?;
                self.read_xref_stream(&stream)?
            };
            self.merge_trailer(&dict);
            next = dict_get(&dict, "Prev").and_then(Obj::int).map(|p| p as usize);
        }
        dict_get(&self.trailer, "Root").map(|_| ())
    }

    fn read_xref_stream(&mut self, stream: &Obj) -> Option<Dict> {
        let Obj::Stream(dict, _) = stream else { return None };
        let data = unpack(stream)?;
        let Obj::Array(w) = dict_get(dict, "W")? else { return None };
        let w: Vec<usize> = w.iter().map(|v| v.int().map(|i| i as usize)).collect::<Option<_>>()?;
        if w.len() != 3 || w.iter().any(|&n| n > 8) {
            return None;
        }
        let index: Vec<i64> = match dict_get(dict, "Index") {
            Some(Obj::Array(a)) => a.iter().map(Obj::int).collect::<Option<_>>()?,
            _ => vec![0, dict_get(dict, "Size")?.int()?],
        };
        let row = w[0] + w[1] + w[2];
        let mut rows = data.chunks_exact(row.max(1));
        for pair in index.chunks_exact(2) {
            for i in 0..pair[1] {
                let r = rows.next()?;
                let field = |from: usize, len: usize| r[from..from + len].iter().fold(0u64, |acc, &b| acc << 8 | u64::from(b));
                let kind = if w[0] == 0 { 1 } else { field(0, w[0]) };
                let (a, b) = (field(w[0], w[1]), field(w[0] + w[1], w[2]));
                let entry = match kind {
                    0 => Entry::Free,
                    1 => Entry::At(a as usize),
                    2 => Entry::In(a as u32, b as usize),
                    _ => continue,
                };
                self.note(u32::try_from(pair[0] + i).ok()?, entry);
            }
        }
        Some(dict.clone())
    }

    /// Every "N G obj" in the file, the last of each number winning; then the objects packed inside streams.
    fn rebuild(&mut self) {
        let d = &self.data;
        let mut found = Vec::new();
        let mut at = 0;
        while let Some(i) = find_from(d, at, b"obj") {
            at = i + 3;
            if d.get(at).is_some_and(|&c| !is_ws(c) && !is_delim(c)) || i == 0 || !is_ws(d[i - 1]) {
                continue;
            }
            // back over "N G "
            let mut s = i;
            let mut back = |digits: bool| {
                let from = s;
                while s > 0 && (if digits { d[s - 1].is_ascii_digit() } else { is_ws(d[s - 1]) }) {
                    s -= 1;
                }
                from != s
            };
            if back(false) && back(true) && back(false) && back(true) {
                if let Some(num) = (Parser { b: d, at: s }).uint().and_then(|n| u32::try_from(n).ok()) {
                    found.push((num, s));
                }
            }
        }
        for &(num, at) in &found {
            self.xref.insert(num, Entry::At(at));
        }
        let mut catalog = None;
        for &(num, _) in &found {
            let Some(obj) = self.get(num) else { continue };
            let Some(dict) = obj.dict() else { continue };
            let kind = dict_get(dict, "Type");
            if kind.is_some_and(|t| t.is_name("Catalog")) {
                catalog = Some(num);
            } else if kind.is_some_and(|t| t.is_name("XRef")) {
                let dict = dict.clone();
                self.merge_trailer(&dict);
            } else if kind.is_some_and(|t| t.is_name("ObjStm")) {
                if let Some(stm) = self.object_stream(num) {
                    for (i, &(inner, _)) in stm.1.iter().enumerate() {
                        self.xref.entry(inner).or_insert(Entry::In(num, i));
                    }
                }
            }
        }
        let mut at = 0;
        while let Some(i) = find_from(&self.data, at, b"trailer") {
            at = i + 7;
            if let Some(Obj::Dict(dict)) = (Parser { b: &self.data, at }).object(0) {
                // (the last one written is the one in force)
                self.trailer.retain(|(k, _)| !dict.iter().any(|(n, _)| n == k));
                self.trailer.extend(dict);
            }
        }
        if dict_get(&self.trailer, "Root").is_none() {
            if let Some(num) = catalog {
                self.trailer.push((b"Root".to_vec(), Obj::Ref(num)));
            }
        }
    }

    /// The object written at `at` ("N G obj … endobj"), with its number.
    fn indirect(&self, at: usize) -> Option<(u32, Obj)> {
        let mut p = Parser { b: &self.data, at };
        let num = u32::try_from(p.uint()?).ok()?;
        p.uint()?;
        p.ws();
        if !p.keyword(b"obj") {
            return None;
        }
        let obj = p.object(0)?;
        p.ws();
        let Obj::Dict(dict) = obj else { return Some((num, obj)) };
        if !p.keyword(b"stream") {
            return Some((num, Obj::Dict(dict)));
        }
        if p.starts(b"\r\n") {
            p.at += 2;
        } else if p.peek().is_some_and(|c| c == b'\n' || c == b'\r') {
            p.at += 1;
        }
        let start = p.at;
        let said = match dict_get(&dict, "Length") {
            Some(Obj::Int(n)) => Some(*n),
            // (a length kept in another object; not while that object is being read itself)
            Some(Obj::Ref(n)) if *n != num => self.get(*n).and_then(|o| o.int()),
            _ => None,
        };
        let end = said
            .and_then(|n| start.checked_add(usize::try_from(n).ok()?))
            .filter(|&end| {
                let mut after = Parser { b: &self.data, at: end.min(self.data.len()) };
                after.ws();
                end <= self.data.len() && after.starts(b"endstream")
            })
            .or_else(|| {
                // the length is wrong or missing: up to the word that ends it
                let mut end = find_from(&self.data, start, b"endstream")?;
                if end > start && self.data[end - 1] == b'\n' {
                    end -= 1;
                }
                if end > start && self.data[end - 1] == b'\r' {
                    end -= 1;
                }
                Some(end)
            })?;
        Some((num, Obj::Stream(dict, self.data[start..end].to_vec())))
    }

    fn object_stream(&self, num: u32) -> Option<ObjStm> {
        if let Some(hit) = self.streams.borrow().get(&num) {
            return hit.clone();
        }
        self.streams.borrow_mut().insert(num, None); // (a stream that points at itself ends here)
        let made = (|| {
            let stream = match self.xref.get(&num)? {
                Entry::At(at) => self.indirect(*at)?.1,
                _ => return None,
            };
            let dict = stream.dict()?;
            let (count, first) = (dict_get(dict, "N")?.int()? as usize, dict_get(dict, "First")?.int()? as usize);
            let data = unpack(&stream)?;
            let mut p = Parser { b: &data, at: 0 };
            let mut index = Vec::with_capacity(count.min(100_000));
            for _ in 0..count {
                index.push((u32::try_from(p.uint()?).ok()?, first.checked_add(p.uint()? as usize)?));
            }
            Some(Rc::new((data, index)))
        })();
        self.streams.borrow_mut().insert(num, made.clone());
        made
    }

    /// Object `num`; `None` when there's no such object (a reference to it then means "nothing").
    pub(super) fn get(&self, num: u32) -> Option<Rc<Obj>> {
        if let Some(hit) = self.cache.borrow().get(&num) {
            return hit.clone();
        }
        self.cache.borrow_mut().insert(num, None); // (an object that needs itself ends here)
        let obj = match self.xref.get(&num).copied() {
            Some(Entry::At(at)) => self.indirect(at).filter(|(n, _)| *n == num).map(|(_, o)| o),
            Some(Entry::In(stream, place)) => self.object_stream(stream).and_then(|s| {
                let &(inner, at) = s.1.get(place)?;
                (inner == num).then(|| Parser { b: &s.0, at }.object(0)).flatten()
            }),
            _ => None,
        }
        .map(Rc::new);
        self.cache.borrow_mut().insert(num, obj.clone());
        obj
    }

    /// What `obj` stands for: itself, or the object it points at.
    fn resolve(&self, obj: &Obj) -> Option<Rc<Obj>> {
        let mut current = Rc::new(obj.clone());
        for _ in 0..8 {
            match &*current {
                Obj::Ref(n) => current = self.get(*n)?,
                _ => return Some(current),
            }
        }
        None
    }

    /// The pages in reading order.
    pub(super) fn pages(&self) -> Result<Vec<Page>, PdfError> {
        let root = dict_get(&self.trailer, "Root").and_then(|r| self.resolve(r)).ok_or(PdfError::Unreadable)?;
        let Some(Obj::Ref(top)) = root.dict().and_then(|d| dict_get(d, "Pages")) else { return Err(PdfError::Unreadable) };
        let mut pages = Vec::new();
        self.walk(*top, &Dict::new(), 0, &mut HashSet::new(), &mut pages);
        if pages.is_empty() {
            return Err(PdfError::Unreadable);
        }
        Ok(pages)
    }

    fn walk(&self, num: u32, above: &Dict, depth: u32, seen: &mut HashSet<u32>, pages: &mut Vec<Page>) {
        if depth > 64 || !seen.insert(num) {
            return;
        }
        let Some(node) = self.get(num) else { return };
        let Obj::Dict(dict) = &*node else { return };
        let kids = dict_get(dict, "Kids").and_then(|k| self.resolve(k));
        let Some(Obj::Array(kids)) = kids.as_deref() else {
            // A damaged catalog may point back to itself. Only page leaves belong here.
            if dict_get(dict, "Type").is_some_and(|kind| kind.is_name("Page")) {
                pages.push(Page { num, inherited: above.clone() });
            }
            return;
        };
        let mut mine = above.clone();
        for key in INHERITED {
            if let Some(v) = dict_get(dict, key) {
                dict_set(&mut mine, key, v.clone());
            }
        }
        for kid in kids {
            if let Obj::Ref(k) = kid {
                self.walk(*k, &mine, depth + 1, seen, pages);
            }
        }
    }

    /// A part of the page tree (a page, or a node with pages under it).
    fn is_tree_node(&self, obj: &Obj) -> bool {
        let Obj::Dict(d) = obj else { return false };
        match dict_get(d, "Type") {
            Some(t) => t.is_name("Page") || t.is_name("Pages"),
            None => dict_get(d, "Kids").is_some() && dict_get(d, "Count").is_some(),
        }
    }
}

/// A stream's data unpacked (cross-reference and object streams: plain or Flate, with the PNG row filters).
fn unpack(stream: &Obj) -> Option<Vec<u8>> {
    let Obj::Stream(dict, data) = stream else { return None };
    let one = |o: &Obj| match o {
        Obj::Array(a) if a.len() == 1 => Some(a[0].clone()),
        Obj::Array(_) => None,
        other => Some(other.clone()),
    };
    let filter = match dict_get(dict, "Filter") {
        None | Some(Obj::Null) => return Some(data.clone()),
        Some(Obj::Array(a)) if a.is_empty() => return Some(data.clone()),
        Some(f) => one(f)?,
    };
    if !filter.is_name("FlateDecode") && !filter.is_name("Fl") {
        return None;
    }
    let plain = miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(data, MAX_UNPACKED).ok()?;
    let parms = dict_get(dict, "DecodeParms").and_then(one);
    let parms = parms.as_ref().and_then(Obj::dict);
    let number = |key: &str, default: i64| parms.and_then(|p| dict_get(p, key)).and_then(Obj::int).unwrap_or(default);
    match number("Predictor", 1) {
        1 => Some(plain),
        10..=15 => {
            let columns = usize::try_from(number("Columns", 1)).ok().filter(|&c| c > 0)?;
            let mut out: Vec<u8> = Vec::with_capacity(plain.len());
            for (r, row) in plain.chunks_exact(columns + 1).enumerate() {
                for (i, &x) in row[1..].iter().enumerate() {
                    let left = if i > 0 { out[r * columns + i - 1] } else { 0 };
                    let up = if r > 0 { out[(r - 1) * columns + i] } else { 0 };
                    let corner = if r > 0 && i > 0 { out[(r - 1) * columns + i - 1] } else { 0 };
                    let guess = match row[0] {
                        0 => 0,
                        1 => left,
                        2 => up,
                        3 => ((u16::from(left) + u16::from(up)) / 2) as u8,
                        4 => {
                            let (a, b, c) = (i16::from(left), i16::from(up), i16::from(corner));
                            let (pa, pb, pc) = ((b - c).abs(), (a - c).abs(), (a + b - 2 * c).abs());
                            if pa <= pb && pa <= pc {
                                left
                            } else if pb <= pc {
                                up
                            } else {
                                corner
                            }
                        }
                        _ => return None,
                    };
                    out.push(x.wrapping_add(guess));
                }
            }
            Some(out)
        }
        _ => None,
    }
}

// ───────────────────────────── writing ─────────────────────────────

fn serialize(obj: &Obj, out: &mut Vec<u8>) {
    let dict = |d: &Dict, out: &mut Vec<u8>| {
        out.extend_from_slice(b"<<");
        for (k, v) in d {
            serialize(&Obj::Name(k.clone()), out);
            out.push(b' ');
            serialize(v, out);
        }
        out.extend_from_slice(b">>");
    };
    match obj {
        Obj::Null => out.extend_from_slice(b"null"),
        Obj::Bool(b) => out.extend_from_slice(if *b { b"true" } else { b"false" }),
        Obj::Int(i) => out.extend_from_slice(i.to_string().as_bytes()),
        Obj::Real(r) => out.extend_from_slice(r),
        Obj::Name(n) => {
            out.push(b'/');
            for &c in n {
                if c == b'#' || is_ws(c) || is_delim(c) || !(33..=126).contains(&c) {
                    out.extend_from_slice(format!("#{c:02X}").as_bytes());
                } else {
                    out.push(c);
                }
            }
        }
        Obj::Str(s) => {
            out.push(b'(');
            for &c in s {
                match c {
                    b'(' | b')' | b'\\' => out.extend_from_slice(&[b'\\', c]),
                    b'\r' => out.extend_from_slice(b"\\r"),
                    _ => out.push(c),
                }
            }
            out.push(b')');
        }
        Obj::Array(a) => {
            out.push(b'[');
            for (i, item) in a.iter().enumerate() {
                if i > 0 {
                    out.push(b' ');
                }
                serialize(item, out);
            }
            out.push(b']');
        }
        Obj::Dict(d) => dict(d, out),
        Obj::Stream(d, data) => {
            let mut d = d.clone();
            dict_set(&mut d, "Length", Obj::Int(data.len() as i64));
            dict(&d, out);
            out.extend_from_slice(b"\nstream\n");
            out.extend_from_slice(data);
            out.extend_from_slice(b"\nendstream");
        }
        Obj::Ref(n) => out.extend_from_slice(format!("{n} 0 R").as_bytes()),
    }
}

fn name(n: &str) -> Obj {
    Obj::Name(n.as_bytes().to_vec())
}

fn real(v: f64) -> Obj {
    Obj::Real(format!("{v:.2}").into_bytes())
}

fn entries(pairs: &[(&str, Obj)]) -> Dict {
    pairs.iter().map(|(k, v)| (k.as_bytes().to_vec(), v.clone())).collect()
}

/// A picture for a page of its own.
pub(super) enum Picture<'a> {
    /// A JPEG file's bytes (three colours), put in as they are.
    Jpeg(&'a [u8]),
    /// Straight BGRA: stored as colours plus a see-through mask.
    Bgra(&'a [u8]),
}

/// A new PDF being put together.
pub(super) struct Builder {
    out: Vec<u8>,
    /// Where each object starts (0: not written yet). Object 1 is the catalog, 2 the list of pages.
    offsets: Vec<usize>,
    kids: Vec<u32>,
}

impl Builder {
    pub(super) fn new() -> Builder {
        Builder { out: b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec(), offsets: vec![0; 3], kids: Vec::new() }
    }

    pub(super) fn page_count(&self) -> usize {
        self.kids.len()
    }

    fn alloc(&mut self) -> u32 {
        self.offsets.push(0);
        (self.offsets.len() - 1) as u32
    }

    fn write(&mut self, num: u32, obj: &Obj) {
        self.offsets[num as usize] = self.out.len();
        self.out.extend_from_slice(format!("{num} 0 obj\n").as_bytes());
        serialize(obj, &mut self.out);
        self.out.extend_from_slice(b"\nendobj\n");
    }

    fn add(&mut self, obj: &Obj) -> u32 {
        let num = self.alloc();
        self.write(num, obj);
        num
    }

    /// Copies `pages` of `doc` (with everything they use) to the end of this document, each turned by `turn_by`
    /// degrees more. Links to pages that don't come along are dropped.
    pub(super) fn add_pages(&mut self, doc: &Doc, pages: &[Page], turn_by: i64) {
        let mut memo: HashMap<u32, u32> = HashMap::new();
        for page in pages {
            let num = self.alloc();
            memo.insert(page.num, num);
            self.kids.push(num);
        }
        let mut queue: Vec<(u32, u32)> = Vec::new();
        for page in pages {
            let Some(source) = doc.get(page.num) else { continue };
            let mut dict = source.dict().cloned().unwrap_or_default();
            dict.retain(|(k, _)| k != b"Parent");
            for (k, v) in &page.inherited {
                if !dict.iter().any(|(have, _)| have == k) {
                    dict.push((k.clone(), v.clone()));
                }
            }
            if turn_by != 0 {
                let now = dict_get(&dict, "Rotate").and_then(|r| doc.resolve(r)).and_then(|r| r.int()).unwrap_or(0);
                dict_set(&mut dict, "Rotate", Obj::Int((now + turn_by).rem_euclid(360)));
            }
            dict_set(&mut dict, "Type", name("Page"));
            let mut copy = self.rewrite(&Obj::Dict(dict), doc, &mut memo, &mut queue, 0);
            if let Obj::Dict(d) = &mut copy {
                d.push((b"Parent".to_vec(), Obj::Ref(2)));
            }
            self.write(memo[&page.num], &copy);
            while let Some((from, to)) = queue.pop() {
                let obj = doc.get(from).map_or(Obj::Null, |o| self.rewrite(&o, doc, &mut memo, &mut queue, 0));
                self.write(to, &obj);
            }
        }
    }

    /// `obj` with every reference pointing at this document's copy (queued to be copied when it's new).
    fn rewrite(&mut self, obj: &Obj, doc: &Doc, memo: &mut HashMap<u32, u32>, queue: &mut Vec<(u32, u32)>, depth: u32) -> Obj {
        if depth > 120 {
            return Obj::Null;
        }
        let mut dict = |d: &Dict, me: &mut Builder| d.iter().map(|(k, v)| (k.clone(), me.rewrite(v, doc, memo, queue, depth + 1))).collect::<Dict>();
        match obj {
            Obj::Ref(n) => {
                if let Some(&have) = memo.get(n) {
                    return Obj::Ref(have);
                }
                match doc.get(*n) {
                    // (another page, or the tree above: it would drag the whole document along)
                    Some(target) if !doc.is_tree_node(&target) => {
                        let num = self.alloc();
                        memo.insert(*n, num);
                        queue.push((*n, num));
                        Obj::Ref(num)
                    }
                    _ => Obj::Null,
                }
            }
            Obj::Array(a) => Obj::Array(a.iter().map(|v| self.rewrite(v, doc, memo, queue, depth + 1)).collect()),
            Obj::Dict(d) => Obj::Dict(dict(d, self)),
            Obj::Stream(d, data) => Obj::Stream(dict(d, self), data.clone()),
            other => other.clone(),
        }
    }

    /// A page that is this picture, `w` × `h` pixels shown at 150 dots an inch (a phone photo makes a page about A4).
    pub(super) fn add_picture(&mut self, w: u32, h: u32, picture: Picture) {
        let (pw, ph) = (f64::from(w) * 72.0 / 150.0, f64::from(h) * 72.0 / 150.0);
        let mut image = entries(&[("Type", name("XObject")), ("Subtype", name("Image")), ("Width", Obj::Int(w.into())), ("Height", Obj::Int(h.into())), ("BitsPerComponent", Obj::Int(8))]);
        let data = match picture {
            Picture::Jpeg(jpeg) => {
                image.extend(entries(&[("ColorSpace", name("DeviceRGB")), ("Filter", name("DCTDecode"))]));
                jpeg.to_vec()
            }
            Picture::Bgra(bgra) => {
                let alpha: Vec<u8> = bgra.chunks_exact(4).map(|p| p[3]).collect();
                let mut mask = image.clone();
                mask.extend(entries(&[("ColorSpace", name("DeviceGray")), ("Filter", name("FlateDecode"))]));
                let mask = self.add(&Obj::Stream(mask, miniz_oxide::deflate::compress_to_vec_zlib(&alpha, 6)));
                image.extend(entries(&[("ColorSpace", name("DeviceRGB")), ("Filter", name("FlateDecode")), ("SMask", Obj::Ref(mask))]));
                let rgb: Vec<u8> = bgra.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
                miniz_oxide::deflate::compress_to_vec_zlib(&rgb, 6)
            }
        };
        let image = self.add(&Obj::Stream(image, data));
        let content = self.add(&Obj::Stream(Dict::new(), format!("q {pw:.2} 0 0 {ph:.2} 0 0 cm /Im0 Do Q").into_bytes()));
        let page = entries(&[
            ("Type", name("Page")),
            ("Parent", Obj::Ref(2)),
            ("MediaBox", Obj::Array(vec![Obj::Int(0), Obj::Int(0), real(pw), real(ph)])),
            ("Resources", Obj::Dict(entries(&[("XObject", Obj::Dict(entries(&[("Im0", Obj::Ref(image))])))]))),
            ("Contents", Obj::Ref(content)),
        ]);
        let page = self.add(&Obj::Dict(page));
        self.kids.push(page);
    }

    /// The finished file.
    pub(super) fn finish(mut self) -> Vec<u8> {
        self.write(1, &Obj::Dict(entries(&[("Type", name("Catalog")), ("Pages", Obj::Ref(2))])));
        let kids = Obj::Array(self.kids.iter().map(|&k| Obj::Ref(k)).collect());
        self.write(2, &Obj::Dict(entries(&[("Type", name("Pages")), ("Kids", kids), ("Count", Obj::Int(self.kids.len() as i64))])));
        let table = self.out.len();
        let mut tail = format!("xref\n0 {}\n0000000000 65535 f \n", self.offsets.len());
        for &at in &self.offsets[1..] {
            // (a number set aside but never written reads as a free one)
            tail += &if at == 0 { "0000000000 65535 f \n".to_string() } else { format!("{at:010} 00000 n \n") };
        }
        tail += &format!("trailer\n<</Size {} /Root 1 0 R>>\nstartxref\n{table}\n%%EOF\n", self.offsets.len());
        self.out.extend_from_slice(tail.as_bytes());
        self.out
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// A classic PDF out of object bodies (object 1 is the first), its table and trailer written properly.
    pub(in crate::toolbox) fn classic(objects: &[&str], trailer_extra: &str) -> Vec<u8> {
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (i, body) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", i + 1).as_bytes());
        }
        let table = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
        for at in offsets {
            out.extend_from_slice(format!("{at:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R {trailer_extra} >>\nstartxref\n{table}\n%%EOF\n", objects.len() + 1).as_bytes());
        out
    }

    /// Three pages: the paper size and a quarter turn come from the tree; page 2 has its own turn and a link to
    /// page 3; all share one font; the contents of page 1 say their length in another object.
    pub(in crate::toolbox) fn three_pages() -> Vec<u8> {
        classic(
            &[
                "<< /Type /Catalog /Pages 2 0 R >>",
                "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 3 /MediaBox [0 0 300 400] /Rotate 90 /Resources << /Font << /F1 9 0 R >> >> >>",
                "<< /Type /Page /Parent 2 0 R /Contents 6 0 R >>",
                "<< /Type /Pages /Parent 2 0 R /Kids [5 0 R 7 0 R] /Count 2 >>",
                "<< /Type /Page /Parent 4 0 R /Rotate 180 /Contents 8 0 R /Annots [<< /Type /Annot /Subtype /Link /Rect [0 0 9 9] /Dest [7 0 R /Fit] /Contents (to \\(page\\) three) >>] >>",
                "<< /Length 10 0 R >>\nstream\nBT /F1 12 Tf (one) Tj ET\nendstream",
                "<< /Type /Page /Parent 4 0 R /MediaBox [0 0 100.5 200] /Contents 8 0 R >>",
                "<< /Length 3 >>\nstream\nq Q\nendstream",
                "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica#20Bold >>",
                "24",
            ],
            "",
        )
    }

    fn page_dicts(pdf: &[u8]) -> Vec<Dict> {
        let doc = Doc::open(pdf.to_vec()).unwrap();
        doc.pages().unwrap().iter().map(|p| doc.get(p.num).unwrap().dict().unwrap().clone()).collect()
    }

    #[test]
    fn reads_objects() {
        let mut p = Parser { b: b"<< /A#20B [1 -2 3.50 (a\\(b\\)\\101\\n) <4a4B5> true null 7 0 R] /C << /D /E >> >> rest", at: 0 };
        let Some(Obj::Dict(d)) = p.object(0) else { panic!() };
        assert_eq!(d[0].0, b"A B");
        assert_eq!(
            d[0].1,
            Obj::Array(vec![Obj::Int(1), Obj::Int(-2), Obj::Real(b"3.50".to_vec()), Obj::Str(b"a(b)A\n".to_vec()), Obj::Str(vec![0x4A, 0x4B, 0x50]), Obj::Bool(true), Obj::Null, Obj::Ref(7)])
        );
        assert_eq!(dict_get(&d, "C"), Some(&Obj::Dict(vec![(b"D".to_vec(), name("E"))])));
        // written out and read back, it's the same
        let mut out = Vec::new();
        serialize(&Obj::Dict(d.clone()), &mut out);
        assert_eq!(Parser { b: &out, at: 0 }.object(0), Some(Obj::Dict(d)));
        for broken in [&b"<< /A"[..], b"[1 2", b"(never closed", b"<zz>", b"word", b""] {
            assert_eq!(Parser { b: broken, at: 0 }.object(0), None);
        }
        let deep = "[".repeat(5000);
        assert_eq!(Parser { b: deep.as_bytes(), at: 0 }.object(0), None, "no stack overflow");
    }

    #[test]
    fn finds_pages_and_what_they_inherit() {
        let doc = Doc::open(three_pages()).unwrap();
        let pages = doc.pages().unwrap();
        assert_eq!(pages.iter().map(|p| p.num).collect::<Vec<_>>(), [3, 5, 7]);
        assert_eq!(dict_get(&pages[2].inherited, "Rotate"), Some(&Obj::Int(90)));
        let Some(Obj::Stream(_, data)) = doc.get(6).as_deref().cloned() else { panic!() };
        assert_eq!(data, b"BT /F1 12 Tf (one) Tj ET", "a length kept in another object");
    }

    #[test]
    fn takes_pages_out_turned() {
        let doc = Doc::open(three_pages()).unwrap();
        let pages = doc.pages().unwrap();
        // all three, a quarter turn more
        let mut b = Builder::new();
        b.add_pages(&doc, &pages, 90);
        let made = b.finish();
        let dicts = page_dicts(&made);
        assert_eq!(dicts.iter().map(|d| dict_get(d, "Rotate").cloned()).collect::<Vec<_>>(), [Some(Obj::Int(180)), Some(Obj::Int(270)), Some(Obj::Int(180))]);
        assert_eq!(dict_get(&dicts[0], "MediaBox"), Some(&Obj::Array(vec![Obj::Int(0), Obj::Int(0), Obj::Int(300), Obj::Int(400)])));
        assert_eq!(dict_get(&dicts[2], "MediaBox"), Some(&Obj::Array(vec![Obj::Int(0), Obj::Int(0), Obj::Real(b"100.5".to_vec()), Obj::Int(200)])));
        let copy = Doc::open(made.clone()).unwrap();
        // the link on page 2 still points at page 3, and the font was copied once
        let Some(Obj::Array(annots)) = dict_get(&dicts[1], "Annots") else { panic!() };
        let Some(Obj::Array(dest)) = dict_get(annots[0].dict().unwrap(), "Dest") else { panic!() };
        assert_eq!(dest[0], Obj::Ref(copy.pages().unwrap()[2].num));
        assert_eq!(dict_get(annots[0].dict().unwrap(), "Contents"), Some(&Obj::Str(b"to (page) three".to_vec())));
        assert_eq!(made.windows(15).filter(|w| w == b"/Helvetica#20Bo").count(), 1);
        assert_eq!(made.windows(8).filter(|w| w == b"(one) Tj").count(), 1);

        // page 2 alone: the link to a page that didn't come is dropped, nothing of the other pages comes along
        let mut b = Builder::new();
        b.add_pages(&doc, &pages[1..2], 0);
        let made = b.finish();
        let dicts = page_dicts(&made);
        assert_eq!(dicts.len(), 1);
        assert_eq!(dict_get(&dicts[0], "Rotate"), Some(&Obj::Int(180)), "its own turn, kept");
        let Some(Obj::Array(annots)) = dict_get(&dicts[0], "Annots") else { panic!() };
        let Some(Obj::Array(dest)) = dict_get(annots[0].dict().unwrap(), "Dest") else { panic!() };
        assert_eq!(dest[0], Obj::Null);
        assert!(!made.windows(8).any(|w| w == b"(one) Tj") && made.windows(9).any(|w| w == b"Helvetica"));

        // two documents into one
        let mut b = Builder::new();
        b.add_pages(&doc, &pages, 0);
        b.add_pages(&doc, &pages[..1], 0);
        assert_eq!(b.page_count(), 4);
        assert_eq!(page_dicts(&b.finish()).len(), 4);
    }

    #[test]
    fn reads_packed_tables_and_object_streams() {
        // objects 1 to 3 inside an object stream (4), the table itself a packed stream (5) with row filters
        let bodies = ["<< /Type /Catalog /Pages 2 0 R >>", "<< /Type /Pages /Kids [3 0 R] /Count 1 >>", "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 10 20] >>"];
        let mut index = String::new();
        let mut packed = String::new();
        for (i, body) in bodies.iter().enumerate() {
            index += &format!("{} {} ", i + 1, packed.len());
            packed += body;
            packed.push(' ');
        }
        let stm = miniz_oxide::deflate::compress_to_vec_zlib(format!("{index}{packed}").as_bytes(), 6);
        let mut out = b"%PDF-1.5\n".to_vec();
        let stm_at = out.len();
        out.extend_from_slice(format!("4 0 obj\n<< /Type /ObjStm /N 3 /First {} /Filter /FlateDecode /Length {} >>\nstream\n", index.len(), stm.len()).as_bytes());
        out.extend_from_slice(&stm);
        out.extend_from_slice(b"\nendstream\nendobj\n");
        let table_at = out.len();
        // rows of (kind, 2 bytes, 1 byte), each written with the "up" filter
        let rows: Vec<[u8; 4]> = vec![[0, 0, 0, 0], [2, 0, 4, 0], [2, 0, 4, 1], [2, 0, 4, 2], [1, (stm_at >> 8) as u8, stm_at as u8, 0], [1, (table_at >> 8) as u8, table_at as u8, 0]];
        let mut filtered = Vec::new();
        let mut above = [0u8; 4];
        for row in &rows {
            filtered.push(2);
            filtered.extend(row.iter().zip(above).map(|(v, up)| v.wrapping_sub(up)));
            above = *row;
        }
        let table = miniz_oxide::deflate::compress_to_vec_zlib(&filtered, 6);
        out.extend_from_slice(format!("5 0 obj\n<< /Type /XRef /Size 6 /W [1 2 1] /Root 1 0 R /Filter [/FlateDecode] /DecodeParms << /Predictor 12 /Columns 4 >> /Length {} >>\nstream\n", table.len()).as_bytes());
        out.extend_from_slice(&table);
        out.extend_from_slice(format!("\nendstream\nendobj\nstartxref\n{table_at}\n%%EOF\n").as_bytes());

        let doc = Doc::open(out.clone()).unwrap();
        assert_eq!(doc.pages().unwrap().iter().map(|p| p.num).collect::<Vec<_>>(), [3]);
        let mut b = Builder::new();
        b.add_pages(&doc, &doc.pages().unwrap(), 270);
        assert_eq!(dict_get(&page_dicts(&b.finish())[0], "Rotate"), Some(&Obj::Int(270)));

        // the same file with its "startxref" pointing nowhere: found object by object
        let at = find_last(&out, b"startxref").unwrap();
        out.truncate(at);
        out.extend_from_slice(b"startxref\n999999\n%%EOF\n");
        assert_eq!(Doc::open(out).unwrap().pages().unwrap().len(), 1);
    }

    #[test]
    fn mends_broken_files_and_refuses_locked_ones() {
        // a wrong table and a wrong stream length
        let mut pdf = String::from_utf8(three_pages()).unwrap().replace("/Length 3 >>", "/Length 999 >>");
        let table = pdf.find("xref\n").unwrap();
        pdf.insert_str(table - 30, "% junk that moves everything after it\n");
        let doc = Doc::open(pdf.into_bytes()).unwrap();
        assert_eq!(doc.pages().unwrap().len(), 3);
        let Some(Obj::Stream(_, data)) = doc.get(8).as_deref().cloned() else { panic!() };
        assert_eq!(data, b"q Q");

        let locked = classic(&["<< /Type /Catalog /Pages 2 0 R >>", "<< /Type /Pages /Kids [3 0 R] /Count 1 >>", "<< /Type /Page /Parent 2 0 R >>", "<< /Filter /Standard /V 1 >>"], "/Encrypt 4 0 R");
        assert_eq!(Doc::open(locked).err(), Some(PdfError::Password));
        for bad in [&b""[..], b"hello", b"%PDF-1.4\nnothing in here", b"%PDF-1.4\n1 0 obj\n<< /Type /Catalog /Pages 1 0 R >>\nendobj\n"] {
            assert_eq!(Doc::open(bad.to_vec()).err(), Some(PdfError::Unreadable));
        }
        // a page tree that loops ends
        let looped = classic(&["<< /Type /Catalog /Pages 2 0 R >>", "<< /Type /Pages /Kids [2 0 R 3 0 R] /Count 1 >>", "<< /Type /Page /Parent 2 0 R >>"], "");
        assert_eq!(Doc::open(looped).unwrap().pages().unwrap().len(), 1);
    }

    #[test]
    fn makes_pages_out_of_pictures() {
        let mut b = Builder::new();
        b.add_picture(300, 150, Picture::Jpeg(&[0xFF, 0xD8, 1, 2, 3, 0xFF, 0xD9]));
        b.add_picture(2, 1, Picture::Bgra(&[10, 20, 30, 255, 40, 50, 60, 0]));
        let made = b.finish();
        let doc = Doc::open(made).unwrap();
        let pages = doc.pages().unwrap();
        assert_eq!(pages.len(), 2);
        let image_of = |num: u32| {
            let page = doc.get(num).unwrap();
            let Some(Obj::Dict(res)) = dict_get(page.dict().unwrap(), "Resources") else { panic!() };
            let Some(Obj::Dict(x)) = dict_get(res, "XObject") else { panic!() };
            doc.resolve(dict_get(x, "Im0").unwrap()).unwrap()
        };
        let first = doc.get(pages[0].num).unwrap();
        assert_eq!(dict_get(first.dict().unwrap(), "MediaBox"), Some(&Obj::Array(vec![Obj::Int(0), Obj::Int(0), Obj::Real(b"144.00".to_vec()), Obj::Real(b"72.00".to_vec())])));
        let Obj::Stream(d, data) = &*image_of(pages[0].num) else { panic!() };
        assert!(dict_get(d, "Filter").unwrap().is_name("DCTDecode") && data == &[0xFF, 0xD8, 1, 2, 3, 0xFF, 0xD9] && dict_get(d, "Length") == Some(&Obj::Int(7)));
        let image = image_of(pages[1].num);
        assert_eq!(unpack(&image).unwrap(), [30, 20, 10, 60, 50, 40], "red, green, blue");
        let mask = doc.resolve(dict_get(image.dict().unwrap(), "SMask").unwrap()).unwrap();
        assert_eq!(unpack(&mask).unwrap(), [255, 0]);
    }
}
