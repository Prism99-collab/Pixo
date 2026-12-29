//! A small visible-only cache. File access and resource extraction stay off
//! the render thread. Native handles are released even if the page has closed.
use crate::layout::Identity;
use pixo_core::Wake;
use pixo_kit::Theme;
use pixo_ui::{Fit, Image, Rect, Ui};
use std::{
    collections::HashMap,
    sync::mpsc::{channel, Receiver, TryRecvError},
};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::{LPARAM, WPARAM},
        UI::{Shell::ExtractIconExW, WindowsAndMessaging::*},
    },
};

struct Icon(isize);

// Window and class icons belong to the app. Only own and destroy copies.
// A sluggish app must not delay the rest of the batch indefinitely.
fn window_icon(path: &str, id: Identity) -> Option<HICON> {
    let hwnd = crate::desktop::verified_handle(path, id)?;
    unsafe {
        let mut raw = 0usize;
        SendMessageTimeoutW(
            hwnd,
            WM_GETICON,
            WPARAM(ICON_BIG as usize),
            LPARAM(0),
            SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
            12,
            Some(&mut raw),
        );
        if raw == 0 {
            raw = GetClassLongPtrW(hwnd, GCLP_HICON);
        }
        if raw == 0 {
            raw = GetClassLongPtrW(hwnd, GCLP_HICONSM);
        }
        if raw == 0 {
            return None;
        }
        CopyIcon(HICON(raw as _)).ok()
    }
}
impl Drop for Icon {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                let _ = DestroyIcon(HICON(self.0 as _));
            }
        }
    }
}

#[derive(Default)]
pub struct Icons {
    pub(super) previews: crate::thumbnails::Previews,
    loaded: HashMap<String, (u64, Option<Identity>, Option<Image>)>,
    pub live: HashMap<String, Identity>,
    requests: Vec<(String, Option<Identity>)>,
    pending: Option<Receiver<(String, Option<Identity>, Icon)>>,
}

impl Icons {
    pub fn draw(&mut self, ui: &mut Ui, th: &Theme, path: &str, live: Option<Identity>, r: Rect) {
        // The initial preview can beat the live window scan. Upgrade the file
        // icon in place when the verified app becomes available.
        let live = self.live.get(path).copied().or(live);
        let cached = self.loaded.get_mut(path);
        let refresh = cached
            .as_ref()
            .is_none_or(|(_, source, _)| live.is_some() && live != *source);
        if refresh
            && self.pending.is_none()
            && self.requests.len() < 24
            && !self.requests.iter().any(|(p, _)| p == path)
        {
            self.requests.push((path.to_string(), live));
        }
        if let Some((seen, _, image)) = cached {
            *seen = ui.st.frame;
            if let Some(image) = image {
                ui.cv.image(image, r, 0., 1., Fit::Contain);
                return;
            }
        }
        let glyph = match path.rsplit('\\').next().unwrap_or("") {
            "Code.exe" => "\u{E943}",
            "Browser.exe" => "\u{E774}",
            "Terminal.exe" => "\u{E756}",
            "Mail.exe" => "\u{E715}",
            "Files.exe" => "\u{E8B7}",
            "Notes.exe" => "\u{E70B}",
            _ => "\u{ECAA}",
        };
        ui.cv
            .text(glyph, r, &th.icon(r.h.min(16.)).center().middle());
    }

    pub fn receive(&mut self, ui: &Ui) {
        self.previews.receive(ui);
        if let Some(rx) = &self.pending {
            loop {
                match rx.try_recv() {
                    Ok((path, source, h)) => {
                        let image = if h.0 == 0 {
                            None
                        } else {
                            ui.cv.g.image_from_hicon(HICON(h.0 as _))
                        };
                        // Keep room for five cards in flight without allowing
                        // earlier desks to permanently crowd out later icons.
                        if self.loaded.len() >= 120 && !self.loaded.contains_key(&path) {
                            if let Some(oldest) = self
                                .loaded
                                .iter()
                                .min_by_key(|(_, (seen, _, _))| *seen)
                                .map(|(path, _)| path.clone())
                            {
                                self.loaded.remove(&oldest);
                            }
                        }
                        self.loaded.insert(path, (ui.st.frame, source, image));
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        self.pending = None;
                        break;
                    }
                }
            }
        }
    }

    pub fn request(&mut self, wake: &Wake) {
        self.previews.start(wake);
        if self.requests.is_empty() {
            return;
        }
        let paths = std::mem::take(&mut self.requests);
        let wake = wake.clone();
        let (tx, rx) = channel();
        if std::thread::Builder::new()
            .name("pixo-desk-icons".into())
            .spawn(move || {
                for (i, (p, live)) in paths.into_iter().enumerate() {
                    let mut h = live.and_then(|id| window_icon(&p, id)).unwrap_or_default();
                    if h.is_invalid() && crate::desktop::fixed_exe(&p) {
                        let name: Vec<_> = p.encode_utf16().chain([0]).collect();
                        unsafe {
                            ExtractIconExW(PCWSTR(name.as_ptr()), 0, Some(&mut h), None, 1);
                        }
                    }
                    if tx.send((p, live, Icon(h.0 as isize))).is_err() {
                        return;
                    }
                    if i % 4 == 3 {
                        wake();
                    }
                }
                drop(tx);
                wake();
            })
            .is_ok()
        {
            self.pending = Some(rx);
        }
    }
}
