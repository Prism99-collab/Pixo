//! Documents the AI reads and writes (Word, Excel, PowerPoint, PDF), its web tools, and speech.
//! No UI here: plain data out. Everything that touches a file, the network, the microphone or the speakers blocks
//! (each function says so): call it from a worker thread.

mod docx;
mod md;
/// Readable inline labels for chat. Source Markdown remains available for copy and export.
pub fn inline_text(s: &str) -> String { md::plain(s) }
mod spoken;
pub use spoken::spoken_text;
pub use md::{parse as parse_markdown, Block as MarkdownBlock, Kind as MarkdownKind};
mod pdfw;
mod pptx;
mod re;
mod text;
mod xlsx;

pub mod deep;
pub mod ocr;
pub mod pdf;
pub mod reader;
pub mod web;
pub mod writer;

pub mod xml;
pub mod zip;

#[cfg(test)]
pub(crate) fn test_dir(name: &str) -> std::path::PathBuf {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let root = option_env!("CARGO_TARGET_DIR").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir).join("pixo-docs-tests");
        let _ = std::fs::remove_dir_all(&root);
        std::env::set_var("PIXO_DATA", root.join("data"));
    });
    let dir = pixo_core::paths::data_dir().parent().map(|root| root.join(name)).unwrap_or_default();
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    dir
}
