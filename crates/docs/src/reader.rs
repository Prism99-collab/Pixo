//! Reads the documents people actually have (Pixo 2's DocReader.cs): PDF (its text; a scanned page is read with
//! Windows' own text recognition), Excel (.xlsx, every sheet as rows), PowerPoint (.pptx, slide by slide), Word
//! (.docx) and pictures (the text in them, read by Windows). Everything stays on this PC.

use crate::re::re;
use crate::xml::{self, Token};
use crate::zip::Archive;
use crate::{ocr, pdf, text};
use std::collections::BTreeMap;
use std::path::Path;

/// The kinds `read` understands (besides plain text, which the caller reads itself).
pub const KINDS: [&str; 13] = [".pdf", ".xlsx", ".xlsm", ".pptx", ".docx", ".png", ".jpg", ".jpeg", ".bmp", ".gif", ".tif", ".tiff", ".webp"];

const MAX_CHARS: usize = 30000;
/// The most one part of an Office file may inflate to.
const PART_MAX: usize = 96 << 20;

/// What the file says, as text for the AI. `None`: not one of these kinds, the caller reads it as text. Problems
/// come back as a sentence ("Error: couldn't read it (…)"), never as a failure. Blocks (a scanned PDF or a picture:
/// up to 25 s of text recognition).
pub fn read(path: &Path) -> Option<String> {
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default();
    let done = match ext.as_str() {
        ".pdf" => read_pdf(path),
        ".xlsx" | ".xlsm" => excel(path),
        ".pptx" => slides(path),
        ".docx" => docx(path),
        ".png" | ".jpg" | ".jpeg" | ".bmp" | ".gif" | ".tif" | ".tiff" | ".webp" => Ok(picture(path)),
        ".xls" | ".doc" | ".ppt" => Ok(format!("This is an old Office file ({ext}): it can't be read directly. Open it and save it as {ext}x, or read it with the app.")),
        _ => return None,
    };
    Some(done.unwrap_or_else(|e| format!("Error: couldn't read it ({e})")))
}

fn cut(s: &str) -> String {
    if text::len(s) > MAX_CHARS {
        format!("{}\n…(the document goes on; only the start was read)", text::prefix(s, MAX_CHARS))
    } else {
        s.to_string()
    }
}

// ───────────────────────────── PDF ─────────────────────────────

fn read_pdf(path: &Path) -> Result<String, String> {
    let size = std::fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > 400 << 20 {
        return Err("the file is too large".into());
    }
    let mut doc = pdf::Pdf::open(std::fs::read(path).map_err(|e| e.to_string())?)?;
    let pages = doc.page_count();
    let mut sb = String::new();
    let mut empty = Vec::new();
    for n in 1..=pages {
        if sb.len() > MAX_CHARS {
            break;
        }
        let text = re!(r"[ \t]+\n").replace(&doc.page_text(n - 1), "\n").trim().to_string();
        if text::len(&text) < 20 {
            empty.push(n);
            sb += &format!("[page {n}: OCR]\n");
        } else {
            sb += &format!("[page {n}]\n{text}\n");
        }
    }
    drop(doc);
    // pages that are pictures (a scan): Windows reads their text, a few pages at most
    if !empty.is_empty() {
        let seen = ocr::pdf_pages(path, &empty[..empty.len().min(8)]);
        for n in empty {
            let with = match seen.get(&n).filter(|t| !t.is_empty()) {
                Some(t) => format!("[page {n}, scanned: read by text recognition]\n{t}"),
                None => format!("[page {n}: a picture with no readable text]"),
            };
            sb = sb.replace(&format!("[page {n}: OCR]"), &with);
        }
    }
    let all = sb.trim();
    if all.is_empty() {
        return Ok("This PDF has no text that could be read.".into());
    }
    Ok(cut(&format!("PDF, {pages} page{}:\n{all}", if pages == 1 { "" } else { "s" })))
}

// ───────────────────────────── Excel ─────────────────────────────

/// "C7" → 2 (A = 0).
fn column_of(reference: &str) -> Option<usize> {
    let letters = reference.chars().take_while(|c| c.is_alphabetic()).take(8);
    let n = letters.fold(0usize, |n, c| n * 26 + (c.to_ascii_uppercase() as usize).saturating_sub('A' as usize) + 1);
    n.checked_sub(1)
}

fn excel(path: &Path) -> Result<String, String> {
    let zip = Archive::open(path)?;
    let load = |name: &str| zip.find(name).map(|_| zip.read_text(name, PART_MAX)).transpose();

    // the shared texts (most cells point into them)
    let mut shared: Vec<String> = Vec::new();
    if let Some(ss) = load("xl/sharedStrings.xml")? {
        let (mut in_si, mut in_t, mut phonetic) = (false, false, 0);
        for t in xml::Reader::new(&ss) {
            match t {
                Token::Start { name, empty, .. } => match xml::local(name) {
                    "si" => {
                        shared.push(String::new());
                        in_si = !empty;
                    }
                    "rPh" if !empty => phonetic += 1, // (how a word is said, in Japanese files: not the cell's text)
                    "t" => in_t = !empty,
                    _ => {}
                },
                Token::End { name } => match xml::local(name) {
                    "si" => in_si = false,
                    "rPh" => phonetic = (phonetic - 1).max(0),
                    "t" => in_t = false,
                    _ => {}
                },
                Token::Text(s) if in_si && in_t && phonetic == 0 => {
                    if let Some(last) = shared.last_mut() {
                        last.push_str(&s);
                    }
                }
                _ => {}
            }
        }
    }

    // the sheets, in the workbook's order, with their names
    let book = load("xl/workbook.xml")?.ok_or("not an Excel workbook")?;
    let mut targets: Vec<(String, String)> = Vec::new();
    if let Some(rels) = load("xl/_rels/workbook.xml.rels")? {
        for t in xml::Reader::new(&rels) {
            if let Token::Start { name, attrs, .. } = t {
                if xml::local(name) == "Relationship" {
                    targets.push((xml::attr(attrs, "Id").unwrap_or_default(), xml::attr(attrs, "Target").unwrap_or_default()));
                }
            }
        }
    }
    let mut sb = String::new();
    let mut sheet_no = 0;
    for t in xml::Reader::new(&book) {
        let Token::Start { name, attrs, .. } = t else { continue };
        if xml::local(name) != "sheet" {
            continue;
        }
        sheet_no += 1;
        let sheet_name = xml::attr(attrs, "name").unwrap_or_else(|| format!("Sheet{sheet_no}"));
        let target = xml::attr_local(attrs, "id").and_then(|rid| targets.iter().find(|(id, _)| *id == rid).map(|(_, t)| t.clone())).unwrap_or_else(|| format!("worksheets/sheet{sheet_no}.xml"));
        let target = if target.starts_with('/') { target.trim_start_matches('/').to_string() } else { format!("xl/{target}") };
        let Some(sheet) = load(&target)? else { continue };
        sb += &format!("## Sheet “{sheet_name}”\n");
        let rows = sheet_rows(&sheet, &shared, &mut sb);
        if rows == 0 {
            sb += "(empty)\n";
        }
        sb += "\n";
        if sb.len() > MAX_CHARS * 4 {
            break;
        }
    }
    Ok(cut(sb.trim()))
}

/// Writes a sheet's rows as `| a | b |` lines; how many it wrote.
fn sheet_rows(sheet: &str, shared: &[String], sb: &mut String) -> usize {
    let mut rows = 0;
    let mut cells: BTreeMap<usize, String> = BTreeMap::new();
    // the cell being read: its column, its type, and its v / t / f texts
    let (mut col, mut kind) = (None, String::new());
    let (mut v, mut inline, mut formula): (Option<String>, String, Option<String>) = (None, String::new(), None);
    let (mut in_row, mut in_cell) = (false, false);
    let mut inside = ""; // "v", "t" or "f" while in one
    let end_cell = |cells: &mut BTreeMap<usize, String>, col: Option<usize>, kind: &str, v: Option<String>, inline: &str, formula: Option<String>| {
        let v = v.unwrap_or_default();
        let mut value = match kind {
            "s" => v.parse::<usize>().ok().and_then(|i| shared.get(i).cloned()).unwrap_or(v),
            "inlineStr" => inline.to_string(),
            "b" => if v == "1" { "TRUE" } else { "FALSE" }.to_string(),
            _ => v,
        };
        if let Some(f) = formula.filter(|f| !f.is_empty()) {
            value += &format!(" (={f})");
        }
        if !value.is_empty() && cells.len() < 16384 {
            cells.insert(col.unwrap_or(cells.len()).min(16383), value.replace('\n', " ").replace('|', "/"));
        }
    };
    for t in xml::Reader::new(sheet) {
        match t {
            Token::Start { name, attrs, empty } => match xml::local(name) {
                "row" => {
                    cells.clear();
                    in_row = true;
                    if empty {
                        in_row = false;
                    }
                }
                "c" if in_row => {
                    col = column_of(&xml::attr(attrs, "r").unwrap_or_default());
                    kind = xml::attr(attrs, "t").unwrap_or_default();
                    (v, formula) = (None, None);
                    inline.clear();
                    in_cell = !empty;
                }
                "v" if in_cell && !empty && v.is_none() => {
                    v = Some(String::new());
                    inside = "v";
                }
                "f" if in_cell && !empty && formula.is_none() => {
                    formula = Some(String::new());
                    inside = "f";
                }
                "t" if in_cell && !empty => inside = "t",
                _ => {}
            },
            Token::Text(s) => match inside {
                "v" => v.get_or_insert_with(String::new).push_str(&s),
                "f" => formula.get_or_insert_with(String::new).push_str(&s),
                "t" => inline.push_str(&s),
                _ => {}
            },
            Token::End { name } => match xml::local(name) {
                "v" | "f" | "t" => inside = "",
                "c" if in_cell => {
                    in_cell = false;
                    end_cell(&mut cells, col, &kind, v.take(), &inline, formula.take());
                }
                "row" if in_row => {
                    in_row = false;
                    let Some((&last, _)) = cells.iter().next_back() else { continue };
                    *sb += &format!("| {} |\n", (0..=last).map(|i| cells.get(&i).map_or("", String::as_str)).collect::<Vec<_>>().join(" | "));
                    rows += 1;
                    if rows >= 400 {
                        *sb += "…(more rows)\n";
                        break;
                    }
                    if sb.len() > MAX_CHARS {
                        break;
                    }
                }
                _ => {}
            },
        }
    }
    rows
}

// ───────────────────────────── PowerPoint ─────────────────────────────

fn slides(path: &Path) -> Result<String, String> {
    let zip = Archive::open(path)?;
    let pattern = re!(r"^ppt/slides/slide(\d+)\.xml$");
    let mut found: Vec<(u64, &str)> = zip.entries.iter().filter_map(|e| pattern.captures(&e.name).map(|m| (m.at(1).parse().unwrap_or(u64::MAX), e.name.as_str()))).collect();
    found.sort_by_key(|f| f.0);
    let mut sb = format!("Presentation, {} slides:\n", found.len());
    for (n, (_, name)) in found.iter().enumerate() {
        let slide = zip.read_text(name, PART_MAX)?;
        sb += &format!("[slide {}]\n", n + 1);
        // each paragraph: the text of its runs
        let (mut depth, mut in_t) = (0, false);
        let mut para = String::new();
        for t in xml::Reader::new(&slide) {
            match t {
                Token::Start { name, empty, .. } => match xml::local(name) {
                    "p" if !empty => {
                        depth += 1;
                        if depth == 1 {
                            para.clear();
                        }
                    }
                    "t" => in_t = !empty,
                    _ => {}
                },
                Token::Text(s) if in_t && depth > 0 => para.push_str(&s),
                Token::End { name } => match xml::local(name) {
                    "t" => in_t = false,
                    "p" if depth > 0 => {
                        depth -= 1;
                        if depth == 0 && !para.trim().is_empty() {
                            sb += para.trim();
                            sb.push('\n');
                        }
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        if sb.len() > MAX_CHARS {
            break;
        }
    }
    Ok(cut(sb.trim()))
}

// ───────────────────────────── Word ─────────────────────────────

fn docx(path: &Path) -> Result<String, String> {
    let zip = Archive::open(path)?;
    if zip.find("word/document.xml").is_none() {
        return Ok("Error: not a readable Word document.".into());
    }
    let doc = zip.read_text("word/document.xml", PART_MAX)?;
    let mut out = String::new();
    for t in xml::Reader::new(&doc) {
        match t {
            Token::Text(s) => out.push_str(&s),
            Token::End { name: "w:p" } => out.push('\n'),
            Token::Start { name: "w:tab", .. } => out.push('\t'),
            _ => {}
        }
        if out.len() > MAX_CHARS * 4 {
            break;
        }
    }
    Ok(if text::len(&out) > MAX_CHARS { format!("{}\n…(cut)", text::prefix(&out, MAX_CHARS)) } else { out })
}

// ───────────────────────────── pictures ─────────────────────────────

fn picture(path: &Path) -> String {
    let text = ocr::file(path);
    if text.is_empty() {
        "A picture with no readable text in it (to see what it shows, attach it to the chat).".into()
    } else {
        format!("Text in the picture (read by Windows' text recognition):\n{}", cut(&text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::writer;

    const DOC: &str = "# Plan for März\nBy the team\n\n## Costs\nWe spend **wisely** — see https://example.com/x.\n\n- First point\n- Second point with `code`\n\n| Item | Price |\n|--|--:|\n| Café | $1,200.50 |\n| Thé | $800 |\n| Total | =SUM(B2:B3) |\n\n> Quoted words here\n\n```\nlet a = 1;\n```\n\\pagebreak\n## Next\nThe last paragraph, long enough to wrap around the line when it is laid out on the page because it keeps going and going.";

    fn written(name: &str, content: &str) -> std::path::PathBuf {
        let dir = pixo_core::paths::data_dir().parent().unwrap().join("reader");
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join(name);
        writer::write(&file, content).unwrap();
        file
    }

    #[test]
    fn word_round_trip() {
        let _ = crate::test_dir("reader-docx");
        let text = read(&written("plan.docx", DOC)).unwrap();
        for piece in ["Plan for März\nBy the team\nCosts\n", "We spend wisely — see https://example.com/x.", "First point\nSecond point with code\n", "Café", "$1,200.50", "Quoted words here\nlet a = 1;\n", "The last paragraph"] {
            assert!(text.contains(piece), "{piece:?} in {text:?}");
        }
    }

    #[test]
    fn excel_round_trip() {
        let _ = crate::test_dir("reader-xlsx");
        let text = read(&written("plan.xlsx", DOC)).unwrap();
        assert!(text.starts_with("## Sheet “Plan for März”\n| Plan for März |\n| • First point |") || text.contains("## Sheet “Costs”"), "{text}");
        for piece in ["| Item | Price |\n| Café | 1200.5 |\n| Thé | 800 |\n| Total |  (=SUM(B4:B5)) |", "## Sheet “Next”", "The last paragraph"] {
            assert!(text.contains(piece), "{piece:?} in {text}");
        }
    }

    #[test]
    fn powerpoint_round_trip() {
        let _ = crate::test_dir("reader-pptx");
        let text = read(&written("plan.pptx", DOC)).unwrap();
        assert!(text.starts_with("Presentation, ") && text.contains("[slide 1]\nPlan for März\nBy the team\n[slide 2]\nCosts\n"), "{text}");
        for piece in ["First point\nSecond point with code", "Item\nPrice\nCafé\n$1,200.50", "“Quoted words here”", "let a = 1;", "[slide 3]"] {
            assert!(text.contains(piece), "{piece:?} in {text}");
        }
    }

    #[test]
    fn pdf_round_trip() {
        let _ = crate::test_dir("reader-pdf");
        let file = written("plan.pdf", DOC);
        let mut doc = pdf::Pdf::open(std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(doc.page_count(), 2);
        let first = doc.page_text(0);
        for piece in ["Plan for März", "By the team", "Costs", "We spend wisely — see https://example.com/x.", "• First point", "• Second point with code", "Item Price", "Café $1,200.50", "Total =SUM(B2:B3)", "Quoted words here", "let a = 1;", "1 / 2"] {
            assert!(first.contains(piece), "{piece:?} in {first:?}");
        }
        let second = doc.page_text(1);
        assert!(second.contains("Next\n") && second.contains("keeps going and going.") && second.contains("2 / 2"), "{second:?}");
        assert!(second.lines().filter(|l| l.contains("The last paragraph") || l.contains("going and going")).count() == 2, "wrapped lines stay lines: {second:?}");
        let all = read(&file).unwrap();
        assert!(all.starts_with("PDF, 2 pages:\n[page 1]\nPlan for März\n") && all.contains("\n[page 2]\n"), "{all}");
        // many pages: the count is right and reading stops when there's enough
        let long = written("long.pdf", &"A paragraph of ordinary words that fills the line.\n\n".repeat(900));
        let text = read(&long).unwrap();
        assert!(text.starts_with("PDF, ") && text.ends_with("only the start was read)") && text::len(&text) < MAX_CHARS + 100, "{}", text::len(&text));
    }

    /// Real PDFs made by other programs, when this PC has some: they open, and text comes out of them.
    #[test]
    fn pdfs_from_other_programs() {
        let mut found = Vec::new();
        for root in ["C:\\Program Files\\Adobe\\Acrobat DC\\Acrobat", "C:\\Program Files\\Adobe\\Acrobat DC\\Acrobat\\DocTemplates\\ENU", "C:\\Program Files\\Adobe\\Acrobat DC\\Acrobat\\IDTemplates\\ENU", "C:\\Program Files\\Adobe\\Acrobat DC\\Acrobat\\plug_ins\\Annotations\\Stamps\\ENU", "C:\\Windows\\System32\\spool\\tools", "C:\\Program Files\\Git\\mingw64\\share\\doc\\git-doc"] {
            for e in std::fs::read_dir(root).into_iter().flatten().flatten() {
                if e.path().extension().is_some_and(|x| x.eq_ignore_ascii_case("pdf")) && e.metadata().is_ok_and(|m| m.len() < 8 << 20) {
                    found.push(e.path());
                }
            }
        }
        let mut with_text = 0;
        for path in found.iter().take(14) {
            let clock = std::time::Instant::now();
            match pdf::Pdf::open(std::fs::read(path).unwrap()) {
                Ok(mut doc) => {
                    let pages = doc.page_count();
                    let chars: usize = (0..pages.min(30)).map(|i| text::len(&doc.page_text(i))).sum();
                    with_text += usize::from(chars > 40);
                    println!("{}: extracted {chars} chars, {pages} pages ({:?})", path.file_name().unwrap().to_string_lossy().len(), clock.elapsed());
                }
                Err(e) => println!("{}: {e}", path.file_name().unwrap().to_string_lossy().len()),
            }
            assert!(clock.elapsed().as_secs() < 20);
        }
        assert!(found.is_empty() || with_text > 0, "none of {} PDFs gave text", found.len());
    }

    #[test]
    fn other_kinds_and_broken_files() {
        let dir = crate::test_dir("reader-misc");
        assert_eq!(read(Path::new("notes.txt")), None);
        assert_eq!(read(Path::new("noext")), None);
        assert!(read(Path::new("old.XLS")).unwrap().contains("old Office file (.xls)") && read(Path::new("old.doc")).unwrap().contains("save it as .docx"));
        for name in ["a.pdf", "a.xlsx", "a.pptx", "a.docx"] {
            assert!(read(&dir.join(name)).unwrap().starts_with("Error: couldn't read it ("), "missing {name}");
            std::fs::write(dir.join(name), b"this is not what its name says").unwrap();
            assert!(read(&dir.join(name)).unwrap().starts_with("Error: couldn't read it ("), "junk {name}");
        }
        // a zip that isn't the document its name says
        let mut w = crate::zip::Writer::new();
        w.add("hello.txt", b"hi").unwrap();
        let zip = w.finish();
        std::fs::write(dir.join("b.xlsx"), &zip).unwrap();
        std::fs::write(dir.join("b.docx"), &zip).unwrap();
        std::fs::write(dir.join("b.pptx"), &zip).unwrap();
        assert_eq!(read(&dir.join("b.xlsx")).unwrap(), "Error: couldn't read it (not an Excel workbook)");
        assert_eq!(read(&dir.join("b.docx")).unwrap(), "Error: not a readable Word document.");
        assert_eq!(read(&dir.join("b.pptx")).unwrap(), "Presentation, 0 slides:");
        assert_eq!((column_of("C7"), column_of("aa10"), column_of("7"), column_of("")), (Some(2), Some(26), None, None));
    }

    /// A PDF cut anywhere, or with bytes changed, is an error or some text: never a crash or a hang.
    #[test]
    fn damaged_pdfs() {
        let _ = crate::test_dir("reader-damaged");
        let good = writer::render(Path::new("a.pdf"), DOC).unwrap();
        let clock = std::time::Instant::now();
        for cut in (0..good.len()).step_by(good.len() / 60 + 1) {
            if let Ok(mut doc) = pdf::Pdf::open(good[..cut].to_vec()) {
                let _ = doc.page_text(0);
            }
            let mut flipped = good.clone();
            for b in flipped.iter_mut().skip(cut).take(3) {
                *b = b.wrapping_add(77);
            }
            if let Ok(mut doc) = pdf::Pdf::open(flipped) {
                for i in 0..doc.page_count().min(3) {
                    let _ = doc.page_text(i);
                }
            }
        }
        assert!(clock.elapsed().as_secs() < 30);
        // the table gone: found again by scanning
        let at = good.windows(4).rposition(|w| w == b"xref").unwrap();
        let mut no_table = good[..at].to_vec();
        no_table.extend_from_slice(b"trailer\n<< /Root 1 0 R >>\n");
        let mut doc = pdf::Pdf::open(no_table).unwrap();
        assert!(doc.page_count() == 2 && doc.page_text(0).contains("Plan for März"));
    }

    /// A page drawn as a picture of text: Windows reads it (skipped where no recognition language is installed).
    #[test]
    fn pictures_are_read_by_windows() {
        let dir = crate::test_dir("reader-ocr");
        assert!(read(&dir.join("missing.png")).unwrap().starts_with("A picture with no readable text"));
        std::fs::write(dir.join("junk.png"), b"not a picture").unwrap();
        assert!(read(&dir.join("junk.png")).unwrap().starts_with("A picture with no readable text"));
        // our own PDF, its first page read as a picture
        let file = dir.join("scan.pdf");
        writer::write(&file, "# INVOICE NUMBER SEVEN\n\nPlease pay the amount shown below before Friday.").unwrap();
        let seen = ocr::pdf_pages(&file, &[1, 9]);
        match seen.get(&1) {
            Some(text) if !text.is_empty() => assert!(text.to_uppercase().contains("INVOICE"), "{text}"),
            _ => println!("no text recognition on this PC: not checked"),
        }
        assert!(!seen.contains_key(&9));
    }
}
