//! One slot per type of work. As a slot frees, the next request comes
//! from the current viewport. Fast scrolling cannot build a backlog.
use super::*;
use pixo_tools::{new_cancel, Cancel};
use pixo_ui::Pixels;
use std::{sync::atomic::Ordering, time::Duration};

struct Lane<T, R> {
    tx: Option<mpsc::SyncSender<(T, mpsc::Sender<R>, Wake)>>,
    result: Option<Receiver<R>>,
}
impl<T, R> Default for Lane<T, R> {
    fn default() -> Self {
        Self {
            tx: None,
            result: None,
        }
    }
}
impl<T: Send + 'static, R: Send + 'static> Lane<T, R> {
    fn take(&mut self) -> Option<R> {
        let result = self.result.as_ref()?.try_recv();
        if matches!(result, Err(TryRecvError::Empty)) {
            return None;
        }
        self.result = None;
        result.ok()
    }
    fn start(&mut self, task: T, wake: &Wake, work: fn(T) -> R) -> bool {
        if self.result.is_some() {
            return false;
        }
        let (done, rx) = mpsc::channel();
        let mut message = (task, done, wake.clone());
        if let Some(tx) = &self.tx {
            match tx.try_send(message) {
                Ok(()) => {
                    self.result = Some(rx);
                    return true;
                }
                Err(mpsc::TrySendError::Full(_)) => return false,
                Err(mpsc::TrySendError::Disconnected(m)) => message = m,
            }
        }
        let (tx, requests) = mpsc::sync_channel::<(T, mpsc::Sender<R>, Wake)>(1);
        if tx.try_send(message).is_err() {
            return false;
        }
        if std::thread::Builder::new()
            .name("download-preview".into())
            .spawn(move || {
                while let Ok((task, done, wake)) = requests.recv_timeout(Duration::from_secs(6)) {
                    if done.send(work(task)).is_ok() {
                        wake();
                    }
                }
            })
            .is_err()
        {
            return false;
        }
        self.tx = Some(tx);
        self.result = Some(rx);
        true
    }
}

#[derive(Default)]
pub(super) struct Previews {
    decoder: Lane<String, (String, Option<Pixels>)>,
    probe: Lane<(Grab, u64, Cancel), ()>,
    cancel: Option<Cancel>,
    cache: HashMap<String, (Option<Image>, f64)>,
    order: VecDeque<String>,
    discard_decode: bool,
    paused: Option<std::time::Instant>,
}

impl Previews {
    pub fn pause(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.paused = Some(std::time::Instant::now());
        // Preserve a viewport for the slide and a quick reversal. Forget
        // failures so reopening can retry files that were still being written.
        self.order.retain(|key| matches!(self.cache.get(key), Some((Some(_), _))));
        self.order.drain(..self.order.len().saturating_sub(6));
        self.cache.retain(|key, _| self.order.contains(key));
    }
    pub fn resume(&mut self) {
        if self.paused.take().is_some_and(|at| at.elapsed() > Duration::from_secs(5)) {
            self.clear();
        }
    }
    pub fn clear(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.discard_decode = self.decoder.result.is_some();
        self.cache.clear();
        self.order.clear();
        // Do not drop the receivers. The slots remain occupied until their
        // previous tasks finish, even across rapid page changes.
    }
    pub fn poll(&mut self, ui: &mut Ui) {
        self.probe.take();
        let decoded = self.decoder.take();
        if self.discard_decode {
            self.discard_decode = self.decoder.result.is_some();
            return;
        }
        if let Some((path, pixels)) = decoded {
            let image = pixels.and_then(|p| ui.cv.g.image_from_bgra(p.width, p.height, &p.bgra));
            if self.cache.len() >= 48 {
                if let Some(old) = self.order.pop_front() {
                    self.cache.remove(&old);
                }
            }
            self.order.push_back(path.clone());
            self.cache.insert(path, (image, ui.st.time));
        }
    }
    pub fn decode_failed(&self, path: &str) -> bool {
        matches!(self.cache.get(path), Some((None, _)))
    }
    pub fn backfill(&mut self, grab: &Grab, id: u64, wake: &Wake) -> bool {
        if self.probe.result.is_some() {
            return false;
        }
        let cancel = self.cancel.get_or_insert_with(new_cancel).clone();
        self.probe
            .start((grab.clone(), id, cancel), wake, |(grab, id, cancel)| {
                grab.backfill(id, &cancel)
            })
    }
    pub fn get(&mut self, path: &str, wake: &Wake, visible: bool) -> Option<(&Image, f64)> {
        if path.is_empty() {
            return None;
        }
        if let Some((image, at)) = self.cache.get(path) {
            if visible && self.order.len() > 6 {
                if let Some(index) = self.order.iter().position(|key| key == path) {
                    if index < self.order.len() - 6 {
                        let key = self.order.remove(index)?;
                        self.order.push_back(key);
                    }
                }
            }
            return Some((image.as_ref()?, *at));
        }
        if visible && self.decoder.result.is_none() {
            self.decoder.start(path.to_owned(), wake, |path| {
                let pixels = Pixels::from_file(Path::new(&path), 96);
                (path, pixels)
            });
        }
        None
    }
}
impl Drop for Previews {
    fn drop(&mut self) {
        self.clear();
    }
}

#[test]
fn sliding_away_does_not_start_a_decoder() {
    let mut p = Previews::default();
    let wake: Wake = std::sync::Arc::new(|| {});
    p.pause();
    assert!(p.get("preview.jpg", &wake, false).is_none());
    assert!(p.decoder.result.is_none());
}

#[test]
fn slot_has_no_scroll_backlog() {
    let mut lane = Lane::default();
    let (tx, rx) = mpsc::channel();
    let wake: Wake = std::sync::Arc::new(move || {
        let _ = tx.send(());
    });
    assert!(lane.start(1, &wake, |n| n));
    assert!(!lane.start(2, &wake, |n| n));
    rx.recv_timeout(Duration::from_secs(3)).unwrap();
    assert_eq!(lane.take(), Some(1));
    assert!(lane.start(3, &wake, |n| n));
    rx.recv_timeout(Duration::from_secs(3)).unwrap();
    assert_eq!(lane.take(), Some(3));
}

#[test]
fn decodes_scaled_pixels_on_worker() {
    // One red pixel, 24-bit BMP.
    let mut bmp = [0u8; 58];
    bmp[..2].copy_from_slice(b"BM");
    for (i, value) in [
        (2, 58),
        (10, 54),
        (14, 40),
        (18, 1),
        (22, 1),
        (26, 1),
        (28, 24),
        (34, 4),
        (56, 255),
    ] {
        bmp[i] = value;
    }
    let path = std::env::temp_dir().join(format!("pixo-thumb-{}.bmp", std::process::id()));
    std::fs::write(&path, bmp).unwrap();
    let result = std::thread::spawn({
        let path = path.clone();
        move || Pixels::from_file(&path, 96)
    })
    .join();
    std::fs::remove_file(path).unwrap();
    let image = result.unwrap().unwrap();
    assert_eq!((image.width, image.height), (1, 1));
    assert_eq!(image.bgra, [0, 0, 255, 255]);
}
