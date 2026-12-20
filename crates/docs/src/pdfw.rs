//! PDF documents, A4 (Pixo 2's DocPdf.cs): text measured with the real letter widths (Arial's, which Helvetica
//! shares), so lines wrap exactly and right-aligned numbers line up; a title with a rule under it; headings that never
//! sit alone at the foot of a page; bullets and numbers with hanging indents; quotes with a bar; code in a grey box;
//! real tables (column widths from their content, wrapped cells, a navy header repeated on each new page, light
//! bands, a bold total row); clickable links; the title small at the top of later pages; "n / N" at the foot of each.
//! Latin languages (the PDF's built-in fonts); other letters show as "?", so those documents are better as .docx.

use crate::md::*;
use crate::text;
use std::sync::OnceLock;

// ───────────── letters and their widths ─────────────

fn spelled(c: char) -> Option<&'static str> {
    Some(match c {
        '☐' => "[ ]",
        '☑' => "[x]",
        '✓' | '✔' => "v",
        '✗' | '✘' => "x",
        '→' => "->",
        '←' => "<-",
        '⇒' => "=>",
        '≥' => ">=",
        '≤' => "<=",
        '≠' => "!=",
        '≈' => "~",
        '−' => "-",
        '\u{202F}' | '\u{2009}' => " ",
        '\t' => "    ",
        '★' | '☆' => "*",
        '◦' | '▪' => "-",
        '●' => "\u{95}", // (the bullet's WinAnsi byte)
        _ => return None,
    })
}

/// Text as the PDF fonts' letters (WinAnsi): accents kept, symbols spelled out, others as '?'.
pub(crate) fn ansi_bytes(s: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(s.len());
    for c in s.chars() {
        if (' '..'\u{7F}').contains(&c) || ('\u{A0}'..='\u{FF}').contains(&c) {
            bytes.push(c as u8);
        } else if let Some(i) = text::CP1252_HIGH.iter().position(|&h| h == c && h != '\0') {
            bytes.push(0x80 + i as u8);
        } else if let Some(sp) = spelled(c) {
            bytes.extend(sp.chars().map(|x| x as u8));
        } else {
            bytes.push(text::ascii_base(c).unwrap_or(b'?'));
        }
    }
    bytes
}

/// The width of every WinAnsi byte, in em, read from a TrueType font file. `None`: not a font this reads.
fn ttf_widths(font: &[u8]) -> Option<[f64; 256]> {
    let u16_at = |at: usize| Some(u16::from_be_bytes(font.get(at..at + 2)?.try_into().ok()?) as usize);
    let u32_at = |at: usize| Some(u32::from_be_bytes(font.get(at..at + 4)?.try_into().ok()?) as usize);
    let table = |tag: &[u8; 4]| (0..u16_at(4)?).map(|i| 12 + i * 16).find(|&rec| font.get(rec..rec + 4) == Some(tag)).and_then(|rec| u32_at(rec + 8));
    let (head, hhea, hmtx, cmap) = (table(b"head")?, table(b"hhea")?, table(b"hmtx")?, table(b"cmap")?);
    let units = u16_at(head + 18)?.max(1) as f64;
    let metrics = u16_at(hhea + 34)?.max(1);
    // the Windows Unicode map (format 4)
    let sub = (0..u16_at(cmap + 2)?).map(|i| cmap + 4 + i * 8).find(|&rec| u16_at(rec) == Some(3) && u16_at(rec + 2) == Some(1)).and_then(|rec| u32_at(rec + 4))? + cmap;
    if u16_at(sub)? != 4 {
        return None;
    }
    let segs = u16_at(sub + 6)? / 2;
    let (ends, starts, deltas, offsets) = (sub + 14, sub + 16 + segs * 2, sub + 16 + segs * 4, sub + 16 + segs * 6);
    let glyph = |c: usize| -> Option<usize> {
        let seg = (0..segs).find(|&s| u16_at(ends + s * 2).is_some_and(|end| end >= c))?;
        if u16_at(starts + seg * 2)? > c {
            return None;
        }
        let (delta, offset) = (u16_at(deltas + seg * 2)?, u16_at(offsets + seg * 2)?);
        let g = if offset == 0 {
            c + delta
        } else {
            match u16_at(offsets + seg * 2 + offset + (c - u16_at(starts + seg * 2)?) * 2)? {
                0 => return None,
                g => g + delta,
            }
        };
        Some(g & 0xFFFF).filter(|&g| g != 0)
    };
    let mut w = [0.556; 256];
    for (b, width) in w.iter_mut().enumerate().skip(32) {
        let c = match b {
            0x80..=0x9F => text::CP1252_HIGH[b - 0x80] as usize,
            _ => b,
        };
        if c == 0 {
            continue;
        }
        if let Some(advance) = glyph(c).and_then(|g| u16_at(hmtx + g.min(metrics - 1) * 4)) {
            *width = advance as f64 / units;
        }
    }
    Some(w)
}

/// Per font (regular, bold, italic, bold italic): each WinAnsi byte's width in em.
pub(crate) fn widths() -> &'static [[f64; 256]; 4] {
    static WIDTHS: OnceLock<[[f64; 256]; 4]> = OnceLock::new();
    WIDTHS.get_or_init(|| {
        let fonts = std::path::PathBuf::from(std::env::var_os("WINDIR").or_else(|| std::env::var_os("SystemRoot")).unwrap_or_else(|| "C:\\Windows".into())).join("Fonts");
        // no Arial (very rare): an average width keeps it readable
        ["arial.ttf", "arialbd.ttf", "ariali.ttf", "arialbi.ttf"].map(|file| std::fs::read(fonts.join(file)).ok().and_then(|f| ttf_widths(&f)).unwrap_or([0.556; 256]))
    })
}

// ───────────── the page writer ─────────────

const W: f64 = 595.28;
const H: f64 = 841.89;
const ML: f64 = 62.0;
const MR: f64 = 62.0;
const MT: f64 = 68.0;
const MB: f64 = 72.0;
const WD: f64 = W - ML - MR;

struct Link {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    url: String,
}

/// Fonts: 1 Helvetica, 2 bold, 3 italic, 4 bold italic, 5 Courier, 6 Courier bold.
struct Pages {
    pages: Vec<String>,
    links: Vec<Vec<Link>>,
    y: f64,
}

fn f(v: f64) -> String {
    text::num(v, 2)
}

fn rgb(hex: &str) -> String {
    (0..3).map(|i| f(hex.get(i * 2..i * 2 + 2).and_then(|h| u8::from_str_radix(h, 16).ok()).unwrap_or(0) as f64 / 255.0)).collect::<Vec<_>>().join(" ")
}

fn measure(s: &str, font: usize, size: f64) -> f64 {
    let bytes = ansi_bytes(s);
    if font >= 5 {
        return bytes.len() as f64 * 0.6 * size;
    }
    let w = &widths()[(font - 1).min(3)];
    bytes.iter().map(|&b| w[b as usize]).sum::<f64>() * size
}

impl Pages {
    fn new() -> Pages {
        Pages { pages: vec![String::new()], links: vec![Vec::new()], y: H - MT }
    }

    fn new_page(&mut self) {
        self.pages.push(String::new());
        self.links.push(Vec::new());
        self.y = H - MT;
    }

    /// Room for `h` more points, else a new page (true).
    fn need(&mut self, h: f64) -> bool {
        if self.y - h >= MB || self.y >= H - MT - 0.5 {
            return false;
        }
        self.new_page();
        true
    }

    fn page(&mut self) -> &mut String {
        let last = self.pages.len() - 1;
        &mut self.pages[last]
    }

    fn rect(&mut self, x: f64, y: f64, w: f64, h: f64, fill: &str) {
        *self.page() += &format!("{} rg {} {} {} {} re f\n", rgb(fill), f(x), f(y), f(w), f(h));
    }

    fn line_at(&mut self, x1: f64, y1: f64, x2: f64, y2: f64, color: &str, width: f64) {
        *self.page() += &format!("{} RG {} w {} {} m {} {} l S\n", rgb(color), f(width), f(x1), f(y1), f(x2), f(y2));
    }

    fn text(&mut self, x: f64, y: f64, font: usize, size: f64, color: &str, s: &str) {
        if s.is_empty() {
            return;
        }
        let mut out = format!("BT /F{font} {} Tf {} rg {} {} Td (", f(size), rgb(color), f(x), f(y));
        for b in ansi_bytes(s) {
            match b {
                b'(' | b')' | b'\\' => {
                    out.push('\\');
                    out.push(b as char);
                }
                0..=0x7F => out.push(b as char),
                _ => out += &format!("\\{b:03o}"),
            }
        }
        *self.page() += &(out + ") Tj ET\n");
    }

    fn link(&mut self, x: f64, y: f64, w: f64, h: f64, url: &str) {
        let last = self.links.len() - 1;
        self.links[last].push(Link { x, y, w, h, url: url.to_string() });
    }
}

#[derive(Clone)]
struct Tok {
    text: String,
    font: usize,
    color: &'static str,
    link: Option<String>,
    space: bool,
    width: f64,
}

struct PLine {
    toks: Vec<Tok>,
    width: f64,
}

/// Lays text out in lines of at most `width` points (long words break where they must).
fn layout_runs(runs: &[Run], width: f64, size: f64, bold: bool, italic: bool, color: &'static str) -> Vec<PLine> {
    let mut toks = Vec::new();
    for r in runs {
        let font = if r.code { if r.bold || bold { 6 } else { 5 } } else { (if r.bold || bold { 2 } else { 1 }) + (if r.italic || italic { 2 } else { 0 }) };
        let col = if r.link.is_some() { ACCENT2 } else if r.code { "24292F" } else { color };
        // words and the runs of spaces between them
        let flat = r.text.replace('\n', " ");
        let mut rest = flat.as_str();
        while !rest.is_empty() {
            let space = rest.starts_with(' ');
            let end = rest.find(|c: char| (c == ' ') != space).unwrap_or(rest.len());
            let piece = if space { " " } else { &rest[..end] };
            toks.push(Tok { text: piece.to_string(), font, color: col, link: r.link.clone(), space, width: measure(piece, font, size) });
            rest = &rest[end..];
        }
    }
    let mut lines: Vec<PLine> = Vec::new();
    let mut cur: Vec<Tok> = Vec::new();
    let mut w = 0.0;
    fn push(lines: &mut Vec<PLine>, cur: &mut Vec<Tok>, w: &mut f64) {
        while cur.last().is_some_and(|t| t.space) {
            *w -= cur.pop().map_or(0.0, |t| t.width);
        }
        lines.push(PLine { toks: std::mem::take(cur), width: w.max(0.0) });
        *w = 0.0;
    }
    for t in toks {
        if t.space && cur.is_empty() {
            continue;
        }
        if !t.space && w + t.width > width && !cur.is_empty() {
            push(&mut lines, &mut cur, &mut w);
        }
        if !t.space && t.width > width {
            // a word longer than the line: cut it into pieces that fit (each as long as fits, one letter at least)
            let mut part = String::new();
            let mut pw = 0.0;
            for c in t.text.chars() {
                let cw = measure(c.encode_utf8(&mut [0; 4]), t.font, size);
                if !part.is_empty() && pw + cw > width - w {
                    w += pw;
                    cur.push(Tok { text: std::mem::take(&mut part), width: pw, ..t.clone() });
                    push(&mut lines, &mut cur, &mut w);
                    pw = 0.0;
                }
                part.push(c);
                pw += cw;
            }
            w += pw;
            cur.push(Tok { text: part, width: pw, ..t.clone() });
            continue;
        }
        w += t.width;
        cur.push(t);
    }
    if !cur.is_empty() || lines.is_empty() {
        push(&mut lines, &mut cur, &mut w);
    }
    lines
}

fn draw_line(pg: &mut Pages, line: &PLine, x: f64, baseline: f64, size: f64, align: char, width: f64) {
    let mut at = match align {
        'r' => x + width - line.width,
        'c' => x + (width - line.width) / 2.0,
        _ => x,
    };
    // runs of the same look go out as one piece of text
    let mut i = 0;
    while i < line.toks.len() {
        let t = &line.toks[i];
        let mut s = t.text.clone();
        let mut w = t.width;
        let mut j = i + 1;
        while let Some(n) = line.toks.get(j).filter(|n| n.font == t.font && n.color == t.color && n.link == t.link) {
            s += &n.text;
            w += n.width;
            j += 1;
        }
        pg.text(at, baseline, t.font, size, t.color, &s);
        if let Some(link) = &t.link {
            pg.link(at, baseline - size * 0.25, w, size * 1.1, link);
            pg.line_at(at, baseline - 1.4, at + w, baseline - 1.4, ACCENT2, 0.5);
        }
        at += w;
        i = j;
    }
}

/// What's drawn beside each line of a flow.
enum Beside {
    Nothing,
    /// A quote's bar.
    Bar,
    /// A code block's grey box.
    Box,
    /// A list's mark, on the first line: where, its font, its text.
    Mark(f64, usize, String),
}

/// Lines down the page, onto new pages as needed.
#[allow(clippy::too_many_arguments)]
fn flow(pg: &mut Pages, lines: &[PLine], x: f64, width: f64, size: f64, leading: f64, align: char, beside: &Beside) {
    for (i, line) in lines.iter().enumerate() {
        pg.need(leading);
        let top = pg.y;
        let baseline = top - leading + (leading - size) / 2.0 + size * 0.22;
        match beside {
            Beside::Bar => pg.rect(ML + 2.0, top - leading, 2.6, leading, ACCENT3),
            Beside::Box => pg.rect(ML, top - leading, WD, leading + 0.4, "F4F5F7"),
            Beside::Mark(at, font, mark) if i == 0 => pg.text(*at, baseline, *font, size, ACCENT2, mark),
            _ => {}
        }
        draw_line(pg, line, x, baseline, size, align, width);
        pg.y -= leading;
    }
}

pub(crate) fn pdf(md: &str, fallback_title: &str) -> Vec<u8> {
    let blocks = parse(md);
    let doc_title = title_of(&blocks, fallback_title);
    let mut pg = Pages::new();
    const X0: f64 = ML;
    const BODY: f64 = 10.5;
    const LEAD: f64 = 15.6;
    let (mut title_done, mut after_title) = (false, false);
    let mut prev: Option<Kind> = None;
    let mut counters = [0i64; 4];

    for b in &blocks {
        if b.kind != Kind::Number {
            counters = [0; 4];
        }
        match b.kind {
            Kind::Heading if b.level == 1 && !title_done && prev.is_none() => {
                let lines = layout_runs(&runs(&b.text), WD, 24.0, true, false, ACCENT);
                flow(&mut pg, &lines, X0, WD, 24.0, 30.0, 'l', &Beside::Nothing);
                pg.y -= 6.0;
                pg.line_at(X0, pg.y, X0 + WD, pg.y, ACCENT2, 1.4);
                pg.y -= 18.0;
                (title_done, after_title, prev) = (true, true, Some(b.kind));
                continue;
            }
            Kind::Heading => {
                let (size, color, before, after) = match (b.level as i64 - i64::from(title_done)).clamp(1, 3) {
                    1 => (17.0, ACCENT, 16.0, 6.0),
                    2 => (13.5, ACCENT2, 12.0, 4.0),
                    _ => (11.5, INK, 9.0, 3.0),
                };
                let lines = layout_runs(&runs(&b.text), WD, size, true, false, color);
                if pg.y < H - MT - 1.0 {
                    pg.y -= before;
                }
                pg.need(lines.len() as f64 * size * 1.3 + after + LEAD * 2.0); // never alone at the foot of a page
                flow(&mut pg, &lines, X0, WD, size, size * 1.3, 'l', &Beside::Nothing);
                pg.y -= after;
            }
            Kind::Paragraph => {
                let subtitle = after_title && text::len(&b.text) < 140 && !b.text.contains('\n'); // only the line right under the title
                let size = if subtitle { 12.5 } else { BODY };
                for part in b.text.split('\n') {
                    flow(&mut pg, &layout_runs(&runs(part), WD, size, false, false, if subtitle { MUTED } else { INK }), X0, WD, size, if subtitle { 17.0 } else { LEAD }, 'l', &Beside::Nothing);
                }
                pg.y -= if subtitle { 12.0 } else { 7.0 };
            }
            Kind::Bullet | Kind::Number => {
                let indent = 4.0 + b.level as f64 * 18.0;
                let (gutter, beside) = if b.kind == Kind::Bullet {
                    (16.0, Beside::Mark(X0 + indent + 2.0, 2, if b.level == 0 { "•" } else { "-" }.to_string()))
                } else {
                    let l = b.level.min(3);
                    counters[l] = if counters[l] == 0 { b.num.max(1) } else { counters[l] + 1 };
                    counters[l + 1..].fill(0);
                    let mark = if l == 1 { format!("{}.", (b'a' + ((counters[l] - 1) % 26) as u8) as char) } else { format!("{}.", counters[l]) };
                    (20.0, Beside::Mark(X0 + indent + 20.0 - 5.0 - measure(&mark, 1, BODY), 1, mark))
                };
                let lines = layout_runs(&runs(&b.text), WD - indent - gutter, BODY, false, false, INK);
                flow(&mut pg, &lines, X0 + indent + gutter, WD - indent - gutter, BODY, LEAD - 1.0, 'l', &beside);
                pg.y -= 3.0;
            }
            Kind::Quote => {
                let lines = layout_runs(&runs(&b.text), WD - 22.0, BODY, false, true, "4B5563");
                pg.y -= 7.0;
                flow(&mut pg, &lines, X0 + 16.0, WD - 22.0, BODY, LEAD, 'l', &Beside::Bar);
                pg.y -= 9.0;
            }
            Kind::Code => {
                const SIZE: f64 = 8.8;
                const CODE_LEAD: f64 = 12.0;
                let per_line = (((WD - 20.0) / (0.6 * SIZE)) as usize).max(20);
                let mut all = Vec::new();
                for raw in b.text.split('\n') {
                    let chars: Vec<char> = raw.replace('\t', "    ").chars().collect();
                    let mut pieces: Vec<String> = chars.chunks(per_line).map(|c| c.iter().collect()).collect();
                    if pieces.is_empty() {
                        pieces.push(String::new());
                    }
                    for part in pieces {
                        let width = text::len(&part) as f64 * 0.6 * SIZE;
                        all.push(PLine { toks: vec![Tok { text: part, font: 5, color: "24292F", link: None, space: false, width }], width });
                    }
                }
                pg.need(if all.len() <= 18 { all.len() as f64 * CODE_LEAD + 12.0 } else { CODE_LEAD + 8.0 }); // a short block stays in one piece
                pg.rect(X0, pg.y - 5.0, WD, 5.0, "F4F5F7");
                pg.y -= 5.0;
                flow(&mut pg, &all, X0 + 10.0, WD - 20.0, SIZE, CODE_LEAD, 'l', &Beside::Box);
                pg.rect(X0, pg.y - 5.0, WD, 5.0, "F4F5F7");
                pg.y -= 15.0;
            }
            Kind::Rule => {
                pg.need(16.0);
                pg.y -= 6.0;
                pg.line_at(X0, pg.y, X0 + WD, pg.y, RULE, 0.8);
                pg.y -= 12.0;
            }
            Kind::PageBreak => pg.new_page(),
            Kind::Table => {
                if !b.rows.is_empty() {
                    table(&mut pg, &b.rows, b.align.as_deref());
                    pg.y -= 12.0;
                }
            }
        }
        prev = Some(b.kind);
        after_title = false;
    }
    file(pg, &doc_title)
}

fn table(pg: &mut Pages, rows: &[Vec<String>], align: Option<&[char]>) {
    const SIZE: f64 = 9.4;
    const LEAD: f64 = 12.6;
    const PAD_X: f64 = 6.0;
    const PAD_Y: f64 = 5.0;
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let cell = |r: usize, c: usize| rows[r].get(c).map_or("", String::as_str);
    // widths: as wide as the content asks, at least the longest word, together the page's width
    let mut natural = vec![0f64; cols];
    let mut min = vec![0f64; cols];
    for c in 0..cols {
        for r in 0..rows.len() {
            let t = plain(cell(r, c));
            let font = if r == 0 { 2 } else { 1 };
            natural[c] = natural[c].max(measure(&t, font, SIZE) + PAD_X * 2.0 + 1.0);
            for word in t.split(' ') {
                min[c] = min[c].max((WD / cols as f64 * 1.6).min(measure(word, font, SIZE) + PAD_X * 2.0 + 1.0));
            }
        }
    }
    let (sum_n, sum_m): (f64, f64) = (natural.iter().sum(), min.iter().sum());
    let widths: Vec<f64> = if sum_n <= WD {
        natural.iter().map(|n| n * WD / sum_n).collect()
    } else if sum_m <= WD {
        (0..cols).map(|c| min[c] + (natural[c] - min[c]) * (WD - sum_m) / (sum_n - sum_m).max(1.0)).collect()
    } else {
        min.iter().map(|m| m * WD / sum_m).collect()
    };
    let numeric: Vec<bool> = (0..cols)
        .map(|c| {
            let vals: Vec<String> = rows.iter().skip(1).map(|r| r.get(c).map(|t| plain(t).trim().to_string()).unwrap_or_default()).filter(|v| !v.is_empty()).collect();
            !vals.is_empty() && vals.iter().all(|v| looks_numeric(v) || v == "-" || v == "—")
        })
        .collect();
    let align_of = |c: usize| match align.and_then(|a| a.get(c)) {
        Some(&a) if a != 'l' => a,
        _ if numeric[c] => 'r',
        _ => 'l',
    };
    let layout_row = |r: usize| -> Vec<Vec<PLine>> { (0..cols).map(|c| layout_runs(&runs(cell(r, c)), widths[c] - PAD_X * 2.0, SIZE, r == 0 || is_total_row(&rows[r]), false, if r == 0 { "FFFFFF" } else { INK })).collect() };
    let height = |cells: &[Vec<PLine>]| cells.iter().map(Vec::len).max().unwrap_or(1) as f64 * LEAD + PAD_Y * 2.0;
    let draw_row = |pg: &mut Pages, cells: &[Vec<PLine>], h: f64, fill: Option<&str>, total: bool| {
        let top = pg.y;
        if let Some(fill) = fill {
            pg.rect(ML, top - h, WD, h, fill);
        }
        if total {
            pg.line_at(ML, top, ML + WD, top, ACCENT2, 1.1);
        }
        let mut x = ML;
        for (c, lines) in cells.iter().enumerate() {
            let mut y = top - PAD_Y;
            for line in lines {
                let baseline = y - LEAD + (LEAD - SIZE) / 2.0 + SIZE * 0.22;
                draw_line(pg, line, x + PAD_X, baseline, SIZE, align_of(c), widths[c] - PAD_X * 2.0);
                y -= LEAD;
            }
            x += widths[c];
        }
        pg.y -= h;
        pg.line_at(ML, pg.y, ML + WD, pg.y, RULE, 0.6);
    };

    let header = layout_row(0);
    let header_h = height(&header);
    pg.need(header_h + LEAD * 2.0 + PAD_Y * 2.0);
    draw_row(pg, &header, header_h, Some(ACCENT), false);
    for r in 1..rows.len() {
        let cells = layout_row(r);
        let h = height(&cells);
        if pg.need(h) {
            draw_row(pg, &header, header_h, Some(ACCENT), false); // a new page: the header again
        }
        let total = is_total_row(&rows[r]);
        draw_row(pg, &cells, h, if total { Some("E3E9F3") } else if r % 2 == 0 { Some(BAND) } else { None }, total);
    }
}

/// A PDF text string: plain when it's simple ASCII, else UTF-16 (any language, for the title).
fn pdf_string(s: &str, ascii: bool) -> String {
    let simple = |c: char| (' '..'\u{7F}').contains(&c);
    if ascii || s.chars().all(simple) {
        let mut out = String::from("(");
        for c in s.chars().filter(|&c| simple(c)) {
            if matches!(c, '(' | ')' | '\\') {
                out.push('\\');
            }
            out.push(c);
        }
        return out + ")";
    }
    format!("<FEFF{}>", s.encode_utf16().map(|u| format!("{u:04X}")).collect::<String>())
}

/// The file: catalog, pages (each with its text, links, the title above and the page number below), fonts.
fn file(mut pg: Pages, title: &str) -> Vec<u8> {
    let count = pg.pages.len();
    for i in 0..count {
        let num = format!("{} / {count}", i + 1);
        let w = measure(&num, 1, 8.5);
        // drawn on a scratch page with the same writer, then added to the page's own drawing
        let mut tmp = Pages::new();
        tmp.text((W - w) / 2.0, 38.0, 1, 8.5, "8A8F98", &num);
        if i > 0 {
            let t = if title.encode_utf16().count() > 80 { format!("{}…", text::prefix(title, 80)) } else { title.to_string() };
            tmp.text(ML, H - 40.0, 1, 8.5, "8A8F98", &t);
            tmp.line_at(ML, H - 46.0, W - MR, H - 46.0, "E5E8EE", 0.6);
        }
        pg.pages[i] += &tmp.pages[0];
    }

    let mut objects: Vec<Vec<u8>> = Vec::new();
    fn add(objects: &mut Vec<Vec<u8>>, o: String) -> usize {
        objects.push(o.into_bytes());
        objects.len()
    }
    let (catalog, pages_id, info) = (1, 2, 3);
    objects.resize(3, Vec::new());
    let font_ids: Vec<usize> = ["Helvetica", "Helvetica-Bold", "Helvetica-Oblique", "Helvetica-BoldOblique", "Courier", "Courier-Bold"].iter().map(|font| add(&mut objects, format!("<< /Type /Font /Subtype /Type1 /BaseFont /{font} /Encoding /WinAnsiEncoding >>"))).collect();
    let font_res = font_ids.iter().enumerate().map(|(i, id)| format!("/F{} {id} 0 R", i + 1)).collect::<Vec<_>>().join(" ");
    let mut page_ids = Vec::new();
    for i in 0..count {
        let packed = miniz_oxide::deflate::compress_to_vec_zlib(pg.pages[i].as_bytes(), 9);
        let mut content = format!("<< /Length {} /Filter /FlateDecode >>\nstream\n", packed.len()).into_bytes();
        content.extend_from_slice(&packed);
        content.extend_from_slice(b"\nendstream");
        objects.push(content);
        let content_id = objects.len();
        let annots: Vec<String> = pg.links[i]
            .iter()
            .map(|l| format!("{} 0 R", add(&mut objects, format!("<< /Type /Annot /Subtype /Link /Rect [{} {} {} {}] /Border [0 0 0] /A << /S /URI /URI {} >> >>", n(l.x), n(l.y), n(l.x + l.w), n(l.y + l.h), pdf_string(&l.url, true)))))
            .collect();
        page_ids.push(add(
            &mut objects,
            format!(
                "<< /Type /Page /Parent {pages_id} 0 R /MediaBox [0 0 {} {}] /Resources << /Font << {font_res} >> >> /Contents {content_id} 0 R{} >>",
                n(W),
                n(H),
                if annots.is_empty() { String::new() } else { format!(" /Annots [{}]", annots.join(" ")) }
            ),
        ));
    }
    let t = pixo_core::time::local_now();
    objects[catalog - 1] = format!("<< /Type /Catalog /Pages {pages_id} 0 R /ViewerPreferences << /DisplayDocTitle true >> >>").into_bytes();
    objects[pages_id - 1] = format!("<< /Type /Pages /Kids [{}] /Count {count} >>", page_ids.iter().map(|p| format!("{p} 0 R")).collect::<Vec<_>>().join(" ")).into_bytes();
    objects[info - 1] = format!("<< /Title {} /Producer (Pixo) /CreationDate (D:{:04}{:02}{:02}{:02}{:02}{:02}) >>", pdf_string(title, false), t.year, t.month, t.day, t.hour, t.minute, t.second).into_bytes();

    let mut out: Vec<u8> = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(o);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    let mut x = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for o in offsets {
        x += &format!("{o:010} 00000 n \n");
    }
    x += &format!("trailer\n<< /Size {} /Root {catalog} 0 R /Info {info} 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1);
    out.extend_from_slice(x.as_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_become_winansi() {
        assert_eq!(ansi_bytes("Aé€•…"), [b'A', 0xE9, 0x80, 0x95, 0x85]);
        assert_eq!(ansi_bytes("☑ → ā 中 😀 ●\t"), b"[x] -> a ? ? \x95    ");
        assert_eq!(ansi_bytes("\u{1}\n"), b"??");
    }

    #[test]
    fn arial_widths_are_read() {
        let w = widths();
        // (Arial's own numbers: a space is 0.278 em, "W" 0.944, bold is wider)
        assert!((w[0][b' ' as usize] - 0.278).abs() < 0.001 && (w[0][b'W' as usize] - 0.944).abs() < 0.001, "{} {}", w[0][32], w[0][b'W' as usize]);
        assert!(w[1][b'a' as usize] > w[0][b'i' as usize] && (w[0][0x80] - 0.556).abs() < 0.001 && w[0][0x95] > 0.3);
        assert!((measure("Hello", 5, 10.0) - 30.0).abs() < 1e-9 && measure("Hello", 1, 10.0) > 20.0);
        assert!(ttf_widths(b"not a font").is_none() && ttf_widths(&[0; 64]).is_none());
    }

    #[test]
    fn wraps_lines() {
        let lines = layout_runs(&runs("one two **three** four five six seven"), 60.0, 10.0, false, false, INK);
        assert!(lines.len() >= 3 && lines.iter().all(|l| l.width <= 60.0 + 1e-6 && !l.toks.is_empty() && !l.toks[0].space && !l.toks[l.toks.len() - 1].space));
        let text: String = lines.iter().map(|l| l.toks.iter().map(|t| t.text.as_str()).collect::<String>()).collect::<Vec<_>>().join(" ");
        assert_eq!(text, "one two three four five six seven");
        // a word longer than the line is cut, nothing lost
        let long = layout_runs(&runs(&"x".repeat(80)), 50.0, 10.0, false, false, INK);
        assert!(long.len() > 5 && long.iter().map(|l| l.toks.iter().map(|t| t.text.len()).sum::<usize>()).sum::<usize>() == 80);
        assert_eq!(layout_runs(&[], 50.0, 10.0, false, false, INK).len(), 1);
    }

    #[test]
    fn strings() {
        assert_eq!(pdf_string("a(b)\\", false), "(a\\(b\\)\\\\)");
        assert_eq!(pdf_string("é", false), "<FEFF00E9>");
        assert_eq!(pdf_string("https://x.test/é(1)", true), "(https://x.test/\\(1\\))");
        assert_eq!((rgb("FF0080"), f(12.345), f(3.0)), ("1 0 0.5".into(), "12.35".into(), "3".into()));
    }
}
