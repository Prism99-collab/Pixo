//! Search, Calls and Clipboard share this loader. Only visible rows upload pixels.
use pixo_core::Wake;
use pixo_search::icons::{for_file, Icon};
use pixo_ui::{Fit, Image, Rect, Ui};
use std::{
    collections::{hash_map::Entry, HashMap},
    sync::{mpsc, Arc, Weak},
};

// Enough for the visible grid plus neighbouring rows on either side.
const MAX_IMAGES: usize = 32;
const QUEUE: usize = 12;

struct Worker {
    request: mpsc::SyncSender<Weak<str>>,
    ready: mpsc::Receiver<(Arc<str>, Option<Arc<Icon>>)>,
}
impl Worker {
    fn start(wake: Wake) -> Option<Self> {
        let (request, work) = mpsc::sync_channel::<Weak<str>>(QUEUE);
        let (reply, ready) = mpsc::sync_channel(QUEUE);
        std::thread::Builder::new()
            .name("Page icons".into())
            .spawn(move || {
                while let Ok(key) = work.recv() {
                    // Scrolling away releases the key before a slow shell
                    // extension gets a chance to start work on a stale row.
                    let Some(path) = key.upgrade() else { continue };
                    let pixels = for_file(&path);
                    if reply.send((path, pixels)).is_err() {
                        break;
                    }
                    wake();
                }
            })
            .ok()?;
        Some(Self { request, ready })
    }
}

enum State {
    Pending,
    Pixels(Arc<Icon>),
    Ready(Option<Image>),
}

struct Slot {
    used: u64,
    state: State,
}

#[derive(Default)]
pub struct Cache {
    worker: Option<Worker>,
    images: HashMap<Arc<str>, Slot>,
    frame: Option<u64>,
}

impl Cache {
    fn begin_frame(&mut self, frame: u64) {
        if self.frame == Some(frame) {
            return;
        }
        self.frame = Some(frame);
        // Keep a request for one more frame while rows register their demand.
        self.images.retain(|_, slot| {
            matches!(slot.state, State::Ready(_)) || frame.saturating_sub(slot.used) <= 1
        });
        let Some(worker) = &self.worker else { return };
        loop {
            let (key, icon) = match worker.ready.try_recv() {
                Ok(result) => result,
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.reset_worker();
                    break;
                }
            };
            if let Entry::Occupied(mut slot) = self.images.entry(key.clone()) {
                // A file can disappear and reappear while its first lookup runs.
                if !Arc::ptr_eq(slot.key(), &key) || !matches!(slot.get().state, State::Pending) {
                    continue;
                }
                slot.get_mut().state = match icon {
                    Some(icon) => State::Pixels(icon),
                    None => State::Ready(None),
                };
            }
        }
    }

    fn reset_worker(&mut self) {
        self.worker = None;
        self.images
            .retain(|_, slot| !matches!(slot.state, State::Pending));
    }

    fn request(&mut self, path: &str, frame: u64, wake: &Wake) -> bool {
        let key: Arc<str> = path.into();
        if self.worker.is_none() {
            self.worker = Worker::start(wake.clone());
        }
        let Some(worker) = &self.worker else {
            return false;
        };
        match worker.request.try_send(Arc::downgrade(&key)) {
            Ok(()) => {}
            Err(mpsc::TrySendError::Full(_)) => return false,
            Err(mpsc::TrySendError::Disconnected(_)) => {
                self.reset_worker();
                return false;
            }
        }
        if self.images.len() >= MAX_IMAGES {
            if let Some(old) = self
                .images
                .iter()
                .min_by_key(|(_, slot)| slot.used)
                .map(|(key, _)| key.clone())
            {
                self.images.remove(&old);
            }
        }
        self.images.insert(
            key,
            Slot {
                used: frame,
                state: State::Pending,
            },
        );
        true
    }

    /// Keep just the icons in the last painted frame for the outgoing slide.
    /// Drop queued weak keys so the worker skips stale shell lookups.
    pub fn pause(&mut self) {
        self.worker = None;
        self.images.retain(|_, slot| Some(slot.used) == self.frame
            && matches!(slot.state, State::Ready(Some(_))));
    }

    pub fn draw_cached(&self, ui: &mut Ui, path: &str, r: Rect, rad: f32) -> bool {
        if let Some(Slot { state: State::Ready(Some(img)), .. }) = self.images.get(path) {
            ui.cv.image(img, r, rad, 1., Fit::Cover);
            return true;
        }
        false
    }

    pub fn draw(&mut self, ui: &mut Ui, wake: &Wake, path: &str, r: Rect, rad: f32) -> bool {
        if path.starts_with("\\\\") {
            return false;
        }
        let frame = ui.st.frame;
        self.begin_frame(frame);
        let Some(slot) = self.images.get_mut(path) else {
            if !self.request(path, frame, wake) {
                // A queue full of cancelled requests may drain without a reply.
                ui.wake_in(0.08);
            }
            return false;
        };
        slot.used = frame;
        if let State::Pixels(icon) = &slot.state {
            slot.state = State::Ready(ui.cv.g.image_from_bgra(icon.width, icon.height, &icon.bgra));
        }
        if let State::Ready(Some(img)) = &slot.state {
            ui.cv.image(img, r, rad, 1., Fit::Cover);
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrolling_cancels_queued_paths_and_ignores_late_replies() {
        let (request, work) = mpsc::sync_channel(2);
        let (reply, ready) = mpsc::channel();
        let mut cache = Cache {
            worker: Some(Worker { request, ready }),
            ..Default::default()
        };
        let wake = pixo_core::no_wake();
        assert!(cache.request("slow", 1, &wake));
        assert!(cache.request("gone", 1, &wake));
        assert!(!cache.request("fresh", 1, &wake));
        assert!(!cache.images.contains_key("fresh"));
        let stale = work.recv().unwrap().upgrade().unwrap();
        cache.begin_frame(3);
        assert!(work.recv().unwrap().upgrade().is_none());
        assert!(cache.request("slow", 3, &wake));
        let current = work.recv().unwrap().upgrade().unwrap();
        reply.send((stale, None)).unwrap();
        cache.begin_frame(4);
        assert!(matches!(cache.images["slow"].state, State::Pending));
        cache.images.get_mut("slow").unwrap().used = 4;
        reply
            .send((current, Some(Arc::new(Icon::default()))))
            .unwrap();
        cache.begin_frame(5);
        assert!(matches!(cache.images["slow"].state, State::Pixels(_)));
        cache.begin_frame(6);
        assert!(cache.images.is_empty());
    }

    #[test]
    fn stopped_worker_leaves_visible_rows_retryable() {
        let (request, _work) = mpsc::sync_channel(1);
        let (reply, ready) = mpsc::channel();
        let mut cache = Cache {
            worker: Some(Worker { request, ready }),
            ..Default::default()
        };
        assert!(cache.request("visible", 1, &pixo_core::no_wake()));
        drop(reply);
        cache.begin_frame(2);
        assert!(cache.worker.is_none());
        assert!(cache.images.is_empty());
    }

    #[test]
    fn eviction_keeps_recent_icons_at_capacity() {
        let (request, _work) = mpsc::sync_channel(1);
        let (_reply, ready) = mpsc::channel();
        let mut cache = Cache {
            worker: Some(Worker { request, ready }),
            ..Default::default()
        };
        for i in 0..MAX_IMAGES {
            cache.images.insert(
                i.to_string().into(),
                Slot {
                    used: i as u64,
                    state: State::Ready(None),
                },
            );
        }
        assert!(cache.request("next", 40, &pixo_core::no_wake()));
        assert_eq!(cache.images.len(), MAX_IMAGES);
        assert!(!cache.images.contains_key("0"));
        assert!(cache
            .images
            .contains_key((MAX_IMAGES - 1).to_string().as_str()));
    }
}
