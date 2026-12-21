//! Reads the text of a PDF (in place of Pixo 2's PdfPig): the cross-reference table or stream (and a rebuild by
//! scanning when it's broken), object streams, the usual filters (Flate, LZW, ASCII85, ASCIIHex, RunLength, with PNG
//! predictors), the page tree, and each page's text operators with its fonts' ToUnicode maps and encodings. Words and
//! lines are put back from where the text was drawn.
//!
//! A protected (encrypted) file is an error that says so; a page whose letters can't be mapped to characters gives
//! no text (the caller has Windows read it as a picture) rather than garbage.
//! Bounded for hostile files: sizes, depths, counts and total work are all capped; nothing panics.

use crate::text::CP1252_HIGH;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

const STREAM_MAX: usize = 64 << 20; // one stream, decoded
const WORK_MAX: usize = 768 << 20; // all streams decoded for one document
const OBJECTS_MAX: usize = 4_000_000; // values parsed for one document
const PAGES_MAX: usize = 20_000;
const PAGE_TEXT_MAX: usize = 400_000;
const OPS_MAX: usize = 3_000_000; // operators run for one page

// ───────────────────────────── values ─────────────────────────────

#[derive(Clone, Debug, PartialEq)]
enum Obj {
    Null,
    Bool(bool),
    Num(f64),
    Name(String),
    Str(Vec<u8>),
    Arr(Vec<Obj>),
    Dict(Dict),
    Ref(u32),
    /// Its dictionary and where its bytes are in the file.
    Stream(Dict, usize, usize),
}

type Dict = Vec<(String, Obj)>;

fn get<'a>(d: &'a Dict, key: &str) -> &'a Obj {
    d.iter().find(|(k, _)| k == key).map_or(&Obj::Null, |(_, v)| v)
}

impl Obj {
    fn num(&self) -> Option<f64> {
        match self {
            Obj::Num(n) => Some(*n),
            _ => None,
        }
    }

    fn int(&self) -> Option<i64> {
        self.num().filter(|n| n.is_finite()).map(|n| n as i64)
    }

    fn name(&self) -> Option<&str> {
        match self {
            Obj::Name(n) => Some(n),
            _ => None,
        }
    }

    fn dict(&self) -> Option<&Dict> {
        match self {
            Obj::Dict(d) | Obj::Stream(d, _, _) => Some(d),
            _ => None,
        }
    }

    fn arr(&self) -> &[Obj] {
        match self {
            Obj::Arr(a) => a,
            _ => &[],
        }
    }
}

// ───────────────────────────── the lexer ─────────────────────────────

fn is_space(b: u8) -> bool {
    matches!(b, 0 | 9 | 10 | 12 | 13 | 32)
}

fn is_delim(b: u8) -> bool {
    matches!(b, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

enum Tok {
    Obj(Obj),
    /// An operator or keyword (`Tj`, `obj`, `stream`…).
    Word(Vec<u8>),
    End,
}

struct Lex<'a> {
    d: &'a [u8],
    i: usize,
    /// Values still allowed (shared by the whole document).
    budget: &'a std::cell::Cell<usize>,
}

impl<'a> Lex<'a> {
    fn skip_space(&mut self) {
        while let Some(&b) = self.d.get(self.i) {
            if is_space(b) {
                self.i += 1;
            } else if b == b'%' {
                while self.d.get(self.i).is_some_and(|&b| b != b'\n' && b != b'\r') {
                    self.i += 1;
                }
            } else {
                break;
            }
        }
    }

    fn spend(&self) -> bool {
        let left = self.budget.get();
        self.budget.set(left.saturating_sub(1));
        left > 0
    }

    fn next(&mut self, depth: u32) -> Tok {
        self.skip_space();
        let Some(&b) = self.d.get(self.i) else { return Tok::End };
        if !self.spend() {
            self.i = self.d.len();
            return Tok::End;
        }
        match b {
            b'/' => {
                self.i += 1;
                let mut name = Vec::new();
                let d = self.d;
                while let Some(&c) = d.get(self.i).filter(|&&c| !is_space(c) && !is_delim(c)) {
                    let hex = |at: usize| d.get(at).and_then(|&h| (h as char).to_digit(16));
                    match (c, hex(self.i + 1), hex(self.i + 2)) {
                        (b'#', Some(h), Some(l)) => {
                            name.push((h * 16 + l) as u8);
                            self.i += 3;
                        }
                        _ => {
                            name.push(c);
                            self.i += 1;
                        }
                    }
                }
                Tok::Obj(Obj::Name(String::from_utf8_lossy(&name).into_owned()))
            }
            b'(' => Tok::Obj(Obj::Str(self.literal_string())),
            b'<' if self.d.get(self.i + 1) == Some(&b'<') => {
                self.i += 2;
                let mut dict = Dict::new();
                if depth > 60 {
                    return Tok::Obj(Obj::Null);
                }
                loop {
                    self.skip_space();
                    if self.d.get(self.i..self.i + 2) == Some(b">>") {
                        self.i += 2;
                        break;
                    }
                    match self.next(depth + 1) {
                        Tok::Obj(Obj::Name(key)) => match self.value(depth + 1) {
                            Some(v) => dict.push((key, v)),
                            None => break,
                        },
                        Tok::End => break,
                        _ => {} // (not a key: skipped)
                    }
                }
                Tok::Obj(Obj::Dict(dict))
            }
            b'<' => {
                self.i += 1;
                let mut out = Vec::new();
                let mut high = None;
                while let Some(&c) = self.d.get(self.i) {
                    self.i += 1;
                    if c == b'>' {
                        break;
                    }
                    if let Some(v) = (c as char).to_digit(16) {
                        match high.take() {
                            Some(h) => out.push((h * 16 + v) as u8),
                            None => high = Some(v),
                        }
                    }
                }
                if let Some(h) = high {
                    out.push((h * 16) as u8);
                }
                Tok::Obj(Obj::Str(out))
            }
            b'[' => {
                self.i += 1;
                let mut arr = Vec::new();
                if depth > 60 {
                    return Tok::Obj(Obj::Null);
                }
                loop {
                    self.skip_space();
                    if self.d.get(self.i) == Some(&b']') {
                        self.i += 1;
                        break;
                    }
                    match self.value(depth + 1) {
                        Some(v) => arr.push(v),
                        None => break,
                    }
                }
                Tok::Obj(Obj::Arr(arr))
            }
            b'+' | b'-' | b'.' | b'0'..=b'9' => {
                let start = self.i;
                self.i += 1;
                while self.d.get(self.i).is_some_and(|&c| c.is_ascii_digit() || c == b'.' || c == b'-') {
                    self.i += 1;
                }
                let text = std::str::from_utf8(&self.d[start..self.i]).unwrap_or("0");
                let n: f64 = text.parse().unwrap_or(0.0);
                // `12 0 R`: a reference
                if depth < 100 && n >= 0.0 && n.fract() == 0.0 && !text.contains('.') {
                    let save = self.i;
                    if let Some(gen_end) = self.digits_then(b'R') {
                        self.i = gen_end;
                        return Tok::Obj(Obj::Ref(n as u32));
                    }
                    self.i = save;
                }
                Tok::Obj(Obj::Num(n))
            }
            b')' | b'>' | b']' | b'{' | b'}' => {
                self.i += 1; // (a stray closer: skipped)
                Tok::Word(vec![b])
            }
            _ => {
                let start = self.i;
                while self.d.get(self.i).is_some_and(|&c| !is_space(c) && !is_delim(c)) {
                    self.i += 1;
                }
                if self.i == start {
                    self.i += 1;
                }
                let word = &self.d[start..self.i];
                Tok::Obj(match word {
                    b"true" => Obj::Bool(true),
                    b"false" => Obj::Bool(false),
                    b"null" => Obj::Null,
                    _ => return Tok::Word(word.to_vec()),
                })
            }
        }
    }

    /// After a whole number: spaces, digits, spaces, then `word` on its own. The place just after it.
    fn digits_then(&self, word: u8) -> Option<usize> {
        let mut i = self.i;
        let spaces = |mut i: usize| {
            let from = i;
            while self.d.get(i).is_some_and(|&c| is_space(c)) {
                i += 1;
            }
            (i > from).then_some(i)
        };
        i = spaces(i)?;
        let from = i;
        while self.d.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        if i == from || i - from > 5 {
            return None;
        }
        i = spaces(i)?;
        (self.d.get(i) == Some(&word) && self.d.get(i + 1).is_none_or(|&c| is_space(c) || is_delim(c))).then_some(i + 1)
    }

    /// The next value; `None` at the end (or at a keyword, which is left out).
    fn value(&mut self, depth: u32) -> Option<Obj> {
        match self.next(depth) {
            Tok::Obj(o) => Some(o),
            Tok::Word(_) => Some(Obj::Null),
            Tok::End => None,
        }
    }

    fn literal_string(&mut self) -> Vec<u8> {
        self.i += 1;
        let mut out = Vec::new();
        let mut depth = 1;
        while let Some(&c) = self.d.get(self.i) {
            self.i += 1;
            match c {
                b'(' => {
                    depth += 1;
                    out.push(c);
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    out.push(c);
                }
                b'\\' => {
                    let Some(&e) = self.d.get(self.i) else { break };
                    self.i += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'0'..=b'7' => {
                            let mut v = (e - b'0') as u32;
                            for _ in 0..2 {
                                match self.d.get(self.i) {
                                    Some(&o @ b'0'..=b'7') => {
                                        v = v * 8 + (o - b'0') as u32;
                                        self.i += 1;
                                    }
                                    _ => break,
                                }
                            }
                            out.push(v as u8);
                        }
                        b'\r' => {
                            if self.d.get(self.i) == Some(&b'\n') {
                                self.i += 1;
                            }
                        }
                        b'\n' => {}
                        other => out.push(other),
                    }
                }
                c => out.push(c),
            }
        }
        out
    }
}

// ───────────────────────────── filters ─────────────────────────────

fn inflate(data: &[u8]) -> Vec<u8> {
    use miniz_oxide::inflate::{decompress_to_vec_with_limit, decompress_to_vec_zlib_with_limit};
    // (a stream cut short still gives what came before the cut)
    match decompress_to_vec_zlib_with_limit(data, STREAM_MAX) {
        Ok(out) => out,
        Err(e) if !e.output.is_empty() => e.output,
        Err(_) => decompress_to_vec_with_limit(data, STREAM_MAX).unwrap_or_else(|e| e.output),
    }
}

fn lzw(data: &[u8], early: bool) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    // each entry: where its bytes are in `out` (start, length); the first 258 are the bytes themselves and two marks
    let mut table: Vec<(usize, usize)> = Vec::with_capacity(4096);
    let (mut bits, mut acc, mut have) = (9u32, 0u32, 0u32);
    let mut prev: Option<(usize, usize)> = None;
    for &b in data {
        acc = (acc << 8) | b as u32;
        have += 8;
        while have >= bits {
            let code = ((acc >> (have - bits)) & ((1 << bits) - 1)) as usize;
            have -= bits;
            if code == 256 {
                table.clear();
                bits = 9;
                prev = None;
                continue;
            }
            if code == 257 || out.len() > STREAM_MAX {
                return out;
            }
            let start = out.len();
            if code < 256 {
                out.push(code as u8);
            } else if let Some(&(s, l)) = table.get(code - 258) {
                out.extend_from_within(s..s + l);
            } else if let (Some((s, l)), true) = (prev, code - 258 == table.len()) {
                out.extend_from_within(s..s + l);
                out.push(out[start]);
            } else {
                return out; // damaged
            }
            if let Some((s, l)) = prev {
                // the entry before + this one's first byte: they sit side by side in `out`
                if table.len() < 4096 - 258 {
                    table.push((s, l + 1));
                }
            }
            prev = Some((start, out.len() - start));
            let next = table.len() + 258 + usize::from(early);
            bits = match next {
                n if n >= 2048 => 12,
                n if n >= 1024 => 11,
                n if n >= 512 => 10,
                _ => 9,
            };
        }
    }
    out
}

fn ascii85(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut group = [0u32; 5];
    let mut n = 0;
    let body = data.strip_prefix(b"<~").unwrap_or(data);
    for &c in body {
        match c {
            b'~' => break,
            b'z' if n == 0 => out.extend_from_slice(&[0; 4]),
            b'!'..=b'u' => {
                group[n] = (c - b'!') as u32;
                n += 1;
                if n == 5 {
                    let v = group.iter().fold(0u32, |v, &g| v.wrapping_mul(85).wrapping_add(g));
                    out.extend_from_slice(&v.to_be_bytes());
                    n = 0;
                }
            }
            _ => {}
        }
    }
    if n > 1 {
        for g in group.iter_mut().skip(n) {
            *g = 84;
        }
        let v = group.iter().fold(0u32, |v, &g| v.wrapping_mul(85).wrapping_add(g));
        out.extend_from_slice(&v.to_be_bytes()[..n - 1]);
    }
    out
}

fn ascii_hex(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut high = None;
    for &c in data {
        if c == b'>' {
            break;
        }
        if let Some(v) = (c as char).to_digit(16) {
            match high.take() {
                Some(h) => out.push((h * 16 + v) as u8),
                None => high = Some(v),
            }
        }
    }
    if let Some(h) = high {
        out.push((h * 16) as u8);
    }
    out
}

fn run_length(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(&n) = data.get(i) {
        i += 1;
        match n {
            0..=127 => {
                let end = (i + n as usize + 1).min(data.len());
                out.extend_from_slice(&data[i..end]);
                i = end;
            }
            128 => break,
            _ => {
                let Some(&b) = data.get(i) else { break };
                out.extend(std::iter::repeat_n(b, 257 - n as usize));
                i += 1;
            }
        }
        if out.len() > STREAM_MAX {
            break;
        }
    }
    out
}

/// Undoes a PNG (10-15) or TIFF (2) predictor.
fn unpredict(data: Vec<u8>, parms: &Dict) -> Vec<u8> {
    let int = |key: &str, default: i64| get(parms, key).int().unwrap_or(default).clamp(1, 1 << 20) as usize;
    let predictor = get(parms, "Predictor").int().unwrap_or(1);
    if predictor < 2 {
        return data;
    }
    let (colors, bpc, columns) = (int("Colors", 1).min(32), int("BitsPerComponent", 8).min(16), int("Columns", 1));
    let bpp = (colors * bpc).div_ceil(8).max(1);
    let row_len = (columns * colors * bpc).div_ceil(8);
    if predictor == 2 {
        let mut data = data;
        if bpc == 8 {
            for row in data.chunks_mut(row_len) {
                for i in bpp..row.len() {
                    row[i] = row[i].wrapping_add(row[i - bpp]);
                }
            }
        }
        return data;
    }
    let mut out = Vec::with_capacity(data.len());
    let mut prior = vec![0u8; row_len];
    for row in data.chunks(row_len + 1) {
        let (kind, row) = (row[0], &row[1..]);
        let mut cur = vec![0u8; row_len];
        for i in 0..row.len().min(row_len) {
            let left = if i >= bpp { cur[i - bpp] } else { 0 } as i32;
            let up = prior[i] as i32;
            let up_left = if i >= bpp { prior[i - bpp] } else { 0 } as i32;
            let add = match kind {
                1 => left,
                2 => up,
                3 => (left + up) / 2,
                4 => {
                    let p = left + up - up_left;
                    let (pa, pb, pc) = ((p - left).abs(), (p - up).abs(), (p - up_left).abs());
                    if pa <= pb && pa <= pc {
                        left
                    } else if pb <= pc {
                        up
                    } else {
                        up_left
                    }
                }
                _ => 0,
            };
            cur[i] = row[i].wrapping_add(add as u8);
        }
        out.extend_from_slice(&cur);
        prior = cur;
    }
    out
}

// ───────────────────────────── the document ─────────────────────────────

#[derive(Clone, Copy, Debug)]
enum Where {
    At(usize),
    /// In an object stream: its number, and the index inside.
    In(u32, usize),
}

/// A PDF open for reading. Made by [`Pdf::open`]; holds the whole file.
pub struct Pdf {
    d: Vec<u8>,
    xref: HashMap<u32, Where>,
    trailer: Dict,
    cache: HashMap<u32, Obj>,
    /// Object streams, decoded: their bytes and where each object starts.
    packs: HashMap<u32, Rc<(Vec<u8>, Vec<(u32, usize)>)>>,
    fonts: HashMap<u32, Rc<Font>>,
    pages: Vec<Page>,
    budget: std::cell::Cell<usize>,
    work: usize,
}

struct Page {
    resources: Obj,
    contents: Obj,
}

fn find_last(d: &[u8], what: &[u8]) -> Option<usize> {
    d.windows(what.len()).rposition(|w| w == what)
}

fn find_from(d: &[u8], from: usize, what: &[u8]) -> Option<usize> {
    d.get(from..)?.windows(what.len()).position(|w| w == what).map(|i| i + from)
}

impl Pdf {
    /// Reads the file's structure and counts its pages (instant for a file already in memory; no text is read yet).
    /// An error for something that isn't a PDF, a damaged one, or one protected by a password.
    pub fn open(data: Vec<u8>) -> Result<Pdf, String> {
        // (some files have a few bytes before the header: offsets count from it)
        let head = find_from(&data[..data.len().min(1024)], 0, b"%PDF-").ok_or("not a PDF file")?;
        let data = if head > 0 { data[head..].to_vec() } else { data };
        let mut pdf = Pdf { d: data, xref: HashMap::new(), trailer: Dict::new(), cache: HashMap::new(), packs: HashMap::new(), fonts: HashMap::new(), pages: Vec::new(), budget: std::cell::Cell::new(OBJECTS_MAX), work: 0 };
        pdf.read_xref();
        if pdf.root().is_none() {
            pdf.rebuild();
        }
        if !matches!(get(&pdf.trailer, "Encrypt"), Obj::Null) {
            return Err("this PDF is protected (encrypted): its text can't be read".into());
        }
        let root = pdf.root().ok_or("the PDF is damaged (no catalog)")?;
        pdf.walk_pages(&root);
        if pdf.pages.is_empty() {
            // the table may point at the wrong places: once more from a scan of the file
            pdf.rebuild();
            if let Some(root) = pdf.root() {
                pdf.walk_pages(&root);
            }
        }
        if pdf.pages.is_empty() {
            return Err("the PDF is damaged (no pages)".into());
        }
        Ok(pdf)
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    fn root(&mut self) -> Option<Dict> {
        let root = get(&self.trailer, "Root").clone();
        self.resolve(&root).dict().filter(|d| !matches!(get(d, "Pages"), Obj::Null)).cloned()
    }

    fn lex_at(&self, at: usize) -> Lex<'_> {
        Lex { d: &self.d, i: at.min(self.d.len()), budget: &self.budget }
    }

    // ───────────── cross-references ─────────────

    fn read_xref(&mut self) {
        let tail = self.d.len().saturating_sub(2048);
        let Some(mark) = find_last(&self.d[tail..], b"startxref") else { return };
        let mut lex = self.lex_at(tail + mark + 9);
        let Some(mut at) = lex.value(0).and_then(|o| o.int()).map(|n| n as usize) else { return };
        let mut seen = HashSet::new();
        let mut queue = vec![at];
        while let Some(next) = queue.pop() {
            at = next;
            if at >= self.d.len() || !seen.insert(at) || seen.len() > 64 {
                continue;
            }
            let dict = if self.d[at..].starts_with(b"xref") { self.xref_table(at + 4) } else { self.xref_stream(at) };
            let Some(dict) = dict else { continue };
            // (older sections after newer ones: what's already known wins)
            if let Some(prev) = get(&dict, "Prev").int() {
                queue.push(prev as usize);
            }
            if let Some(hybrid) = get(&dict, "XRefStm").int() {
                queue.push(hybrid as usize);
            }
            for (k, v) in dict {
                if matches!(get(&self.trailer, &k), Obj::Null) {
                    self.trailer.push((k, v));
                }
            }
        }
    }

    fn xref_table(&mut self, at: usize) -> Option<Dict> {
        let mut lex = self.lex_at(at);
        let mut found = Vec::new();
        loop {
            match lex.next(0) {
                Tok::Obj(Obj::Num(start)) => {
                    let count = lex.value(0)?.int()?;
                    let mut n = start as i64;
                    for _ in 0..count.clamp(0, 10_000_000) {
                        let (offset, _gen) = (lex.value(0)?.int()?, lex.value(0)?);
                        let kind = lex.next(0);
                        if matches!(&kind, Tok::Word(w) if w == b"n") && offset > 0 && n >= 0 {
                            found.push((n as u32, offset as usize));
                        } else if !matches!(kind, Tok::Word(_)) {
                            return None;
                        }
                        n += 1;
                    }
                }
                Tok::Word(w) if w == b"trailer" => break,
                _ => return None,
            }
        }
        let trailer = lex.value(0)?.dict()?.clone();
        for (n, offset) in found {
            self.xref.entry(n).or_insert(Where::At(offset));
        }
        Some(trailer)
    }

    fn xref_stream(&mut self, at: usize) -> Option<Dict> {
        let (_, obj) = self.object_at(at)?;
        let Obj::Stream(dict, start, len) = &obj else { return None };
        if get(dict, "Type").name() != Some("XRef") {
            return None;
        }
        let data = self.decode(dict, *start, *len).ok()?;
        let w: Vec<usize> = get(dict, "W").arr().iter().map(|o| o.int().unwrap_or(0).clamp(0, 8) as usize).collect();
        if w.len() < 3 {
            return None;
        }
        let row = w[0] + w[1] + w[2];
        if row == 0 {
            return None;
        }
        let size = get(dict, "Size").int().unwrap_or(0);
        let index: Vec<i64> = match get(dict, "Index").arr() {
            [] => vec![0, size],
            a => a.iter().map(|o| o.int().unwrap_or(0)).collect(),
        };
        let mut rows = data.chunks_exact(row);
        for pair in index.chunks_exact(2) {
            for n in pair[0]..pair[0].saturating_add(pair[1].clamp(0, 10_000_000)) {
                let Some(r) = rows.next() else { break };
                let field = |from: usize, len: usize| r[from..from + len].iter().fold(0u64, |v, &b| (v << 8) | b as u64);
                let kind = if w[0] == 0 { 1 } else { field(0, w[0]) };
                let (a, b) = (field(w[0], w[1]), field(w[0] + w[1], w[2]));
                let place = match kind {
                    1 => Where::At(a as usize),
                    2 => Where::In(a as u32, b as usize),
                    _ => continue,
                };
                if let Ok(n) = u32::try_from(n) {
                    self.xref.entry(n).or_insert(place);
                }
            }
        }
        Some(dict.clone())
    }

    /// The table is missing or wrong: every `n g obj` in the file is found again (the last one of a number wins).
    fn rebuild(&mut self) {
        self.xref.clear();
        self.cache.clear();
        self.packs.clear();
        let d = std::mem::take(&mut self.d);
        let mut packs = Vec::new();
        let mut trailers = Vec::new();
        let mut at = 0;
        while let Some(found) = find_from(&d, at, b"obj") {
            at = found + 3;
            // back over "n g " before it
            let back = |mut i: usize, want: fn(u8) -> bool| {
                let end = i;
                while i > 0 && want(d[i - 1]) {
                    i -= 1;
                }
                (i < end).then_some(i)
            };
            let Some(start) = back(found, is_space).and_then(|i| back(i, |b| b.is_ascii_digit())).and_then(|i| back(i, is_space)).and_then(|i| back(i, |b| b.is_ascii_digit())) else { continue };
            if start > 0 && !is_space(d[start - 1]) {
                continue;
            }
            let Some(n) = std::str::from_utf8(&d[start..found]).ok().and_then(|t| t.split_ascii_whitespace().next()).and_then(|t| t.parse::<u32>().ok()) else { continue };
            self.xref.insert(n, Where::At(start));
            let peek = &d[at..d.len().min(at + 400)];
            if find_from(peek, 0, b"/ObjStm").is_some() {
                packs.push(n);
            }
            if find_from(peek, 0, b"/XRef").is_some() {
                trailers.push(start);
            }
        }
        let mut at = 0;
        let mut plain = Vec::new();
        while let Some(found) = find_from(&d, at, b"trailer") {
            at = found + 7;
            plain.push(at);
        }
        self.d = d;
        self.trailer.clear();
        // the newest trailer that names a catalog
        for at in plain.into_iter().rev() {
            if let Some(dict) = self.lex_at(at).value(0).and_then(|o| o.dict().cloned()).filter(|d| !matches!(get(d, "Root"), Obj::Null)) {
                self.trailer = dict;
                break;
            }
        }
        if self.trailer.is_empty() {
            for at in trailers.into_iter().rev() {
                if let Some((_, obj)) = self.object_at(at) {
                    if let Some(dict) = obj.dict().filter(|d| !matches!(get(d, "Root"), Obj::Null)) {
                        self.trailer = dict.clone();
                        break;
                    }
                }
            }
        }
        // what's packed inside object streams
        for n in packs {
            if let Some(pack) = self.pack(n) {
                for (i, &(inner, _)) in pack.1.iter().enumerate() {
                    self.xref.entry(inner).or_insert(Where::In(n, i));
                }
            }
        }
    }

    // ───────────── objects ─────────────

    /// The object written at `at` (`n g obj …`): its number and value.
    fn object_at(&self, at: usize) -> Option<(u32, Obj)> {
        let mut lex = self.lex_at(at);
        let n = lex.value(0)?.int()?;
        lex.value(0)?.int()?;
        if !matches!(lex.next(0), Tok::Word(w) if w == b"obj") {
            return None;
        }
        let value = lex.value(0)?;
        let Obj::Dict(dict) = value else { return Some((n as u32, value)) };
        lex.skip_space();
        if !self.d[lex.i..].starts_with(b"stream") {
            return Some((n as u32, Obj::Dict(dict)));
        }
        let mut start = lex.i + 6;
        if self.d.get(start) == Some(&b'\r') {
            start += 1;
        }
        if self.d.get(start) == Some(&b'\n') {
            start += 1;
        }
        // its length as written when that lands on "endstream", else up to the next "endstream"
        let written = match get(&dict, "Length") {
            Obj::Num(n) => Some(*n as usize),
            Obj::Ref(r) => match self.xref.get(r) {
                Some(&Where::At(a)) if a != at => self.object_at(a).and_then(|(_, o)| o.int()).map(|n| n as usize),
                _ => None,
            },
            _ => None,
        };
        let ends_there = |len: usize| start.checked_add(len).and_then(|end| self.d.get(end..)).is_some_and(|rest| rest.iter().skip_while(|&&b| is_space(b)).take(9).eq(b"endstream".iter()));
        let len = match written.filter(|&len| ends_there(len)) {
            Some(len) => len,
            None => find_from(&self.d, start, b"endstream").unwrap_or(self.d.len()) - start,
        };
        Some((n as u32, Obj::Stream(dict, start, len)))
    }

    fn object(&mut self, n: u32) -> Obj {
        if let Some(o) = self.cache.get(&n) {
            return o.clone();
        }
        let obj = match self.xref.get(&n).copied() {
            Some(Where::At(at)) => self.object_at(at).filter(|(found, _)| *found == n).map(|(_, o)| o),
            Some(Where::In(pack, index)) => self.pack(pack).and_then(|p| {
                let &(_, at) = p.1.get(index).filter(|(inner, _)| *inner == n).or_else(|| p.1.iter().find(|(inner, _)| *inner == n))?;
                Lex { d: &p.0, i: at.min(p.0.len()), budget: &self.budget }.value(0)
            }),
            None => None,
        }
        .unwrap_or(Obj::Null);
        if self.cache.len() < 200_000 {
            self.cache.insert(n, obj.clone());
        }
        obj
    }

    fn pack(&mut self, n: u32) -> Option<Rc<(Vec<u8>, Vec<(u32, usize)>)>> {
        if let Some(p) = self.packs.get(&n) {
            return Some(p.clone());
        }
        let Some(&Where::At(at)) = self.xref.get(&n) else { return None };
        let (_, Obj::Stream(dict, start, len)) = self.object_at(at)? else { return None };
        let data = self.decode(&dict, start, len).ok()?;
        let first = get(&dict, "First").int()?.max(0) as usize;
        let count = get(&dict, "N").int()?.clamp(0, 1_000_000);
        let mut index = Vec::new();
        {
            let mut lex = Lex { d: &data, i: 0, budget: &self.budget };
            for _ in 0..count {
                let (Some(inner), Some(offset)) = (lex.value(0).and_then(|o| o.int()), lex.value(0).and_then(|o| o.int())) else { break };
                index.push((inner as u32, first.saturating_add(offset.max(0) as usize)));
            }
        }
        let pack = Rc::new((data, index));
        self.packs.insert(n, pack.clone());
        Some(pack)
    }

    /// What a value stands for: itself, or the object it refers to.
    fn resolve(&mut self, o: &Obj) -> Obj {
        let mut o = o.clone();
        for _ in 0..16 {
            match o {
                Obj::Ref(n) => o = self.object(n),
                other => return other,
            }
        }
        Obj::Null
    }

    fn entry(&mut self, d: &Dict, key: &str) -> Obj {
        let v = get(d, key).clone();
        self.resolve(&v)
    }

    /// A stream's bytes with its filters undone.
    fn decode(&mut self, dict: &Dict, start: usize, len: usize) -> Result<Vec<u8>, String> {
        let raw = self.d.get(start..start.saturating_add(len)).ok_or("a stream runs past the end of the file")?.to_vec();
        let filter = self.entry(dict, "Filter");
        let parms = self.entry(dict, "DecodeParms");
        let filters: Vec<Obj> = match filter {
            Obj::Arr(a) => a,
            Obj::Null => Vec::new(),
            one => vec![one],
        };
        let mut data = raw;
        for (i, f) in filters.iter().enumerate() {
            let p = match &parms {
                Obj::Arr(a) => a.get(i).cloned().unwrap_or(Obj::Null),
                other => other.clone(),
            };
            let p = self.resolve(&p);
            let empty = Dict::new();
            let p = p.dict().unwrap_or(&empty);
            let name = self.resolve(f);
            data = match name.name().unwrap_or("") {
                "FlateDecode" | "Fl" => unpredict(inflate(&data), p),
                "LZWDecode" | "LZW" => unpredict(lzw(&data, get(p, "EarlyChange").int() != Some(0)), p),
                "ASCII85Decode" | "A85" => ascii85(&data),
                "ASCIIHexDecode" | "AHx" => ascii_hex(&data),
                "RunLengthDecode" | "RL" => run_length(&data),
                other => return Err(format!("a stream is packed in a way that isn't read ({other})")),
            };
            self.work += data.len();
            if self.work > WORK_MAX {
                return Err("the PDF is too large to read".into());
            }
        }
        Ok(data)
    }

    fn stream_bytes(&mut self, o: &Obj) -> Vec<u8> {
        match self.resolve(o) {
            Obj::Stream(dict, start, len) => self.decode(&dict, start, len).unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    // ───────────── pages ─────────────

    fn walk_pages(&mut self, root: &Dict) {
        self.pages.clear();
        let mut seen = HashSet::new();
        // (node, the resources it inherits); kids are pushed in reverse so they come out in order
        let mut stack = vec![(get(root, "Pages").clone(), Obj::Null)];
        while let Some((node, inherited)) = stack.pop() {
            if let Obj::Ref(n) = node {
                if !seen.insert(n) {
                    continue;
                }
            }
            let Some(dict) = self.resolve(&node).dict().cloned() else { continue };
            let own = self.entry(&dict, "Resources");
            let resources = if matches!(own, Obj::Null) { inherited } else { own };
            let kids = self.entry(&dict, "Kids");
            if get(&dict, "Type").name() == Some("Pages") || !kids.arr().is_empty() {
                if stack.len() + kids.arr().len() > PAGES_MAX * 2 {
                    break;
                }
                stack.extend(kids.arr().iter().rev().map(|k| (k.clone(), resources.clone())));
            } else {
                self.pages.push(Page { resources, contents: get(&dict, "Contents").clone() });
                if self.pages.len() >= PAGES_MAX {
                    break;
                }
            }
        }
    }

    /// The text of page `index` (0-based), words and lines put back in reading order. Empty when the page has no text
    /// or its letters can't be told (a scan, or fonts without a character map). Blocks for a large page.
    pub fn page_text(&mut self, index: usize) -> String {
        let Some(page) = self.pages.get(index) else { return String::new() };
        let (resources, contents) = (page.resources.clone(), page.contents.clone());
        let mut data = Vec::new();
        match self.resolve(&contents) {
            Obj::Arr(parts) => {
                for part in parts.iter().take(10_000) {
                    data.extend(self.stream_bytes(part));
                    data.push(b'\n');
                    if data.len() > STREAM_MAX {
                        break;
                    }
                }
            }
            _ => data = self.stream_bytes(&contents),
        }
        let mut run = Run { out: Builder::default(), ops: 0 };
        self.interpret(&data, &resources, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0], 0, &mut run);
        run.out.finish()
    }

    // ───────────── fonts ─────────────

    fn font(&mut self, resources: &Obj, name: &str) -> Rc<Font> {
        let res = self.resolve(resources);
        let fonts = res.dict().map(|d| self.entry(d, "Font")).unwrap_or(Obj::Null);
        let entry = fonts.dict().map(|d| get(d, name).clone()).unwrap_or(Obj::Null);
        let key = match entry {
            Obj::Ref(n) => Some(n),
            _ => None,
        };
        if let Some(f) = key.and_then(|k| self.fonts.get(&k)) {
            return f.clone();
        }
        let font = Rc::new(match self.resolve(&entry).dict() {
            Some(d) => self.load_font(&d.clone()),
            None => Font::default(),
        });
        if let Some(k) = key.filter(|_| self.fonts.len() < 5000) {
            self.fonts.insert(k, font.clone());
        }
        font
    }

    fn load_font(&mut self, d: &Dict) -> Font {
        let mut f = Font::default();
        let subtype = get(d, "Subtype").name().unwrap_or("").to_string();
        let base = self.entry(d, "BaseFont").name().unwrap_or("").to_string();
        let to_unicode = get(d, "ToUnicode").clone();
        if !matches!(to_unicode, Obj::Null) {
            let bytes = self.stream_bytes(&to_unicode);
            f.to_unicode = Some(CMap::parse(&bytes, &self.budget));
        }
        let encoding = self.entry(d, "Encoding");
        if subtype == "Type0" {
            f.wide = true;
            // a ready-made map whose codes are Unicode already
            let enc = encoding.name().unwrap_or("");
            f.ucs2 = enc.contains("UCS2") || enc.contains("UTF16");
            let kids = self.entry(d, "DescendantFonts");
            let child = kids.arr().first().cloned().unwrap_or(Obj::Null);
            if let Some(child) = self.resolve(&child).dict().cloned() {
                f.default_width = self.entry(&child, "DW").num().unwrap_or(1000.0);
                let w = self.entry(&child, "W");
                let w = w.arr();
                let mut i = 0;
                while i < w.len() && f.cid_widths.len() < 100_000 {
                    let Some(first) = w[i].int() else { break };
                    match self.resolve(&w[i + 1..].first().cloned().unwrap_or(Obj::Null)) {
                        Obj::Arr(list) => {
                            for (k, width) in list.iter().enumerate().take(70_000) {
                                f.cid_widths.insert((first + k as i64) as u32, width.num().unwrap_or(0.0));
                            }
                            i += 2;
                        }
                        Obj::Num(last) => {
                            let width = w.get(i + 2).and_then(Obj::num).unwrap_or(0.0);
                            for cid in first..=(last as i64).min(first + 70_000) {
                                f.cid_widths.insert(cid as u32, width);
                            }
                            i += 3;
                        }
                        _ => break,
                    }
                }
            }
            return f;
        }
        // one byte a letter: the font's own table, then what the file changes in it
        let symbolic = base.contains("Symbol") || base.contains("Dingbats") || base.contains("Wingdings");
        let (base_enc, differences) = match &encoding {
            Obj::Name(n) => (n.clone(), Obj::Null),
            Obj::Dict(e) => (self.entry(e, "BaseEncoding").name().unwrap_or("").to_string(), self.entry(e, "Differences")),
            _ => (String::new(), Obj::Null),
        };
        let mut table = match base_enc.as_str() {
            "WinAnsiEncoding" => win_ansi(),
            "MacRomanEncoding" => mac_roman(),
            "StandardEncoding" | "MacExpertEncoding" => standard(),
            _ if subtype == "TrueType" => win_ansi(),
            _ => standard(),
        };
        if symbolic && base_enc.is_empty() {
            table[0xB7] = '•';
        }
        let mut code = 0usize;
        for item in differences.arr() {
            match item {
                Obj::Num(n) => code = (*n as i64).clamp(0, 255) as usize,
                Obj::Name(glyph) => {
                    if code < 256 {
                        table[code] = glyph_char(glyph).unwrap_or('\0');
                    }
                    code += 1;
                }
                _ => {}
            }
        }
        f.table = Some(Box::new(table));
        f.first_char = self.entry(d, "FirstChar").int().unwrap_or(0).max(0) as usize;
        f.widths = self.entry(d, "Widths").arr().iter().take(256).map(|w| w.num().unwrap_or(0.0)).collect();
        let descriptor = self.entry(d, "FontDescriptor");
        f.default_width = descriptor.dict().and_then(|fd| get(fd, "MissingWidth").num()).unwrap_or(0.0);
        if f.widths.is_empty() {
            // one of the 14 built-in fonts: Courier is 0.6 em everywhere, the others are close to Arial
            f.builtin = Some(if base.contains("Courier") { Builtin::Mono } else if base.contains("Bold") { Builtin::Bold } else { Builtin::Regular });
        }
        f
    }

    // ───────────── a page's drawing ─────────────

    fn interpret(&mut self, data: &[u8], resources: &Obj, ctm: Matrix, depth: u32, run: &mut Run) {
        let budget = std::cell::Cell::new(OBJECTS_MAX);
        let mut lex = Lex { d: data, i: 0, budget: &budget };
        let mut stack: Vec<Obj> = Vec::new();
        let mut gs = Graphics { ctm, ..Graphics::default() };
        let mut saved: Vec<Graphics> = Vec::new();
        loop {
            let word = match lex.next(0) {
                Tok::End => break,
                Tok::Obj(o) => {
                    if stack.len() < 512 {
                        stack.push(o);
                    }
                    continue;
                }
                Tok::Word(w) => w,
            };
            run.ops += 1;
            if run.ops > OPS_MAX || run.out.text.len() > PAGE_TEXT_MAX {
                break;
            }
            let num = |i: usize| stack.get(i).and_then(Obj::num).unwrap_or(0.0);
            // the last `n` values, as numbers
            let last = |n: usize| -> Option<Vec<f64>> { stack.len().checked_sub(n).map(|from| stack[from..].iter().map(|o| o.num().unwrap_or(0.0)).collect()) };
            match &word[..] {
                b"q" => {
                    if saved.len() < 64 {
                        saved.push(gs.clone());
                    }
                }
                b"Q" => {
                    if let Some(g) = saved.pop() {
                        gs = g;
                    }
                }
                b"cm" => {
                    if let Some(m) = last(6) {
                        gs.ctm = mul(&[m[0], m[1], m[2], m[3], m[4], m[5]], &gs.ctm);
                    }
                }
                b"BT" => {
                    gs.tm = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
                    gs.tlm = gs.tm;
                }
                b"Tf" => {
                    if let (Some(Obj::Name(name)), Some(size)) = (stack.len().checked_sub(2).and_then(|i| stack.get(i)), stack.last().and_then(Obj::num)) {
                        gs.font = Some(self.font(resources, name));
                        gs.size = size;
                    }
                }
                b"Td" | b"TD" => {
                    if let Some(v) = last(2) {
                        if word == b"TD" {
                            gs.leading = -v[1];
                        }
                        gs.next_line(v[0], v[1]);
                    }
                }
                b"Tm" => {
                    if let Some(m) = last(6) {
                        gs.tm = [m[0], m[1], m[2], m[3], m[4], m[5]];
                        gs.tlm = gs.tm;
                    }
                }
                b"T*" => gs.next_line(0.0, -gs.leading),
                b"Tc" => gs.char_space = num(stack.len().saturating_sub(1)),
                b"Tw" => gs.word_space = num(stack.len().saturating_sub(1)),
                b"Tz" => gs.scale = num(stack.len().saturating_sub(1)) / 100.0,
                b"TL" => gs.leading = num(stack.len().saturating_sub(1)),
                b"Ts" => gs.rise = num(stack.len().saturating_sub(1)),
                b"Tj" | b"'" | b"\"" => {
                    if word != b"Tj" {
                        if word == b"\"" {
                            if let Some(v) = stack.len().checked_sub(3).map(|i| (num(i), num(i + 1))) {
                                (gs.word_space, gs.char_space) = v;
                            }
                        }
                        gs.next_line(0.0, -gs.leading);
                    }
                    if let Some(Obj::Str(s)) = stack.last() {
                        gs.show(s, &mut run.out);
                    }
                }
                b"TJ" => {
                    if let Some(Obj::Arr(parts)) = stack.last() {
                        for part in parts {
                            match part {
                                Obj::Str(s) => gs.show(s, &mut run.out),
                                Obj::Num(n) => gs.advance(-n / 1000.0 * gs.size * gs.scale),
                                _ => {}
                            }
                        }
                    }
                }
                b"Do" => {
                    if let (Some(Obj::Name(name)), true) = (stack.last(), depth < 6) {
                        let res = self.resolve(resources);
                        let xobjects = res.dict().map(|d| self.entry(d, "XObject")).unwrap_or(Obj::Null);
                        let form = xobjects.dict().map(|d| get(d, name).clone()).unwrap_or(Obj::Null);
                        if let Obj::Stream(dict, start, len) = self.resolve(&form) {
                            if get(&dict, "Subtype").name() == Some("Form") {
                                let m: Vec<f64> = self.entry(&dict, "Matrix").arr().iter().map(|o| o.num().unwrap_or(0.0)).collect();
                                let inner = if m.len() == 6 { mul(&[m[0], m[1], m[2], m[3], m[4], m[5]], &gs.ctm) } else { gs.ctm };
                                let own = self.entry(&dict, "Resources");
                                let res = if matches!(own, Obj::Null) { resources.clone() } else { own };
                                if let Ok(bytes) = self.decode(&dict, start, len) {
                                    self.interpret(&bytes, &res, inner, depth + 1, run);
                                }
                            }
                        }
                    }
                }
                b"BI" => {
                    // a picture written in the page: over its bytes to the `EI` that stands alone
                    let mut at = find_from(data, lex.i, b"ID").map_or(data.len(), |i| i + 2);
                    loop {
                        match find_from(data, at, b"EI") {
                            Some(e) if is_space(data[e - 1]) && data.get(e + 2).is_none_or(|&b| is_space(b)) => {
                                at = e + 2;
                                break;
                            }
                            Some(e) => at = e + 2,
                            None => {
                                at = data.len();
                                break;
                            }
                        }
                    }
                    lex.i = at;
                }
                _ => {}
            }
            stack.clear();
        }
    }
}

struct Run {
    out: Builder,
    ops: usize,
}

// ───────────────────────────── fonts ─────────────────────────────

#[derive(Clone, Copy)]
enum Builtin {
    Regular,
    Bold,
    Mono,
}

#[derive(Default)]
struct Font {
    /// Codes of more than one byte (a Type0 font).
    wide: bool,
    ucs2: bool,
    to_unicode: Option<CMap>,
    table: Option<Box<[char; 256]>>,
    first_char: usize,
    widths: Vec<f64>,
    cid_widths: HashMap<u32, f64>,
    default_width: f64,
    builtin: Option<Builtin>,
}

impl Font {
    /// The next letter of a string: how many bytes it takes, its code, its text (`None`: can't be told).
    fn letter(&self, s: &[u8]) -> (usize, u32, Option<String>) {
        let len = if self.wide { self.to_unicode.as_ref().and_then(|m| m.code_len(s)).unwrap_or(2).min(s.len()) } else { 1 };
        let code = s[..len].iter().fold(0u32, |v, &b| (v << 8) | b as u32);
        let mapped = self.to_unicode.as_ref().and_then(|m| m.get(code, len));
        let text = mapped.or_else(|| {
            if let Some(t) = &self.table {
                Some(t[(code & 0xFF) as usize]).filter(|&c| c != '\0').map(String::from)
            } else if self.ucs2 {
                char::from_u32(code).map(String::from)
            } else {
                None
            }
        });
        (len, code, text)
    }

    /// A letter's width, in em.
    fn width(&self, code: u32) -> f64 {
        if self.wide {
            return self.cid_widths.get(&code).copied().unwrap_or(self.default_width) / 1000.0;
        }
        let byte = (code & 0xFF) as usize;
        match self.builtin {
            Some(Builtin::Mono) => 0.6,
            Some(b) => {
                // (the built-in fonts' letters, by way of the character the code stands for)
                let c = self.table.as_ref().map_or('\0', |t| t[byte]);
                let ansi = crate::pdfw::ansi_bytes(c.encode_utf8(&mut [0; 4]));
                crate::pdfw::widths()[if matches!(b, Builtin::Bold) { 1 } else { 0 }][ansi.first().copied().unwrap_or(b'n') as usize]
            }
            None => byte.checked_sub(self.first_char).and_then(|i| self.widths.get(i)).copied().filter(|&w| w > 0.0).unwrap_or(if self.default_width > 0.0 { self.default_width } else { 500.0 }) / 1000.0,
        }
    }
}

/// A font's map from codes to text (its ToUnicode stream).
#[derive(Default)]
struct CMap {
    one: HashMap<(u32, u8), String>,
    /// (bytes, first code, last code, the first one's text as UTF-16)
    ranges: Vec<(u8, u32, u32, Vec<u16>)>,
    /// (bytes, lowest, highest) of the codes it knows
    spaces: Vec<(u8, u32, u32)>,
}

fn code_of(s: &[u8]) -> u32 {
    s.iter().take(4).fold(0u32, |v, &b| (v << 8) | b as u32)
}

fn utf16_be(s: &[u8]) -> Vec<u16> {
    s.chunks(2).map(|c| if c.len() == 2 { u16::from_be_bytes([c[0], c[1]]) } else { c[0] as u16 }).collect()
}

impl CMap {
    fn parse(data: &[u8], budget: &std::cell::Cell<usize>) -> CMap {
        let mut map = CMap::default();
        let mut lex = Lex { d: data, i: 0, budget };
        let mut pending: Vec<Obj> = Vec::new();
        let mut mode = 0; // 1 codespace, 2 bfchar, 3 bfrange
        loop {
            match lex.next(0) {
                Tok::End => break,
                Tok::Word(w) => {
                    mode = match &w[..] {
                        b"begincodespacerange" => 1,
                        b"beginbfchar" => 2,
                        b"beginbfrange" => 3,
                        _ => 0,
                    };
                    pending.clear();
                }
                Tok::Obj(o) => {
                    pending.push(o);
                    let size = map.one.len() + map.ranges.len();
                    match (mode, &pending[..]) {
                        (1, [Obj::Str(lo), Obj::Str(hi)]) => {
                            if map.spaces.len() < 100 {
                                map.spaces.push((lo.len().min(4) as u8, code_of(lo), code_of(hi)));
                            }
                            pending.clear();
                        }
                        (2, [Obj::Str(src), dst]) => {
                            if let (Obj::Str(dst), true) = (dst, size < 300_000) {
                                map.one.insert((code_of(src), src.len().min(4) as u8), String::from_utf16_lossy(&utf16_be(dst)));
                            }
                            pending.clear();
                        }
                        (3, [Obj::Str(lo), Obj::Str(hi), dst]) => {
                            let (len, lo, hi) = (lo.len().min(4) as u8, code_of(lo), code_of(hi));
                            match dst {
                                Obj::Str(first) if size < 300_000 => map.ranges.push((len, lo, hi, utf16_be(first))),
                                Obj::Arr(each) => {
                                    for (k, d) in each.iter().enumerate().take(65536) {
                                        if let (Obj::Str(d), true) = (d, map.one.len() < 300_000) {
                                            map.one.insert((lo.wrapping_add(k as u32), len), String::from_utf16_lossy(&utf16_be(d)));
                                        }
                                    }
                                }
                                _ => {}
                            }
                            pending.clear();
                        }
                        (1..=3, p) if p.len() >= 3 => pending.clear(),
                        (0, _) => pending.clear(),
                        _ => {}
                    }
                }
            }
        }
        map
    }

    /// How many bytes the code at the start of `s` takes.
    fn code_len(&self, s: &[u8]) -> Option<usize> {
        (1..=s.len().min(4)).find(|&n| self.spaces.iter().any(|&(len, lo, hi)| len as usize == n && (lo..=hi).contains(&code_of(&s[..n]))))
    }

    fn get(&self, code: u32, len: usize) -> Option<String> {
        // (some one-byte fonts write their codes on two bytes)
        if let Some(s) = self.one.get(&(code, len as u8)).or_else(|| self.one.get(&(code, 2)).filter(|_| len == 1)) {
            return Some(s.clone());
        }
        let (_, lo, _, first) = self.ranges.iter().find(|r| r.0 as usize == len && (r.1..=r.2).contains(&code))?;
        let mut units = first.clone();
        let last = units.last_mut()?;
        *last = last.wrapping_add((code - lo) as u16);
        Some(String::from_utf16_lossy(&units))
    }
}

fn win_ansi() -> [char; 256] {
    let mut t = ['\0'; 256];
    for (b, c) in t.iter_mut().enumerate().skip(32) {
        *c = match b {
            0x7F => '\0',
            0x80..=0x9F => CP1252_HIGH[b - 0x80],
            _ => char::from_u32(b as u32).unwrap_or('\0'),
        };
    }
    t
}

fn mac_roman() -> [char; 256] {
    const HIGH: &str = "ÄÅÇÉÑÖÜáàâäãåçéèêëíìîïñóòôöõúùûü†°¢£§•¶ß®©™´¨≠ÆØ∞±≤≥¥µ∂∑∏π∫ªºΩæø¿¡¬√ƒ≈∆«»…\u{A0}ÀÃÕŒœ–—“”‘’÷◊ÿŸ⁄¤‹›ﬁﬂ‡·‚„‰ÂÊÁËÈÍÎÏÌÓÔ\u{F8FF}ÒÚÛÙıˆ˜¯˘˙˚¸˝˛ˇ";
    let mut t = win_ansi();
    for (i, c) in HIGH.chars().enumerate().take(128) {
        t[0x80 + i] = c;
    }
    t
}

fn standard() -> [char; 256] {
    const HIGH: &[(usize, &str)] = &[(0xA1, "¡¢£⁄¥ƒ§¤'“«‹›ﬁﬂ"), (0xB1, "–†‡·"), (0xB6, "¶•‚„”»…‰"), (0xBF, "¿"), (0xC1, "`´ˆ˜¯˘˙¨"), (0xCA, "˚¸"), (0xCD, "˝˛ˇ"), (0xD0, "—"), (0xE1, "Æ"), (0xE3, "ª"), (0xE8, "ŁØŒº"), (0xF1, "æ"), (0xF5, "ı"), (0xF8, "łøœß")];
    let mut t = ['\0'; 256];
    for (b, c) in t.iter_mut().enumerate().take(0x7F).skip(32) {
        *c = b as u8 as char;
    }
    (t[0x27], t[0x60]) = ('’', '‘');
    for &(from, chars) in HIGH {
        for (i, c) in chars.chars().enumerate() {
            t[from + i] = c;
        }
    }
    t
}

/// U+0020…U+007E, in order.
const ASCII_GLYPHS: &str = "space exclam quotedbl numbersign dollar percent ampersand quotesingle parenleft parenright asterisk plus comma hyphen period slash zero one two three four five six seven eight nine colon semicolon less equal greater question at A B C D E F G H I J K L M N O P Q R S T U V W X Y Z bracketleft backslash bracketright asciicircum underscore grave a b c d e f g h i j k l m n o p q r s t u v w x y z braceleft bar braceright asciitilde";
/// U+00A1…U+00FF, in order.
const LATIN_GLYPHS: &str = "exclamdown cent sterling currency yen brokenbar section dieresis copyright ordfeminine guillemotleft logicalnot sfthyphen registered macron degree plusminus twosuperior threesuperior acute mu paragraph periodcentered cedilla onesuperior ordmasculine guillemotright onequarter onehalf threequarters questiondown Agrave Aacute Acircumflex Atilde Adieresis Aring AE Ccedilla Egrave Eacute Ecircumflex Edieresis Igrave Iacute Icircumflex Idieresis Eth Ntilde Ograve Oacute Ocircumflex Otilde Odieresis multiply Oslash Ugrave Uacute Ucircumflex Udieresis Yacute Thorn germandbls agrave aacute acircumflex atilde adieresis aring ae ccedilla egrave eacute ecircumflex edieresis igrave iacute icircumflex idieresis eth ntilde ograve oacute ocircumflex otilde odieresis divide oslash ugrave uacute ucircumflex udieresis yacute thorn ydieresis";
const OTHER_GLYPHS: &[(&str, char)] = &[
    ("Euro", '€'), ("quotesinglbase", '‚'), ("florin", 'ƒ'), ("quotedblbase", '„'), ("ellipsis", '…'), ("dagger", '†'), ("daggerdbl", '‡'), ("circumflex", 'ˆ'), ("perthousand", '‰'), ("Scaron", 'Š'),
    ("guilsinglleft", '‹'), ("OE", 'Œ'), ("Zcaron", 'Ž'), ("quoteleft", '‘'), ("quoteright", '’'), ("quotedblleft", '“'), ("quotedblright", '”'), ("bullet", '•'), ("endash", '–'), ("emdash", '—'),
    ("tilde", '˜'), ("trademark", '™'), ("scaron", 'š'), ("guilsinglright", '›'), ("oe", 'œ'), ("zcaron", 'ž'), ("Ydieresis", 'Ÿ'), ("fi", 'ﬁ'), ("fl", 'ﬂ'), ("ff", 'ﬀ'), ("ffi", 'ﬃ'), ("ffl", 'ﬄ'),
    ("fraction", '⁄'), ("Lslash", 'Ł'), ("lslash", 'ł'), ("dotlessi", 'ı'), ("breve", '˘'), ("dotaccent", '˙'), ("ring", '˚'), ("hungarumlaut", '˝'), ("ogonek", '˛'), ("caron", 'ˇ'), ("minus", '−'),
    ("nbspace", '\u{A0}'), ("nonbreakingspace", '\u{A0}'), ("hyphenminus", '-'), ("periodcentered", '·'), ("middot", '·'), ("mu1", 'µ'), ("notequal", '≠'), ("lessequal", '≤'), ("greaterequal", '≥'),
    ("approxequal", '≈'), ("infinity", '∞'), ("arrowright", '→'), ("arrowleft", '←'), ("checkmark", '✓'), ("degree", '°'), ("apostrophe", '\''), ("quotereversed", '‛'), ("Gcaron", 'Ǧ'), ("gcaron", 'ǧ'),
    ("Cacute", 'Ć'), ("cacute", 'ć'), ("Ccaron", 'Č'), ("ccaron", 'č'), ("Sacute", 'Ś'), ("sacute", 'ś'), ("Zacute", 'Ź'), ("zacute", 'ź'), ("Zdotaccent", 'Ż'), ("zdotaccent", 'ż'), ("Nacute", 'Ń'),
    ("nacute", 'ń'), ("Aogonek", 'Ą'), ("aogonek", 'ą'), ("Eogonek", 'Ę'), ("eogonek", 'ę'), ("Rcaron", 'Ř'), ("rcaron", 'ř'), ("Ecaron", 'Ě'), ("ecaron", 'ě'), ("Uring", 'Ů'), ("uring", 'ů'),
    ("Gbreve", 'Ğ'), ("gbreve", 'ğ'), ("Idotaccent", 'İ'), ("Scedilla", 'Ş'), ("scedilla", 'ş'), ("Ohungarumlaut", 'Ő'), ("ohungarumlaut", 'ő'), ("Uhungarumlaut", 'Ű'), ("uhungarumlaut", 'ű'),
];

/// The character a glyph's name stands for: the Latin names, `uni00E9`, `u1F600`, a name with a `.suffix`.
fn glyph_char(name: &str) -> Option<char> {
    let name = name.split('.').next().filter(|n| !n.is_empty())?;
    let in_row = |row: &str, base: u32| row.split(' ').position(|n| n == name).and_then(|i| char::from_u32(base + i as u32));
    if let Some(c) = in_row(ASCII_GLYPHS, 0x20).or_else(|| in_row(LATIN_GLYPHS, 0xA1)).or_else(|| OTHER_GLYPHS.iter().find(|(n, _)| *n == name).map(|&(_, c)| c)) {
        return Some(c);
    }
    let hex = name.strip_prefix("uni").and_then(|h| h.get(..4)).or_else(|| name.strip_prefix('u').filter(|h| (4..=6).contains(&h.len())))?;
    u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
}

// ───────────────────────────── where text lands ─────────────────────────────

type Matrix = [f64; 6];

fn mul(a: &Matrix, b: &Matrix) -> Matrix {
    [a[0] * b[0] + a[1] * b[2], a[0] * b[1] + a[1] * b[3], a[2] * b[0] + a[3] * b[2], a[2] * b[1] + a[3] * b[3], a[4] * b[0] + a[5] * b[2] + b[4], a[4] * b[1] + a[5] * b[3] + b[5]]
}

#[derive(Clone)]
struct Graphics {
    ctm: Matrix,
    tm: Matrix,
    tlm: Matrix,
    font: Option<Rc<Font>>,
    size: f64,
    char_space: f64,
    word_space: f64,
    scale: f64,
    leading: f64,
    rise: f64,
}

impl Default for Graphics {
    fn default() -> Self {
        let id = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        Graphics { ctm: id, tm: id, tlm: id, font: None, size: 0.0, char_space: 0.0, word_space: 0.0, scale: 1.0, leading: 0.0, rise: 0.0 }
    }
}

impl Graphics {
    fn next_line(&mut self, tx: f64, ty: f64) {
        self.tlm = mul(&[1.0, 0.0, 0.0, 1.0, tx, ty], &self.tlm);
        self.tm = self.tlm;
    }

    fn advance(&mut self, tx: f64) {
        self.tm = mul(&[1.0, 0.0, 0.0, 1.0, tx, 0.0], &self.tm);
    }

    fn show(&mut self, s: &[u8], out: &mut Builder) {
        let Some(font) = self.font.clone() else { return };
        let at = |g: &Graphics| {
            let m = mul(&g.tm, &g.ctm);
            (m[2] * g.rise + m[4], m[3] * g.rise + m[5], m)
        };
        let (x0, y0, m) = at(self);
        // the line's direction and the letters' height, as drawn
        let along = (m[0].hypot(m[1])).max(1e-9);
        let (dir_x, dir_y) = (m[0] / along, m[1] / along);
        let size = (self.size * m[2].hypot(m[3])).abs().max(0.01);
        let mut text = String::new();
        let mut i = 0;
        while i < s.len() {
            let (len, code, letter) = font.letter(&s[i..]);
            let len = len.max(1);
            i += len;
            match letter {
                Some(l) => text.push_str(&l),
                None => text.push('\u{FFFD}'),
            }
            let space = if len == 1 && code == 32 { self.word_space } else { 0.0 };
            self.advance((font.width(code) * self.size + self.char_space + space) * self.scale);
        }
        let (x1, y1, _) = at(self);
        out.add(Piece { x0, y0, x1, y1, dir_x, dir_y, size, text });
    }
}

struct Piece {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
    dir_x: f64,
    dir_y: f64,
    size: f64,
    text: String,
}

/// Puts the pieces of text back together: a space where there's a gap, a new line where the text moves down.
#[derive(Default)]
struct Builder {
    text: String,
    last: Option<Piece>,
    unknown: usize,
    known: usize,
}

impl Builder {
    fn add(&mut self, mut p: Piece) {
        // (control characters some fonts map letters to)
        p.text = p.text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        if p.text.is_empty() {
            return;
        }
        for c in p.text.chars().filter(|c| !c.is_whitespace()) {
            if c == '\u{FFFD}' || ('\u{E000}'..='\u{F8FF}').contains(&c) {
                self.unknown += 1;
            } else {
                self.known += 1;
            }
        }
        if let Some(prev) = &self.last {
            let (dx, dy) = (p.x0 - prev.x1, p.y0 - prev.y1);
            let along = dx * prev.dir_x + dy * prev.dir_y;
            let across = -dx * prev.dir_y + dy * prev.dir_x;
            let size = prev.size.max(p.size);
            // the same words drawn twice a hair apart (a false bold): once is enough
            if p.text == prev.text && (p.x0 - prev.x0).abs() < size * 0.1 && (p.y0 - prev.y0).abs() < size * 0.1 {
                return;
            }
            let ends_open = !self.text.ends_with(char::is_whitespace) && !p.text.starts_with(char::is_whitespace);
            if across.abs() > size * 0.55 {
                self.text.truncate(self.text.trim_end_matches(' ').len());
                self.text.push('\n');
                if across.abs() > size * 2.1 {
                    self.text.push('\n'); // a wider gap: another paragraph
                }
            } else if ends_open && (along > size * 0.18 || along < -size * 0.6) {
                self.text.push(' ');
            }
        }
        self.text.push_str(&p.text);
        self.last = Some(p);
    }

    fn finish(self) -> String {
        // mostly letters that couldn't be told: not text anyone can read
        if self.unknown * 3 > self.known + self.unknown {
            return String::new();
        }
        let mut out = String::with_capacity(self.text.len());
        let mut blank = 0;
        for line in self.text.replace('\u{FFFD}', "").lines() {
            let line = line.trim_end();
            blank = if line.trim().is_empty() { blank + 1 } else { 0 };
            if blank <= 1 {
                out.push_str(line);
                out.push('\n');
            }
        }
        out.trim().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crash_guard_non_ascii_glyph_names() {
        // PDF names pass through from_utf8_lossy and can contain a replacement
        // character spanning the fourth byte of a "uni" code.
        assert_eq!(glyph_char("uni123\u{fffd}"), None);
        assert_eq!(glyph_char("uni20AC0301"), Some('\u{20ac}'));
    }

    fn lex_all(s: &[u8]) -> Vec<Obj> {
        let budget = std::cell::Cell::new(1000);
        let mut lex = Lex { d: s, i: 0, budget: &budget };
        std::iter::from_fn(|| lex.value(0)).collect()
    }

    #[test]
    fn reads_values() {
        let got = lex_all(b"12 -3.5 /Na#6De (a\\(b\\)\\101\\n(c)) <48 656C6c6F7> [1 2 X 3 0 R] << /K 5 /L << /M true >> >> null % c\n.5 12 0 Rx");
        assert_eq!(
            got,
            vec![
                Obj::Num(12.0),
                Obj::Num(-3.5),
                Obj::Name("Name".into()),
                Obj::Str(b"a(b)A\n(c)".to_vec()),
                Obj::Str(b"Hellop".to_vec()),
                Obj::Arr(vec![Obj::Num(1.0), Obj::Num(2.0), Obj::Null, Obj::Ref(3)]),
                Obj::Dict(vec![("K".into(), Obj::Num(5.0)), ("L".into(), Obj::Dict(vec![("M".into(), Obj::Bool(true))]))]),
                Obj::Null,
                Obj::Num(0.5),
                Obj::Num(12.0),
                Obj::Num(0.0),
                Obj::Null,
            ]
        );
        // unclosed and nested without end: an answer, not a hang or a crash
        for bad in [&b"<< /A [ ( "[..], b"<<<<<<<<", &b"[".repeat(5000), &b"<<".repeat(5000), b"(((((", b"/", b"<", b"12 0", b"\\"] {
            let _ = lex_all(bad);
        }
    }

    #[test]
    fn undoes_filters() {
        assert_eq!(ascii85(b"<~87cURD]i,\"Ebo80~>"), b"Hello World!");
        assert_eq!(ascii85(b"z!!"), [0, 0, 0, 0, 0]);
        assert_eq!(ascii_hex(b"48 65 6C6c 6F>zz"), b"Hello");
        assert_eq!(run_length(&[2, b'a', b'b', b'c', 254, b'x', 128, 9]), b"abcxxx");
        // LZW: the PDF reference's own example
        assert_eq!(lzw(&[0x80, 0x0B, 0x60, 0x50, 0x22, 0x0C, 0x0C, 0x85, 0x01], true), [45, 45, 45, 45, 45, 65, 45, 45, 45, 66]);
        let packed = miniz_oxide::deflate::compress_to_vec_zlib(b"some text some text", 6);
        assert_eq!(inflate(&packed), b"some text some text");
        assert_eq!(inflate(&packed[..packed.len() - 6]).len() > 4, true, "a cut stream gives its start");
        assert!(inflate(b"garbage").len() < 100);
        // PNG "up" rows
        let parms = vec![("Predictor".to_string(), Obj::Num(12.0)), ("Columns".to_string(), Obj::Num(3.0))];
        assert_eq!(unpredict(vec![2, 1, 2, 3, 2, 1, 1, 1], &parms), [1, 2, 3, 2, 3, 4]);
    }

    #[test]
    fn glyph_names_and_tables() {
        assert_eq!((glyph_char("eacute"), glyph_char("A"), glyph_char("space"), glyph_char("uni20AC"), glyph_char("u1F600"), glyph_char("fi"), glyph_char("a.sc"), glyph_char("g123")), (Some('é'), Some('A'), Some(' '), Some('€'), Some('😀'), Some('ﬁ'), Some('a'), None));
        assert_eq!((win_ansi()[0x80], win_ansi()[0xE9], mac_roman()[0x8E], mac_roman()[0xD2], standard()[0xAE], standard()[0x27], standard()[0xE9]), ('€', 'é', 'é', '“', 'ﬁ', '’', 'Ø'));
        assert_eq!((LATIN_GLYPHS.split(' ').count(), ASCII_GLYPHS.split(' ').count()), (95, 95));
    }

    #[test]
    fn character_maps() {
        let src = b"/CIDInit /ProcSet findresource begin 1 begincodespacerange <0000> <FFFF> endcodespacerange\n2 beginbfchar <0003> <0020> <0010> <00660069> endbfchar\n2 beginbfrange <0024> <0026> <0041> <0030> <0031> [<00E9> <D83DDE00>] endbfrange end";
        let budget = std::cell::Cell::new(10_000);
        let m = CMap::parse(src, &budget);
        assert_eq!((m.get(3, 2), m.get(0x10, 2), m.get(0x25, 2), m.get(0x26, 2), m.get(0x30, 2), m.get(0x31, 2), m.get(0x99, 2), m.get(3, 1)), (Some(" ".into()), Some("fi".into()), Some("B".into()), Some("C".into()), Some("é".into()), Some("😀".into()), None, Some(" ".into())));
        assert_eq!((m.code_len(&[0, 3, 0, 4]), m.code_len(&[7])), (Some(2), None));
    }

    #[test]
    fn not_pdfs_and_protected_ones() {
        assert_eq!(Pdf::open(b"hello".to_vec()).err().as_deref(), Some("not a PDF file"));
        assert!(Pdf::open(b"%PDF-1.4\n".to_vec()).is_err());
        let locked = b"%PDF-1.4\n1 0 obj << /Type /Catalog /Pages 2 0 R >> endobj\n2 0 obj << /Type /Pages /Kids [] /Count 0 >> endobj\ntrailer << /Root 1 0 R /Encrypt << /V 2 >> >>\n%%EOF".to_vec();
        assert!(Pdf::open(locked).is_err_and(|e| e.contains("protected")));
    }
}
