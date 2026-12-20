//! Text for speech only. Display, export and history retain the original Markdown.
use crate::md::{parse, runs, Kind};
pub fn spoken_text(input: &str) -> String {
    let mut lines = vec![];
    for block in parse(input) {
        let text = match block.kind {
            Kind::Code => {
                lines.push(pixo_core::loc::t("Code skipped"));
                continue;
            }
            Kind::Table => block
                .rows
                .into_iter()
                .map(|cells| cells.join(", "))
                .collect::<Vec<_>>()
                .join(". "),
            Kind::PageBreak | Kind::Rule => continue,
            _ => block.text,
        };
        let mut line = String::new();
        for run in runs(&text) {
            if run.link.as_deref() == Some(&run.text) {
                line.push_str(&pixo_core::loc::t("a link"));
            } else {
                line.push_str(&run.text);
            }
        }
        let words = line
            .split_whitespace()
            .map(|w| {
                if w.as_bytes().get(1..3) == Some(b":\\") {
                    w.trim_end_matches(['\\', '.', ','])
                        .rsplit('\\')
                        .next()
                        .unwrap_or("")
                } else {
                    w
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        if !words.is_empty() {
            lines.push(words)
        }
    }
    lines.join("\n")
}
#[test]
fn skips_code_and_links_but_keeps_their_labels() {
    let say=spoken_text("## **Hello**\n\n[Read more](https://example.com) and https://example.org/path\n\n```rs\nSECRET\n```\n\nC:\\private\\report.txt");
    assert!(
        say.contains("Hello") && say.contains("Read more") && say.contains("report.txt"),
        "{say}"
    );
    for word in ["example", "private", "**", "SECRET"] {
        assert!(!say.contains(word), "{say}");
    }
}
