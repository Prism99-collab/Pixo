//! Real, well-made documents from what the AI writes (markdown): Word (.docx), Excel (.xlsx), PDF and PowerPoint
//! (.pptx), each in one calm house style (navy and blue accents, clear type, generous spacing) so a file from Pixo
//! looks finished, not generated. Built by hand (the formats are zipped XML / PDF objects): no Office needed.
//! Anything else is written as text (UTF-8). See docx.rs, xlsx.rs, pdfw.rs, pptx.rs for what each format gets.

use crate::re::re;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use windows::core::HSTRING;
use windows::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH};
use windows::Win32::System::Com::CoCreateGuid;

fn ext(path: &Path) -> String {
    path.extension().map(|e| format!(".{}", e.to_string_lossy().to_lowercase())).unwrap_or_default()
}

fn stem(path: &Path) -> String {
    path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// .docx, .xlsx, .pdf or .pptx: written as a real document, not as text.
pub fn is_document(path: &Path) -> bool {
    matches!(ext(path).as_str(), ".docx" | ".xlsx" | ".pdf" | ".pptx")
}

/// The file's bytes for this content: a document for the four formats, else the text itself. Instant (no disk).
pub fn render(path: &Path, content: &str) -> Result<Vec<u8>, String> {
    let mut content = content;
    if is_document(path) {
        // Models often wrap an otherwise valid document in a markdown fence.
        if let Some(fence) = re!(r"(?i)\A\s*```(?:md|markdown|csv|tsv|text)?[ \t]*\r?\n([\s\S]*?)\r?\n```\s*\z").captures(content) {
            content = fence.at(1);
        }
        if content.trim().is_empty() {
            return Err("The document has no content.".into());
        }
    }
    let title = stem(path);
    match ext(path).as_str() {
        ".docx" => crate::docx::docx(content, &title),
        ".xlsx" => crate::xlsx::xlsx(content, &title),
        ".pdf" => Ok(crate::pdfw::pdf(content, &title)),
        ".pptx" => crate::pptx::pptx(content, &title),
        _ => Ok(content.as_bytes().to_vec()),
    }
}

/// Writes the file (blocks). One that's already there is first copied to Pixo's folder (replaced\, the last 40
/// kept), and the new one takes its place in one step: a crash or a full disk in the middle never leaves your
/// document broken.
pub fn write(path: &Path, content: &str) -> Result<(), String> {
    write_with(path, content, true, &AtomicBool::new(false))
}

/// `write`, stoppable, and with `replace` false it fails rather than take the place of a file that's there.
pub fn write_with(path: &Path, content: &str, replace: bool, cancel: &AtomicBool) -> Result<(), String> {
    let stopped = || if cancel.load(Ordering::Relaxed) { Err("cancelled".to_string()) } else { Ok(()) };
    stopped()?;
    let data = render(path, content)?;
    stopped()?;
    if replace && path.exists() {
        keep_original(path);
    }
    publish(path, &data, replace, cancel)
}

/// Puts `data` at `path` in one step, through a temporary file beside it (blocks). A file created by another program
/// in the meantime survives when `replace` is false: that's an error.
pub fn publish(path: &Path, data: &[u8], replace: bool, cancel: &AtomicBool) -> Result<(), String> {
    let stopped = || if cancel.load(Ordering::Relaxed) { Err("cancelled".to_string()) } else { Ok(()) };
    stopped()?;
    let full = std::path::absolute(path).map_err(|e| e.to_string())?;
    let folder = full.parent().ok_or("no folder to write in")?;
    fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let id = unsafe { CoCreateGuid() }.map(|g| g.to_u128()).unwrap_or_else(|_| pixo_core::time::tick_ms() as u128);
    let temp = folder.join(format!(".pixo-{id:032x}.tmp"));
    let done = (|| {
        let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&temp).map_err(|e| e.to_string())?;
        f.write_all(data).and_then(|()| f.sync_all()).map_err(|e| e.to_string())?;
        drop(f);
        stopped()?;
        let flags = if replace { MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH } else { MOVEFILE_WRITE_THROUGH };
        unsafe { MoveFileExW(&HSTRING::from(temp.as_path()), &HSTRING::from(full.as_path()), flags) }.map_err(|e| e.message())
    })();
    if done.is_err() {
        let _ = fs::remove_file(&temp);
    }
    done
}

fn keep_original(path: &Path) {
    let dir = pixo_core::paths::data("replaced");
    let t = pixo_core::time::local_now();
    let copy = dir.join(format!("{} {:04}-{:02}-{:02} {:02}{:02}{:02}{}", stem(path), t.year, t.month, t.day, t.hour, t.minute, t.second, ext(path)));
    if let Err(e) = fs::create_dir_all(&dir).and_then(|()| fs::copy(path, copy).map(|_| ())) {
        pixo_core::log!("documents: the original couldn't be kept aside ({e})");
        return;
    }
    // the last 40 are kept
    let mut kept: Vec<(std::time::SystemTime, PathBuf)> = fs::read_dir(&dir).into_iter().flatten().flatten().filter_map(|e| Some((e.metadata().ok()?.created().ok()?, e.path()))).collect();
    kept.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, old) in kept.into_iter().skip(40) {
        let _ = fs::remove_file(old);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xml::{self, Token};
    use crate::zip::Archive;

    const REPORT: &str = "# Quarterly report\nPrepared by Pixo & co\n\n## Sales <2026>\nRevenue grew **12%** — see [the site](https://example.com/a?b=1&c=2) or https://pixo.test/x.\n\n- First point\n  - Nested *point*\n- [x] Done\n\n1. One\n2. Two\n\n> A quote that says \"hello\".\n\n```\nlet x = 1 < 2;\n\tindented\n```\n\n| Item | Price | Share |\n|:--|--:|:-:|\n| Café crème | $1,200.50 | 60% |\n| Thé | $800 | 40% |\n| **Total** | =SUM(B2:B3) | |\n\nchart: column Sales by item\n\n---\n\\pagebreak\n## Second part\nNotes: remember to smile\n\nLine one  \nline two";

    /// Every part is there, is well-formed XML, and every part a relationship or content type names exists.
    fn check_package(bytes: Vec<u8>, required: &[&str]) -> Archive {
        let z = Archive::from_bytes(bytes).unwrap();
        assert_eq!(z.entries[0].name, "[Content_Types].xml");
        for name in required {
            assert!(z.find(name).is_some(), "missing {name}");
        }
        for e in &z.entries {
            let text = z.read_text(&e.name, 8 << 20).unwrap();
            xml::well_formed(&text).unwrap_or_else(|err| panic!("{}: {err}", e.name));
            if e.name.ends_with(".rels") {
                // the folder the relationships belong to: "a/_rels/b.xml.rels" → "a"
                let base = e.name.split("_rels/").next().unwrap().trim_end_matches('/');
                for t in xml::Reader::new(&text) {
                    let Token::Start { name: "Relationship", attrs, .. } = t else { continue };
                    if xml::attr(attrs, "TargetMode").is_some() {
                        continue;
                    }
                    let mut at: Vec<&str> = base.split('/').filter(|p| !p.is_empty()).collect();
                    let target = xml::attr(attrs, "Target").unwrap();
                    for piece in target.split('/') {
                        if piece == ".." {
                            at.pop();
                        } else {
                            at.push(piece);
                        }
                    }
                    assert!(z.find(&at.join("/")).is_some(), "{}: {target} isn't in the package", e.name);
                }
            }
        }
        let types = z.read_text("[Content_Types].xml", 1 << 20).unwrap();
        let overrides: Vec<String> = xml::Reader::new(&types).filter_map(|t| if let Token::Start { name: "Override", attrs, .. } = t { xml::attr(attrs, "PartName") } else { None }).collect();
        for part in &overrides {
            assert!(z.find(part.trim_start_matches('/')).is_some(), "content type for a missing part {part}");
        }
        for e in z.entries.iter().filter(|e| e.name.ends_with(".xml") && e.name != "[Content_Types].xml") {
            assert!(overrides.contains(&format!("/{}", e.name)), "{} has no content type", e.name);
        }
        z
    }

    #[test]
    fn word_document() {
        let z = check_package(render(Path::new("report.docx"), REPORT).unwrap(), &["_rels/.rels", "docProps/core.xml", "word/document.xml", "word/styles.xml", "word/numbering.xml", "word/settings.xml", "word/footer1.xml", "word/_rels/document.xml.rels"]);
        let doc = z.read_text("word/document.xml", 1 << 20).unwrap();
        for piece in ["<w:pStyle w:val=\"Title\"/>", "<w:pStyle w:val=\"Subtitle\"/>", "<w:pStyle w:val=\"Heading1\"/>", "Sales &lt;2026&gt;", "<w:hyperlink r:id=\"rIdL1\"", "<w:numId w:val=\"2\"/>", "<w:tab/>", "<w:br w:type=\"page\"/>", "<w:tblHeader/>", "<w:jc w:val=\"right\"/>", "<w:r><w:br/></w:r>", "w:pgSz w:w=\"11906\""] {
            assert!(doc.contains(piece), "{piece}");
        }
        let rels = z.read_text("word/_rels/document.xml.rels", 1 << 20).unwrap();
        assert!(rels.contains("Target=\"https://example.com/a?b=1&amp;c=2\" TargetMode=\"External\"") && rels.contains("rIdL2"));
        assert!(z.read_text("word/numbering.xml", 1 << 20).unwrap().contains("<w:num w:numId=\"2\"><w:abstractNumId w:val=\"1\"/>"));
        assert!(z.read_text("docProps/core.xml", 1 << 20).unwrap().contains("<dc:title>Quarterly report</dc:title>"));
        // a wide table turns the page
        let wide = render(Path::new("w.docx"), "| a | b | c | d | e | f | g |\n|--|--|--|--|--|--|--|\n| 1 | 2 | 3 | 4 | 5 | 6 | 7 |").unwrap();
        assert!(check_package(wide, &[]).read_text("word/document.xml", 1 << 20).unwrap().contains("w:orient=\"landscape\""));
    }

    #[test]
    fn excel_workbook() {
        let z = check_package(render(Path::new("report.xlsx"), REPORT).unwrap(), &["_rels/.rels", "docProps/core.xml", "xl/workbook.xml", "xl/styles.xml", "xl/_rels/workbook.xml.rels", "xl/worksheets/sheet1.xml", "xl/worksheets/sheet2.xml", "xl/worksheets/_rels/sheet2.xml.rels", "xl/drawings/drawing1.xml", "xl/charts/chart1.xml"]);
        // (the line under the title comes before any "## ": it's a first sheet of its own, with the workbook's title)
        assert!(z.read_text("xl/worksheets/sheet1.xml", 1 << 20).unwrap().contains("Quarterly report"));
        let sheet = z.read_text("xl/worksheets/sheet2.xml", 1 << 20).unwrap();
        for piece in ["<c r=\"A1\"", "Sales &lt;2026&gt;", "<c r=\"B4\" s=", "<v>1200.5</v>", "<v>0.6</v>", "<f>SUM(B4:B5)</f>", "<autoFilter ref=\"A3:C5\"/>", "state=\"frozen\"", "<mergeCell ref=\"A1:C1\"/>", "<drawing r:id=\"rId1\"/>", "Café crème"] {
            assert!(sheet.contains(piece), "{piece}");
        }
        let book = z.read_text("xl/workbook.xml", 1 << 20).unwrap();
        assert!(book.contains("<sheet name=\"Sales &lt;2026&gt;\" sheetId=\"2\" r:id=\"rId2\"/>") && book.contains("&apos;Sales &lt;2026&gt;&apos;!$A$3:$C$5"), "{book}");
        let styles = z.read_text("xl/styles.xml", 1 << 20).unwrap();
        assert!(styles.contains("formatCode=\"&quot;$&quot;#,##0.00;-&quot;$&quot;#,##0.00\"") && styles.contains("formatCode=\"0%\""));
        let chart = z.read_text("xl/charts/chart1.xml", 1 << 20).unwrap();
        assert!(chart.contains("<c:barChart><c:barDir val=\"col\"/>") && chart.contains("!$B$4:$B$5") && chart.contains("<a:t>Sales by item</a:t>"));
        // rows without a table: CSV
        let csv = check_package(render(Path::new("a.xlsx"), "```csv\nname,qty\n\"Smith, J\",3\n```").unwrap(), &["xl/worksheets/sheet1.xml"]);
        assert!(csv.read_text("xl/worksheets/sheet1.xml", 1 << 20).unwrap().contains("Smith, J") && csv.find("xl/charts/chart1.xml").is_none());
    }

    #[test]
    fn powerpoint_deck() {
        let z = check_package(
            render(Path::new("report.pptx"), REPORT).unwrap(),
            &["_rels/.rels", "docProps/core.xml", "ppt/presentation.xml", "ppt/_rels/presentation.xml.rels", "ppt/slideMasters/slideMaster1.xml", "ppt/slideLayouts/slideLayout1.xml", "ppt/theme/theme1.xml", "ppt/presProps.xml", "ppt/viewProps.xml", "ppt/tableStyles.xml", "ppt/slides/slide1.xml", "ppt/slides/_rels/slide1.xml.rels", "ppt/notesMasters/notesMaster1.xml"],
        );
        let slides = z.entries.iter().filter(|e| e.name.starts_with("ppt/slides/slide")).count();
        assert!(slides >= 3, "{slides}");
        assert!(z.read_text("ppt/slides/slide1.xml", 1 << 20).unwrap().contains("<a:t>Quarterly report</a:t>"));
        let all: String = z.entries.iter().filter(|e| e.name.starts_with("ppt/slides/slide")).map(|e| z.read_text(&e.name, 1 << 20).unwrap()).collect();
        assert!(all.contains("<a:tbl>") && all.contains("type=\"slidenum\"") && all.contains("buAutoNum") && !all.contains("remember to smile"));
        let notes: String = z.entries.iter().filter(|e| e.name.starts_with("ppt/notesSlides/notesSlide")).map(|e| z.read_text(&e.name, 1 << 20).unwrap()).collect();
        assert!(notes.contains("remember to smile"));
        assert!(z.read_text("ppt/presentation.xml", 1 << 20).unwrap().contains("<p:notesMasterIdLst>"));
        // no notes: no notes master
        assert!(check_package(render(Path::new("b.pptx"), "## Just a slide\n- point").unwrap(), &[]).find("ppt/notesMasters/notesMaster1.xml").is_none());
    }

    #[test]
    fn fences_empty_documents_and_plain_text() {
        assert_eq!(render(Path::new("a.txt"), "```\nkept as it is\n```").unwrap(), b"```\nkept as it is\n```");
        assert_eq!(render(Path::new("noext"), "").unwrap(), b"");
        for name in ["a.docx", "a.xlsx", "a.pdf", "a.pptx"] {
            assert_eq!(render(Path::new(name), " \n ").unwrap_err(), "The document has no content.");
            assert_eq!(render(Path::new(name), "```markdown\n\n```").unwrap_err(), "The document has no content.");
        }
        let fenced = render(Path::new("a.docx"), " ```MD  \r\n# Inside\r\n```\n").unwrap();
        let doc = Archive::from_bytes(fenced).unwrap().read_text("word/document.xml", 1 << 20).unwrap();
        assert!(doc.contains("Inside") && !doc.contains("```"));
        assert!(is_document(Path::new("C:\\x\\A.PDF")) && !is_document(Path::new("a.doc")) && !is_document(Path::new("pdf")));
    }

    #[test]
    fn hostile_markdown_never_panics() {
        let nasty = ["|", "||", "| |\n|--|", "#", "###### ", "- ", "1. ", "> ", "```", "****", "[](", "=", "|a|\n|-|\n|=1/0|\n|=|", "\u{0}\u{FFFF}<&>\"'", "😀😀😀", &"a|".repeat(3000), &"# x\n".repeat(500), &"| a | b |\n".repeat(400), &"x".repeat(20000), "chart: pie", "---\n---\n---", "Notes:"];
        for md in nasty {
            for name in ["a.docx", "a.xlsx", "a.pdf", "a.pptx"] {
                let clock = std::time::Instant::now();
                let made = render(Path::new(name), md);
                assert!(clock.elapsed().as_secs() < 3, "{name} {md:.20} took {:?}", clock.elapsed());
                if let Ok(bytes) = made {
                    assert!(bytes.len() > 100, "{name} {md:.20}");
                    if name != "a.pdf" {
                        check_package(bytes, &[]);
                    }
                }
            }
        }
    }

    #[test]
    fn writes_replace_safely() {
        let dir = crate::test_dir("writer");
        let file = dir.join("sub").join("note.md");
        write(&file, "one").unwrap();
        write(&file, "two").unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "two");
        // the one it replaced was kept aside
        let kept: Vec<_> = fs::read_dir(pixo_core::paths::data("replaced")).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("note ")).collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(fs::read_to_string(kept[0].path()).unwrap(), "one");
        // create mode never takes the place of a file
        assert!(write_with(&file, "three", false, &AtomicBool::new(false)).is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "two");
        assert!(write_with(&dir.join("new.txt"), "x", false, &AtomicBool::new(false)).is_ok());
        // stopped: nothing written, nothing left behind
        assert_eq!(write_with(&dir.join("never.txt"), "x", true, &AtomicBool::new(true)), Err("cancelled".to_string()));
        let left: Vec<String> = fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert!(!left.iter().any(|n| n.contains(".tmp") || n == "never.txt"), "{left:?}");
    }
}
