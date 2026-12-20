//! Which apps are using the microphone or camera right now: the data behind Windows' own privacy indicator
//! (`CapabilityAccessManager\ConsentStore`: an app in use has `LastUsedTimeStop == 0`). Event driven: the worker
//! waits on a registry change notification, nothing is polled.

use crate::ffi::*;
use crate::worker;
use pixo_core::Wake;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};

const ROOT: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore";
const HKCU: Handle = 0x8000_0001u32 as i32 as isize as Handle;
const KEY_READ: u32 = 0x20019;

/// Who holds the microphone and the camera.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PrivacySnapshot {
    pub mic_in_use: bool,
    pub cam_in_use: bool,
    /// The app that took the microphone last (a display name: "chrome", "WindowsCamera").
    pub mic_app: Option<String>,
    pub cam_app: Option<String>,
    /// Which app that is: its exe path, or its package name for Store apps.
    pub mic_app_key: Option<String>,
    /// Every app holding the microphone right now, newest first (an always-on one like NVIDIA Broadcast can sit
    /// beside a call).
    pub mic_app_keys: Vec<String>,
    pub cam_app_keys: Vec<String>,
}

struct Inner {
    wake: Wake,
    snap: Mutex<PrivacySnapshot>,
    key: AtomicUsize,
    event: AtomicUsize,
    watch: AtomicU64,
    pending: AtomicBool,
}

/// Microphone / camera in use, and by which app.
pub struct PrivacyService {
    inner: Arc<Inner>,
}

impl PrivacyService {
    /// Starts watching on the worker; the first reading arrives with a wake. Instant.
    pub fn new(wake: Wake) -> PrivacyService {
        let inner = Arc::new(Inner { wake, snap: Mutex::new(PrivacySnapshot::default()), key: AtomicUsize::new(0), event: AtomicUsize::new(0), watch: AtomicU64::new(0), pending: AtomicBool::new(false) });
        let weak = Arc::downgrade(&inner);
        worker::run(move || start(weak));
        PrivacyService { inner }
    }

    /// The latest state. Instant.
    pub fn snapshot(&self) -> PrivacySnapshot {
        self.inner.snap.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

impl Drop for PrivacyService {
    fn drop(&mut self) {
        let (watch, key, event) = (self.inner.watch.swap(0, Ordering::SeqCst), self.inner.key.swap(0, Ordering::SeqCst), self.inner.event.swap(0, Ordering::SeqCst));
        if watch != 0 {
            worker::unwatch(watch);
        }
        // (closed from the worker: it is never waiting on them at that moment)
        worker::run(move || unsafe {
            if key != 0 {
                RegCloseKey(key as Handle);
            }
            if event != 0 {
                CloseHandle(event as Handle);
            }
        });
    }
}

fn start(weak: Weak<Inner>) {
    let Some(inner) = weak.upgrade() else { return };
    let mut key: Handle = std::ptr::null_mut();
    if unsafe { RegOpenKeyExW(HKCU, wide(ROOT).as_ptr(), 0, KEY_READ, &mut key) } != 0 {
        pixo_core::log!("privacy: Windows keeps no microphone / camera record here");
        return;
    }
    let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
    inner.key.store(key as usize, Ordering::SeqCst);
    inner.event.store(event as usize, Ordering::SeqCst);
    if !event.is_null() {
        let w = weak.clone();
        let id = worker::watch(event, move || {
            // writes come in bursts: one reading a moment after the first of them
            let Some(inner) = w.upgrade() else { return };
            if !inner.pending.swap(true, Ordering::SeqCst) {
                let w = w.clone();
                worker::after(250, move || read(w));
            }
        });
        inner.watch.store(id, Ordering::SeqCst);
    }
    read(weak);
}

/// Listens for the next change, then reads (in that order: a change in between is never missed).
fn read(weak: Weak<Inner>) {
    let Some(inner) = weak.upgrade() else { return };
    inner.pending.store(false, Ordering::SeqCst);
    let (key, event) = (inner.key.load(Ordering::SeqCst), inner.event.load(Ordering::SeqCst));
    if key == 0 {
        return;
    }
    if event != 0 {
        // names and values, the whole tree, whichever thread asked
        let r = unsafe { RegNotifyChangeKeyValue(key as Handle, 1, 0x1 | 0x4 | 0x1000_0000, event as Handle, 1) };
        if r != 0 {
            pixo_core::log!("privacy: Windows won't say when it changes ({r}); looking again in 30 s");
            let w = weak.clone();
            worker::after(30_000, move || read(w));
        }
    }
    let (mics, cams) = (active(key as Handle, "microphone"), active(key as Handle, "webcam"));
    let next = PrivacySnapshot {
        mic_in_use: !mics.is_empty(),
        cam_in_use: !cams.is_empty(),
        mic_app: mics.first().map(|m| m.0.clone()),
        cam_app: cams.first().map(|m| m.0.clone()),
        mic_app_key: mics.first().map(|m| m.1.clone()),
        mic_app_keys: mics.into_iter().map(|m| m.1).collect(),
        cam_app_keys: cams.into_iter().map(|m| m.1).collect(),
    };
    let changed = {
        let mut s = inner.snap.lock().unwrap_or_else(|p| p.into_inner());
        let changed = *s != next;
        *s = next;
        changed
    };
    if changed {
        (inner.wake)();
    }
}

struct Key(Handle);
impl Key {
    fn open(parent: Handle, name: &str) -> Option<Key> {
        let mut k: Handle = std::ptr::null_mut();
        (unsafe { RegOpenKeyExW(parent, wide(name).as_ptr(), 0, KEY_READ, &mut k) } == 0).then_some(Key(k))
    }
    fn children(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut name = [0u16; 512];
        for i in 0.. {
            let mut len = name.len() as u32;
            let r = unsafe { RegEnumKeyExW(self.0, i, name.as_mut_ptr(), &mut len, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) };
            match r {
                0 => out.push(String::from_utf16_lossy(&name[..len as usize])),
                234 => {} // a name longer than any app's: skipped
                _ => break,
            }
        }
        out
    }
    fn qword(&self, name: &str) -> Option<u64> {
        let (mut v, mut len, mut kind) = (0u64, 8u32, 0u32);
        let r = unsafe { RegQueryValueExW(self.0, wide(name).as_ptr(), std::ptr::null_mut(), &mut kind, &mut v as *mut u64 as *mut u8, &mut len) };
        (r == 0 && kind == 11 && len == 8).then_some(v)
    }
    /// When the app took the capability, if it still holds it.
    fn in_use_since(&self) -> Option<u64> {
        let start = self.qword("LastUsedTimeStart").filter(|s| *s != 0)?;
        (self.qword("LastUsedTimeStop")? == 0).then_some(start)
    }
}
impl Drop for Key {
    fn drop(&mut self) {
        unsafe { RegCloseKey(self.0) };
    }
}

/// Every app using a capability right now, the one that started last first: a display name and its key.
fn active(root: Handle, capability: &str) -> Vec<(String, String)> {
    let mut list: Vec<(u64, String, String)> = Vec::new();
    let Some(k) = Key::open(root, capability) else { return Vec::new() };
    for name in k.children() {
        let Some(sub) = Key::open(k.0, &name) else { continue };
        if name == "NonPackaged" {
            for exe in sub.children() {
                if let Some(since) = Key::open(sub.0, &exe).and_then(|e| e.in_use_since()) {
                    let path = exe.replace('#', "\\");
                    list.push((since, exe_name(&path), path));
                }
            }
        } else if let Some(since) = sub.in_use_since() {
            list.push((since, pretty_package(&name), name));
        }
    }
    list.sort_by(|a, b| b.0.cmp(&a.0));
    list.into_iter().map(|(_, n, k)| (n, k)).collect()
}

/// "C:\Program Files\App\app.exe" → "app".
fn exe_name(path: &str) -> String {
    let file = path.rsplit('\\').next().unwrap_or(path);
    match file.rfind('.') {
        Some(dot) if dot > 0 => file[..dot].to_string(),
        _ => file.to_string(),
    }
}

/// "Microsoft.WindowsCamera_8wekyb3d8bbwe" → "WindowsCamera".
fn pretty_package(pkg: &str) -> String {
    let n = pkg.split('_').next().unwrap_or(pkg);
    n.rsplit('.').next().unwrap_or(n).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(exe_name("C:\\Program Files\\SteelSeries\\GG\\apps\\sonar\\SteelSeriesSonar.exe"), "SteelSeriesSonar");
        assert_eq!(exe_name("C:\\tools\\noext"), "noext");
        assert_eq!(pretty_package("Microsoft.WindowsCamera_8wekyb3d8bbwe"), "WindowsCamera");
        assert_eq!(pretty_package("5319275A.WhatsAppDesktop_cv1g1gvanyjgm"), "WhatsAppDesktop");
        assert_eq!(pretty_package("Plain"), "Plain");
    }
}
