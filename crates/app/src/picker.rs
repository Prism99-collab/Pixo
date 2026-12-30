use std::path::PathBuf;

pub(crate) fn choose(folder: bool, multiple: bool) -> windows::core::Result<Vec<PathBuf>> {
    choose_named(folder, multiple, if folder || multiple { "" } else { "Attach a file to your next message" })
}
pub(crate) fn choose_named(
    folder: bool,
    multiple: bool,
    title: &str,
) -> windows::core::Result<Vec<PathBuf>> {
    use windows::Win32::{System::Com::*, UI::Shell::*};
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let result = (|| {
            let dlg: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            dlg.SetOptions(
                dlg.GetOptions()?
                    | FOS_FORCEFILESYSTEM
                    | if folder {
                        FOS_PICKFOLDERS
                    } else if !multiple {
                        FOS_FILEMUSTEXIST
                    } else {
                        FOS_ALLOWMULTISELECT | FOS_FILEMUSTEXIST
                    },
            )?;
            if !title.is_empty() {
                dlg.SetTitle(&windows::core::HSTRING::from(title))?;
            }
            if let Err(e) = dlg.Show(None) {
                if e.code() == windows::core::HRESULT::from_win32(1223) {
                    return Ok(Vec::new());
                }
                return Err(e);
            }
            let files = dlg.GetResults()?;
            let mut paths = Vec::new();
            for i in 0..files.GetCount()? {
                let ptr = files.GetItemAt(i)?.GetDisplayName(SIGDN_FILESYSPATH)?;
                let path = ptr.to_string();
                CoTaskMemFree(Some(ptr.0.cast()));
                paths.push(PathBuf::from(path?));
            }
            Ok(paths)
        })();
        CoUninitialize();
        result
    }
}
