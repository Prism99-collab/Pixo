//! Fetch only visible local executable icons. Native handles remain owned even if the page closes mid-batch.
use super::*;
use pixo_hw::App;
use std::sync::mpsc::{channel, Receiver};
use windows::{
    core::PCWSTR,
    Win32::UI::{
        Shell::ExtractIconExW,
        WindowsAndMessaging::{DestroyIcon, HICON},
    },
};

struct Icon(isize);
impl Drop for Icon {
    fn drop(&mut self) {
        if self.0 != 0 {
            unsafe {
                let _ = DestroyIcon(HICON(self.0 as *mut _));
            }
        }
    }
}
fn extract(path: &str) -> Icon {
    let wide = path.encode_utf16().chain([0]).collect::<Vec<_>>();
    let mut icon = HICON::default();
    unsafe {
        ExtractIconExW(PCWSTR(wide.as_ptr()), 0, Some(&mut icon), None, 1);
    }
    Icon(icon.0 as isize)
}

#[derive(Default)]
pub(super) struct Icons {
    cache: HashMap<String, Option<pixo_ui::Image>>,
    pending: Option<Receiver<Vec<(String, Icon)>>>,
}
impl Icons {
    pub fn request(&mut self, ui: &mut Ui, apps: &[App], wake: &Wake) {
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(batch) => {
                    for (path, h) in batch {
                        let img = if h.0 == 0 {
                            None
                        } else {
                            ui.cv.g.image_from_hicon(HICON(h.0 as *mut _))
                        };
                        self.cache.insert(path, img);
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Err(_) => {}
            }
            self.pending = None;
        }
        if self.cache.len() > 64 {
            self.cache
                .retain(|key, _| apps.iter().any(|a| a.path.as_ref() == Some(key)));
        }
        let paths = apps
            .iter()
            .filter_map(|a| a.path.as_ref())
            .filter(|p| !p.starts_with(r"\\") && !self.cache.contains_key(*p))
            .cloned()
            .collect::<Vec<_>>();
        if paths.is_empty() {
            return;
        }
        let (tx, rx) = channel();
        let wake = wake.clone();
        if std::thread::Builder::new()
            .name("pixo-hw-icons".into())
            .spawn(move || {
                let batch = paths
                    .into_iter()
                    .map(|p| {
                        let h = extract(&p);
                        (p, h)
                    })
                    .collect();
                if tx.send(batch).is_ok() {
                    wake();
                }
            })
            .is_ok()
        {
            self.pending = Some(rx);
        }
    }
    pub fn draw(&self, ui: &mut Ui, th: &Theme, app: &App, r: Rect) {
        if let Some(Some(img)) = app.path.as_ref().and_then(|p| self.cache.get(p)) {
            ui.cv.image(img, r, 0., 1., pixo_ui::Fit::Contain);
        } else {
            ui.cv.text(
                "\u{ECAA}",
                r,
                &pixo_ui::TextStyle::icon(14., th.dim).center().middle(),
            );
        }
    }
}
