//! Excel workbooks (Pixo 2's DocXlsx.cs). Each "## " heading starts a sheet (named after it); the first "# " heading
//! is the workbook's title. Every sheet: its title in row 1, the table's header in row 3 (styled, filters on, frozen
//! below it), the data from row 4. Formulas are written by the AI as if the header were row 1 (the way anyone writes
//! them), and moved down to where the table really is. Numbers, money, percents and ISO dates become real values with
//! formats; a "Total" row is bold with a line above it; columns fit their content; long text wraps. A line
//! "chart: column|bar|line|pie|area [title]" under a table adds a chart of it beside the table. Text under a table
//! becomes notes below it.

use crate::md::*;
use crate::re::{re, Regex};
use crate::text;

const TITLE_ROWS: usize = 2; // the title row and a breath under it: the table's header is row 3 on every sheet
const SHEET_NS: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

#[derive(Default)]
struct SheetSpec {
    name: String,
    title: Option<String>,
    tables: Vec<(Option<String>, Vec<Vec<String>>)>,
    notes: Vec<String>,
    chart: Option<String>,
    chart_title: Option<String>,
}

fn chart_line() -> &'static Regex {
    re!(r"(?i)^\s*chart\s*:\s*(column|columns|bar|bars|line|lines|pie|area|donut|doughnut)\b\s*[-:–]?\s*(.*)$")
}

fn sheets_from(content: &str, fallback_title: &str) -> Vec<SheetSpec> {
    let blocks = parse(content);
    let mut sheets: Vec<SheetSpec> = Vec::new();
    let mut book_title: Option<String> = None;
    let mut open = false; // a sheet is being filled (the last one)
    let mut caption: Option<String> = None;
    fn cur<'a>(sheets: &'a mut Vec<SheetSpec>, open: &mut bool) -> &'a mut SheetSpec {
        if !*open {
            sheets.push(SheetSpec::default());
            *open = true;
        }
        let last = sheets.len() - 1;
        &mut sheets[last]
    }

    if !blocks.iter().any(|b| b.kind == Kind::Table) {
        // no markdown table: CSV-like rows (comma, semicolon or tab)
        let content = content.replace('\r', "");
        let mut lines: Vec<&str> = content.split('\n').filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with("```") && !l.trim_start().starts_with('#')).collect();
        let count = |c: char| lines.iter().take(5).map(|l| l.matches(c).count()).sum::<usize>();
        let sep = ['\t', ';', ','].into_iter().rev().max_by_key(|&c| count(c)).filter(|_| !lines.is_empty()).unwrap_or(',');
        let chart = lines.last().and_then(|l| chart_line().captures(l)).map(|m| (m.at(1).to_lowercase(), m.at(2).trim().to_string()));
        if chart.is_some() {
            lines.pop();
        }
        let mut s = SheetSpec { title: blocks.iter().find(|b| b.kind == Kind::Heading).map(|b| b.text.clone()), ..SheetSpec::default() };
        if let Some((kind, title)) = chart {
            (s.chart, s.chart_title) = (Some(kind), Some(title));
        }
        s.tables.push((None, lines.iter().map(|l| split_csv(l, sep)).collect()));
        sheets.push(s);
    } else {
        for b in &blocks {
            match b.kind {
                Kind::Heading if b.level == 1 && book_title.is_none() && sheets.is_empty() => book_title = Some(plain(&b.text)),
                Kind::Heading if b.level <= 2 => {
                    sheets.push(SheetSpec { title: Some(plain(&b.text)), ..SheetSpec::default() });
                    open = true;
                    caption = None;
                }
                Kind::Heading => caption = Some(plain(&b.text)),
                Kind::Table => cur(&mut sheets, &mut open).tables.push((caption.take(), b.rows.clone())),
                Kind::Paragraph | Kind::Bullet | Kind::Number | Kind::Quote => {
                    let text = plain(&b.text);
                    let s = cur(&mut sheets, &mut open);
                    match chart_line().captures(&text).filter(|_| b.kind == Kind::Paragraph) {
                        Some(m) => {
                            s.chart = Some(m.at(1).to_lowercase());
                            s.chart_title = Some(m.at(2).trim().trim_matches('"').to_string());
                        }
                        None => s.notes.push(match b.kind {
                            Kind::Bullet => format!("• {text}"),
                            Kind::Number => format!("{}. {text}", b.num),
                            _ => text,
                        }),
                    }
                }
                _ => {}
            }
        }
    }
    sheets.retain(|s| !s.tables.is_empty() || !s.notes.is_empty());
    if sheets.is_empty() {
        sheets.push(SheetSpec::default());
    }
    // names: from the headings, Excel's rules (31 letters, no []:*?/\), each different
    let mut used: Vec<String> = Vec::new();
    let count = sheets.len();
    for (i, s) in sheets.iter_mut().enumerate() {
        if s.title.is_none() && i == 0 {
            s.title = book_title.clone();
        }
        let name = re!(r"(?i)^(sheet|feuille|onglet)\s*\d*\s*[:\-–]\s*").replace(s.title.as_deref().unwrap_or(""), "");
        let mut name = re!(r"[\[\]:*?/\\']").replace(&name, " ").trim().to_string();
        if name.is_empty() {
            name = if count == 1 { "Sheet1".into() } else { format!("Sheet{}", i + 1) };
        }
        name = text::prefix_utf16(&name, 31).trim().to_string();
        let base = name.clone();
        let mut k = 2;
        while used.contains(&name.to_lowercase()) {
            name = format!("{} {k}", text::prefix_utf16(&base, 27));
            k += 1;
        }
        used.push(name.to_lowercase());
        if s.title.is_none() {
            s.title = Some(if count == 1 { book_title.clone().unwrap_or_else(|| readable(fallback_title)) } else { name.clone() });
        }
        if i == 0 && book_title.is_some() {
            s.title = book_title.clone(); // the first sheet carries the workbook's title (its tab keeps its own name)
        }
        s.name = name;
    }
    sheets
}

// ───────────── cell values ─────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CellKind {
    Empty,
    Text,
    Number,
    Percent,
    Money,
    Date,
    Formula,
}

#[derive(Clone, Debug, PartialEq)]
struct Cell {
    kind: CellKind,
    text: String,
    value: f64,
    decimals: usize,
    symbol: String,
    symbol_after: bool,
}

impl Cell {
    fn new(kind: CellKind, text: &str) -> Cell {
        Cell { kind, text: text.to_string(), value: 0.0, decimals: 0, symbol: String::new(), symbol_after: false }
    }
}

/// Days since 1899-12-30 (Excel's day numbers) for "2026-12-19" or "2026-12-19 14:30"; `None`: no such date.
fn oa_date(s: &str) -> Option<f64> {
    let part = |from: usize, len: usize| s.get(from..from + len)?.parse::<i64>().ok();
    let (y, m, d) = (part(0, 4)?, part(5, 2)?, part(8, 2)?);
    let leap = y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    let days_in = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if !(1..=9999).contains(&y) || !(1..=12).contains(&m) || d < 1 || d > days_in[(m - 1) as usize] {
        return None;
    }
    let (h, mi) = if s.len() > 10 { (part(11, 2)?, part(14, 2)?) } else { (0, 0) };
    if h > 23 || mi > 59 {
        return None;
    }
    // days from the civil date (the same arithmetic as pixo_core::time)
    let yy = if m <= 2 { y - 1 } else { y };
    let (era, yoe) = (yy.div_euclid(400), yy.rem_euclid(400));
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let unix_days = era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719468;
    Some((unix_days + 25569) as f64 + (h * 60 + mi) as f64 / 1440.0)
}

fn parse_cell(raw: &str) -> Cell {
    // Markdown emphasis can consume multiplication signs and underscores inside formulas.
    let mut s = raw.trim().to_string();
    if !s.starts_with('=') {
        s = plain(&s).trim().to_string();
    }
    if s.is_empty() || matches!(s.as_str(), "-" | "—" | "–") {
        return Cell::new(if s.is_empty() { CellKind::Empty } else { CellKind::Text }, &s);
    }
    if s.starts_with('=') && s.len() > 1 {
        return Cell::new(CellKind::Formula, &s[1..]);
    }
    // ISO dates (and date-times): real dates
    if re!(r"^\d{4}-\d{2}-\d{2}( \d{2}:\d{2})?$").is_match(&s) {
        if let Some(value) = oa_date(&s) {
            return Cell { value, decimals: usize::from(s.len() > 10), ..Cell::new(CellKind::Date, &s) };
        }
    }
    // phone numbers, codes with leading zeros, long ids: text
    if s.starts_with('+') || re!(r"^0\d").is_match(&s) || s.chars().filter(char::is_ascii_digit).count() > 15 {
        return Cell::new(CellKind::Text, &s);
    }
    let pct = s.ends_with('%');
    let body = if pct { s[..s.len() - 1].trim() } else { &s };
    let money = re!("(?i)^(?<pre>[$€£¥₹]|USD|EUR|GBP|MAD|DH|DHS)?\\s*(?<num>[-−+(]?\\s*\\d[\\d\\s\u{A0}\u{202F},.']*\\)?)\\s*(?<post>[$€£¥₹]|USD|EUR|GBP|MAD|DH|DHS|dirhams?)?$");
    let Some(m) = money.captures(body) else { return Cell::new(CellKind::Text, &s) };
    let (pre, post) = (m.at(money.group("pre")), m.at(money.group("post")));
    let mut num = m.at(money.group("num")).replace([' ', '\u{A0}', '\u{202F}', '\''], "").replace('−', "-");
    let mut neg = num.starts_with('(') && num.ends_with(')');
    num = num.trim_matches(['(', ')', '+']).to_string();
    if let Some(rest) = num.strip_prefix('-') {
        neg = !neg;
        num = rest.to_string();
    }
    let Some((mut v, dec)) = try_number(&num) else { return Cell::new(CellKind::Text, &s) };
    if neg {
        v = -v;
    }
    let sym = if !pre.is_empty() { pre } else { post };
    if pct {
        return Cell { value: v / 100.0, decimals: dec, ..Cell::new(CellKind::Percent, &s) };
    }
    if !sym.is_empty() {
        return Cell { value: v, decimals: dec, symbol: symbol_of(sym), symbol_after: pre.is_empty(), ..Cell::new(CellKind::Money, &s) };
    }
    Cell { value: v, decimals: dec, ..Cell::new(CellKind::Number, &s) }
}

fn symbol_of(s: &str) -> String {
    match s.to_uppercase().as_str() {
        "USD" => "$".into(),
        "EUR" => "€".into(),
        "GBP" => "£".into(),
        "DHS" | "DIRHAM" | "DIRHAMS" | "DH" => "DH".into(),
        _ => s.to_string(),
    }
}

/// "1,234.5", "1.234,5", "1234,5", "12,000": the last separator with 1-2 digits after it (or any '.') is the decimal point.
fn try_number(s: &str) -> Option<(f64, usize)> {
    if !re!(r"^\d[\d,.]*$").is_match(s) {
        return None;
    }
    let (last_dot, last_comma) = (s.rfind('.'), s.rfind(','));
    let norm = match (last_dot, last_comma) {
        (Some(d), Some(c)) => {
            if d > c {
                s.replace(',', "")
            } else {
                s.replace('.', "").replace(',', ".")
            }
        }
        (None, Some(_)) => {
            if re!(r"^\d{1,3}(,\d{3})+$").is_match(s) {
                s.replace(',', "")
            } else if s.matches(',').count() == 1 {
                s.replace(',', ".")
            } else {
                s.replace(',', "")
            }
        }
        (Some(_), None) if re!(r"^\d{1,3}(\.\d{3}){2,}$").is_match(s) => s.replace('.', ""), // 1.234.567
        _ => s.to_string(),
    };
    if norm.matches('.').count() > 1 {
        return None;
    }
    let v: f64 = norm.parse().ok()?;
    Some((v, norm.find('.').map_or(0, |dot| norm.len() - dot - 1)))
}

/// The format a column's numbers share: money with its symbol, percents, decimals, plain counts, years/ids.
fn column_format(header: &str, cells: &[&Cell]) -> String {
    let nums: Vec<&&Cell> = cells.iter().filter(|c| matches!(c.kind, CellKind::Number | CellKind::Money | CellKind::Percent | CellKind::Date)).collect();
    // a column of formulas only: a percent when its header says so (progress, share, rate...)
    if nums.is_empty() {
        return if !cells.iter().any(|c| c.kind == CellKind::Formula) {
            String::new()
        } else if re!(r"(?i)%|percent|pourcent|progress|progr[eè]s|rate|taux|share|ratio|margin|marge|completion|growth|croissance|avancement").is_match(header) {
            "0%".into()
        } else {
            "#,##0.00".into()
        };
    }
    let how_many = |kind: CellKind| nums.iter().filter(|c| c.kind == kind).count();
    if how_many(CellKind::Date) * 2 > nums.len() {
        return if nums.iter().any(|c| c.decimals == 1) { "yyyy-mm-dd hh:mm".into() } else { "yyyy-mm-dd".into() };
    }
    let max_dec = nums.iter().map(|c| c.decimals).max().unwrap_or(0);
    let dec = max_dec.min(2);
    let d = if dec > 0 { format!(".{}", "0".repeat(dec)) } else { String::new() };
    // the symbol most of the money cells carry (the first one met when two are as common)
    let mut groups: Vec<((&str, bool), usize)> = Vec::new();
    for c in nums.iter().filter(|c| c.kind == CellKind::Money) {
        let key = (c.symbol.as_str(), c.symbol_after);
        match groups.iter_mut().find(|g| g.0 == key) {
            Some(g) => g.1 += 1,
            None => groups.push((key, 1)),
        }
    }
    if let Some(&((symbol, after), _)) = groups.iter().rev().max_by_key(|g| g.1) {
        let q = format!("\"{}\"", symbol.replace('"', ""));
        let fmt = if after {
            format!("#,##0{d}\\ {q}")
        } else if symbol.encode_utf16().count() > 1 {
            format!("{q}\\ #,##0{d}")
        } else {
            format!("{q}#,##0{d}")
        };
        return format!("{fmt};-{fmt}");
    }
    if how_many(CellKind::Percent) * 2 > nums.len() {
        return format!("0{}%", if max_dec > 0 { ".0" } else { "" });
    }
    let yearish = re!(r"(?i)\b(year|ann[ée]e|id|code|zip|postal|no\.?|n°|#|number|num[ée]ro|ref)\b").is_match(header)
        || nums.iter().all(|c| c.kind == CellKind::Number && c.decimals == 0 && (1900.0..=2100.0).contains(&c.value));
    if yearish {
        return "0".into();
    }
    format!("#,##0{d}")
}

/// A formula written as if the header were row 1: its row numbers moved down to the table's real place.
fn shift_formula(f: &str, by: usize) -> String {
    if by == 0 {
        return f.to_string();
    }
    let mut sb = String::new();
    // Protect literal strings and quoted sheet names such as 'Q1'.
    for part in re!(r#"("(?:[^"]|"")*"|'(?:[^']|'')*')"#).split(f) {
        if part.starts_with('"') || part.starts_with('\'') {
            sb += part;
            continue;
        }
        sb += &re!(r"(?<![A-Za-z_\d.$])(\$?)([A-Za-z]{1,3})(\$?)(\d+)(?![\d(!A-Za-z_])").replace_with(part, |m| {
            // locked rows ($14) too: they were written in the same "header in row 1" picture
            match m.at(4).parse::<usize>() {
                Ok(row) if (1..=1_048_000).contains(&row) => format!("{}{}{}{}", m.at(1), m.at(2).to_uppercase(), m.at(3), row + by),
                _ => m.as_str().to_string(),
            }
        });
    }
    sb
}

// ───────────── styles ─────────────

struct XlStyles {
    fmts: Vec<String>,
    xfs: Vec<String>,
    xf_index: Vec<String>,
}

const F_BODY: usize = 0;
const F_HEADER: usize = 1;
const F_BOLD: usize = 2;
const F_TITLE: usize = 3;
const F_NOTE: usize = 4;
const F_CAPTION: usize = 5;
const L_NONE: usize = 0;
const L_HEADER: usize = 2;
const L_BAND: usize = 3;
const L_TOTAL: usize = 4;
const B_NONE: usize = 0;
const B_THIN: usize = 1;
const B_TOTAL: usize = 2;

impl XlStyles {
    fn new() -> XlStyles {
        XlStyles { fmts: Vec::new(), xfs: vec!["<xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/>".into()], xf_index: vec![String::new()] }
    }

    fn fmt(&mut self, code: &str) -> usize {
        if code.is_empty() {
            return 0;
        }
        164 + match self.fmts.iter().position(|f| f == code) {
            Some(i) => i,
            None => {
                self.fmts.push(code.to_string());
                self.fmts.len() - 1
            }
        }
    }

    fn xf(&mut self, font: usize, fill: usize, border: usize, fmt: &str, h: &str, wrap: bool, v: &str) -> usize {
        let f = self.fmt(fmt);
        let key = format!("{font}|{fill}|{border}|{f}|{h}|{wrap}|{v}");
        if let Some(i) = self.xf_index.iter().position(|k| *k == key) {
            return i;
        }
        let align = format!("<alignment vertical=\"{v}\"{}{}/>", if h.is_empty() { String::new() } else { format!(" horizontal=\"{h}\"") }, if wrap { " wrapText=\"1\"" } else { "" });
        self.xfs.push(format!("<xf numFmtId=\"{f}\" fontId=\"{font}\" fillId=\"{fill}\" borderId=\"{border}\" xfId=\"0\" applyNumberFormat=\"1\" applyFont=\"1\" applyFill=\"1\" applyBorder=\"1\" applyAlignment=\"1\">{align}</xf>"));
        self.xf_index.push(key);
        self.xfs.len() - 1
    }

    fn xml(&self) -> String {
        let font = |inner: &str| format!("<font>{inner}<name val=\"Calibri\"/><family val=\"2\"/><scheme val=\"minor\"/></font>");
        let fill = |rgb: &str| format!("<fill><patternFill patternType=\"solid\"><fgColor rgb=\"FF{rgb}\"/><bgColor indexed=\"64\"/></patternFill></fill>");
        let side = |name: &str, style: &str, rgb: &str| format!("<{name} style=\"{style}\"><color rgb=\"FF{rgb}\"/></{name}>");
        let mut sb = format!("{XML_HEAD}<styleSheet xmlns=\"{SHEET_NS}\">");
        if !self.fmts.is_empty() {
            sb += &format!("<numFmts count=\"{}\">", self.fmts.len());
            for (i, code) in self.fmts.iter().enumerate() {
                sb += &format!("<numFmt numFmtId=\"{}\" formatCode=\"{}\"/>", 164 + i, x(code));
            }
            sb += "</numFmts>";
        }
        sb += "<fonts count=\"6\">";
        sb += &font(&format!("<sz val=\"11\"/><color rgb=\"FF{INK}\"/>"));
        sb += &font("<b/><sz val=\"11\"/><color rgb=\"FFFFFFFF\"/>");
        sb += &font(&format!("<b/><sz val=\"11\"/><color rgb=\"FF{INK}\"/>"));
        sb += &font(&format!("<b/><sz val=\"16\"/><color rgb=\"FF{ACCENT}\"/>"));
        sb += &font(&format!("<i/><sz val=\"10\"/><color rgb=\"FF{MUTED}\"/>"));
        sb += &font(&format!("<b/><sz val=\"12\"/><color rgb=\"FF{ACCENT2}\"/>"));
        sb += "</fonts>";
        sb += "<fills count=\"5\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill>";
        sb += &(fill(ACCENT) + &fill(BAND) + &fill("E3E9F3") + "</fills>");
        sb += "<borders count=\"3\"><border><left/><right/><top/><bottom/><diagonal/></border>";
        for top in [side("top", "thin", RULE), side("top", "medium", ACCENT2)] {
            sb += &format!("<border>{}{}{top}{}<diagonal/></border>", side("left", "thin", RULE), side("right", "thin", RULE), side("bottom", "thin", RULE));
        }
        sb += "</borders>";
        sb += "<cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs>";
        sb += &format!("<cellXfs count=\"{}\">{}</cellXfs>", self.xfs.len(), self.xfs.concat());
        sb += "<cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles>";
        sb + "</styleSheet>"
    }
}

// ───────────── the workbook ─────────────

struct ChartTable {
    header_row: usize,
    first: usize,
    last: usize,
    num_cols: Vec<usize>,
}

/// A number as .NET's "R" writes it: the shortest text that reads back the same.
fn r(v: f64) -> String {
    format!("{v}")
}

pub(crate) fn xlsx(content: &str, fallback_title: &str) -> Result<Vec<u8>, String> {
    let sheets = sheets_from(content, fallback_title);
    let mut st = XlStyles::new();
    let mut parts = Parts::default();
    let (mut types, mut book_sheets, mut book_rels, mut defined) = (String::new(), String::new(), String::new(), String::new());
    let mut charts = 0;

    for (si, s) in sheets.iter().enumerate() {
        let mut rows_xml = String::new();
        let mut widths: Vec<f64> = Vec::new();
        let mut wrap_cols: Vec<usize> = Vec::new();
        let mut max_col = 1;
        let mut filter: Option<String> = None;
        let mut chart_table: Option<ChartTable> = None;

        fn width(widths: &mut Vec<f64>, c: usize, w: f64) {
            if widths.len() <= c {
                widths.resize(c + 1, 0.0);
            }
            widths[c] = widths[c].max(w);
        }
        let row = |rows_xml: &mut String, row: usize, cells: &str, height: Option<f64>| {
            *rows_xml += &format!("<row r=\"{row}\"{}>{cells}</row>", height.map(|h| format!(" ht=\"{}\" customHeight=\"1\"", n(h))).unwrap_or_default());
        };
        let str_cell = |c: usize, row: usize, text: &str, xf: usize| format!("<c r=\"{}{row}\" s=\"{xf}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>", col(c), x(text));

        // the title
        let title_xf = st.xf(F_TITLE, L_NONE, B_NONE, "", "", false, "center");
        row(&mut rows_xml, 1, &str_cell(0, 1, s.title.as_deref().unwrap_or(&s.name), title_xf), Some(26.0));
        let mut r_at = TITLE_ROWS; // the last row written (1-based)

        for (ti, (caption, table)) in s.tables.iter().enumerate() {
            if table.is_empty() {
                continue;
            }
            let cols = table.iter().map(Vec::len).max().unwrap_or(0);
            max_col = max_col.max(cols);
            if ti != 0 {
                r_at += 1; // a blank row between two tables
                if let Some(caption) = caption {
                    r_at += 1;
                    let xf = st.xf(F_CAPTION, L_NONE, B_NONE, "", "", false, "center");
                    row(&mut rows_xml, r_at, &str_cell(0, r_at, caption, xf), Some(20.0));
                }
            }
            let header = &table[0];
            let data = &table[1..];
            let parsed: Vec<Vec<Cell>> = data.iter().map(|row| (0..cols).map(|c| parse_cell(row.get(c).map_or("", String::as_str))).collect()).collect();
            let formats: Vec<String> = (0..cols)
                .map(|c| {
                    let column: Vec<&Cell> = parsed.iter().zip(data).filter(|(_, d)| !is_total_row(d)).map(|(p, _)| &p[c]).collect();
                    column_format(&header.get(c).map(|h| plain(h)).unwrap_or_default(), &column)
                })
                .collect();
            let numeric: Vec<bool> = formats.iter().map(|f| !f.is_empty()).collect();

            // the header row
            r_at += 1;
            if ti == 0 {
                r_at = TITLE_ROWS + 1;
            }
            let header_row = r_at;
            let mut hx = String::new();
            for c in 0..cols {
                let text = header.get(c).map(|h| plain(h)).unwrap_or_default();
                let xf = st.xf(F_HEADER, L_HEADER, B_THIN, "", if numeric[c] { "right" } else { "left" }, true, "center");
                hx += &str_cell(c, header_row, &text, xf);
                width(&mut widths, c, (text::len(&text) as f64 * 1.1 + 4.0).min(30.0));
            }
            row(&mut rows_xml, header_row, &hx, Some(24.0));

            // the data
            let shift = header_row - 1; // formulas were written with the header in row 1
            for (i, cells) in parsed.iter().enumerate() {
                r_at += 1;
                let total = is_total_row(&data[i]);
                let fill = if total { L_TOTAL } else if i % 2 == 1 { L_BAND } else { L_NONE };
                let border = if total { B_TOTAL } else { B_THIN };
                let mut cx = String::new();
                for (c, cell) in cells.iter().enumerate() {
                    let bold = total || data[i].get(c).is_some_and(|t| re!(r"^\*\*.+\*\*$").is_match(t.trim()));
                    let font = if bold { F_BOLD } else { F_BODY };
                    let name = format!("{}{r_at}", col(c));
                    match cell.kind {
                        CellKind::Formula => {
                            let xf = st.xf(font, fill, border, &formats[c], if numeric[c] { "right" } else { "" }, false, "center");
                            cx += &format!("<c r=\"{name}\" s=\"{xf}\"><f>{}</f></c>", x(&shift_formula(&cell.text, shift)));
                            width(&mut widths, c, 12.0);
                        }
                        CellKind::Number | CellKind::Money | CellKind::Percent | CellKind::Date => {
                            let fmt = if !formats[c].is_empty() { formats[c].as_str() } else if cell.kind == CellKind::Percent { "0%" } else { "" };
                            let xf = st.xf(font, fill, border, fmt, "right", false, "center");
                            cx += &format!("<c r=\"{name}\" s=\"{xf}\"><v>{}</v></c>", r(cell.value));
                            width(&mut widths, c, text::len(&cell.text) as f64 + 4.0);
                        }
                        _ => {
                            let long = cell.text.encode_utf16().count() > 48;
                            if long && !wrap_cols.contains(&c) {
                                wrap_cols.push(c);
                            }
                            let xf = st.xf(font, fill, border, "", "", long, if long { "top" } else { "center" });
                            cx += &str_cell(c, r_at, &cell.text, xf);
                            width(&mut widths, c, (text::len(&cell.text) as f64 * 1.05 + 3.0).min(50.0));
                        }
                    }
                }
                row(&mut rows_xml, r_at, &cx, None);
            }
            if filter.is_none() && !data.is_empty() {
                let last_data = r_at - usize::from(is_total_row(&data[data.len() - 1]));
                filter = Some(format!("{}{header_row}:{}{last_data}", col(0), col(cols - 1)));
                let mut num_cols: Vec<usize> = (1..cols).filter(|&c| numeric[c] && !formats[c].starts_with("yyyy") && formats[c] != "0").collect();
                // percents beside amounts would flatten the chart: amounts only, unless it's all percents
                if num_cols.iter().any(|&c| !formats[c].contains('%')) {
                    num_cols.retain(|&c| !formats[c].contains('%'));
                }
                if !num_cols.is_empty() && last_data > header_row {
                    chart_table = Some(ChartTable { header_row, first: header_row + 1, last: last_data, num_cols });
                }
            }
        }

        // notes under the tables
        if !s.notes.is_empty() {
            r_at += 1;
            let xf = st.xf(F_NOTE, L_NONE, B_NONE, "", "", false, "top");
            for note in &s.notes {
                r_at += 1;
                row(&mut rows_xml, r_at, &str_cell(0, r_at, note, xf), None);
            }
        }

        // the sheet
        let mut sx = format!("{XML_HEAD}<worksheet xmlns=\"{SHEET_NS}\" xmlns:r=\"{REL_NS}\">");
        sx += "<sheetPr><pageSetUpPr fitToPage=\"1\"/></sheetPr>";
        sx += &format!("<dimension ref=\"A1:{}{}\"/>", col(max_col - 1), r_at.max(1));
        sx += &format!("<sheetViews><sheetView {}showGridLines=\"0\" workbookViewId=\"0\">", if si == 0 { "tabSelected=\"1\" " } else { "" });
        if filter.is_some() {
            let below = TITLE_ROWS + 2;
            sx += &format!("<pane ySplit=\"{}\" topLeftCell=\"A{below}\" activePane=\"bottomLeft\" state=\"frozen\"/><selection pane=\"bottomLeft\" activeCell=\"A{below}\" sqref=\"A{below}\"/>", TITLE_ROWS + 1);
        }
        sx += "</sheetView></sheetViews><sheetFormatPr defaultRowHeight=\"18\" customHeight=\"1\"/><cols>";
        for c in 0..max_col {
            let w = widths.get(c).copied().filter(|&w| w > 0.0).unwrap_or(10.0).clamp(9.0, if wrap_cols.contains(&c) { 52.0 } else { 46.0 });
            sx += &format!("<col min=\"{0}\" max=\"{0}\" width=\"{1}\" customWidth=\"1\"/>", c + 1, n(w));
        }
        sx += &format!("</cols><sheetData>{rows_xml}</sheetData>");
        let quoted = format!("'{}'", s.name.replace('\'', "''"));
        if let Some(filter) = &filter {
            sx += &format!("<autoFilter ref=\"{filter}\"/>");
            defined += &format!("<definedName name=\"_xlnm._FilterDatabase\" localSheetId=\"{si}\" hidden=\"1\">{}!{}</definedName>", x(&quoted), re!(r"([A-Z]+)(\d+)").replace(filter, "$$$1$$$2"));
        }
        if max_col > 1 {
            sx += &format!("<mergeCells count=\"1\"><mergeCell ref=\"A1:{}1\"/></mergeCells>", col(max_col - 1));
        }
        sx += "<pageMargins left=\"0.5\" right=\"0.5\" top=\"0.6\" bottom=\"0.6\" header=\"0.3\" footer=\"0.3\"/>";
        sx += &format!("<pageSetup orientation=\"{}\" fitToWidth=\"1\" fitToHeight=\"0\"/>", if max_col > 6 { "landscape" } else { "portrait" });

        // a chart beside the table
        let mut sheet_rels = None;
        if let (Some(_), Some(ct)) = (&s.chart, &chart_table) {
            charts += 1;
            sx += "<drawing r:id=\"rId1\"/>";
            sheet_rels = Some(format!("{XML_HEAD}{RELS_OPEN}<Relationship Id=\"rId1\" Type=\"{REL_NS}/drawing\" Target=\"../drawings/drawing{charts}.xml\"/></Relationships>"));
            let from_col = max_col + 1;
            parts.set(
                format!("xl/drawings/drawing{charts}.xml"),
                format!(
                    "{XML_HEAD}<xdr:wsDr xmlns:xdr=\"http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"{REL_NS}\" xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\">\
<xdr:twoCellAnchor editAs=\"oneCell\"><xdr:from><xdr:col>{from_col}</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{TITLE_ROWS}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from><xdr:to><xdr:col>{}</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to>\
<xdr:graphicFrame macro=\"\"><xdr:nvGraphicFramePr><xdr:cNvPr id=\"2\" name=\"Chart {charts}\"/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr><xdr:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/></xdr:xfrm>\
<a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/chart\"><c:chart r:id=\"rId1\"/></a:graphicData></a:graphic></xdr:graphicFrame><xdr:clientData/></xdr:twoCellAnchor></xdr:wsDr>",
                    from_col + 8,
                    TITLE_ROWS + 18
                ),
            );
            parts.set(format!("xl/drawings/_rels/drawing{charts}.xml.rels"), format!("{XML_HEAD}{RELS_OPEN}<Relationship Id=\"rId1\" Type=\"{REL_NS}/chart\" Target=\"../charts/chart{charts}.xml\"/></Relationships>"));
            parts.set(format!("xl/charts/chart{charts}.xml"), chart_xml(s, ct));
            types += &format!("<Override PartName=\"/xl/drawings/drawing{charts}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.drawing+xml\"/>");
            types += &format!("<Override PartName=\"/xl/charts/chart{charts}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.drawingml.chart+xml\"/>");
        }
        sx += "</worksheet>";
        let no = si + 1;
        parts.set(format!("xl/worksheets/sheet{no}.xml"), sx);
        if let Some(rels) = sheet_rels {
            parts.set(format!("xl/worksheets/_rels/sheet{no}.xml.rels"), rels);
        }
        types += &format!("<Override PartName=\"/xl/worksheets/sheet{no}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>");
        book_sheets += &format!("<sheet name=\"{}\" sheetId=\"{no}\" r:id=\"rId{no}\"/>", x(&s.name));
        book_rels += &format!("<Relationship Id=\"rId{no}\" Type=\"{REL_NS}/worksheet\" Target=\"worksheets/sheet{no}.xml\"/>");
    }

    parts.set(
        "[Content_Types].xml",
        format!("{XML_HEAD}{TYPES_HEAD}<Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/><Override PartName=\"/xl/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml\"/>{types}{CORE_TYPE}</Types>"),
    );
    parts.set("_rels/.rels", format!("{XML_HEAD}{RELS_OPEN}<Relationship Id=\"rId1\" Type=\"{REL_NS}/officeDocument\" Target=\"xl/workbook.xml\"/>{CORE_REL}</Relationships>"));
    parts.set("docProps/core.xml", core_props(sheets[0].title.as_deref().unwrap_or(fallback_title)));
    parts.set(
        "xl/workbook.xml",
        format!(
            "{XML_HEAD}<workbook xmlns=\"{SHEET_NS}\" xmlns:r=\"{REL_NS}\"><bookViews><workbookView activeTab=\"0\"/></bookViews><sheets>{book_sheets}</sheets>{}<calcPr calcId=\"191029\" fullCalcOnLoad=\"1\"/></workbook>",
            if defined.is_empty() { String::new() } else { format!("<definedNames>{defined}</definedNames>") }
        ),
    );
    parts.set("xl/_rels/workbook.xml.rels", format!("{XML_HEAD}{RELS_OPEN}{book_rels}<Relationship Id=\"rId{}\" Type=\"{REL_NS}/styles\" Target=\"styles.xml\"/></Relationships>", sheets.len() + 1));
    parts.set("xl/styles.xml", st.xml());
    parts.zip()
}

/// A chart of a table: the first column as categories, the number columns as series (pie: the first one).
fn chart_xml(s: &SheetSpec, t: &ChartTable) -> String {
    let sheet = x(&format!("'{}'", s.name.replace('\'', "''")));
    let (header_row, first, last) = (t.header_row, t.first, t.last);
    let kind = match s.chart.as_deref().unwrap_or("") {
        "bar" | "bars" => "bar",
        "line" | "lines" => "line",
        "pie" => "pie",
        "donut" | "doughnut" => "doughnut",
        "area" => "area",
        _ => "col",
    };
    let round = matches!(kind, "pie" | "doughnut");
    let series: Vec<usize> = t.num_cols.iter().copied().take(if round { 1 } else { 6 }).collect();
    let mut sb = String::new();
    for (i, &c) in series.iter().enumerate() {
        let color = SERIES_COLORS[i % SERIES_COLORS.len()];
        let cl = col(c);
        sb += &format!("<c:ser><c:idx val=\"{i}\"/><c:order val=\"{i}\"/><c:tx><c:strRef><c:f>{sheet}!${cl}${header_row}</c:f></c:strRef></c:tx>");
        if round {
            sb += "<c:spPr><a:ln w=\"19050\"><a:solidFill><a:srgbClr val=\"FFFFFF\"/></a:solidFill></a:ln></c:spPr>";
            for p in 0..=(last - first) {
                sb += &format!("<c:dPt><c:idx val=\"{p}\"/><c:bubble3D val=\"0\"/><c:spPr><a:solidFill><a:srgbClr val=\"{}\"/></a:solidFill><a:ln w=\"19050\"><a:solidFill><a:srgbClr val=\"FFFFFF\"/></a:solidFill></a:ln></c:spPr></c:dPt>", SERIES_COLORS[p % SERIES_COLORS.len()]);
            }
            sb += "<c:dLbls><c:numFmt formatCode=\"0%\" sourceLinked=\"0\"/><c:spPr><a:noFill/><a:ln><a:noFill/></a:ln></c:spPr><c:txPr><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:defRPr sz=\"1000\" b=\"1\"><a:solidFill><a:srgbClr val=\"FFFFFF\"/></a:solidFill></a:defRPr></a:pPr><a:endParaRPr lang=\"en-US\"/></a:p></c:txPr><c:showLegendKey val=\"0\"/><c:showVal val=\"0\"/><c:showCatName val=\"0\"/><c:showSerName val=\"0\"/><c:showPercent val=\"1\"/><c:showBubbleSize val=\"0\"/><c:showLeaderLines val=\"0\"/></c:dLbls>";
        } else if kind == "line" {
            sb += &format!("<c:spPr><a:ln w=\"28575\" cap=\"rnd\"><a:solidFill><a:srgbClr val=\"{color}\"/></a:solidFill><a:round/></a:ln></c:spPr><c:marker><c:symbol val=\"circle\"/><c:size val=\"5\"/><c:spPr><a:solidFill><a:srgbClr val=\"{color}\"/></a:solidFill><a:ln><a:noFill/></a:ln></c:spPr></c:marker>");
        } else {
            sb += &format!("<c:spPr><a:solidFill><a:srgbClr val=\"{color}\"/></a:solidFill><a:ln><a:noFill/></a:ln></c:spPr>{}", if matches!(kind, "col" | "bar") { "<c:invertIfNegative val=\"0\"/>" } else { "" });
        }
        sb += &format!("<c:cat><c:strRef><c:f>{sheet}!$A${first}:$A${last}</c:f></c:strRef></c:cat>");
        sb += &format!("<c:val><c:numRef><c:f>{sheet}!${cl}${first}:${cl}${last}</c:f></c:numRef></c:val>");
        if kind == "line" {
            sb += "<c:smooth val=\"0\"/>";
        }
        sb += "</c:ser>";
    }
    let bar = kind == "bar";
    let axis_text = format!("<c:txPr><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:defRPr sz=\"900\"><a:solidFill><a:srgbClr val=\"{MUTED}\"/></a:solidFill></a:defRPr></a:pPr><a:endParaRPr lang=\"en-US\"/></a:p></c:txPr>");
    let axes = if round {
        String::new()
    } else {
        format!(
            "<c:catAx><c:axId val=\"500000001\"/><c:scaling><c:orientation val=\"{}\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"{}\"/><c:numFmt formatCode=\"General\" sourceLinked=\"1\"/><c:majorTickMark val=\"none\"/><c:minorTickMark val=\"none\"/><c:tickLblPos val=\"nextTo\"/><c:spPr><a:ln w=\"9525\"><a:solidFill><a:srgbClr val=\"{RULE}\"/></a:solidFill></a:ln></c:spPr>{axis_text}<c:crossAx val=\"500000002\"/><c:crosses val=\"autoZero\"/><c:auto val=\"1\"/><c:lblAlgn val=\"ctr\"/><c:lblOffset val=\"100\"/><c:noMultiLvlLbl val=\"0\"/></c:catAx>\
<c:valAx><c:axId val=\"500000002\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"{}\"/><c:majorGridlines><c:spPr><a:ln w=\"9525\"><a:solidFill><a:srgbClr val=\"EEF1F5\"/></a:solidFill></a:ln></c:spPr></c:majorGridlines><c:numFmt formatCode=\"General\" sourceLinked=\"1\"/><c:majorTickMark val=\"none\"/><c:minorTickMark val=\"none\"/><c:tickLblPos val=\"nextTo\"/><c:spPr><a:ln><a:noFill/></a:ln></c:spPr>{axis_text}<c:crossAx val=\"500000001\"/><c:crosses val=\"{}\"/><c:crossBetween val=\"between\"/></c:valAx>",
            if bar { "maxMin" } else { "minMax" },
            if bar { "l" } else { "b" },
            if bar { "t" } else { "l" },
            if bar { "max" } else { "autoZero" }
        )
    };
    const AX: &str = "<c:axId val=\"500000001\"/><c:axId val=\"500000002\"/>";
    let group = match kind {
        "col" | "bar" => format!("<c:barChart><c:barDir val=\"{kind}\"/><c:grouping val=\"clustered\"/><c:varyColors val=\"0\"/>{sb}<c:gapWidth val=\"70\"/><c:overlap val=\"-10\"/>{AX}</c:barChart>"),
        "line" => format!("<c:lineChart><c:grouping val=\"standard\"/><c:varyColors val=\"0\"/>{sb}<c:marker val=\"1\"/>{AX}</c:lineChart>"),
        "area" => format!("<c:areaChart><c:grouping val=\"standard\"/><c:varyColors val=\"0\"/>{sb}{AX}</c:areaChart>"),
        "doughnut" => format!("<c:doughnutChart><c:varyColors val=\"1\"/>{sb}<c:firstSliceAng val=\"0\"/><c:holeSize val=\"55\"/></c:doughnutChart>"),
        _ => format!("<c:pieChart><c:varyColors val=\"1\"/>{sb}<c:firstSliceAng val=\"0\"/></c:pieChart>"),
    };
    let title = match s.chart_title.as_deref().filter(|t| !t.trim().is_empty()) {
        Some(t) => t,
        None if series.len() == 1 => "",
        None => s.title.as_deref().unwrap_or(""),
    };
    let title_xml = if title.is_empty() {
        "<c:autoTitleDeleted val=\"1\"/>".to_string()
    } else {
        format!("<c:title><c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:defRPr sz=\"1300\" b=\"1\"><a:solidFill><a:srgbClr val=\"{INK}\"/></a:solidFill></a:defRPr></a:pPr><a:r><a:rPr lang=\"en-US\" sz=\"1300\" b=\"1\"><a:solidFill><a:srgbClr val=\"{INK}\"/></a:solidFill></a:rPr><a:t>{}</a:t></a:r></a:p></c:rich></c:tx><c:overlay val=\"0\"/></c:title><c:autoTitleDeleted val=\"0\"/>", x(title))
    };
    let legend = if round || series.len() > 1 { format!("<c:legend><c:legendPos val=\"b\"/><c:overlay val=\"0\"/>{axis_text}</c:legend>") } else { String::new() };
    format!(
        "{XML_HEAD}<c:chartSpace xmlns:c=\"http://schemas.openxmlformats.org/drawingml/2006/chart\" xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" xmlns:r=\"{REL_NS}\"><c:roundedCorners val=\"0\"/><c:chart>{title_xml}<c:plotArea><c:layout/>{group}{axes}<c:spPr><a:noFill/><a:ln><a:noFill/></a:ln></c:spPr></c:plotArea>{legend}<c:plotVisOnly val=\"1\"/><c:dispBlanksAs val=\"gap\"/></c:chart>\
<c:spPr><a:solidFill><a:srgbClr val=\"FFFFFF\"/></a:solidFill><a:ln w=\"9525\"><a:solidFill><a:srgbClr val=\"{RULE}\"/></a:solidFill></a:ln></c:spPr></c:chartSpace>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(raw: &str) -> (CellKind, f64, usize, String, bool) {
        let c = parse_cell(raw);
        (c.kind, c.value, c.decimals, c.symbol, c.symbol_after)
    }

    #[test]
    fn reads_cells() {
        use CellKind::*;
        assert_eq!(cell("1,234.5"), (Number, 1234.5, 1, "".into(), false));
        assert_eq!(cell("1.234,56"), (Number, 1234.56, 2, "".into(), false));
        assert_eq!(cell("12,000"), (Number, 12000.0, 0, "".into(), false));
        assert_eq!(cell("1234,5"), (Number, 1234.5, 1, "".into(), false));
        assert_eq!(cell("1.234.567"), (Number, 1234567.0, 0, "".into(), false));
        assert_eq!(cell("**$1,200**"), (Money, 1200.0, 0, "$".into(), false));
        assert_eq!(cell("(45.10) EUR"), (Money, -45.1, 2, "€".into(), true));
        assert_eq!(cell("1\u{202F}200 dirhams"), (Money, 1200.0, 0, "DH".into(), true));
        assert_eq!(cell("−12 %"), (Percent, -0.12, 0, "".into(), false));
        assert_eq!(cell("2026-12-19"), (Date, 46375.0, 0, "".into(), false));
        assert_eq!(cell("1900-03-01 12:00"), (Date, 61.5, 1, "".into(), false));
        for text in ["2026-02-30", "+212 600", "007", "1234567890123456", "abc", "—", "1.2.3", "12 apples"] {
            assert_eq!(parse_cell(text).kind, Text, "{text}");
        }
        assert_eq!((parse_cell("").kind, parse_cell("=SUM(B2:B4)*2").text, parse_cell("=").kind), (Empty, "SUM(B2:B4)*2".into(), Text));
    }

    #[test]
    fn formats_and_formulas() {
        let cells: Vec<Cell> = ["$1,200.50", "$3", "x"].iter().map(|t| parse_cell(t)).collect();
        assert_eq!(column_format("Price", &cells.iter().collect::<Vec<_>>()), "\"$\"#,##0.00;-\"$\"#,##0.00");
        let f = |header: &str, raw: &[&str]| {
            let cells: Vec<Cell> = raw.iter().map(|t| parse_cell(t)).collect();
            column_format(header, &cells.iter().collect::<Vec<_>>())
        };
        assert_eq!(f("Cost", &["12 MAD", "5 MAD"]), "#,##0\\ \"MAD\";-#,##0\\ \"MAD\"");
        assert_eq!(f("Cost", &["USD 5"]), "\"$\"#,##0;-\"$\"#,##0");
        assert_eq!(f("Share", &["12.5%", "3%"]), "0.0%");
        assert_eq!(f("Year", &["2024", "2025"]), "0");
        assert_eq!(f("Count", &["2024", "12"]), "#,##0");
        assert_eq!(f("Ref no.", &["5", "12"]), "0");
        assert_eq!(f("When", &["2026-01-01", "2026-01-02 10:00"]), "yyyy-mm-dd hh:mm");
        assert_eq!((f("Progress", &["=B2/C2"]), f("Sum", &["=B2+C2"]), f("Name", &["a"])), ("0%".into(), "#,##0.00".into(), "".into()));
        assert_eq!(shift_formula("SUM(b2:B$4)+'Q1'!A1*LOG10(2)+\"A1\"+Sheet2!C3+A1B", 2), "SUM(B4:B$6)+'Q1'!A3*LOG10(2)+\"A1\"+Sheet2!C5+A1B");
        assert_eq!(shift_formula("A1", 0), "A1");
    }

    #[test]
    fn plans_sheets() {
        let s = sheets_from("# Budget 2026\n## Sheet 1: Costs [draft]\n| Item | Cost |\n|--|--|\n| A | 1 |\n\nchart: pie \"Split\"\n- a note\n## Costs  draft\n| X |\n|--|\n| 1 |\n## Empty", "file");
        assert_eq!(s.iter().map(|s| (s.name.as_str(), s.title.as_deref())).collect::<Vec<_>>(), [("Costs  draft", Some("Budget 2026")), ("Costs  draft 2", Some("Costs  draft"))]);
        assert_eq!((s[0].chart.as_deref(), s[0].chart_title.as_deref(), &s[0].notes), (Some("pie"), Some("Split"), &vec!["• a note".to_string()]));
        let t = sheets_from("# T\n## S\n| Item | Price |\n|--|--|\n| a | $1 |\n\nchart: column Sales by item\n\n---\n## Two\nx", "f");
        assert_eq!((t[0].chart.as_deref(), t[0].chart_title.as_deref()), (Some("column"), Some("Sales by item")));
        let csv = sheets_from("# Sales\nname;qty\na;1\nb;2\nchart: bars - Units", "my_file");
        assert_eq!((csv.len(), csv[0].name.as_str(), csv[0].tables[0].1.len(), csv[0].chart.as_deref(), csv[0].chart_title.as_deref()), (1, "Sales", 3, Some("bars"), Some("Units")));
        assert_eq!(csv[0].tables[0].1[1], ["a", "1"]);
        let bare = sheets_from("a,b\n1,2", "my_file-v2");
        assert_eq!((bare[0].name.as_str(), bare[0].title.as_deref()), ("Sheet1", Some("my file v2")));
        let long = sheets_from(&format!("## {}\n|a|\n|-|\n|1|", "😀".repeat(40)), "f");
        assert_eq!(long[0].name.encode_utf16().count(), 30);
    }
}
