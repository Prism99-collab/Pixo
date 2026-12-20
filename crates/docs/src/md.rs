//! What the document writers share (Pixo 2's DocWriter.cs): the markdown the AI writes, read once into blocks and
//! runs, the house style, and the small helpers of the Office formats.

use crate::re::re;
use crate::{text, xml, zip};

// ───────────────────────────── the house style ─────────────────────────────

pub(crate) const INK: &str = "1F2328";
pub(crate) const MUTED: &str = "6B7280";
pub(crate) const ACCENT: &str = "1F3864";
pub(crate) const ACCENT2: &str = "2F5597";
pub(crate) const ACCENT3: &str = "5B9BD5";
pub(crate) const BAND: &str = "F2F5FA";
pub(crate) const RULE: &str = "D6DCE5";
pub(crate) const SERIES_COLORS: [&str; 8] = ["2F5597", "ED7D31", "70AD47", "FFC000", "5B9BD5", "A5A5A5", "7030A0", "C00000"];

// ───────────────────────────── markdown, read once ─────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Heading,
    Paragraph,
    Bullet,
    Number,
    Code,
    Table,
    Rule,
    Quote,
    PageBreak,
}

#[derive(Clone, Debug)]
pub struct Block {
    pub kind: Kind,
    pub text: String,
    pub level: usize,
    pub rows: Vec<Vec<String>>,
    pub align: Option<Vec<char>>,
    pub num: i64,
    /// A code block's language, lowercase ("chart", "rust"; "" when none was given).
    pub lang: String,
}

impl Block {
    fn new(kind: Kind, text: impl Into<String>) -> Block {
        Block { kind, text: text.into(), level: 0, rows: Vec::new(), align: None, num: 0, lang: String::new() }
    }
}

fn indent(ws: &str) -> usize {
    text::len(&ws.replace('\t', "    ")) / 2
}

fn is_table_row(line: &str) -> bool {
    re!(r"^\s*\|.*\|\s*$").is_match(line)
}

fn is_separator(line: &str) -> bool {
    re!(r"^\s*\|?(\s*:?-{2,}:?\s*\|)+\s*:?-{0,}:?\s*\|?\s*$").is_match(line)
}

fn cells(line: &str) -> Vec<String> {
    // split on | but not on \| (an escaped bar inside a cell)
    let t = line.trim();
    let inner = t.strip_prefix('|').and_then(|t| t.strip_suffix('|')).unwrap_or("");
    re!(r"(?<!\\)\|").split(inner).iter().map(|c| c.replace("\\|", "|").trim().to_string()).collect()
}

pub fn parse(md: &str) -> Vec<Block> {
    let mut blocks: Vec<Block> = Vec::new();
    let md = md.replace('\r', "");
    let lines: Vec<&str> = md.split('\n').collect();
    let mut para = String::new();
    fn flush(para: &mut String, blocks: &mut Vec<Block>) {
        if !para.is_empty() {
            blocks.push(Block::new(Kind::Paragraph, para.trim()));
            para.clear();
        }
    }
    let quote_line = re!(r"^\s*>\s?(.*)$");
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim_end();
        if line.trim_start().starts_with("```") {
            flush(&mut para, &mut blocks);
            let lang = line.trim_start().trim_start_matches('`').trim().to_lowercase();
            let mut code = String::new();
            i += 1;
            while i < lines.len() && !lines[i].trim_start().starts_with("```") {
                code.push_str(lines[i].trim_end());
                code.push('\n');
                i += 1;
            }
            blocks.push(Block { lang, ..Block::new(Kind::Code, code.trim_end_matches('\n')) });
        } else if line.trim().is_empty() {
            flush(&mut para, &mut blocks);
        } else if re!(r"(?i)^\s*(\\pagebreak|\\newpage|\[\s*page\s*break\s*\]|<\s*pagebreak\s*/?\s*>|<!--\s*page\s*break\s*-->|---\s*page\s*break\s*---)\s*$").is_match(line) {
            flush(&mut para, &mut blocks);
            blocks.push(Block::new(Kind::PageBreak, ""));
        } else if is_table_row(line) {
            flush(&mut para, &mut blocks);
            let mut rows = Vec::new();
            let mut align: Option<Vec<char>> = None;
            while i < lines.len() && is_table_row(lines[i]) {
                if is_separator(lines[i]) {
                    if align.is_none() {
                        align = Some(cells(lines[i]).iter().map(|c| if c.starts_with(':') && c.ends_with(':') { 'c' } else if c.ends_with(':') { 'r' } else { 'l' }).collect());
                    }
                } else {
                    rows.push(cells(lines[i]));
                }
                i += 1;
            }
            i -= 1;
            if !rows.is_empty() {
                blocks.push(Block { rows, align, ..Block::new(Kind::Table, "") });
            }
        } else if let Some(h) = re!(r"^\s*(#{1,6})\s+(.*?)\s*#*\s*$").captures(line) {
            flush(&mut para, &mut blocks);
            blocks.push(Block { level: h.at(1).len(), ..Block::new(Kind::Heading, h.at(2).trim()) });
        } else if re!(r"^\s*(?:---+|\*\*\*+|___+)\s*$").is_match(line) {
            flush(&mut para, &mut blocks);
            blocks.push(Block::new(Kind::Rule, ""));
        } else if let Some(q) = quote_line.captures(line) {
            flush(&mut para, &mut blocks);
            let mut quote = q.at(1).trim().to_string();
            while let Some(more) = lines.get(i + 1).and_then(|l| quote_line.captures(l)) {
                quote.push(' ');
                quote.push_str(more.at(1).trim());
                i += 1;
            }
            blocks.push(Block::new(Kind::Quote, quote.trim()));
        } else if let Some(li) = re!(r"^(\s*)([-*•+])\s+(.*)$").captures(line) {
            flush(&mut para, &mut blocks);
            let t = re!(r"^\[\s\]\s+").replace(li.at(3), "☐ ");
            let t = re!(r"^\[[xX]\]\s+").replace(&t, "☑ ");
            blocks.push(Block { level: indent(li.at(1)).min(3), ..Block::new(Kind::Bullet, t) });
        } else if let Some(ni) = re!(r"^(\s*)(\d+)[.)]\s+(.*)$").captures(line) {
            flush(&mut para, &mut blocks);
            blocks.push(Block { level: indent(ni.at(1)).min(3), num: ni.at(2).parse::<i32>().map_or(1, i64::from), ..Block::new(Kind::Number, ni.at(3)) });
        } else {
            // a line ending in two spaces or a backslash keeps its line break
            if !para.is_empty() {
                let before = lines[i - 1];
                para.push(if before.ends_with("  ") || before.ends_with('\\') { '\n' } else { ' ' });
            }
            para.push_str(line.trim().trim_end_matches('\\'));
        }
        i += 1;
    }
    flush(&mut para, &mut blocks);
    blocks
}

/// A piece of a line with one look.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Run {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub link: Option<String>,
}

/// Only web and mail links become clickable (never a file or a script).
fn safe_link(url: &str) -> Option<String> {
    re!(r"(?i)^(https?://|mailto:)").is_match(url).then(|| url.to_string())
}

/// A line of text as runs: bold, italic, code, links (markdown links and bare web addresses).
pub(crate) fn runs(s: &str) -> Vec<Run> {
    let inline = re!(r#"\*\*\*(.+?)\*\*\*|\*\*(.+?)\*\*|__(.+?)__|`([^`]+)`|(?<![\w*])\*([^*\s][^*]*?)\*(?!\w)|(?<![\w_])_([^_\s][^_]*?)_(?![\w_])|\[([^\]]+)\]\(([^)\s]+)\)|(https?://[^\s<>\]\)]+[^\s<>\]\).,;:!?'"])"#);
    let mut list = Vec::new();
    let mut at = 0;
    let plain = |t: &str| Run { text: t.to_string(), ..Run::default() };
    for m in inline.find_iter(s) {
        if m.start() > at {
            list.push(plain(&s[at..m.start()]));
        }
        let g = |i: usize| m.get(i);
        list.push(if let Some(t) = g(1) {
            Run { bold: true, italic: true, ..plain(t) }
        } else if let Some(t) = g(2).or(g(3)) {
            Run { bold: true, ..plain(t) }
        } else if let Some(t) = g(4) {
            Run { code: true, ..plain(t) }
        } else if let Some(t) = g(5).or(g(6)) {
            Run { italic: true, ..plain(t) }
        } else if let Some(t) = g(7) {
            Run { link: safe_link(m.at(8)), ..plain(t) }
        } else {
            Run { link: safe_link(m.at(9)), ..plain(m.at(9)) }
        });
        at = m.end();
    }
    if at < s.len() {
        list.push(plain(&s[at..]));
    }
    list
}

/// The text without its markdown marks.
pub(crate) fn plain(s: &str) -> String {
    runs(s).into_iter().map(|r| r.text).collect()
}

/// Text made safe for XML: the characters XML forbids dropped, the rest escaped.
pub(crate) fn x(s: &str) -> String {
    let clean: String = s.chars().filter(|&c| !matches!(c, '\0'..='\u{8}' | '\u{B}' | '\u{C}' | '\u{E}'..='\u{1F}' | '\u{FFFE}' | '\u{FFFF}')).collect();
    xml::escape(&clean)
}

pub(crate) fn is_total_row(row: &[String]) -> bool {
    row.first().is_some_and(|c| re!(r"(?i)^(grand\s+)?totals?:?$|^sum$|^somme$|^total\s+g[ée]n[ée]ral$|^subtotal$|^sous-total$|^average$|^moyenne$").is_match(plain(c).trim()))
}

pub(crate) fn looks_numeric(cell: &str) -> bool {
    re!(r"(?i)^[-−+(]?\s*[$€£¥₹]?\s*\d[\d\s,.']*\s*(%|[$€£¥₹]|k|m|bn|mad|dh|usd|eur)?\)?$").is_match(plain(cell).trim())
}

/// A column's letters: 0 → A, 26 → AA.
pub(crate) fn col(c: usize) -> String {
    let mut s = String::new();
    let mut c = c + 1;
    while c > 0 {
        s.insert(0, (b'A' + ((c - 1) % 26) as u8) as char);
        c = (c - 1) / 26;
    }
    s
}

pub(crate) fn split_csv(line: &str, sep: char) -> Vec<String> {
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '"' {
            if quoted && chars.peek() == Some(&'"') {
                cur.push('"');
                chars.next();
            } else {
                quoted = !quoted;
            }
        } else if ch == sep && !quoted {
            cells.push(std::mem::take(&mut cur));
        } else {
            cur.push(ch);
        }
    }
    cells.push(cur);
    cells
}

/// The parts of an Office file, in the order they were added. Setting a part again replaces it in place.
#[derive(Default)]
pub(crate) struct Parts(pub Vec<(String, String)>);

impl Parts {
    pub fn set(&mut self, name: impl Into<String>, xml: impl Into<String>) {
        let (name, xml) = (name.into(), xml.into());
        match self.0.iter_mut().find(|(n, _)| *n == name) {
            Some(part) => part.1 = xml,
            None => self.0.push((name, xml)),
        }
    }

    pub fn zip(mut self) -> Result<Vec<u8>, String> {
        // [Content_Types].xml first: some readers expect it there
        self.0.sort_by_key(|(name, _)| name != "[Content_Types].xml");
        let mut w = zip::Writer::new();
        for (name, xml) in &self.0 {
            w.add(name, xml.as_bytes())?;
        }
        Ok(w.finish())
    }
}

pub(crate) const XML_HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>";

pub(crate) fn core_props(title: &str) -> String {
    let now = pixo_core::time::iso_utc(pixo_core::time::now_unix());
    format!(
        "{XML_HEAD}<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:dcterms=\"http://purl.org/dc/terms/\" xmlns:dcmitype=\"http://purl.org/dc/dcmitype/\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">\
<dc:title>{}</dc:title><dcterms:created xsi:type=\"dcterms:W3CDTF\">{now}</dcterms:created><dcterms:modified xsi:type=\"dcterms:W3CDTF\">{now}</dcterms:modified></cp:coreProperties>",
        x(title)
    )
}

pub(crate) const CORE_TYPE: &str = "<Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>";
pub(crate) const CORE_REL: &str = "<Relationship Id=\"rIdCore\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/>";
pub(crate) const TYPES_HEAD: &str = "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/>";
pub(crate) const RELS_OPEN: &str = "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">";
pub(crate) const REL_NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// A file's name made readable: "q3_report-final" → "q3 report final".
pub(crate) fn readable(name: &str) -> String {
    re!(r"[_\-]+").replace(name, " ")
}

/// The document's title: its first heading, else the file's name made readable.
pub(crate) fn title_of(blocks: &[Block], fallback: &str) -> String {
    match blocks.iter().find(|b| b.kind == Kind::Heading) {
        Some(h) => plain(&h.text),
        None => readable(fallback).trim().to_string(),
    }
}

/// `0.###`
pub(crate) fn n(v: f64) -> String {
    text::num(v, 3)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(md: &str) -> Vec<(Kind, String, usize)> {
        parse(md).into_iter().map(|b| (b.kind, b.text, b.level)).collect()
    }

    #[test]
    fn reads_blocks() {
        let md = "# Title ##\nA line  \nkept\\\nand joined\nhere\n\n## Sub\n- one\n  - [ ] todo\n    * [x] done\n3) three\n> quoted\n> more\n\n---\n```rust\nlet a = 1;\n\n  b\n```\n\\newpage\n[ Page Break ]\n| A | B\\|C |\n|:--|--:|\n| 1 | 2 |\ntail";
        let got = kinds(md);
        assert_eq!(
            got,
            vec![
                (Kind::Heading, "Title".into(), 1),
                (Kind::Paragraph, "A line\nkept\nand joined here".into(), 0),
                (Kind::Heading, "Sub".into(), 2),
                (Kind::Bullet, "one".into(), 0),
                (Kind::Bullet, "☐ todo".into(), 1),
                (Kind::Bullet, "☑ done".into(), 2),
                (Kind::Number, "three".into(), 0),
                (Kind::Quote, "quoted more".into(), 0),
                (Kind::Rule, "".into(), 0),
                (Kind::Code, "let a = 1;\n\n  b".into(), 0),
                (Kind::PageBreak, "".into(), 0),
                (Kind::PageBreak, "".into(), 0),
                (Kind::Table, "".into(), 0),
                (Kind::Paragraph, "tail".into(), 0),
            ]
        );
        let blocks = parse(md);
        let table = blocks.iter().find(|b| b.kind == Kind::Table).unwrap();
        assert_eq!(table.rows, vec![vec!["A".to_string(), "B|C".into()], vec!["1".into(), "2".into()]]);
        assert_eq!(table.align, Some(vec!['l', 'r']));
        assert_eq!(blocks.iter().find(|b| b.kind == Kind::Number).unwrap().num, 3);
        assert!(parse("").is_empty() && parse("\r\n \r\n").is_empty());
        assert_eq!(kinds("```\nnever closed"), vec![(Kind::Code, "never closed".into(), 0)]);
        assert_eq!(parse("99999999999999999999. big")[0].num, 1);
    }

    #[test]
    fn reads_runs() {
        let r = runs("a **b** *c* `d` ***e*** __f__ _g_ [h](https://x.test/p) [bad](file:///c) https://y.test/z. 2*3*4 snake_case_name");
        let look: Vec<(&str, bool, bool, bool, Option<&str>)> = r.iter().filter(|r| r.text.trim().len() > 0).map(|r| (r.text.as_str(), r.bold, r.italic, r.code, r.link.as_deref())).collect();
        assert_eq!(
            look,
            vec![
                ("a ", false, false, false, None),
                ("b", true, false, false, None),
                ("c", false, true, false, None),
                ("d", false, false, true, None),
                ("e", true, true, false, None),
                ("f", true, false, false, None),
                ("g", false, true, false, None),
                ("h", false, false, false, Some("https://x.test/p")),
                ("bad", false, false, false, None),
                ("https://y.test/z", false, false, false, Some("https://y.test/z")),
                (". 2*3*4 snake_case_name", false, false, false, None),
            ]
        );
        assert_eq!(plain("**Total** of `x`"), "Total of x");
        assert_eq!(runs(""), vec![]);
    }

    #[test]
    fn helpers() {
        assert_eq!(x("a<b>\u{1}&\u{FFFF}\t\n"), "a&lt;b&gt;&amp;\t\n");
        assert!(is_total_row(&["**Total:**".into()]) && is_total_row(&["Grand  totals".into()]) && is_total_row(&["Total général".into()]) && !is_total_row(&["Totally".into()]) && !is_total_row(&[]));
        for yes in ["12", "-1,234.50", "(45)", "$ 9", "12 %", "3.5k", "1 200 MAD", "€5"] {
            assert!(looks_numeric(yes), "{yes}");
        }
        for no in ["abc", "12 apples", "", "-"] {
            assert!(!looks_numeric(no), "{no}");
        }
        assert_eq!((col(0), col(25), col(26), col(701), col(702)), ("A".into(), "Z".into(), "AA".into(), "ZZ".into(), "AAA".into()));
        assert_eq!(split_csv("a,\"b,c\",\"d\"\"e\",", ','), ["a", "b,c", "d\"e", ""]);
        assert_eq!(title_of(&parse("text\n## The *real* one"), "x"), "The real one");
        assert_eq!(title_of(&parse("text"), "q3_report--final"), "q3 report final");
        assert_eq!((n(26.0), n(1.0 / 3.0)), ("26".into(), "0.333".into()));
    }
}
