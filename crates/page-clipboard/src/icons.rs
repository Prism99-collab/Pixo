//! Fetch shell icons on one short-lived worker; only upload visible images.
use pixo_core::Wake;
use pixo_search::icons::{for_file, Icon};
use pixo_ui::{Fit, Image, Rect, Ui};
use std::{
    collections::HashMap,
    sync::{mpsc, Arc},
};
struct Worker {
    request: mpsc::Sender<String>,
    ready: mpsc::Receiver<(String, Option<Arc<Icon>>)>,
}
impl Worker {
    fn start(wake: Wake) -> Self {
        let (request, work) = mpsc::channel::<String>();
        let (reply, ready) = mpsc::channel();
        std::thread::spawn(move || {
            while let Ok(path) = work.recv() {
                let pixels = for_file(&path);
                if reply.send((path, pixels)).is_err() {
                    break;
                }
                wake();
            }
        });
        Self { request, ready }
    }
}
#[derive(Default)]
pub struct Cache {
    worker: Option<Worker>,
    images: HashMap<String, Option<Image>>,
}
impl Cache {
    pub fn draw(&mut self, ui: &mut Ui, wake: &Wake, path: &str, r: Rect, rad: f32) -> bool {
        if path.starts_with("\\\\") {
            return false;
        }
        let worker = self
            .worker
            .get_or_insert_with(|| Worker::start(wake.clone()));
        while let Ok((p, icon)) = worker.ready.try_recv() {
            let img =
                icon.and_then(|icon| ui.cv.g.image_from_bgra(icon.width, icon.height, &icon.bgra));
            self.images.insert(p, img);
        }
        match self.images.get(path) {
            Some(Some(img)) => {
                ui.cv.image(img, r, rad, 1., Fit::Cover);
                true
            }
            Some(None) => false,
            None => {
                if self.images.len() >= 96 {
                    self.images.clear();
                }
                self.images.insert(path.into(), None);
                let _ = worker.request.send(path.into());
                false
            }
        }
    }
}
