//! "Make me a Word document about…": is the user asking for a file, and under which name and format should it be
//! written. All instant.

use crate::util::rx;

fn verb() -> &'static crate::rx::Rx {
    rx!(r"\b(make|build|draft|write|generate|design|edit|restyle|draw|paint|illustrate|prepare|create|export|convert|save|turn|put|give me|i need|cr[ée]e|fais|dessine|g[ée]n[ée]re|exporte|enregistre)\b")
}

fn format() -> &'static crate::rx::Rx {
    rx!(r"\b(?:(?<word>word document|(?<=to )word|(?<=in )word|(?<=as )word|(?<=into )word|word file|ms word|docx?)|(?<book>excel|xlsx?|spreadsheet|workbook)|(?<deck>pptx?|power\s*point|slide\s*deck|slides|pr[ée]sentation)|(?<pdf>pdf)|(?<image>images?|pictures?|photos?|wallpapers?|drawings?|posters?|illustrations?|logos?|png|jpe?g|affiche|dessin))\b")
}

/// Does the request ask for a document, a workbook, a deck, a PDF or a picture to be made?
pub fn is_creation(request: &str) -> bool {
    verb().is_match(request) && format().is_match(request)
}

/// Where the extension starts in a path (its last dot, when that's in the file's name and not its last character).
fn extension_at(path: &str) -> Option<usize> {
    let name_from = path.rfind(['\\', '/', ':']).map_or(0, |i| i + 1);
    path[name_from..].rfind('.').map(|i| name_from + i)
}

fn extension(path: &str) -> String {
    extension_at(path).map(|i| path[i..].to_lowercase()).filter(|e| e.len() > 1).unwrap_or_default()
}

fn change_extension(path: &str, ext: &str) -> String {
    format!("{}{ext}", &path[..extension_at(path).unwrap_or(path.len())])
}

/// The path a `write_file` step should really write: old Office formats become the modern ones, and a file asked
/// for as "a Word document" gets that format, whatever name the model gave it. `Err`: the reason it can't be
/// written, to give back to the model.
pub fn target(path: &str, request: &str, creating: bool) -> Result<String, String> {
    if path.trim().is_empty() {
        return Err("Give the file a name.".into());
    }
    let ext = extension(path);
    if matches!(ext.as_str(), ".png" | ".jpg" | ".jpeg" | ".gif" | ".webp" | ".bmp" | ".tif" | ".tiff") {
        return Err("Use create_image for pictures. Text cannot be saved as image data.".into());
    }
    if matches!(ext.as_str(), ".doc" | ".ppt" | ".xls") {
        if !creating {
            return Err("Save a new copy in the modern Office format.".into());
        }
        return Ok(change_extension(path, &format!("{ext}x")));
    }
    if creating && matches!(ext.as_str(), "" | ".txt" | ".md") && verb().is_match(request) && !rx!(r"\b(txt|plain text|markdown|md|csv|code|script)\b").is_match(request) {
        // "Convert this PDF to Word" names both the input and the requested output.
        let destination = rx!(r"\b(?:convert|turn|export|save)\b.*\b(?:to|into|as)\s+(?:an?\s+)?(?<target>.+)").find(request);
        let text = destination.map_or(request.to_string(), |m| format!("to {}", m.name("target")));
        let mut formats: Vec<&str> = Vec::new();
        for m in format().find_all(&text) {
            let kind = if m.has("book") {
                ".xlsx"
            } else if m.has("deck") {
                ".pptx"
            } else if m.has("word") {
                ".docx"
            } else if m.has("pdf") {
                ".pdf"
            } else {
                "image"
            };
            if !formats.contains(&kind) {
                formats.push(kind);
            }
        }
        match formats[..] {
            [] => {}
            ["image"] => return Err("Use create_image for pictures.".into()),
            [one] => return Ok(change_extension(path, one)),
            _ => return Err("Specify the output extension for each file.".into()),
        }
    }
    Ok(if ext.is_empty() { format!("{path}.txt") } else { path.to_string() })
}

/// Does the answer say a file was made? (Checked against the steps that really ran.)
pub fn claims_saved(answer: &str) -> bool {
    rx!(r"\b(?:i(?:['’]ve| have)?\s+(?:made|saved|created|generated|exported|attached)|(?:file|document|workbook|deck|presentation|picture|image) (?:is (?:now )?ready|(?:was |has been )?(?:saved|created|attached))|download (?:your|the)|saved (?:to|as))\b|^\s*done[.!]").is_match(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creation_requests() {
        assert!(is_creation("make me a Word document about cats") && is_creation("crée une présentation") && is_creation("convert it to word") && is_creation("draw a logo"));
        assert!(!is_creation("what is a pdf") && !is_creation("make it shorter") && !is_creation("write a word about it"));
    }

    #[test]
    fn targets() {
        let ok = |s: &str| Ok::<String, String>(s.to_string());
        assert_eq!(target("report", "write a report as a word document", true), ok("report.docx"));
        assert_eq!(target(r"C:\a.b\notes.txt", "make an excel workbook of my notes", true), ok(r"C:\a.b\notes.xlsx"));
        assert_eq!(target("out.md", "convert this pdf to word", true), ok("out.docx"));
        assert_eq!(target("out", "make a spreadsheet and a pdf", true), Err("Specify the output extension for each file.".into()));
        assert_eq!(target("out", "draw a poster", true), Err("Use create_image for pictures.".into()));
        assert_eq!(target("notes", "write my notes as plain text", true), ok("notes.txt"));
        assert_eq!(target("notes", "write a pdf", false), ok("notes.txt"));
        assert_eq!(target("old.DOC", "", true), ok("old.docx"));
        assert_eq!(target("old.xls", "", false), Err("Save a new copy in the modern Office format.".into()));
        assert_eq!(target("a.png", "", true), Err("Use create_image for pictures. Text cannot be saved as image data.".into()));
        assert_eq!(target("  ", "", true), Err("Give the file a name.".into()));
        assert_eq!(target("code.py", "write a pdf", true), ok("code.py"));
        assert_eq!(target(r"C:\dir.v2\file", "", true), ok(r"C:\dir.v2\file.txt"));
    }

    #[test]
    fn saved_claims() {
        assert!(claims_saved("I've saved it to your Desktop.") && claims_saved("The document is now ready") && claims_saved("Done! Anything else?") && claims_saved("I created the file"));
        assert!(!claims_saved("I can make that for you") && !claims_saved("Not done yet"));
    }
}
