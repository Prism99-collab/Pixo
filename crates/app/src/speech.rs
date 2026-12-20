//! Installed Windows voices. COM objects stay on the thread that opened them.
use std::sync::{Once, OnceLock};
use windows::{
    core::{PCWSTR, PWSTR},
    Win32::{Media::Speech::*, System::Com::*},
};

fn take_string(value: PWSTR) -> String {
    unsafe {
        if value.is_null() {
            return String::new();
        }
        let text = value.to_string().unwrap_or_default();
        CoTaskMemFree(Some(value.as_ptr().cast()));
        text
    }
}

fn installed() -> windows::core::Result<Vec<(String, String, ISpObjectToken)>> {
    let mut result = vec![];
    unsafe {
        let category: ISpObjectTokenCategory =
            CoCreateInstance(&SpObjectTokenCategory, None, CLSCTX_INPROC_SERVER)?;
        category.SetId(SPCAT_VOICES, false)?;
        let list = category.EnumTokens(PCWSTR::null(), PCWSTR::null())?;
        let mut count = 0;
        list.GetCount(&mut count)?;
        for i in 0..count {
            let Ok(token) = list.Item(i) else { continue };
            let Ok(id) = token.GetId().map(take_string) else {
                continue;
            };
            let Ok(name) = token.GetStringValue(PCWSTR::null()).map(take_string) else {
                continue;
            };
            if !name.is_empty() && !id.is_empty() {
                result.push((id, name, token));
            }
        }
    }
    Ok(result)
}
pub fn voices() -> Option<&'static [(String, String)]> {
    static START: Once = Once::new();
    static VOICES: OnceLock<Vec<(String, String)>> = OnceLock::new();
    START.call_once(|| {
        std::thread::spawn(|| unsafe {
            let init = CoInitializeEx(None, COINIT_MULTITHREADED);
            let rows = installed()
                .unwrap_or_default()
                .into_iter()
                .map(|(id, name, _)| (id, name))
                .collect();
            if init.is_ok() {
                CoUninitialize();
            }
            let _ = VOICES.set(rows);
        });
    });
    VOICES.get().map(Vec::as_slice)
}

/// Only select enumerated installed voices, never instantiate a saved token path directly.
pub fn select(speaker: &ISpVoice, id: &str) {
    if id.is_empty() {
        return;
    }
    if let Some((_, _, token)) = installed()
        .unwrap_or_default()
        .into_iter()
        .find(|(key, _, _)| key.eq_ignore_ascii_case(id))
    {
        unsafe {
            let _ = speaker.SetVoice(&token);
        }
    }
}

#[test]
fn enumerate_without_playback() {
    unsafe {
        let init = CoInitializeEx(None, COINIT_MULTITHREADED);
        let list = installed().unwrap_or_default();
        for (id, name, _) in &list {
            assert!(!id.is_empty() && !name.is_empty());
        }
        drop(list);
        if init.is_ok() {
            CoUninitialize();
        }
    }
}
