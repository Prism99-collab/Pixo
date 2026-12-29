//! Read just the selected local file, after the cursor settles. The worker
//! never owns a renderer or an editor and only the current result is retained.
use super::*;
use pixo_search::icons::{self, Icon};
use pixo_ui::{Fit, Font, Image};
use std::{io::Read, os::windows::fs::MetadataExt, path::Path, sync::mpsc};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Format {
    Code,
    Text,
    Picture,
    Document,
    Other,
}

pub(super) fn format(ext: &str) -> Format {
    match ext {
        "cs" | "js" | "ts" | "tsx" | "jsx" | "py" | "java" | "cpp" | "c" | "h" | "html" | "css"
        | "go" | "rs" | "php" | "rb" | "xaml" | "sql" | "ps1" | "bat" | "cmd" | "sh" => {
            Format::Code
        }
        "txt" | "md" | "log" | "csv" | "ini" | "cfg" | "json" | "xml" | "yml" | "yaml" | "toml" => {
            Format::Text
        }
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "heic" | "heif" | "tif" | "tiff"
        | "avif" | "jxl" | "psd" | "svg" => Format::Picture,
        "mp4" | "mkv" | "mov" | "avi" | "webm" | "wmv" | "m4v" | "pdf" | "docx" | "xlsx"
        | "pptx" | "odt" | "epub" => Format::Document,
        _ => Format::Other,
    }
}

#[derive(Default)]
struct Data {
    text: String,
    pixels: Option<Icon>,
}

fn first_lines(buf: &[u8]) -> String {
    let text = if buf.starts_with(&[255, 254]) || buf.starts_with(&[254, 255]) {
        let words: Vec<_> = buf[2..]
            .chunks_exact(2)
            .map(|pair| {
                if buf[0] == 255 {
                    u16::from_le_bytes([pair[0], pair[1]])
                } else {
                    u16::from_be_bytes([pair[0], pair[1]])
                }
            })
            .collect();
        String::from_utf16_lossy(&words)
    } else {
        String::from_utf8_lossy(buf).into_owned()
    };
    if text.contains('\0') {
        return String::new();
    }
    text.trim_start_matches('\u{feff}')
        .lines()
        .take(8)
        .map(|l| l.chars().take(48).collect::<String>().replace('\t', "  "))
        .collect::<Vec<_>>()
        .join("\n")
}

fn fetch(path: &str, kind: Format) -> Option<Data> {
    if !Path::new(path).is_absolute() || path.starts_with(['\\', '/']) {
        return None;
    }
    let meta = std::fs::symlink_metadata(path).ok()?;
    // Do not hydrate online-only placeholders or follow reparse points.
    if !meta.is_file() || meta.file_attributes() & (0x400 | 0x1000 | 0x40000 | 0x400000) != 0 {
        return None;
    }
    let mut data = Data::default();
    match kind {
        Format::Code | Format::Text => {
            let mut buf = Vec::new();
            std::fs::File::open(path)
                .ok()?
                .take(4096)
                .read_to_end(&mut buf)
                .ok()?;
            data.text = first_lines(&buf);
        }
        Format::Picture | Format::Document => {
            data.pixels = icons::shell_thumb(path, 300).or_else(|| {
                (icons::is_image(path) && meta.len() <= 16 * 1024 * 1024)
                    .then(|| icons::thumbnail(path, 300))
                    .flatten()
            });
        }
        _ => return None,
    }
    Some(data)
}

#[derive(Default)]
pub(super) struct Preview {
    path: String,
    after: f64,
    pending: Option<mpsc::Receiver<(String, Data)>>,
    text: String,
    image: Option<Image>,
    loaded: bool,
}

impl Preview {
    pub fn update(&mut self, ui: &mut Ui, path: &str, kind: Format, wake: Option<&Wake>) {
        if self.path != path {
            self.path = path.to_owned();
            self.after = ui.st.time + 0.09;
            self.text.clear();
            self.image = None;
            self.loaded = false;
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return,
                Ok((target, data)) if target == path => {
                    self.loaded = true;
                    self.text = data.text;
                    self.image = data
                        .pixels
                        .and_then(|pic| ui.cv.g.image_from_bgra(pic.width, pic.height, &pic.bgra));
                }
                _ => {}
            }
            self.pending = None;
        }
        if self.loaded || kind == Format::Other {
            return;
        }
        let Some(wake) = wake.cloned() else {
            return;
        };
        if ui.st.time < self.after {
            ui.wake_in(self.after - ui.st.time);
            return;
        }
        let target = self.path.clone();
        let (tx, rx) = mpsc::channel();
        if std::thread::Builder::new()
            .name("search-preview".into())
            .spawn(move || {
                let data = fetch(&target, kind).unwrap_or_default();
                if tx.send((target, data)).is_ok() {
                    wake();
                }
            })
            .is_ok()
        {
            self.pending = Some(rx);
        } else {
            self.loaded = true;
        }
    }

    pub fn has_content(&self) -> bool {
        self.image.is_some() || !self.text.is_empty()
    }

    pub fn draw(&self, ui: &mut Ui, th: &pixo_kit::Theme, r: Rect) -> bool {
        if let Some(img) = &self.image {
            ui.cv.image(img, r, th.radius(7.), 1., Fit::Contain);
        } else if !self.text.is_empty() {
            snippet(ui, th, r, &self.text);
        } else {
            return false;
        }
        true
    }
}

pub(super) fn snippet(ui: &mut Ui, th: &pixo_kit::Theme, r: Rect, text: &str) {
    let mut area = r.inset(5.);
    area.h = (area.h / 10.).floor() * 10.;
    ui.push_clip(area);
    ui.cv.text(
        text,
        area,
        &th.text(9.)
            .font(Font::MONO)
            .line_height(10.)
            .color(th.ink.a(0.8)),
    );
    ui.pop();
}

#[test]
fn snippets_bound_preview_and_reject_binary() {
    assert_eq!(first_lines(b"\xef\xbb\xbfHello\r\nworld"), "Hello\nworld");
    assert_eq!(first_lines(&[255, 254, 65, 0]), "A");
    assert_eq!(first_lines(b"binary\0blob"), "");
    assert_eq!(
        first_lines("line\n".repeat(20).as_bytes()).lines().count(),
        8
    );
    assert!(fetch(r"\\host\file.py", Format::Code).is_none());
    assert!(fetch("relative.py", Format::Code).is_none());
}

#[test]
fn render_split_code_and_compact_results() {
    use pixo_search::launcher::Kind;
    use pixo_ui::{Gfx, Input, UiState};
    pixo_ui::win::init_com();
    let gfx = Gfx::new(true).unwrap();
    let off = gfx.offscreen(440, 268, 1.).unwrap();
    let theme = pixo_kit::Theme::for_key("mono", 16);
    let mut page = SearchPage::default();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src").join("search_page");
    let rows: Vec<_> = ["actions.rs", "preview.rs", "results.rs", "reminders.rs"]
        .iter()
        .map(|name| {
            let path = source.join(name);
            let size = pixo_tools::toolbox::size_text(path.metadata().unwrap().len());
            (
                name.to_string(),
                "File".into(),
                Action::Open(Entry::new(
                    *name,
                    path.to_string_lossy(),
                    Kind::File,
                    Some(&size),
                )),
            )
        })
        .collect();
    let mut input = Input::default();
    let mut state = UiState::default();
    page.wake = Some(Arc::new(|| {}));
    page.selected = 1;
    for i in 0..28 {
        let mut cv = off.begin(&gfx);
        cv.fill_rect(rect(0., 0., 440., 268.), &theme.body);
        let mut ui = Ui::begin(cv, &mut input, &mut state, i as f64 * 0.1);
        page.results(
            &mut ui,
            &theme,
            rect(22., 10., 396., if i % 2 == 0 { 169. } else { 132. }),
            &rows,
            &mut None,
            &mut None,
        );
        off.end(&gfx, ui.end()).unwrap();
        if i >= 26 {
            if let Some(dir) = std::env::var_os("PIXO_ACTION_RENDER") {
                off.save_png(
                    &gfx,
                    &std::path::PathBuf::from(dir).join(format!("split-{i}.png")),
                )
                .unwrap();
            }
        }
        if i >= 2 && page.preview.loaded && std::env::var_os("PIXO_ACTION_RENDER").is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    assert!(!page.preview.text.is_empty());
}
