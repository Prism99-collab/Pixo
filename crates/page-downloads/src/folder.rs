use std::path::Path;
use windows::{
    core::HSTRING,
    Win32::{System::Com::*, UI::Shell::*},
};

pub fn choose(initial: &Path) -> Option<String> {
    // The calling worker owns this STA. Keep the modal dialog off the render thread.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
        let result = dialog(initial);
        CoUninitialize();
        result.ok()
    }
}
fn dialog(initial: &Path) -> windows::core::Result<String> {
    unsafe {
        let dlg: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dlg.SetOptions(
            dlg.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST,
        )?;
        dlg.SetTitle(&HSTRING::from(pixo_core::loc::t(
            "Where should downloads go?",
        )))?;
        if let Ok(folder) = SHCreateItemFromParsingName::<_, _, IShellItem>(
            &HSTRING::from(initial.as_os_str()),
            None,
        ) {
            let _ = dlg.SetFolder(&folder);
        }
        dlg.Show(None)?;
        let ptr = dlg.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let value = ptr.to_string();
        CoTaskMemFree(Some(ptr.0.cast()));
        Ok(value?)
    }
}
