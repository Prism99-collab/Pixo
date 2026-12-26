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
                let drop = HDROP(medium.0.u.hGlobal.0);
                let count = DragQueryFileW(drop, u32::MAX, None);
                if !(1..=4096).contains(&count) {
                    return None;
                }
                let mut files = Vec::new();
                for i in 0..count {
                    let n = DragQueryFileW(drop, i, None);
                    if !(1..=32767).contains(&n) {
                        return None;
                    }
                    let mut path = vec![0; n as usize + 1];
                    if DragQueryFileW(drop, i, Some(&mut path)) != n {
                        return None;
                    }
                    files.push(PathBuf::from(OsString::from_wide(&path[..n as usize])));
                }
                return Some(Self::Files(files));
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
            let accepted = crate::notch::accepts_point(point.x, point.y) && self.supported.get()
                && target != usize::MAX
                && (!matches!(target,pixo_kit::pages::FLOW | pixo_kit::pages::AUDIO) || self.files.get())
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
    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, point: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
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
            if let Some(payload) = object
                .as_ref()
                .and_then(Payload::read)
                .filter(|_| self.supported.get())
            {
                let page = self.destination.load(Ordering::Relaxed);
                if (!matches!(page,pixo_kit::pages::FLOW | pixo_kit::pages::AUDIO) || matches!(payload, Payload::Files(_)))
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
