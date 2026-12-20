use super::Selection;
use std::{
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};
use windows::{
    core::{w, PCWSTR, PWSTR},
    Win32::{
        Graphics::Gdi::*,
        System::DataExchange::*,
        UI::{
            Controls::Dialogs::*,
            Shell::{DragQueryFileW, ShellExecuteW, HDROP},
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    },
};

pub fn launch(path: &Path, reveal: bool) {
    let value: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        if reveal {
            let args: Vec<u16> = "/select,\""
                .encode_utf16()
                .chain(value[..value.len() - 1].iter().copied())
                .chain([34, 0])
                .collect();
            ShellExecuteW(
                None,
                w!("open"),
                w!("explorer.exe"),
                PCWSTR(args.as_ptr()),
                None,
                SW_SHOWNORMAL,
            );
        } else {
            ShellExecuteW(
                None,
                w!("open"),
                PCWSTR(value.as_ptr()),
                None,
                None,
                SW_SHOWNORMAL,
            );
        }
    }
}

fn selection(buffer: &[u16]) -> Vec<PathBuf> {
    let mut parts = buffer
        .split(|&c| c == 0)
        .take_while(|s| !s.is_empty())
        .map(OsString::from_wide);
    let Some(base) = parts.next().map(PathBuf::from) else {
        return vec![];
    };
    let paths: Vec<_> = parts.map(|s| base.join(s)).collect();
    if paths.is_empty() {
        vec![base]
    } else {
        paths
    }
}

fn filter(kind: super::Kind) -> Vec<u16> {
    let pattern = super::tb::file_patterns(kind);
    let all = pixo_core::loc::t("All files");
    let mut text = String::new();
    if pattern != "*.*" {
        let name = pixo_core::loc::t(super::view::kind_label(kind, 1));
        text.push_str(&format!("{name} ({pattern})\0{pattern}\0"));
    }
    text.push_str(&format!("{all} (*.*)\0*.*\0\0"));
    text.encode_utf16().collect()
}

pub fn pick(kind: super::Kind) -> Result<Option<Selection>, String> {
    let filter = filter(kind);
    let mut data = vec![0u16; 65536];
    let mut cfg = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: PWSTR(data.as_mut_ptr()),
        nMaxFile: data.len() as u32,
        Flags: OFN_ALLOWMULTISELECT | OFN_EXPLORER | OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    if unsafe { GetOpenFileNameW(&mut cfg) }.as_bool() {
        Ok(Some(Selection {
            copied: None,
            files: selection(&data),
            text: None,
        }))
    } else if unsafe { CommDlgExtendedError() }.0 == 0 {
        Ok(None)
    } else {
        Err("Could not open the selected files".into())
    }
}

const FILES: u32 = 15;
const PICTURE: u32 = 2;
const TEXT: u32 = 13;
pub fn available() -> Option<&'static str> {
    [
        (FILES, "Use copied files"),
        (PICTURE, "Use copied picture"),
        (TEXT, "Use copied text"),
    ]
    .into_iter()
    .find(|(f, _)| unsafe { IsClipboardFormatAvailable(*f) }.is_ok())
    .map(|(_, label)| label)
}
struct Clipboard;
impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

fn picture() -> Option<(Vec<u8>, u32, u32)> {
    unsafe {
        let raw = GetClipboardData(PICTURE).ok()?;
        let mut bmp = BITMAP::default();
        if GetObjectW(
            HGDIOBJ(raw.0),
            std::mem::size_of::<BITMAP>() as i32,
            Some((&mut bmp as *mut BITMAP).cast()),
        ) == 0
        {
            return None;
        }
        let (w, h) = (
            u32::try_from(bmp.bmWidth).ok()?,
            u32::try_from(bmp.bmHeight).ok()?,
        );
        let len = w.checked_mul(h)?.checked_mul(4)?;
        if len == 0 || len > 512 * 1024 * 1024 {
            return None;
        }
        let mut pixels = vec![0u8; len as usize];
        let mut info = BITMAPINFO::default();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: bmp.bmWidth,
            biHeight: -bmp.bmHeight,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        };
        let dc = GetDC(None);
        if dc.is_invalid() {
            return None;
        }
        let read = GetDIBits(
            dc,
            HBITMAP(raw.0),
            0,
            h,
            Some(pixels.as_mut_ptr().cast()),
            &mut info,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, dc);
        if read != h as i32 {
            return None;
        }
        // CF_BITMAP is a device bitmap; its fourth byte is reserved.
        for p in pixels.chunks_exact_mut(4) {
            p[3] = 255
        }
        Some((pixels, w, h))
    }
}

pub fn paste() -> Result<Option<Selection>, String> {
    let busy = "The clipboard is busy: try again";
    unsafe { OpenClipboard(None) }.map_err(|_| busy)?;
    let guard = Clipboard;
    if let Ok(h) = unsafe { GetClipboardData(FILES) } {
        let drop = HDROP(h.0);
        let mut files = vec![];
        for i in 0..unsafe { DragQueryFileW(drop, u32::MAX, None) } {
            let n = unsafe { DragQueryFileW(drop, i, None) };
            let mut buf = vec![0; n as usize + 1];
            if n > 0 && unsafe { DragQueryFileW(drop, i, Some(&mut buf)) } == n {
                files.push(PathBuf::from(OsString::from_wide(&buf[..n as usize])));
            }
        }
        if !files.is_empty() {
            return Ok(Some(Selection {
                files,
                ..Default::default()
            }));
        }
    }
    let image = picture();
    drop(guard);
    if let Some((pixels, w, h)) = image {
        let file =
            pixo_tools::toolbox::save_copied_picture(&pixels, w, h).map_err(|e| e.to_string())?;
        return Ok(Some(Selection {
            files: vec![file.path().to_owned()],
            copied: Some(std::sync::Arc::new(file)),
            text: None,
        }));
    }
    let text = pixo_ui::win::clipboard_text()
        .filter(|s| !s.trim().is_empty())
        .ok_or("Nothing to paste")?;
    Ok(Some(Selection {
        copied: None,
        files: vec![],
        text: Some(text),
    }))
}
#[test]
fn dialog_paths_keep_unicode() {
    let data: Vec<u16> = "D:\\my folder\0a é.png\0b.jpg\0\0".encode_utf16().collect();
    assert_eq!(
        selection(&data),
        [
            PathBuf::from("D:\\my folder\\a é.png"),
            PathBuf::from("D:\\my folder\\b.jpg")
        ]
    );
    assert_eq!(
        selection(&"D:\\a.txt\0\0".encode_utf16().collect::<Vec<_>>()),
        [PathBuf::from("D:\\a.txt")]
    );
}

pub fn folder() -> Option<String> {
    use windows::Win32::{
        System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_INPROC_SERVER},
        UI::Shell::{
            FileOpenDialog, IFileOpenDialog, FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS,
            SIGDN_FILESYSPATH,
        },
    };
    unsafe {
        let dlg: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dlg.SetOptions(dlg.GetOptions().ok()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)
            .ok()?;
        dlg.Show(None).ok()?;
        let value = dlg
            .GetResult()
            .ok()?
            .GetDisplayName(SIGDN_FILESYSPATH)
            .ok()?;
        let path = value.to_string().ok();
        CoTaskMemFree(Some(value.0.cast()));
        path
    }
}
