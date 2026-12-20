//! Small Win32 helpers shared by the audio thread and the mic check.

use std::sync::{Mutex, MutexGuard};

use windows::core::{HSTRING, PWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, PROPERTYKEY};
use windows::Win32::Media::Audio::{IMMDevice, PKEY_AudioEndpoint_FormFactor};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED, STGM_READ};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::System::Variant::{VT_LPWSTR, VT_UI4};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::SHLoadIndirectString;

/// A Core Audio object handed to another thread. The MMDevice, EndpointVolume and WASAPI session objects
/// are free-threaded (Windows calls them and their callbacks from any thread), which the `windows` crate
/// can't know.
pub(crate) struct Free<T>(pub T);
unsafe impl<T> Send for Free<T> {}
unsafe impl<T> Sync for Free<T> {}

/// A lock that outlives a panic elsewhere: the data is plain values, never left half-written.
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// COM for this thread (MTA), until dropped. Declare it before any COM object so it is dropped after them.
pub(crate) struct Com(bool);

impl Com {
    pub fn init() -> Com {
        // (a thread already in another mode keeps it: COM is usable either way, and then it isn't ours to close)
        Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() }
        }
    }
}

/// A string Windows allocated for us: copied, then freed.
pub(crate) fn take(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    let s = unsafe { p.to_string() }.unwrap_or_default();
    unsafe { CoTaskMemFree(Some(p.0 as _)) };
    s
}

fn prop_string(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
    unsafe {
        let mut v = store.GetValue(key).ok()?;
        let inner = &v.Anonymous.Anonymous;
        let s = (inner.vt == VT_LPWSTR && !inner.Anonymous.pwszVal.is_null()).then(|| inner.Anonymous.pwszVal.to_string().unwrap_or_default());
        let _ = PropVariantClear(&mut v);
        s
    }
}

fn prop_u32(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<u32> {
    unsafe {
        let mut v = store.GetValue(key).ok()?;
        let inner = &v.Anonymous.Anonymous;
        let n = (inner.vt == VT_UI4).then(|| inner.Anonymous.ulVal);
        let _ = PropVariantClear(&mut v);
        n
    }
}

/// A device's name as Windows shows it ("Speakers (Realtek Audio)") and whether it sits on your head.
pub(crate) fn describe(dev: &IMMDevice) -> (String, bool) {
    let Ok(store) = (unsafe { dev.OpenPropertyStore(STGM_READ) }) else { return (String::new(), false) };
    let name = prop_string(&store, &windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName).unwrap_or_default();
    let form = prop_u32(&store, &PKEY_AudioEndpoint_FormFactor);
    let headphones = is_headphones(&name, form);
    (name, headphones)
}

pub(crate) fn is_headphones(name: &str, form_factor: Option<u32>) -> bool {
    if matches!(form_factor, Some(3 | 5)) {
        return true; // headphones / headset
    }
    let n = name.to_lowercase();
    ["headphone", "headset", "airpods", "buds", "hands-free"].iter().any(|w| n.contains(w))
}

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// The exe a process runs from; None for a process we may not ask about.
pub(crate) fn process_path(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let h = Handle(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        QueryFullProcessImageNameW(h.0, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len).ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

fn parent_pid(pid: u32) -> Option<u32> {
    unsafe {
        let snap = Handle(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?);
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap.0, &mut e).is_ok();
        while more {
            if e.th32ProcessID == pid {
                return Some(e.th32ParentProcessID);
            }
            more = Process32NextW(snap.0, &mut e).is_ok();
        }
        None
    }
}

pub(crate) fn file_name(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

/// The app a sound belongs to. An app built on WebView2 (Teams, WhatsApp, Outlook...) plays and records
/// through a shared `msedgewebview2.exe` helper: the app is the helper's ancestor.
pub(crate) fn app_path(pid: u32) -> Option<String> {
    let mut path = process_path(pid)?;
    let mut pid = pid;
    for _ in 0..4 {
        if !file_name(&path).eq_ignore_ascii_case("msedgewebview2.exe") {
            break;
        }
        let Some(parent) = parent_pid(pid) else { break };
        let Some(p) = process_path(parent) else { break };
        pid = parent;
        path = p;
    }
    Some(path)
}

/// An exe's own description of itself ("Spotify", "Google Chrome"), from its version resource.
pub(crate) fn file_description(path: &str) -> Option<String> {
    unsafe {
        let file = HSTRING::from(path);
        let size = GetFileVersionInfoSizeW(&file, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&file, None, size, data.as_mut_ptr() as _).ok()?;
        let query = |sub: &str| -> Option<&[u16]> {
            let mut p = std::ptr::null_mut();
            let mut len = 0u32;
            let sub = HSTRING::from(sub);
            (VerQueryValueW(data.as_ptr() as _, &sub, &mut p, &mut len).as_bool() && !p.is_null() && len > 0).then(|| std::slice::from_raw_parts(p as *const u16, len as usize))
        };
        // the language the exe was written in, then US English (Unicode, then Latin-1)
        let mut langs = vec![];
        if let Some(t) = query("\\VarFileInfo\\Translation") {
            if t.len() >= 2 {
                langs.push(format!("{:04x}{:04x}", t[0], t[1]));
            }
        }
        langs.extend(["040904b0".to_string(), "040904e4".to_string()]);
        for lang in langs {
            if let Some(s) = query(&format!("\\StringFileInfo\\{lang}\\FileDescription")) {
                let s = String::from_utf16_lossy(s);
                let s = s.trim_matches(|c: char| c == '\0' || c.is_whitespace());
                if !s.is_empty() {
                    return Some(s.to_string());
                }
            }
        }
        None
    }
}

/// "@%SystemRoot%\System32\AudioSrv.Dll,-202" is a pointer to a name in a DLL: the name itself.
pub(crate) fn indirect(s: String) -> String {
    if !s.starts_with('@') {
        return s;
    }
    let mut buf = [0u16; 260];
    match unsafe { SHLoadIndirectString(&HSTRING::from(s.as_str()), &mut buf, None) } {
        Ok(()) => String::from_utf16_lossy(&buf[..buf.iter().position(|c| *c == 0).unwrap_or(0)]),
        Err(_) => String::new(),
    }
}
