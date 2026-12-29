//! Window-only, opt-in previews. Never read the desktop or save image data.
//! Resolve the saved slot against a fresh window list on a bounded worker.
use crate::{
    desktop,
    layout::{matching, Match, Slot},
};
use pixo_ui::{Fit, Image, Rect, Ui};
use std::{
    sync::mpsc::{self, Receiver},
    time::Instant,
};
use windows::Win32::{Foundation::RECT, Graphics::Gdi::*, UI::WindowsAndMessaging::*};

const WIDTH: i32 = 156;
const HEIGHT: i32 = 96;
type Batch = Vec<(usize, Vec<u8>)>;

#[derive(Default)]
pub struct Previews {
    queue: Vec<(usize, Slot)>,
    frames: Vec<(usize, Image)>,
    busy: Option<Receiver<Batch>>,
    last: Option<Instant>,
}

impl Previews {
    pub fn draw(&mut self, ui: &mut Ui, index: usize, slot: &Slot, r: Rect) -> bool {
        if r.w < 16. || r.h < 12. {
            return false;
        }
        ui.wake_in(0.8);
        if self.busy.is_none()
            && self.queue.len() < 12
            && self.last.is_none_or(|t| t.elapsed().as_secs_f32() >= 0.75)
        {
            self.queue.push((index, slot.clone()));
        }
        if let Some((_, img)) = self.frames.iter().find(|(i, _)| *i == index) {
            ui.cv.image(img, r, 4., 0.9, Fit::Cover);
            return true;
        }
        false
    }
    pub fn start(&mut self, wake: &pixo_core::Wake) {
        if self.queue.is_empty() || self.busy.is_some() {
            return;
        }
        let todo = std::mem::take(&mut self.queue);
        self.last = Some(Instant::now());
        let (tx, rx) = mpsc::channel();
        let wake = wake.clone();
        if std::thread::Builder::new()
            .name("desk-previews".into())
            .spawn(move || {
                let windows = desktop::capture().unwrap_or_default();
                let batch = todo
                    .into_iter()
                    .filter_map(|(idx, target)| {
                        let Match::Exact(i) = matching(&target, &windows) else {
                            return None;
                        };
                        Some((idx, thumbnail(&windows[i])?))
                    })
                    .collect();
                if tx.send(batch).is_ok() {
                    wake();
                }
            })
            .is_ok()
        {
            self.busy = Some(rx);
        }
    }
    pub fn receive(&mut self, ui: &Ui) {
        let Some(rx) = &self.busy else { return };
        let batch = match rx.try_recv() {
            Ok(batch) => batch,
            Err(mpsc::TryRecvError::Empty) => return,
            _ => Vec::new(),
        };
        self.busy = None;
        self.frames = batch
            .into_iter()
            .filter_map(|(key, data)| {
                Some((
                    key,
                    ui.cv
                        .g
                        .image_from_bgra(WIDTH as u32, HEIGHT as u32, &data)?,
                ))
            })
            .collect();
    }
}

pub(super) fn thumbnail(slot: &Slot) -> Option<Vec<u8>> {
    if slot.minimized {
        return None;
    }
    let identity = slot.live?;
    let hwnd = desktop::verified_handle(&slot.path, identity)?;
    unsafe {
        let mut affinity = 0;
        GetWindowDisplayAffinity(hwnd, &mut affinity).ok()?;
        if affinity != 0 || IsIconic(hwnd).as_bool() {
            return None;
        }
        let mut client = RECT::default();
        GetClientRect(hwnd, &mut client).ok()?;
        if client.right < 16 || client.bottom < 16 {
            return None;
        }
        let src = GetDC(Some(hwnd));
        if src.0.is_null() {
            return None;
        }
        let mem = CreateCompatibleDC(Some(src));
        let bitmap = CreateCompatibleBitmap(src, WIDTH, HEIGHT);
        let mut bytes = vec![0u8; (WIDTH * HEIGHT * 4) as usize];
        let mut rows = 0;
        if !mem.0.is_null() && !bitmap.0.is_null() {
            let old = SelectObject(mem, bitmap.into());
            SetStretchBltMode(mem, HALFTONE);
            let ok = StretchBlt(
                mem,
                0,
                0,
                WIDTH,
                HEIGHT,
                Some(src),
                0,
                0,
                client.right,
                client.bottom,
                SRCCOPY,
            )
            .as_bool();
            SelectObject(mem, old);
            if ok {
                let mut info = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: WIDTH,
                        biHeight: -HEIGHT,
                        biPlanes: 1,
                        biBitCount: 32,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                rows = GetDIBits(
                    mem,
                    bitmap,
                    0,
                    HEIGHT as u32,
                    Some(bytes.as_mut_ptr().cast()),
                    &mut info,
                    DIB_RGB_COLORS,
                );
            }
        }
        if !bitmap.0.is_null() {
            let _ = DeleteObject(bitmap.into());
        }
        if !mem.0.is_null() {
            let _ = DeleteDC(mem);
        }
        ReleaseDC(Some(hwnd), src);
        if rows != HEIGHT || !bytes.chunks_exact(4).any(|p| p[..3] != bytes[..3]) {
            return None;
        }
        desktop::verified_handle(&slot.path, identity)?;
        for p in bytes.chunks_exact_mut(4) {
            p[3] = 255;
        }
        Some(bytes)
    }
}
