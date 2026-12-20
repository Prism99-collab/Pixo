//! Windows' own text recognition (no download, nothing leaves the PC), in the languages the PC has.
//! Every function here blocks, 25 seconds at most (after that the work goes on behind and what it had is returned).

use std::collections::HashMap;
use std::path::Path;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;
use windows::core::{Result, HSTRING};
use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat, BitmapTransform, ColorManagementMode, ExifOrientationMode};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::{DataWriter, IRandomAccessStream, InMemoryRandomAccessStream};
use windows::Storage::{FileAccessMode, StorageFile};

const LIMIT: Duration = Duration::from_secs(25);

fn full(path: &Path) -> HSTRING {
    HSTRING::from(std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()).as_path())
}

fn read(stream: &IRandomAccessStream) -> Result<String> {
    let engine = match OcrEngine::TryCreateFromUserProfileLanguages() {
        Ok(e) => e,
        Err(_) => OcrEngine::TryCreateFromLanguage(&Language::CreateLanguage(&HSTRING::from("en-US"))?)?,
    };
    let decoder = BitmapDecoder::CreateAsync(stream)?.get()?;
    let max = OcrEngine::MaxImageDimension()?;
    let (w, h) = (decoder.PixelWidth()?, decoder.PixelHeight()?);
    let transform = BitmapTransform::new()?;
    if w > max || h > max {
        let k = (max as f64 / w as f64).min(max as f64 / h as f64);
        transform.SetScaledWidth((w as f64 * k) as u32)?;
        transform.SetScaledHeight((h as f64 * k) as u32)?;
    }
    let bmp = decoder.GetSoftwareBitmapTransformedAsync(BitmapPixelFormat::Bgra8, BitmapAlphaMode::Premultiplied, &transform, ExifOrientationMode::RespectExifOrientation, ColorManagementMode::DoNotColorManage)?.get()?;
    let result = engine.RecognizeAsync(&bmp)?.get()?;
    let mut lines = Vec::new();
    for line in result.Lines()? {
        lines.push(line.Text()?.to_string());
    }
    Ok(lines.join("\n").trim().to_string())
}

/// Waits for Windows' work on a thread of its own, 25 s at most. Empty when it failed or took too long.
fn run(work: impl FnOnce() -> Result<String> + Send + 'static) -> String {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(work().unwrap_or_default());
    });
    rx.recv_timeout(LIMIT).unwrap_or_default()
}

/// The text in a picture file (PNG, JPEG, BMP, GIF, TIFF, WebP). Blocks.
pub fn file(path: &Path) -> String {
    let path = full(path);
    run(move || {
        let file = StorageFile::GetFileFromPathAsync(&path)?.get()?;
        read(&file.OpenAsync(FileAccessMode::Read)?.get()?)
    })
}

/// The text in a picture held in memory (PNG / JPEG bytes). Blocks.
pub fn bytes(picture: &[u8]) -> String {
    let picture = picture.to_vec();
    run(move || {
        let stream = InMemoryRandomAccessStream::new()?;
        let writer = DataWriter::CreateDataWriter(&stream)?;
        writer.WriteBytes(&picture)?;
        writer.StoreAsync()?.get()?;
        writer.FlushAsync()?.get()?;
        writer.DetachStream()?;
        stream.Seek(0)?;
        read(&stream.into())
    })
}

/// The text of some PDF pages (1-based numbers), each drawn as a picture first. Blocks.
pub fn pdf_pages(path: &Path, pages: &[usize]) -> HashMap<usize, String> {
    let found = Arc::new(Mutex::new(HashMap::new()));
    let (path, pages, into) = (full(path), pages.to_vec(), found.clone());
    run(move || {
        let file = StorageFile::GetFileFromPathAsync(&path)?.get()?;
        let pdf = PdfDocument::LoadFromFileAsync(&file)?.get()?;
        let count = pdf.PageCount()? as usize;
        for n in pages {
            if n < 1 || n > count {
                continue;
            }
            let page = pdf.GetPage(n as u32 - 1)?;
            let stream = InMemoryRandomAccessStream::new()?;
            let options = PdfPageRenderOptions::new()?;
            options.SetDestinationWidth(1700)?;
            page.RenderWithOptionsToStreamAsync(&stream, &options)?.get()?;
            stream.Seek(0)?;
            let text = read(&stream.into())?;
            into.lock().unwrap_or_else(|e| e.into_inner()).insert(n, text);
        }
        Ok(String::new())
    });
    // after the 25 s limit the work goes on behind: the caller gets a copy of the pages read so far
    let copy = found.lock().unwrap_or_else(|e| e.into_inner()).clone();
    copy
}
