//! One cover in flight. A change of song replaces the desired key rather
//! than queuing another decode. Only the UI thread touches Direct2D.
use super::*;
use pixo_ui::Pixels;
use std::sync::mpsc::{channel, Receiver, TryRecvError};

type Backdrop = (u32, u32, Vec<u8>);

struct Decoded {
    cover: Option<Pixels>,
    backdrop: Option<Backdrop>,
}

impl Decoded {
    fn from_bytes(bytes: &[u8], crop: [f32; 4], blur: Option<i32>) -> Self {
        let cover = Pixels::from_bytes(bytes, 512);
        let backdrop = cover.as_ref().and_then(|px| {
            logic::soft_art(&px.bgra, px.width as usize, px.height as usize, crop, blur?)
        });
        Self { cover, backdrop }
    }
}

pub(super) struct Pending {
    serial: Option<u64>,
    blur: Option<i32>,
    result: Receiver<Decoded>,
}

impl Pending {
    pub(super) fn discard(&mut self) {
        self.serial = None;
    }

    fn start(
        serial: u64,
        bytes: Arc<Vec<u8>>,
        crop: [f32; 4],
        blur: Option<i32>,
        wake: Wake,
    ) -> Option<Self> {
        let (tx, result) = channel();
        std::thread::Builder::new()
            .name("Music cover".into())
            .spawn(move || {
                let image = Decoded::from_bytes(&bytes, crop, blur);
                if tx.send(image).is_ok() {
                    wake();
                }
            })
            .ok()?;
        Some(Self {
            serial: Some(serial),
            blur,
            result,
        })
    }
}

impl MusicPage {
    pub(super) fn sync_art(&mut self, ui: &mut Ui, snap: &Snapshot, settings: &Settings) {
        let serial = if snap.has_session() {
            snap.art_serial
        } else {
            0
        };
        let blur = settings.music_cover_bg.then_some(settings.music_bg_blur);
        let key = blur.map(|b| (serial, b));
        let bytes = snap.art.as_ref().filter(|_| snap.has_session());
        if self.art_serial != Some(serial) {
            self.art_serial = None;
            self.art = None;
            self.soft = None;
            self.soft_key = None;
        }
        if blur.is_none() {
            self.soft = None;
            self.soft_key = None;
        }

        // Preview fixtures already have pixels and need a deterministic first frame.
        let Some(bytes) = bytes else {
            if let Some(pending) = &mut self.decoding {
                pending.discard();
                if !matches!(pending.result.try_recv(), Err(TryRecvError::Empty)) {
                    self.decoding = None;
                }
            }
            let cover = self.demo.as_ref().and_then(|d| d.cover.as_ref());
            if self.art_serial != Some(serial) {
                self.art_serial = Some(serial);
                self.art = cover.and_then(|px| ui.cv.g.image_from_bgra(240, 240, px));
                if self.art.is_some() {
                    ui.tween_restart(id("music.cover.in"), 0.2);
                }
            }
            if self.soft_key != key && cover.is_some() {
                let image =
                    cover.and_then(|px| logic::soft_art(px, 240, 240, snap.art_info.crop, blur?));
                self.apply_backdrop(ui, key, image);
            }
            return;
        };

        if let Some(job) = &self.decoding {
            let decoded = match job.result.try_recv() {
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => None,
                Ok(decoded) => Some(decoded),
            };
            let same_cover = job.serial == Some(serial);
            let same_blur = job.blur == blur;
            self.decoding = None;
            if same_cover {
                if self.art_serial != Some(serial) {
                    self.art_serial = Some(serial);
                    self.art = decoded
                        .as_ref()
                        .and_then(|d| d.cover.as_ref())
                        .and_then(|p| ui.cv.g.image_from_bgra(p.width, p.height, &p.bgra));
                    if self.art.is_some() {
                        ui.tween_restart(id("music.cover.in"), 0.2);
                    }
                }
                if same_blur {
                    self.apply_backdrop(ui, key, decoded.and_then(|d| d.backdrop));
                }
            }
        }
        if self.art_serial == Some(serial) && (self.art.is_none() || self.soft_key == key) {
            return;
        }
        self.decoding = Pending::start(
            serial,
            bytes.clone(),
            snap.art_info.crop,
            blur,
            self.wake.clone(),
        );
        if self.decoding.is_none() {
            // A failed spawn must not trigger a retry on every animation frame.
            self.art_serial = Some(serial);
            self.soft_key = key;
        }
    }

    fn apply_backdrop(&mut self, ui: &mut Ui, key: Option<(u64, i32)>, image: Option<Backdrop>) {
        let fresh = self.soft_key.map(|k| k.0) != key.map(|k| k.0);
        self.soft_key = key;
        self.soft = image.and_then(|(w, h, px)| ui.cv.g.image_from_bgra(w, h, &px));
        if fresh && self.soft.is_some() {
            ui.tween_restart(id("music.bg.in"), 0.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bitmap() -> Arc<Vec<u8>> {
        let mut bmp = vec![0u8; 54 + 4 * 4 * 3];
        bmp[..2].copy_from_slice(b"BM");
        for (offset, value) in [
            (2, 102),
            (10, 54),
            (14, 40),
            (18, 4),
            (22, 4),
            (26, 1),
            (28, 24),
            (34, 48),
        ] {
            bmp[offset] = value;
        }
        bmp[54..].fill(170);
        Arc::new(bmp)
    }

    #[test]
    fn worker_decodes_once_and_only_builds_requested_backgrounds() {
        let crop = [0., 0., 1., 1.];
        for blur in [None, Some(50)] {
            let job = Pending::start(1, bitmap(), crop, blur, pixo_core::no_wake()).unwrap();
            let result = job.result.recv_timeout(Duration::from_secs(5)).unwrap();
            let cover = result.cover.unwrap();
            assert_eq!((cover.width, cover.height), (4, 4));
            assert_eq!(result.backdrop.is_some(), blur.is_some());
        }
    }

    #[test]
    fn late_cover_cannot_overwrite_the_return_to_an_earlier_song() {
        pixo_ui::win::init_com();
        let gfx = pixo_ui::Gfx::new(true).unwrap();
        let surface = gfx.offscreen(440, 280, 1.).unwrap();
        let mut input = pixo_ui::Input::default();
        let mut state = pixo_ui::UiState::default();
        let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, 1.);
        let mut page = MusicPage::sample();
        let mut snap = page.demo.take().unwrap().snap;
        snap.art = Some(bitmap());
        let mut settings = Settings::default();
        settings.music_cover_bg = false;
        let (tx, result) = channel();
        page.art_serial = Some(1);
        page.decoding = Some(Pending {
            serial: Some(2),
            blur: None,
            result,
        });
        snap.art_serial = 2;
        page.sync_art(&mut ui, &snap, &settings);
        assert!(page.art_serial.is_none());
        tx.send(Decoded {
            cover: None,
            backdrop: None,
        })
        .ok()
        .unwrap();
        snap.art_serial = 1;
        page.sync_art(&mut ui, &snap, &settings);
        assert!(page.art.is_none());
        assert_eq!(page.decoding.as_ref().unwrap().serial, Some(1));
        let deadline = Instant::now() + Duration::from_secs(5);
        while page.decoding.is_some() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
            page.sync_art(&mut ui, &snap, &settings);
        }
        assert!(page.art.is_some());
        assert!(page.soft.is_none());
        surface.end(&gfx, ui.end()).unwrap();
    }
}
