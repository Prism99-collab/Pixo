//! Native data exchange for the notch. A drag never changes clipboard contents.
use pixo_core::Wake;
use std::{
    cell::Cell,
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc, Arc,
    },
};
use windows::{
    core::{implement, Ref, Result},
    Win32::{
        Foundation::{HWND, POINTL},
        System::{
            Com::{
                IDataObject, DVASPECT_CONTENT, FORMATETC, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
            },
            Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE},
            Ole::{
                IDropTarget, IDropTarget_Impl, OleInitialize, OleUninitialize, RegisterDragDrop,
                ReleaseStgMedium, RevokeDragDrop, CF_HDROP, CF_UNICODETEXT, DROPEFFECT,
                DROPEFFECT_COPY, DROPEFFECT_NONE,
            },
            SystemServices::MODIFIERKEYS_FLAGS,
        },
        UI::Shell::{DragQueryFileW, SHCreateDataObject, SHDoDragDrop, DROPFILES, HDROP},
    },
};

#[derive(Debug, PartialEq)]
pub enum Payload {
    Files(Vec<PathBuf>),
    Text(String),
}

pub fn clipboard() -> Option<Payload> {
    let data = unsafe { windows::Win32::System::Ole::OleGetClipboard().ok()? };
    Payload::read(&data)
}

fn format(cf: u16) -> FORMATETC {
    FORMATETC {
        cfFormat: cf,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    }
}
struct Medium(STGMEDIUM);
impl Drop for Medium {
    fn drop(&mut self) {
        unsafe { ReleaseStgMedium(&mut self.0) }
    }
}

const MAX_DROP_FILES: usize = 4096;
const MAX_PATH_UNITS: usize = 32767;
const MAX_DROP_BYTES: usize = 16 << 20;

// Walk Explorer's Unicode file list once. Calling DragQueryFileW twice for
// each path walks all preceding paths repeatedly on the UI thread.
fn wide_files(mut words: &[u16]) -> Option<Payload> {
    let mut files = Vec::new();
    loop {
        let n = words.iter().position(|&unit| unit == 0)?;
        if n == 0 {
            return (!files.is_empty()).then_some(Payload::Files(files));
        }
        if n > MAX_PATH_UNITS || files.len() >= MAX_DROP_FILES {
            return None;
        }
        let path = PathBuf::from(OsString::from_wide(&words[..n]));
        if !path.is_absolute() {
            return None;
        }
        files.push(path);
        words = &words[n + 1..];
    }
}

fn read_files(medium: &Medium) -> Option<Payload> {
    unsafe {
        let h = medium.0.u.hGlobal;
        let size = GlobalSize(h);
        let header = std::mem::size_of::<DROPFILES>();
        if !(header + 2..=MAX_DROP_BYTES).contains(&size) {
            return None;
        }
        let ptr = GlobalLock(h);
        if ptr.is_null() {
            return None;
        }
        let info = ptr.cast::<DROPFILES>().read_unaligned();
        let start = info.pFiles as usize;
        let wide = info.fWide.as_bool();
        let valid = (header..=size - 2).contains(&start);
        let result = if valid && wide && start % 2 == 0 {
            wide_files(std::slice::from_raw_parts(
                ptr.cast::<u8>().add(start).cast::<u16>(),
                (size - start) / 2,
            ))
        } else {
            None
        };
        // Keep legacy ANSI character conversion in the Windows shell.
        let ansi = valid
            && !wide
            && std::slice::from_raw_parts(ptr.cast::<u8>().add(start), size - start)
                .windows(2)
                .any(|pair| pair == [0, 0]);
        let _ = GlobalUnlock(h);
        if !ansi {
            return result;
        }
        let drop = HDROP(h.0);
        let count = DragQueryFileW(drop, u32::MAX, None);
        if !(1..=MAX_DROP_FILES as u32).contains(&count) {
            return None;
        }
        let mut files = Vec::with_capacity(count as usize);
        for i in 0..count {
            let n = DragQueryFileW(drop, i, None);
            if !(1..=MAX_PATH_UNITS as u32).contains(&n) {
                return None;
            }
            let mut path = vec![0; n as usize + 1];
            if DragQueryFileW(drop, i, Some(&mut path)) != n {
                return None;
            }
            let path = PathBuf::from(OsString::from_wide(&path[..n as usize]));
            if !path.is_absolute() {
                return None;
            }
            files.push(path);
        }
        Some(Payload::Files(files))
    }
}

impl Payload {
    fn encode(&self) -> Option<(u16, Vec<u16>)> {
        match self {
            Self::Text(text) if !text.is_empty() && !text.contains('\0') => {
                Some((CF_UNICODETEXT.0, text.encode_utf16().chain([0]).collect()))
            }
            Self::Files(files) if !files.is_empty() => {
                // DROPFILES is a 20-byte header followed by a double-terminated path list.
                let mut words = vec![0u16; std::mem::size_of::<DROPFILES>() / 2];
                words[0] = std::mem::size_of::<DROPFILES>() as u16;
                words[8] = 1;
                for path in files {
                    if !path.is_absolute() || path.as_os_str().encode_wide().any(|c| c == 0) {
                        return None;
                    }
                    words.extend(path.as_os_str().encode_wide().chain([0]));
                }
                words.push(0);
                Some((CF_HDROP.0, words))
            }
            _ => None,
        }
    }
    fn object(&self) -> Result<IDataObject> {
        let (cf, words) = self
            .encode()
            .ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_INVALIDARG))?;
        unsafe {
            let data: IDataObject = SHCreateDataObject(None, None, None)?;
            let h = GlobalAlloc(GMEM_MOVEABLE, words.len() * 2)?;
            let mut medium = Medium(STGMEDIUM {
                tymed: TYMED_HGLOBAL.0 as u32,
                u: STGMEDIUM_0 { hGlobal: h },
                ..Default::default()
            });
            let dest = GlobalLock(h);
            if dest.is_null() {
                return Err(windows::core::Error::from_win32());
            }
            std::ptr::copy_nonoverlapping(words.as_ptr(), dest.cast(), words.len());
            let _ = GlobalUnlock(h);
            data.SetData(&format(cf), &mut medium.0, true)?;
            // Ownership of the allocation passed to the data object on success.
            std::mem::forget(medium);
            Ok(data)
        }
    }
    pub fn drag(&self, hwnd: HWND) -> Result<()> {
        let data = self.object()?;
        unsafe {
            SHDoDragDrop(Some(hwnd), &data, None, DROPEFFECT_COPY)?;
        }
        Ok(())
    }
    fn read(data: &IDataObject) -> Option<Self> {
        unsafe {
            if let Ok(value) = data.GetData(&format(CF_HDROP.0)) {
                let medium = Medium(value);
                if medium.0.tymed != TYMED_HGLOBAL.0 as u32 {
                    return None;
                }
                return read_files(&medium);
            }
            let medium = Medium(data.GetData(&format(CF_UNICODETEXT.0)).ok()?);
            if medium.0.tymed != TYMED_HGLOBAL.0 as u32 {
                return None;
            }
            let h = medium.0.u.hGlobal;
            let n = GlobalSize(h) / 2;
            if !(1..=4_194_304).contains(&n) {
                return None;
            }
            let ptr = GlobalLock(h);
            if ptr.is_null() {
                return None;
            }
            let units = std::slice::from_raw_parts(ptr.cast::<u16>(), n);
            let len = units.iter().position(|&c| c == 0).unwrap_or(n);
            let text = String::from_utf16_lossy(&units[..len]);
            let _ = GlobalUnlock(h);
            (!text.is_empty()).then_some(Self::Text(text))
        }
    }
}

#[implement(IDropTarget)]
struct Target {
    tx: mpsc::Sender<(usize, Payload)>,
    destination: Arc<AtomicUsize>,
    hovering: Arc<AtomicBool>,
    files: Cell<bool>,
    wake: Wake,
    supported: Cell<bool>,
}
impl Target_Impl {
    fn hover(&self, over: bool) {
        if self.hovering.swap(over, Ordering::Relaxed) != over {
            (self.wake)();
        }
    }

    fn effect(&self, point: &POINTL, out: *mut DROPEFFECT) -> bool {
        if out.is_null() {
            return false;
        }
        unsafe {
            let target = self.destination.load(Ordering::Relaxed);
            let accepted = crate::notch::accepts_point(point.x, point.y)
                && self.supported.get()
                && target != usize::MAX
                && (!matches!(target, pixo_kit::pages::AUDIO | pixo_kit::pages::GAMING)
                    || self.files.get())
                && (*out).0 & DROPEFFECT_COPY.0 != 0;
            self.hover(accepted);
            *out = if accepted {
                DROPEFFECT_COPY
            } else {
                DROPEFFECT_NONE
            };
            accepted
        }
    }
}
#[allow(non_snake_case)]
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        object: Ref<'_, IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.supported.set(object.as_ref().is_some_and(|data| {
            self.files
                .set(unsafe { data.QueryGetData(&format(CF_HDROP.0)).is_ok() });
            self.files.get() || unsafe { data.QueryGetData(&format(CF_UNICODETEXT.0)).is_ok() }
        }));
        self.effect(point, effect);
        Ok(())
    }
    fn DragOver(
        &self,
        _: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.effect(point, effect);
        Ok(())
    }
    fn DragLeave(&self) -> Result<()> {
        self.hover(false);
        self.supported.set(false);
        Ok(())
    }
    fn Drop(
        &self,
        object: Ref<'_, IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        point: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        if self.effect(point, effect) {
            // GetData can pump Windows messages. Never reroute a delayed
            // drop to a newly opened page (especially Phone).
            let page = self.destination.load(Ordering::Relaxed);
            if let Some(payload) = object.as_ref().and_then(Payload::read).filter(|_| {
                self.supported.get()
                    && page != usize::MAX
                    && page == self.destination.load(Ordering::Relaxed)
            }) {
                let allowed = match &payload {
                    Payload::Files(_) => true,
                    Payload::Text(s) if page == pixo_kit::pages::FLOW => pixo_page_flow::accepts_link(s),
                    Payload::Text(_) => !matches!(page, pixo_kit::pages::AUDIO | pixo_kit::pages::GAMING),
                };
                if allowed
                    && self.tx.send((page, payload)).is_ok()
                {
                    (self.wake)();
                } else {
                    unsafe { *effect = DROPEFFECT_NONE }
                }
            } else {
                unsafe { *effect = DROPEFFECT_NONE }
            }
        }
        self.hover(false);
        self.supported.set(false);
        Ok(())
    }
}

pub struct Registration {
    hwnd: HWND,
    pub rx: mpsc::Receiver<(usize, Payload)>,
    destination: Arc<AtomicUsize>,
    hovering: Arc<AtomicBool>,
}
impl Registration {
    pub fn route(&self, page: Option<usize>) -> bool {
        self.destination
            .store(page.unwrap_or(usize::MAX), Ordering::Relaxed);
        page.is_some() && self.hovering.load(Ordering::Relaxed)
    }
    pub fn new(hwnd: HWND, wake: Wake) -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        let destination = Arc::new(AtomicUsize::new(usize::MAX));
        let hovering = Arc::new(AtomicBool::new(false));
        let target: IDropTarget = Target {
            destination: destination.clone(),
            hovering: hovering.clone(),
            files: Cell::new(false),
            tx,
            wake,
            supported: Cell::new(false),
        }
        .into();
        unsafe {
            OleInitialize(None)?;
            if let Err(e) = RegisterDragDrop(hwnd, &target) {
                OleUninitialize();
                return Err(e);
            }
        }
        Ok(Self {
            hwnd,
            rx,
            destination,
            hovering,
        })
    }
}
impl Drop for Registration {
    fn drop(&mut self) {
        unsafe {
            let _ = RevokeDragDrop(self.hwnd);
            OleUninitialize();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_list_is_bounded_absolute_and_double_terminated() {
        let decode = |s: &str| wide_files(&s.encode_utf16().collect::<Vec<_>>());
        for bad in ["", "\0\0", "C:\\a\0", "a.txt\0\0", "C:\\a\0..\\b\0\0"] {
            assert!(decode(bad).is_none());
        }
        let mut batch = "C:\\demo.txt\0".repeat(MAX_DROP_FILES);
        batch.push('\0');
        assert!(matches!(decode(&batch), Some(Payload::Files(v)) if v.len() == MAX_DROP_FILES));
        batch.insert_str(0, "D:\\extra.txt\0");
        assert!(decode(&batch).is_none());
    }
    #[test]
    fn round_trip_windows_data_objects() {
        unsafe {
            OleInitialize(None).unwrap();
        }
        for value in [
            Payload::Text("café • 音楽".into()),
            Payload::Files(vec![r"C:\a b.txt".into(), r"D:\東京.png".into()]),
        ] {
            let object = value.object().unwrap();
            assert_eq!(Payload::read(&object), Some(value));
        }
        unsafe {
            OleUninitialize();
        }
    }
}
