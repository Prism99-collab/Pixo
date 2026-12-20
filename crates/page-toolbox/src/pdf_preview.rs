//! First-page preview on the Toolbox inspection worker when Explorer has no thumbnail.
use pixo_search::icons::Icon;
use std::path::Path;
use windows::{
    core::{Result, HSTRING},
    Data::Pdf::{PdfDocument, PdfPageRenderOptions},
    Graphics::Imaging::{
        BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat, BitmapTransform, ColorManagementMode,
        ExifOrientationMode,
    },
    Storage::{StorageFile, Streams::InMemoryRandomAccessStream},
};

pub fn first_page(path: &Path) -> Result<Icon> {
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))?.get()?;
    let doc = PdfDocument::LoadFromFileAsync(&file)?.get()?;
    let page = doc.GetPage(0)?;
    let size = page.Size()?;
    let scale = 320. / size.Width.max(size.Height).max(1.);
    let options = PdfPageRenderOptions::new()?;
    options.SetDestinationWidth((size.Width * scale).clamp(1., 320.) as u32)?;
    options.SetDestinationHeight((size.Height * scale).clamp(1., 320.) as u32)?;
    let stream = InMemoryRandomAccessStream::new()?;
    let drawn = page
        .RenderWithOptionsToStreamAsync(&stream, &options)
        .and_then(|op| op.get());
    let _ = page.Close();
    drawn?;
    stream.Seek(0)?;
    let decoder = BitmapDecoder::CreateAsync(&stream)?.get()?;
    let width = decoder.PixelWidth()?;
    let height = decoder.PixelHeight()?;
    let data = decoder
        .GetPixelDataTransformedAsync(
            BitmapPixelFormat::Bgra8,
            BitmapAlphaMode::Premultiplied,
            &BitmapTransform::new()?,
            ExifOrientationMode::IgnoreExifOrientation,
            ColorManagementMode::ColorManageToSRgb,
        )?
        .get()?;
    Ok(Icon {
        width,
        height,
        bgra: data.DetachPixelData()?.to_vec(),
    })
}

#[test]
fn windows_renders_a_bounded_pdf_preview() {
    pixo_ui::win::init_com();
    let path = std::env::temp_dir().join(format!(
        "pixo-preview-{}-{}.pdf",
        std::process::id(),
        pixo_core::time::tick_ms()
    ));
    let bytes = pixo_docs::writer::render(&path, "# A sample page\n\nTest content").unwrap();
    std::fs::write(&path, bytes).unwrap();
    let result = first_page(&path);
    std::fs::remove_file(path).unwrap();
    let icon = result.unwrap();
    assert!((1..=320).contains(&icon.width) && (1..=320).contains(&icon.height));
    assert_eq!(icon.bgra.len(), (icon.width * icon.height * 4) as usize);
    assert!(icon.bgra.chunks_exact(4).any(|p| p[3] > 0 && p[0] < 180));
}
