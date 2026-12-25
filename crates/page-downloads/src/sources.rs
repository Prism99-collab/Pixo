//! What the typed text will be saved as, shown on the button before it's pressed.
use super::*;
use grab::{music, spotify::{self, Source}};
use pixo_tools::{new_cancel, Cancel};

#[derive(Default)]
pub(super) struct Hint {
    /// A music service's link (Spotify, Apple Music, Deezer) or a song typed in words: always found and saved as audio.
    music: bool,
    track: bool,
    // Spotify share links may resolve to a collection. Only confirmed tracks
    // should open the version picker automatically on Enter.
    direct_track: bool,
    auto: Mode,
}
impl Hint {
    pub fn parse(text: &str) -> Self {
        let link = grab::link_from_text(text);
        let typed = link.is_none() && !text.trim().is_empty();
        let music = typed || text.trim().starts_with("spotify:")
            || link.as_ref().is_some_and(|l| music::recognizes(l) || grab::soundcloud_audio(l));
        let track = spotify::track_url(text);
        Self {
            music,
            track: track.is_some(),
            direct_track: track.is_some_and(|url| url.starts_with("https://open.spotify.com/track/")),
            auto: link.as_ref().map(grab::suggested_mode).unwrap_or_default(),
        }
    }
    pub fn can_choose(&self, selected: Mode) -> bool {
        self.track && self.mode(selected) == Mode::Audio
    }
    pub fn choose_on_submit(&self, selected: Mode) -> bool {
        self.direct_track && self.can_choose(selected)
    }
    pub fn mode(&self, selected: Mode) -> Mode {
        if self.music && !matches!(selected, Mode::Images | Mode::Page) {
            Mode::Audio
        } else if selected == Mode::Auto {
            self.auto
        } else {
            selected
        }
    }
    pub fn label(&self, selected: Mode) -> &'static str {
        if self.choose_on_submit(selected) {
            return "Versions";
        }
        match self.mode(selected) {
            Mode::Audio => "Save audio",
            Mode::Video => "Save video",
            Mode::File => "Save file",
            _ => "Download",
        }
    }
}

type Results = Result<Vec<Source>, &'static str>;
pub(super) struct Picker {
    original: String,
    cancel: Cancel,
    rx: Receiver<Results>,
    results: Option<Results>,
}
impl Drop for Picker {
    fn drop(&mut self) {
        self.cancel
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }
}
impl Picker {
    pub fn start(text: &str, wake: Wake) -> Self {
        let cancel = new_cancel();
        let flag = cancel.clone();
        let (tx, rx) = mpsc::channel();
        let url = spotify::track_url(text);
        let results = match url {
            None => Some(Err("Paste a single Spotify track link.")),
            Some(url) => {
                let _ = std::thread::Builder::new()
                    .name("spotify-matches".into())
                    .spawn(move || {
                        let result = spotify::matches_for(&url, &flag);
                        if tx.send(result).is_ok() {
                            wake();
                        }
                    });
                None
            }
        };
        Self {
            original: text.to_owned(),
            cancel,
            rx,
            results,
        }
    }
}
impl DownloadsPage {
    pub(super) fn sources(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let Some(picker) = self.sources.as_mut() else {
            return;
        };
        let th = cx.th;
        let back = rect(r.right() - 62., r.y, 62., 26.);
        if capsule(ui, th, id("dl.back.sources"), back, &t("Back"), Tone::Plain).clicked
            || ui.take_key(vk::ESCAPE, false, false)
        {
            self.sources = None;
            return;
        }
        ui.cv.text(
            &t("YouTube matches"),
            rect(r.x + 4., r.y, r.w - 72., 26.),
            &th.text(14.).middle().trim(),
        );
        if picker.results.is_none() {
            picker.results = match picker.rx.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err("Search stopped. Try again.")),
            };
        }
        let sources = match &picker.results {
            Some(Ok(rows)) => rows,
            pending => {
                let status = match pending {
                    Some(Err(message)) => *message,
                    _ => "Looking up the Spotify track and searching YouTube…",
                };
                ui.cv.text(
                    &t(status),
                    r.margin(0., 30., 0., 0.),
                    &th.text_dim(11.).center().middle().trim(),
                );
                return;
            }
        };
        ui.cv.text(
            &t("Choose a version you have permission to save."),
            rect(r.x + 4., r.y + 26., r.w - 8., 19.),
            &th.text_dim(10.5).middle().trim(),
        );
        let height = ((r.h - 47.) / 3.).min(52.);
        let mut chosen = None;
        for (i, source) in sources.iter().enumerate() {
            let row = rect(r.x, r.y + 47. + height * i as f32, r.w, height);
            let area = row.inset_xy(5., 0.);
            let w = area.w - 76.;
            ui.cv.text(
                &source.title,
                rect(area.x, area.y, w, height * 0.52),
                &th.text(12.).middle().trim(),
            );
            ui.cv.text(
                &source.by,
                rect(area.x, area.y + height * 0.52, w, height * 0.45),
                &th.text_dim(10.5).middle().trim(),
            );
            let b = rect(area.right() - 70., row.y + (height - 26.) / 2., 70., 26.);
            let hit = capsule(
                ui,
                th,
                id(&source.url),
                b,
                &format!("↓ {}", cx.settings.dl_audio.to_uppercase()),
                Tone::Plain,
            );
            ui.tip(&hit, b, &source.title);
            if hit.clicked {
                chosen = Some(source.url.clone());
            }
        }
        if let Some(url) = chosen {
            let mut settings = cx.settings.clone();
            settings.dl_kind = Mode::Audio.key().into();
            settings.dl_playlist = false;
            if self
                .grab
                .as_ref()
                .and_then(|g| g.start(&url, &settings))
                .is_some()
            {
                // Versions can also be opened from a failed history row.
                // Don't discard a different link the user is still editing.
                if self.draft == picker.original {
                    self.draft.clear();
                    self.hint = Hint::default();
                }
                self.sources = None;
                self.offer = None;
                ui.st.scroll(id("dl.history")).jump(0.);
                pixo_sound::play("Tap");
            } else {
                cx.cmds.push(Cmd::Notice {
                    glyph: "\u{E7BA}".into(),
                    title: t("Could not queue audio"),
                    sub: String::new(),
                });
            }
        }
    }
}

#[test]
fn source_modes() {
    let h = Hint::parse("Listen https://soundcloud.com/example/song");
    assert_eq!(h.mode(Mode::Auto), Mode::Audio);
    assert_eq!(h.mode(Mode::Video), Mode::Audio);
    assert_eq!(h.mode(Mode::File), Mode::Audio);
    assert_eq!(h.mode(Mode::Page), Mode::Page);
    assert_eq!(h.mode(Mode::Images), Mode::Images);
    let h = Hint::parse("spotify:track:4cOdK2wGLETKBW3PvgPWqT");
    assert!(h.can_choose(Mode::Auto));
    assert!(!h.can_choose(Mode::Page));
    assert!(!Hint::parse("https://open.spotify.com/album/4aawyAB9vmqN3uQ7FjRGTy").can_choose(Mode::Auto));
    assert_eq!(h.label(Mode::Auto), "Versions");
    assert!(h.choose_on_submit(Mode::Auto));
    assert!(!h.choose_on_submit(Mode::Images));
    let track = Hint::parse("Listen https://open.spotify.com/intl-fr/track/4cOdK2wGLETKBW3PvgPWqT?si=test");
    assert!(track.choose_on_submit(Mode::Audio));
    assert!(!track.choose_on_submit(Mode::Page));
    let short = Hint::parse("https://spotify.link/example");
    assert!(short.can_choose(Mode::Audio));
    assert!(!short.choose_on_submit(Mode::Audio));
    assert!(!Hint::parse("spotify:playlist:37i9dQZF1DXcBWIGoYBM5M").choose_on_submit(Mode::Audio));
    assert_eq!(Hint::parse("daft punk get lucky").mode(Mode::Video), Mode::Audio);
    assert_eq!(Hint::parse("https://open.spotify.com/album/4aawyAB9vmqN3uQ7FjRGTy").mode(Mode::Auto), Mode::Audio);
    assert_eq!(h.mode(Mode::Page), Mode::Page);
    assert_eq!(
        Hint::parse("https://example.org/photo.png").mode(Mode::Auto),
        Mode::File
    );
}
