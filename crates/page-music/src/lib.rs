//! The Music page (number 13): the song with its lyrics in time.
//!  • Four views (the view button, or ⋯): Lyrics (the cover and the song on the left, the words on the right),
//!    Stage (the words alone, big and centred), Cover (the art large, the song's names, the line now) and Disc
//!    (the cover as a record on a turntable, with the visualizer).
//!  • The lyrics glide to the line being sung; a click on a line jumps the song there; the wheel looks back and
//!    forth, and the words come back to now by themselves (or with "Now"). Untimed lyrics scroll freely.
//!  • Under them: the progress (click or drag to seek, the wheel steps, a click on the time shows what's left)
//!    and the controls (shuffle and repeat when the app has them, the playing app's own volume). The player's
//!    name: click to move on, scroll to switch or open the list by title.
//!  • ⋯ holds the rest: the view, the text size, the sync nudge for this song, the cover as the page's
//!    background, the sleep timer, the visualizer's style, copying the words, looking them up on the web, the
//!    mixer (every app's own volume) and "what's this song?".
//!  • The cover: a double click plays or pauses, a right click copies the song's name.
//!
//! Lyrics come from `pixo_media::lyrics` (LRCLIB, kept on this PC once found), asked on a thread of their own.

mod disc;
mod finder;
pub mod logic;
mod sheet;
mod sys;
mod wave;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use pixo_audio::Audio;
use pixo_core::loc::{fmt, t};
use pixo_core::settings::Settings;
use pixo_core::Wake;
use pixo_kit::theme::{NEON_CYAN, NEON_YELLOW};
use pixo_kit::{circle_button_in, fill_shape, press_scale, slider, stroke_shape, Cmd, Cx, Page, SliderLook, Theme, PAGE_H};
use pixo_media::lyrics::{self, Lyrics};
use pixo_media::songid::{FindState, Finder};
use pixo_media::{Media, Repeat, Snapshot};
use pixo_ui::{argb, black, id, mix, pt, rect, rgb, stop, white, Color, Cursor, Ease, Fit, Id, Image, Paint, Rect, Response, TextStyle, Ui};

use logic::{Meter, Sleep, View};

/// The song's words, as far as the page knows.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Words {
    /// Nothing is playing.
    Idle,
    /// Lyrics are switched off.
    Off,
    Loading,
    Missing,
    Have(Lyrics),
}

/// Which sheet is open over the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sheet {
    Closed,
    Main,
    Mixer,
}

/// A state to build the page in for pictures (no service behind it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sample {
    /// A made-up song playing, its words in time.
    Playing,
    /// The same song with words that aren't timed.
    Untimed,
    /// Nothing playing.
    Empty,
    /// ⋯ open.
    Sheet,
    /// The mixer open.
    Mixer,
    /// "What's this song?" listening.
    Listening,
    /// … and its answer.
    Found,
    /// … and no answer.
    NotFound,
}

pub(crate) struct Demo {
    snap: Snapshot,
    audio: pixo_audio::Snapshot,
    cover: Option<Vec<u8>>,
    pub(crate) find: FindState,
}

#[derive(Default)]
struct SleepShared {
    mode: Sleep,
    at: Option<Instant>,
    song: String,
    run: u64,
}

/// Where the lines of the words sit in their column, measured once per song, width and size.
#[derive(Default)]
struct Layout {
    key: (u64, u32, u32, bool),
    /// (top, height) of each line.
    lines: Vec<(f32, f32)>,
    plain: Vec<std::ops::Range<usize>>,
    total: f32,
}

impl Layout {
    fn visible(&self, top: f32, bottom: f32) -> std::ops::Range<usize> {
        let start = self.lines.partition_point(|&(y, h)| y + h < top);
        let end = self.lines.partition_point(|&(y, _)| y <= bottom);
        start..end
    }
}

// Offsets only. Splitting the entire document per animation frame was
// particularly costly for long, untimed transcripts.
fn plain_ranges(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut start = 0;
    text.split('\n').map(|line| {
        let range = start..start + line.trim_end_matches('\r').len();
        start += line.len() + 1;
        range
    }).collect()
}

#[test]
fn untimed_layout_preserves_unicode_blank_lines_and_visible_bounds() {
    let s = "a\r\n\n日🌙\n";
    let spans = plain_ranges(s);
    assert_eq!(spans.iter().map(|r| &s[r.clone()]).collect::<Vec<_>>(), ["a", "", "日🌙", ""]);
    let layout = Layout { lines: vec![(0., 20.), (22., 12.), (36., 12.)], ..Default::default() };
    assert_eq!(layout.visible(21., 35.), 1..2);
    assert_eq!(layout.visible(20., 36.), 0..3);
    assert_eq!(layout.visible(50., 60.), 3..3);
}

pub struct MusicPage {
    pub(crate) media: Option<Media>,
    pub(crate) audio: Option<Arc<Audio>>,
    pub(crate) wake: Wake,
    pub(crate) finder: Option<Finder>,
    pub(crate) demo: Option<Demo>,

    // A chooser must target the same session even if Windows reorders it while open.
    source_ids: Vec<u32>,
    // the cover
    pub(crate) art: Option<Image>,
    art_px: Option<(usize, usize, Vec<u8>)>,
    art_serial: Option<u64>,
    palette: Option<[Color;2]>,
    frame_position: Duration,
    soft: Option<Image>,
    soft_key: Option<(u64, i32)>,

    // the words
    pub(crate) words: Words,
    pub(crate) ly_key: String,
    ly_rev: u64,
    ly_inbox: Arc<Mutex<Option<(String, Option<Lyrics>, i32)>>>,
    pub(crate) offset: i32,
    pub(crate) line: i32,
    layout: Layout,
    shift: f32,
    shift_now: f32,
    shift_secs: f32,
    shift_jump: bool,
    browsing: bool,
    browse_at: f64,
    prefetched: String,

    // the bars and buttons
    seek_v: f32,
    seeking: bool,
    playhead: pixo_media::playhead::Playhead,
    vol_v: f32,
    vol_drag: bool,
    vol_before: f32,
    flash: Option<(String, f64)>,
    view_seen: Option<View>,
    lyrics_disc: bool,
    cover_pending: Option<(View, f64)>,
    cover_double: bool,

    // the sleep timer
    sleep: Arc<Mutex<SleepShared>>,

    // sheets
    pub(crate) sheet: Sheet,
    pub(crate) sheet_last: Sheet,
    pub(crate) mixer_order: Vec<String>,
    pub(crate) mixer_drag: bool,
    pub(crate) icons: HashMap<String, Option<Image>>,
    pub(crate) icon_inbox: Arc<Mutex<Vec<(String, isize)>>>,

    // "what's this song?"
    pub(crate) find_open: bool,
    pub(crate) find_seen: u8,
    pub(crate) find_since: f64,
    pub(crate) find_cover: pixo_media::songid::CoverRequest,
    pub(crate) find_img: Option<Image>,

    // the record and the visualizer
    meter: Meter,
    phase: f32,
    spin: disc::Spin,
    last_target: (Option<u32>, u64),
}

pub(crate) fn rgb8(c: [u8; 3]) -> Color {
    rgb((c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32)
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl MusicPage {
    /// `media`: what's playing; `audio`: the app's own volume, the mixer, the levels; `wake`: called from the page's
    /// worker threads (lyrics found, a song recognised, the sleep timer) so the notch draws again.
    pub fn new(media: Media, audio: Arc<Audio>, wake: Wake) -> MusicPage {
        let mut p = MusicPage::bare(wake.clone());
        p.finder = Some(Finder::new(wake));
        p.media = Some(media);
        p.audio = Some(audio);
        p
    }

    fn bare(wake: Wake) -> MusicPage {
        MusicPage {
            source_ids: Vec::new(),
            media: None,
            audio: None,
            wake,
            finder: None,
            demo: None,
            art: None,
            art_px: None,
            art_serial: None,
            palette:None,
            frame_position:Duration::ZERO,
            soft: None,
            soft_key: None,
            words: Words::Idle,
            ly_key: String::new(),
            ly_rev: 0,
            ly_inbox: Arc::default(),
            offset: 0,
            line: -2,
            layout: Layout::default(),
            shift: 0.0,
            shift_now: 0.0,
            shift_secs: 0.39,
            shift_jump: true,
            browsing: false,
            browse_at: 0.0,
            prefetched: String::new(),
            seek_v: 0.0,
            seeking: false,
            playhead: Default::default(),
            vol_v: 0.0,
            vol_drag: false,
            vol_before: 0.6,
            flash: None,
            view_seen: None,
            lyrics_disc: false,
            cover_pending: None,
            cover_double: false,
            sleep: Arc::default(),
            sheet: Sheet::Closed,
            sheet_last: Sheet::Main,
            mixer_order: Vec::new(),
            mixer_drag: false,
            icons: HashMap::new(),
            icon_inbox: Arc::default(),
            find_open: false,
            find_seen: 0,
            find_since: 0.0,
            find_cover: Default::default(),
            find_img: None,
            meter: Meter::default(),
            phase: 0.0,
            spin: disc::Spin::default(),
            last_target: (None, 0),
        }
    }

    /// A made-up song on the page, for pictures: its names, a drawn cover, its words. No service is touched.
    pub fn sample() -> MusicPage {
        MusicPage::sample_of(Sample::Playing)
    }

    pub fn sample_of(what: Sample) -> MusicPage {
        let mut p = MusicPage::bare(pixo_core::no_wake());
        let app = |name: &str, volume: f32, muted: bool, active: bool, system: bool| pixo_audio::App { key: name.to_lowercase(), name: name.into(), volume, muted, active, is_system: system, ..Default::default() };
        let audio = pixo_audio::Snapshot {
            ready: true,
            has_output: true,
            volume: 0.5,
            apps: vec![app("Spotify", 0.62, false, true, false), app("Google Chrome", 0.8, false, true, false), app("Discord", 0.45, true, false, false), app("System Sounds", 1.0, false, false, true)],
            ..Default::default()
        };
        let words = ["Headlights on the empty road", "Radio hums a song we know", "City fading in the mirror", "Every mile it's getting clearer", "Hold the wheel and let it glow", "We were never moving slow", "Turn it up into the night", "Driving till the morning light"];
        let mut snap = Snapshot { ready: true, ..Default::default() };
        if what != Sample::Empty {
            let player = |id: u32, name: &str| pixo_media::Player { id, app_id: format!("{name}.exe"), app_name: name.into(), exe: name.to_lowercase(), title: "Night Drive".into(), artist: "Lumen Coast".into(), playing: id == 1, ..Default::default() };
            snap = Snapshot {
                ready: true,
                players: vec![player(1, "Spotify"), player(2, "Chrome")],
                current: Some(1),
                source_app: "Spotify.exe".into(),
                exe: "spotify".into(),
                title: "Night Drive".into(),
                artist: "Lumen Coast".into(),
                album: "Afterglow".into(),
                playing: true,
                has_timeline: true,
                duration: Duration::from_secs(211),
                position: Duration::from_secs(84),
                rate: 1.0,
                can_seek: true,
                can_next: true,
                can_previous: true,
                can_shuffle: true,
                can_repeat: true,
                shuffle: Some(true),
                repeat: Repeat::One,
                art_serial: 1,
                ..Default::default()
            };
            snap.art_info.accent = [0xFF, 0x8A, 0x5B];
            snap.art_info.accent2 = [0xFF, 0xD8, 0x7A];
            p.ly_key = lyrics::key(&snap.title, &snap.artist, snap.duration);
            p.words = Words::Have(if what == Sample::Untimed {
                Lyrics { plain: words.join("\n"), ..Default::default() }
            } else {
                Lyrics { synced: words.iter().enumerate().map(|(i, w)| lyrics::Line { at: Duration::from_secs(78 + i as u64 * 3), text: w.to_string() }).collect(), ..Default::default() }
            });
            p.ly_rev = 1;
        }
        let song = || pixo_media::songid::SongMatch { title: "Night Drive".into(), artist: "Lumen Coast".into(), url: String::new(), cover_url: None, album: Some("Afterglow".into()) };
        let find = match what {
            Sample::Listening => FindState::Listening(pixo_media::songid::Progress { source: pixo_media::songid::Source::Pc, seconds: 3.0, level: 0.7 }),
            Sample::Found => FindState::Found(song()),
            Sample::NotFound => FindState::NotFound(pixo_media::songid::Source::Pc),
            _ => FindState::Idle,
        };
        p.find_open = find != FindState::Idle;
        p.find_seen = finder::kind(&find);
        p.sheet = match what {
            Sample::Sheet => Sheet::Main,
            Sample::Mixer => Sheet::Mixer,
            _ => Sheet::Closed,
        };
        p.demo = Some(Demo { snap, audio, cover: (what != Sample::Empty).then(|| logic::demo_cover(240)), find });
        p
    }

    /// The shell may call this when the song changes while the page is out of view: once you've had the page in
    /// your pages, the next songs' words are looked up as they start, so the page opens on them at once.
    pub fn prefetch(&mut self, settings: &Settings) {
        let Some(media) = &self.media else { return };
        let s = media.snapshot();
        if !settings.lyrics_online || !s.has_session() || s.title.is_empty() || s.duration.is_zero() {
            return;
        }
        let key = lyrics::key(&s.title, &s.artist, s.duration);
        if key == self.prefetched || lyrics::remembered(&key).is_some() {
            return;
        }
        self.prefetched = key;
        let _ = std::thread::Builder::new().name("pixo-lyrics".into()).spawn(move || {
            let _ = lyrics::get(&s.title, &s.artist, &s.album, s.duration, true);
        });
    }

    // ───────────────────────────── what's playing ─────────────────────────────

    fn snapshot(&self) -> Arc<Snapshot> {
        match (&self.demo, &self.media) {
            (Some(d), _) => Arc::new(d.snap.clone()),
            (None, Some(m)) => m.snapshot(),
            _ => Arc::default(),
        }
    }

    pub(crate) fn audio_snapshot(&self) -> Arc<pixo_audio::Snapshot> {
        match (&self.demo, &self.audio) {
            (Some(d), _) => Arc::new(d.audio.clone()),
            (None, Some(a)) => a.snapshot(),
            _ => Arc::default(),
        }
    }

    /// The mixer's entry of the app that's playing (its own volume), if it has one.
    fn player_app(&self, snap: &Snapshot) -> Option<pixo_audio::App> {
        if !snap.has_session() {
            return None;
        }
        match (&self.demo, &self.audio) {
            (Some(d), _) => d.audio.apps.first().cloned(),
            (None, Some(a)) => a.find_app(&snap.source_app),
            _ => None,
        }
    }

    pub(crate) fn say(&mut self, ui: &mut Ui, text: String) {
        self.flash = Some((format!("\u{2713} {text}"), ui.st.time + 1.6));
        ui.wake_in(1.65);
    }

    pub(crate) fn copy(&mut self, ui: &mut Ui, text: &str, said: &str) {
        if text.is_empty() || !pixo_ui::win::set_clipboard_text(text) {
            return;
        }
        pixo_sound::play("Copy");
        self.say(ui, t(said));
    }

    /// The cover's colour when it has one, else the theme's.
    fn sync_palette(&mut self,ui:&mut Ui,th:&Theme,snap:&Snapshot) {
        let info=&snap.art_info;
        let has=self.art.is_some() && info.accent!=pixo_media::art::WHITE;
        let targets=if has {
            [info.accent,info.accent2].map(|v|{
                let ink=th.c(rgb8(v));
                if ink.luma()<0.38 {ink.mix(th.ink,0.4)}else{ink}
            })
        } else {[th.accent,th.accent.mix(th.ink,0.45)]};
        let mut pair=self.palette.unwrap_or(targets);
        for (color,target) in pair.iter_mut().zip(targets) {
            let d=(color.r-target.r).abs()+(color.g-target.g).abs()+(color.b-target.b).abs();
            if ui.st.reduce_motion||d<0.004 {*color=target;} else {
                *color=color.mix(target,1.-(-ui.st.dt.min(0.12)*12.).exp());ui.animate();
            }
        }
        self.palette=Some(pair);
    }

    pub(crate) fn accent(&self, th: &Theme, snap: &Snapshot) -> Color {
        if let Some(pair)=self.palette{return pair[0];}
        if self.art.is_some() && snap.art_info.accent != pixo_media::art::WHITE {
            let c = rgb8(snap.art_info.accent);
            if th.quiet {
                th.c(c)
            } else {
                c
            }
        } else {
            th.accent
        }
    }

    // ───────────────────────────── the cover ─────────────────────────────

    fn sync_art(&mut self, ui: &mut Ui, snap: &Snapshot, settings: &Settings) {
        let serial = if snap.has_session() { snap.art_serial } else { 0 };
        if self.art_serial != Some(serial) {
            self.art_serial = Some(serial);
            self.art = None;
            self.art_px = None;
            if let Some(bytes) = snap.art.as_ref().filter(|_| snap.has_session()) {
                self.art = ui.cv.g.image_from_bytes(bytes, 512);
            } else if let Some(px) = self.demo.as_ref().and_then(|d| d.cover.as_ref()) {
                self.art = ui.cv.g.image_from_bgra(240, 240, px);
            }
            // Keep the previous key until the comparison below so losing
            // a cover also clears its old backdrop.
            if self.art.is_some() {
                ui.tween_restart(id("music.cover.in"), 0.2);
            }
        }
        // Decode the blur source only if the user wants a backdrop. Disabling
        // it must drop both the bitmap and its CPU copy, even mid-track.
        let want = (settings.music_cover_bg && self.art.is_some()).then_some((serial, settings.music_bg_blur));
        if want.is_none() {
            self.art_px = None;
        } else if self.art_px.is_none() && self.soft_key != want {
            self.art_px = if let Some(bytes) = snap.art.as_ref().filter(|_| snap.has_session()) {
                ui.cv.g.pixels_from_bytes(bytes, 192).map(|p| (p.width as usize, p.height as usize, p.bgra))
            } else {
                self.demo.as_ref().and_then(|d| d.cover.as_ref()).map(|px| (240, 240, px.clone()))
            };
        }
        if want != self.soft_key {
            let fresh = self.soft_key.map(|k| k.0) != want.map(|k| k.0);
            self.soft_key = want;
            self.soft = match (&self.art_px, want) {
                (Some((w, h, px)), Some((_, blur))) => logic::soft_art(px, *w, *h, snap.art_info.crop, blur).and_then(|(w, h, px)| ui.cv.g.image_from_bgra(w, h, &px)),
                _ => None,
            };
            if fresh && self.soft.is_some() {
                ui.tween_restart(id("music.bg.in"), 0.0);
            }
        }
    }

    /// The cover as the page's background: the art a few pixels wide, stretched soft, darkened, fading at the
    /// top (under the status line) and the bottom.
    fn draw_backdrop(&mut self, ui: &mut Ui, r: Rect, settings: &Settings) {
        let Some(img) = &self.soft else { return };
        let a = ui.tween(id("music.bg.in"), 1.0, 0.3, Ease::OutCubic);
        // (eased, not straight: a straight ramp leaves a faint line where it starts, under the status line)
        let mask = Paint::vertical(&[stop(0.0, black(0.0)), stop(0.08, black(0.08)), stop(0.17, black(0.31)), stop(0.27, black(0.69)), stop(0.36, black(1.0)), stop(0.78, black(1.0)), stop(1.0, black(0.0))]);
        ui.cv.push_alpha(a);
        ui.cv.push_fade(r, &mask);
        ui.cv.image(img, r, 0.0, settings.music_bg_clear.clamp(10, 100) as f32 / 100.0, Fit::Cover);
        if let Some([base,second])=self.palette{
            let pulse=if settings.animated_visualizer&&!ui.st.reduce_motion {self.meter.beat.clamp(0.,1.)}else{0.};
            ui.cv.fill_rect(r,Paint::horizontal(&[stop(0.,base.a(0.09+0.08*pulse)),stop(0.55,base.a(0.02)),stop(1.,second.a(0.13+0.06*pulse))]));
        }
        ui.cv.fill_rect(r, Paint::vertical(&[stop(0.0, argb(0x70000000)), stop(1.0, argb(0xD8000000))]));
        // Give the type a stable dark field even with a bright video frame.
        ui.cv.fill_rect(r, Paint::horizontal(&[stop(0., black(0.04)), stop(0.36, black(0.28)), stop(1., black(0.56))]));
        ui.cv.pop();
        ui.cv.pop();
    }

    /// The cover in a rounded box (its black bars cut away), or a music note when there's none.
    fn draw_cover(&mut self, ui: &mut Ui, th: &Theme, snap: &Snapshot, r: Rect) {
        let rad = th.radius(12.0);
        match &self.art {
            Some(img) => {
                let a = ui.tween(id("music.cover.in"), 1.0, 0.26, Ease::OutCubic);
                let c = snap.art_info.crop;
                if c[2] > 0.985 && c[3] > 0.985 || c[2] <= 0.05 || c[3] <= 0.05 {
                    ui.cv.image(img, r, rad, a, Fit::Cover);
                } else {
                    // the part inside the bars fills the box: the whole picture is drawn larger, cut to the box
                    let k = (r.w / (img.width as f32 * c[2])).max(r.h / (img.height as f32 * c[3]));
                    let (w, h) = (img.width as f32 * k, img.height as f32 * k);
                    let whole = rect(r.cx() - (c[0] + c[2] / 2.0) * w, r.cy() - (c[1] + c[3] / 2.0) * h, w, h);
                    ui.cv.push_clip_rrect(r, rad);
                    ui.cv.image(img, whole, 0.0, a, Fit::Fill);
                    ui.cv.pop();
                }
            }
            None => {
                fill_shape(ui, th, r, rad, white(0.094));
                ui.cv.text("\u{E8D6}", r, &TextStyle::icon(26.0, th.ink.fade(0.4)));
            }
        }
    }

    // ───────────────────────────── the words ─────────────────────────────

    fn set_words(&mut self, w: Words) {
        self.words = w;
        self.shift = 0.;
        self.shift_now = 0.;
        self.layout = Layout::default();
        self.ly_rev += 1;
        self.line = -2;
        self.browsing = false;
        self.shift_jump = true;
    }

    fn load_words(&mut self, snap: &Snapshot) {
        self.offset = 0;
        self.set_words(Words::Loading);
        let (key, inbox, wake) = (self.ly_key.clone(), self.ly_inbox.clone(), self.wake.clone());
        let (title, artist, album, dur) = (snap.title.clone(), snap.artist.clone(), snap.album.clone(), snap.duration);
        let spawned = std::thread::Builder::new().name("pixo-lyrics".into()).spawn(move || {
            let found = lyrics::get(&title, &artist, &album, dur, true);
            let offset = lyrics::offset_ms(&key);
            *lock(&inbox) = Some((key, found, offset));
            wake();
        });
        if spawned.is_err() {
            self.set_words(Words::Missing);
        }
    }

    /// A new song asks for its words (its length too: a live take and the studio one differ).
    fn sync_song(&mut self, snap: &Snapshot, settings: &Settings) {
        let arrived = lock(&self.ly_inbox).take();
        if let Some((key, found, offset)) = arrived {
            if key == self.ly_key && self.words == Words::Loading {
                self.offset = offset;
                self.set_words(found.map_or(Words::Missing, Words::Have));
            }
        }
        if self.demo.is_some() {
            return;
        }
        let has = snap.has_session() && !snap.title.is_empty();
        let key = if has { lyrics::key(&snap.title, &snap.artist, snap.duration) } else { String::new() };
        if key != self.ly_key {
            self.ly_key = key;
            if !has {
                self.set_words(Words::Idle);
            } else if settings.lyrics_online {
                self.load_words(snap);
            } else {
                self.set_words(Words::Off);
            }
        } else if has && settings.lyrics_online && self.words == Words::Off {
            self.load_words(snap); // (lyrics came back on: the words looked up now)
        } else if !settings.lyrics_online && self.words == Words::Loading {
            self.set_words(Words::Off);
        }
    }

    fn synced(&self) -> Option<&[lyrics::Line]> {
        match &self.words {
            Words::Have(l) if !l.synced.is_empty() => Some(&l.synced),
            _ => None,
        }
    }

    /// The line being sung (a hair early: the eye reads ahead); -1 before the first.
    fn line_now(&self, pos: Duration) -> i32 {
        let Some(lines) = self.synced() else { return -2 };
        let ms = (pos.as_millis() as i64 + self.offset as i64 + 150).max(0) as u64;
        lyrics::line_at(lines, Duration::from_millis(ms)).map_or(-1, |i| i as i32)
    }

    pub(crate) fn nudge(&mut self, delta: i32) {
        if self.ly_key.is_empty() {
            return;
        }
        self.offset = logic::nudge(self.offset, delta);
        self.line = -2;
        if self.demo.is_none() {
            let (key, keep) = (self.ly_key.clone(), self.offset);
            let _ = std::thread::Builder::new().name("pixo-lyrics".into()).spawn(move || lyrics::set_offset(&key, keep));
        }
    }

    fn seek(&mut self, to: Duration) {
        self.playhead = Default::default();
        if let Some(m) = &self.media {
            m.seek(to);
        } else if let Some(d) = &mut self.demo {
            d.snap.position = to.min(d.snap.duration);
        }
        if !self.browsing {
            self.line = -2; // (follow from the new place at once)
        }
    }

    /// The text shown instead of the words, if any.
    fn note(&self) -> Option<String> {
        match &self.words {
            Words::Idle => Some(t("When music plays, its words show here, in time.")),
            Words::Off => Some(String::new()),
            Words::Loading => Some(t("Looking for the words…")),
            Words::Missing => Some(t("No words found for this song.\n⋯ → Find them on the web")),
            Words::Have(l) if l.synced.is_empty() && l.plain.trim().is_empty() => Some(format!("\u{266A}  {}", t("Instrumental"))),
            Words::Have(_) => None,
        }
    }

    /// The words in the song's own light: the ink leaning a third of the way toward the cover's colour; a cover
    /// without colour (or Neon, with its own) keeps the plain ink.
    fn words_ink(&self, th: &Theme, snap: &Snapshot) -> Color {
        if th.is_neon() || self.art.is_none() || snap.art_info.accent == pixo_media::art::WHITE {
            th.ink
        } else {
            th.ink.mix(rgb8(snap.art_info.accent), 0.3).a(th.ink.a)
        }
    }

    fn draw_words(&mut self, ui: &mut Ui, cx: &mut Cx, snap: &Snapshot, host: Rect, stage: bool) {
        let th = cx.th;
        if let Some(note) = self.note() {
            let a = ui.tween_from(mix(id("music.note"), self.ly_rev), 0.0, 1.0, 0.22, 0.0, Ease::OutCubic);
            ui.cv.push_alpha(a);
            let st = TextStyle::new(12.5, th.label).font(th.font_body).wrap().center().middle();
            let idle = self.words == Words::Idle && self.finder.is_some() | self.demo.is_some();
            // (a narrower column: the sentence breaks in two even lines, no orphan word)
            let text = host.inset_xy(((host.w - 220.0) / 2.0).max(12.0), 0.0);
            if idle {
                // nothing plays here: the song may be in the room
                let h = ui.cv.measure(&note, &st, text.w).h;
                let lead = if cx.settings.notch_face && host.h >= h + 78. { 36. } else { 0. };
                let top = host.cy() - (h + 12.0 + 26.0 - lead) / 2.0;
                if lead > 0. {
                    pixo_kit::companion::illustration(ui, cx, rect(host.cx() - 30., top - lead, 60., 30.), "\u{E8D6}");
                }
                ui.cv.text(&note, rect(text.x, top, text.w, h + 2.0), &st.valign_top());
                let label = t("What's this song?");
                let w = pixo_kit::capsule_width(ui, th, &label) + 22.0;
                let b = rect(host.cx() - w / 2.0, top + h + 12.0, w, 26.0);
                let resp = pixo_kit::capsule_shell(ui, th, id("music.find.idle"), b, pixo_kit::Tone::Plain);
                ui.cv.text("\u{E8D6}", rect(b.x + 9.0, b.y, 14.0, b.h), &TextStyle::icon(11.0, th.label));
                ui.cv.text(&label, rect(b.x + 26.0, b.y, b.w - 32.0, b.h), &th.text(11.5).middle());
                ui.tip(&resp, b, &t("Listens to what the PC plays, or to the room, and names the song"));
                if resp.clicked {
                    self.find_start();
                }
            } else {
                ui.cv.text(&note, text, &st);
            }
            ui.cv.pop();
            return;
        }
        let Words::Have(ly) = &self.words else { return };
        let (dim, now) = logic::sizes(&cx.settings.music_size, stage);
        let synced = !ly.synced.is_empty();
        let gap = if stage { 9.0 } else { 7.0 };
        let size = if synced { now } else { dim };
        let mut style = TextStyle::new(size, self.words_ink(th, snap)).font(th.font_body).semibold().wrap().line_height((size * 1.22).round());
        if stage {
            style = style.center();
        }
        let key = (self.ly_rev, host.w.to_bits(), size.to_bits(), stage);
        if !synced && self.layout.key != key {
            self.layout.plain = plain_ranges(&ly.plain);
        }
        let text_of = |i: usize| -> &str {
            let s = if synced { ly.synced[i].text.as_str() } else { &ly.plain[self.layout.plain[i].clone()] };
            if !s.is_empty() { s } else if synced { "\u{266A}" } else { " " }
        };
        let count = if synced { ly.synced.len() } else { self.layout.plain.len() };
        if self.layout.key != key || self.layout.lines.len() != count {
            let mut y = if synced { 0.0 } else { 6.0 + 15.0 + 8.0 }; // (untimed: a note sits above the words)
            let mut lines = Vec::with_capacity(count);
            for i in 0..count {
                let h = ui.cv.measure(text_of(i), &style, host.w).h.max(size * 1.22).ceil();
                lines.push((y, h));
                y += h + gap;
            }
            self.layout.key = key;
            self.layout.lines = lines;
            self.layout.total = y + if synced { 60.0 } else { 40.0 };
            if !synced || self.browsing {
                self.shift = logic::wheel_y(self.shift, 0., host.h, self.layout.total);
            }
            self.shift_jump = true;
        }

        // the wheel looks back and forth
        let wheel = ui.wheel_over(host);
        if wheel != 0.0 {
            let queued = if synced && !self.browsing { self.shift_now } else { self.shift };
            self.shift = logic::scroll_target(self.shift_now, queued, wheel, host.h, self.layout.total);
            self.shift_secs = 0.2;
            if synced {
                self.browsing = true;
                self.browse_at = ui.st.time;
            }
        }
        if self.browsing {
            // the words come back to now after a few quiet seconds
            let left = 4.0 - (ui.st.time - self.browse_at);
            if left <= 0.0 {
                self.browsing = false;
            } else {
                ui.wake_in(left + 0.02);
            }
        }
        if synced && !self.browsing {
            // the column glides so the line being sung sits a little above the middle (in the middle on Stage)
            let (top, h) = self.layout.lines.get(self.line.max(0) as usize).copied().unwrap_or((0.0, size * 1.22));
            let y = logic::follow_y(top, h, host.h, if stage { 0.46 } else { 0.38 });
            if y != self.shift {
                self.shift = y;
                self.shift_secs = 0.39;
            }
        }
        let shift_id = mix(id("music.shift"), self.ly_rev);
        if self.shift_jump {
            self.shift_jump = false;
            ui.tween_restart(shift_id, self.shift);
        }
        self.shift_now = ui.tween(shift_id, self.shift, self.shift_secs, Ease::OutQuart);
        let y0 = host.y + self.shift_now.round();

        let appear = ui.tween_from(mix(id("music.words.in"), self.ly_rev), 0.0, 1.0, 0.26, 0.0, Ease::OutCubic);
        ui.push_clip(host);
        ui.cv.push_fade(host, &Paint::vertical(&[stop(0.0, black(0.0)), stop(0.26, black(1.0)), stop(0.78, black(1.0)), stop(1.0, black(0.0))]));
        ui.pushed_canvas();
        ui.push_alpha(appear);
        if !synced {
            let mut st = TextStyle::new(11.0, th.label).font(th.font_body);
            if stage {
                st = st.center();
            }
            ui.cv.text(&t("Not timed: scroll to read along"), rect(host.x, y0 + 6.0, host.w, 15.0), &st);
        }
        let small = dim / now;
        let (can_seek, line) = (snap.can_seek, self.line);
        let mut jump = None;
        for i in self.layout.visible(host.y - y0 - 8., host.bottom() - y0 + 8.) {
            let (top, h) = self.layout.lines[i];
            let r = rect(host.x, y0 + top, host.w, h);
            if !synced {
                ui.cv.push_alpha(0.8);
                ui.cv.text(text_of(i), r, &style);
                ui.cv.pop();
                continue;
            }
            let lid = mix(mix(id("music.line"), self.ly_rev), i as u64);
            let resp = ui.interact(lid, r);
            let cur = i as i32 == line;
            if resp.hovered && can_seek {
                ui.cursor(Cursor::Hand);
                ui.tip(&resp,r,&format!("{}  ·  {}",logic::clock(ly.synced[i].at),t("Click to seek")));
            }
            // the line being sung at full size and full light; the next one half lit
            let (scale_to, light_to) = if cur { (1.0, 1.0) } else if resp.hovered { (small, 0.72) } else if i as i32 == line + 1 { (small, 0.55) } else { (small, 0.34) };
            let scale = ui.tween(mix(lid, 1), scale_to, if cur { 0.34 } else { 0.26 }, Ease::OutCubic);
            let light = ui.tween(mix(lid, 2), light_to, if resp.hovered { 0.08 } else if cur { 0.34 } else { 0.26 }, Ease::OutCubic);
            ui.cv.push_alpha(light);
            ui.cv.push_scale(scale, scale, pt(if stage { r.cx() } else { r.x }, r.cy()));
            let accent=self.accent(th,snap).mix(th.ink,0.32);
            let ink=if cur{th.ink.mix(accent,0.22)}else{th.ink};
            ui.cv.text(text_of(i),r,&style.color(ink));
            if cur && !self.browsing {
                let end=ly.synced.get(i+1).map_or(snap.duration,|l|l.at);
                let start=ly.synced[i].at;
                let frac=logic::line_fraction(self.frame_position,self.offset,start,end);
                let width=(r.w*0.32).min(94.);
                let bar=rect(if stage{r.cx()-width/2.}else{r.x},r.bottom()+2.,width,2.);
                ui.cv.fill_rrect(bar,1.,th.ink.a(0.16));
                if frac>0. && !ui.st.reduce_motion {
                    ui.cv.fill_rrect(rect(bar.x,bar.y,width*frac,bar.h),1.,accent);
                }
            }
            ui.cv.pop();
            ui.cv.pop();
            if resp.clicked && can_seek {
                jump = Some(i);
            }
        }
        ui.pop();
        ui.pop();
        ui.pop();

        if let Some(i) = jump {
            let at = ly.synced[i].at.as_millis() as i64 - self.offset as i64 + 60;
            self.browsing = false;
            self.seek(Duration::from_millis(at.max(0) as u64));
            pixo_sound::play("Tap");
        }

        // "Now": back to the line being sung after looking around
        let show = ui.fade(id("music.now"), self.browsing, 0.16);
        if show > 0.01 {
            let label = t("Now");
            let st = th.text(11.5).middle();
            let w = (ui.cv.measure(&label, &st, f32::INFINITY).w + 9.0 + 9.0 + 5.0 + 10.0).ceil();
            let b = rect(host.right() - 2.0 - w, host.bottom() - 4.0 - 21.0, w, 21.0);
            ui.push_alpha(show);
            let resp = ui.interact(id("music.now.chip"), b);
            if resp.hovered {
                ui.cursor(Cursor::Hand);
            }
            let k = press_scale(ui, id("music.now.chip"), resp.held || resp.pressed, 0.93);
            ui.push_zoom(k, b.center());
            fill_shape(ui, th, b, th.radius(10.0), th.sheet);
            stroke_shape(ui, th, b, th.radius(10.0), if resp.hovered { th.ink.fade(0.4) } else { th.line }, 1.0);
            ui.cv.text("\u{E74A}", rect(b.x + 9.0, b.y + 0.5, 9.0, b.h), &TextStyle::icon(9.0, th.ink));
            ui.cv.text(&label, rect(b.x + 23.0, b.y, b.w - 23.0, b.h), &st);
            ui.pop();
            ui.pop();
            if resp.clicked && self.browsing {
                self.browsing = false;
            }
        }
    }

    // ───────────────────────────── the content ─────────────────────────────

    /// The player's name under the cover: a click moves to the next player; what was just done flashes here.
    fn draw_source(&mut self, ui: &mut Ui, cx: &mut Cx, snap: &Snapshot, r: Rect) {
        let th = cx.th;
        let st = TextStyle::new(11.0, th.label.fade(0.8)).font(th.font_body).trim().middle();
        if let Some((text, until)) = &self.flash {
            if ui.st.time < *until {
                ui.wake_in(*until - ui.st.time + 0.02);
                ui.cv.text(text, r, &st.color(th.label));
                return;
            }
            self.flash = None;
        }
        if !snap.has_session() {
            return;
        }
        let name = snap.current_player().map(|p| p.app_name.as_str()).filter(|n| !n.is_empty()).unwrap_or("Media");
        let active = snap.players.iter().position(|p| Some(p.id) == snap.current).unwrap_or(0);
        let count = snap.players.len();
        let key = id("music.source");
        let hue = self.accent(th, snap).mix(th.ink, 0.4);
        let right = if count > 1 { 45. } else { 0. };
        let hit = rect(r.x, r.y, r.w - right, r.h);
        let resp = ui.interact(key, hit);
        let menu_key = id("music.sources");
        let mut next = cx.menu.picked(menu_key).and_then(|i| self.source_ids.get(i)).copied();
        if count > 1 {
            let list = rect(hit.right(), r.y, right, r.h);
            let arrow = ui.interact(menu_key, list);
            if resp.hovered || arrow.hovered { ui.cursor(Cursor::Hand); }
            ui.tip(&resp, hit, &t("Several players: click for the next one"));
            ui.tip(&arrow, list, &t("Choose a player"));
            if resp.clicked { next = Some(snap.players[(active + 1) % count].id); }
            if let Some(i) = pixo_kit::wheel_selection(ui, key, r, count, active) {
                next = Some(snap.players[i].id);
            }
            if arrow.clicked || resp.right_clicked {
                self.source_ids.clear();
                let items = snap.players.iter().map(|p| {
                    self.source_ids.push(p.id);
                    let name = if p.is_web { format!("{} · {}", p.app_id, p.app_name) } else { p.app_name.clone() };
                    let text = if p.title.is_empty() { name } else { format!("{}   ·   {}", name, p.title) };
                    pixo_kit::MenuItem::new(&text).checked(Some(p.id) == snap.current).glyph(if p.playing { "\u{E768}" } else { "\u{E769}" })
                }).collect();
                cx.menu.open(ui, menu_key, list, items);
            }
            ui.cv.fill_rrect(list, 5., hue.a(if arrow.hovered { 0.22 } else { 0.10 }));
            ui.cv.text(&format!("{}/{}", active + 1, count), rect(list.x + 1., list.y, 31., list.h), &th.number(10.).middle().center().trim());
            ui.cv.text("\u{E70D}", rect(list.right()-15., list.y, 14., list.h), &TextStyle::icon(9., hue));
        }
        let dot = pt(hit.x + 5., hit.cy());
        if snap.playing { ui.cv.fill_circle(dot, 5., hue.a(0.14)); }
        ui.cv.fill_circle(dot, 2.4, if snap.playing { hue } else { th.dim });
        ui.cv.text(name, rect(hit.x+14., hit.y, hit.w-17., hit.h), &st.color(if resp.hovered { th.ink } else { hue }).semibold());
        if let Some(next) = next.filter(|id| snap.players.iter().any(|p| p.id == *id) && snap.current != Some(*id)) {
            if let Some(m) = &self.media {
                m.select(next);
            } else if let Some(d) = &mut self.demo {
                d.snap.current = Some(next);
            }
            pixo_sound::play("Tap");
        }
    }

    fn artwork(&mut self, ui: &mut Ui, cx: &mut Cx, snap: &Snapshot, r: Rect, view: View) -> f32 {
        let resp = ui.interact(mix(id("music.cover"), snap.track_serial), r);
        if resp.hovered {
            ui.cursor(Cursor::Hand);
        }
        ui.tip(&resp, r, &t("Click to switch cover and disc · double-click to play or pause · right-click to copy song name"));
        // Give immediate visual feedback, but commit only after Windows'
        // double-click interval so play/pause never changes the saved view.
        if self.cover_pending.is_some_and(|(from, _)| from != view) {
            self.cover_pending = None;
        }
        if resp.pressed {
            self.cover_double = resp.double_clicked;
            if resp.double_clicked {
                self.cover_pending = None;
                self.toggle_play();
            }
        }
        if resp.clicked && !self.cover_double {
            let wait = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetDoubleClickTime() } as f64 / 1000.;
            self.cover_pending = Some((view, ui.st.time + wait));
        }
        let was_disc = view == View::Disc || (view == View::Lyrics && self.lyrics_disc);
        let disc = was_disc ^ self.cover_pending.is_some();
        if let Some((_, deadline)) = self.cover_pending {
            if ui.st.time < deadline {
                ui.wake_in(deadline - ui.st.time);
            } else {
                self.cover_pending = None;
                if view == View::Lyrics {
                    self.lyrics_disc = disc;
                } else {
                    self.set_view(ui, cx, if disc { View::Disc } else { View::Cover });
                }
            }
        }
        let key = id("music.disc.morph");
        let p = ui.tween_from(key, was_disc as u8 as f32, disc as u8 as f32, 0.36, 0., Ease::InOutCubic);
        if p > 0. {
            ui.push_zoom(0.88 + 0.12 * p, r.center());
            ui.push_alpha((p * 3.).min(1.));
            self.draw_disc(ui, cx, snap, r);
            ui.pop();
            ui.pop();
        }
        if p < 1. {
            if p > 0. {
                ui.push_alpha(1. - p * p);
                ui.push_clip_rrect(r, 12. + (r.w / 2. - 12.) * p);
            }
            self.draw_cover(ui, cx.th, snap, r);
            if p > 0. {
                ui.pop();
                ui.pop();
            }
        }
        if resp.right_clicked {
            self.copy(ui, &logic::copy_name(&snap.title, &snap.artist), "Song name copied");
        }
        p
    }

    fn toggle_play(&mut self) {
        if let Some(m) = &self.media {
            m.toggle_play_pause();
        } else if let Some(d) = &mut self.demo {
            d.snap.playing = !d.snap.playing;
        }
    }

    /// A line of text that shows all of itself on hover when it's cut at the edge.
    fn hint_line(ui: &mut Ui, name: &str, text: &str, r: Rect, st: &TextStyle) {
        ui.cv.text(text, r, st);
        if !text.is_empty() && ui.cv.measure(text, st, f32::INFINITY).w > r.w {
            let resp = ui.interact(id(name), r);
            ui.tip(&resp, r, text);
        }
    }

    fn draw_content(&mut self, ui: &mut Ui, cx: &mut Cx, snap: &Snapshot, content: Rect, view: View) {
        let th = cx.th;
        let has = snap.has_session() && !snap.title.is_empty();
        let title = if has { snap.title.clone() } else { t("Nothing playing") };
        let artist = if has { snap.artist.as_str() } else { "" };
        let soft = th.label;
        match view {
            View::Lyrics => {
                let top = content.y + 2.0;
                let cover = rect(content.x, top, 85.0, 85.0);
                self.artwork(ui, cx, snap, cover, view);
                let col = rect(content.x, cover.bottom() + 7.0, 112.0, 18.0);
                Self::hint_line(ui, "music.title", &title, col, &th.text(13.5).semibold().trim());
                Self::hint_line(ui, "music.artist", artist, rect(col.x, col.bottom(), col.w, 16.0), &TextStyle::new(12.0, soft).font(th.font_body).trim());
                self.draw_source(ui, cx, snap, rect(col.x, col.bottom() + 16., col.w, 18.));
                self.draw_words(ui, cx, snap, rect(content.x + 128.0, content.y, content.w - 128.0, content.h), false);
            }
            View::Stage => {
                let st = TextStyle::new(11.0, soft).font(th.font_body).trim().center();
                let head = if let Some((text, until)) = self.flash.as_ref().filter(|f| ui.st.time < f.1) {
                    ui.wake_in(*until - ui.st.time + 0.02);
                    text.clone()
                } else if has {
                    logic::stage_title(&snap.title, &snap.artist)
                } else {
                    String::new()
                };
                // A temporary status belongs in the full header, never repeated in the source slot.
                if snap.players.len() > 1 && !self.flash.as_ref().is_some_and(|f| ui.st.time < f.1) {
                    self.draw_source(ui,cx,snap,rect(content.x, content.y, 116., 16.));
                    ui.cv.text(&head, rect(content.x+127., content.y, content.w-127.,15.), &st);
                } else {
                    ui.cv.text(&head, rect(content.x, content.y, content.w, 15.0), &st);
                }
                self.draw_words(ui, cx, snap, rect(content.x, content.y + 16.0, content.w, content.h - 16.0), true);
            }
            View::Cover | View::Disc => {
                let cover = rect(content.x, content.cy()-66., 132., 132.);
                let disc = self.artwork(ui, cx, snap, cover, view);
                let col = rect(content.x + 150., content.y + 4., content.w - 150., content.h-8.);
                self.draw_source(ui, cx, snap, rect(col.x, col.y, col.w - 88., 20.));
                if has {
                    let state = if snap.playing { "Playing" } else { "Paused" };
                    ui.cv.text(&t(state), rect(col.right()-81.,col.y,81.,20.), &th.text_dim(10.5).middle().right().trim());
                }
                let info = rect(col.x, col.y+25., col.w, col.h-25.);
                if !snap.has_session() && (self.finder.is_some() || self.demo.is_some()) {
                    let mid = col.cy() + 6.;
                    pixo_kit::companion::illustration(ui, cx, rect(col.cx() - 30., mid - 48., 60., 32.), "\u{E8D6}");
                    ui.cv.text(&title, rect(col.x, mid - 10., col.w, 21.), &th.title(15.).center().middle().trim());
                    let label = t("What's this song?");
                    let width = (pixo_kit::capsule_width(ui, th, &label) + 10.).min(col.w);
                    let button = rect(col.cx() - width / 2., mid + 22., width, 27.);
                    let hit = pixo_kit::capsule(ui, th, id("music.find.idle"), button, &label, pixo_kit::Tone::Selected);
                    ui.tip(&hit, button, &t("Listens to what the PC plays, or to the room, and names the song"));
                    if hit.clicked { self.find_start(); }
                    return;
                }
                let ts = th.text(17.5).semibold().wrap().line_height(20.0).max_lines(2).trim();
                let th_h = ui.cv.measure(&title, &ts, info.w).h.clamp(20.0, 40.0);
                let album = if has && snap.album != title && snap.album != artist { snap.album.as_str() } else { "" };
                let line = match self.synced() {
                    Some(lines) if disc < 1. && cx.settings.lyrics_online && self.line >= 0 => lines.get(self.line as usize).map_or("", |l| l.text.as_str()),
                    _ => "",
                };
                let ls = TextStyle::new(12.5, self.words_ink(th, snap)).font(th.font_body).wrap().max_lines(2).trim();
                let details = (if artist.is_empty() { 0. } else { 20. }) + (if album.is_empty() { 0. } else { 18. });
                let space = (info.h - th_h - details - 7.).max(0.);
                let line_h = if line.is_empty() { 0.0 } else { ui.cv.measure(line, &ls, info.w).h.min(36.0).ceil().min(space) };
                let viz_h = if disc > 0. && has { space.min(39.) } else { 0.0 };
                let mut total = th_h;
                if !artist.is_empty() {
                    total += 3.0 + 17.0;
                }
                if !album.is_empty() {
                    total += 2.0 + 16.0;
                }
                if line_h > 0.0 {
                    total += (7.0 + line_h) * (1. - disc);
                }
                if viz_h > 0.0 {
                    total += (7.0 + viz_h) * disc;
                }
                let mut y = info.cy() - total / 2.0;
                Self::hint_line(ui, "music.title", &title, rect(info.x, y, info.w, th_h), &ts);
                y += th_h;
                if !artist.is_empty() {
                    Self::hint_line(ui, "music.artist", artist, rect(info.x, y + 3.0, info.w, 17.0), &TextStyle::new(13.0, soft).font(th.font_body).trim());
                    y += 20.0;
                }
                if !album.is_empty() {
                    Self::hint_line(ui, "music.album", album, rect(info.x, y + 2.0, info.w, 16.0), &TextStyle::new(12.0, soft.fade(0.75)).font(th.font_body).trim());
                    y += 18.0;
                }
                if line_h > 0.0 && disc < 0.5 {
                    let a = ui.tween_from(mix(mix(id("music.bigline"), self.ly_rev), self.line as u64), 0.0, 1.0, 0.26, 0.0, Ease::OutCubic);
                    ui.cv.push_alpha(a * (1. - disc * 2.));
                    Self::hint_line(ui, "music.line.now", line, rect(info.x, y + 7.0, info.w, line_h), &ls);
                    ui.cv.pop();
                }
                if viz_h > 0.0 && disc > 0.5 {
                    ui.push_alpha(disc * 2. - 1.);
                    self.draw_visualizer(ui, cx, snap, rect(info.x, y + 7.0, info.w, viz_h));
                    ui.pop();
                }
            }
        }
    }

    /// Reset in-progress gestures before drawing a different player or track.
    /// A browser can reuse the same player ID when a different tab takes over.
    fn sync_target(&mut self, snap: &Snapshot) {
        if self.last_target.0 != snap.current {
            self.vol_drag = false;
            self.vol_before = 0.6;
        }
        let target = (snap.current, snap.track_serial);
        if self.last_target != target {
            self.last_target = target;
            self.seeking = false;
            self.cover_pending = None;
            self.cover_double = false;
        }
    }

    /// Feeds the meter while the music plays (and lets it settle when it doesn't). True while it moves.
    fn run_meter(&mut self, ui: &mut Ui, playing: bool, animated: bool) -> bool {
        let dt = ui.st.dt;
        if playing && animated && !ui.st.reduce_motion {
            let (audio, demo) = (self.audio.clone(), self.demo.is_some());
            let time = ui.st.time;
            self.meter.advance(dt, time, &mut || match &audio {
                Some(a) => a.peaks(),
                None if demo => Some((0.55 + 0.3 * (time * 5.0).sin() as f32, 0.5 + 0.3 * (time * 4.1).cos() as f32)),
                None => None,
            });
            // Keep the visual rhythm independent of coarse browser timestamps and seeks.
            self.phase += dt * (2.35 + 1.65 * self.meter.loud);
            true
        } else if !self.meter.resting() {
            self.meter.rest(dt);
            true
        } else {
            false
        }
    }

    fn draw_disc(&mut self, ui: &mut Ui, cx: &mut Cx, snap: &Snapshot, r: Rect) {
        let th = cx.th;
        // A browser-wide audio peak may be a notification or another tab.
        let playing = snap.has_session() && snap.playing;
        let still = ui.st.reduce_motion;
        let moving = !still && self.spin.step(ui.st.dt, playing);
        let lifted = ui.tween(id("music.arm"), if playing { 0.0 } else { 1.0 }, 0.52, Ease::OutBack(0.17));
        if moving {
            ui.animate();
        }
        let color = if self.art.is_some() { self.accent(th, snap) } else if th.is_neon() { NEON_CYAN } else { th.c(rgb(0x8E8E93)) };
        let look = disc::Look { art: self.art.as_ref(), color, spin: self.spin, lifted, beat: self.meter.beat.clamp(0.0, 1.0), playing: playing && !still };
        disc::draw(&mut ui.cv, th, r.inset(3.0), &look);
    }

    /// Keep the meter aligned to the song title, with the seek bar at full width.
    fn draw_visualizer(&mut self, ui: &mut Ui, cx: &mut Cx, snap: &Snapshot, area: Rect) {
        let r = wave::bounds(area);
        let resp = ui.interact(id("music.viz"), r);
        if resp.hovered {
            ui.cursor(Cursor::Hand);
        }
        if resp.clicked {
            self.next_wave(ui, cx);
        }
        let th = cx.th;
        let style = logic::wave_key(&cx.settings.music_wave);
        let (a, b) = if let Some([a,b])=self.palette.filter(|_|self.art.is_some()) {
            if th.is_neon(){(a.mix(NEON_YELLOW,0.25),b.mix(NEON_CYAN,0.4))}else{(a,b)}
        } else if th.is_neon() {
            (NEON_YELLOW, NEON_CYAN)
        } else if self.art.is_some() && snap.art_info.accent != pixo_media::art::WHITE {
            let (a, b) = (rgb8(snap.art_info.accent), rgb8(snap.art_info.accent2));
            if th.quiet {
                (th.c(a), th.c(b))
            } else {
                (a, b)
            }
        } else {
            (th.accent, th.accent.mix(th.ink, 0.45))
        };
        let motion = cx.settings.animated_visualizer && !ui.st.reduce_motion;
        let levels = if motion { self.meter.level } else { logic::REST };
        let phase = if motion { self.phase } else { 0. };
        if resp.hovered {
            let (next, live) = logic::wave_next(style, cx.settings.animated_visualizer);
            ui.tip(&resp, r, &format!("{}  →  {}", t(logic::wave_name(style, cx.settings.animated_visualizer)), t(logic::wave_name(next, live))));
        }
        let hover = ui.feedback(resp.id, &resp, 0.4);
        let reveal = ui.tween(id("music.viz.reveal"), 1., 0.19, Ease::OutCubic);
        let lift = 0.15 * hover;
        let h = r.h * (0.60 + reveal * 0.40);
        let visual = rect(r.x, r.cy() - h * 0.5, r.w * (0.91 + reveal * 0.09), h);
        ui.cv.push_alpha(0.48 + reveal * 0.52);
        wave::draw(&mut ui.cv, visual, style, &levels, phase, th.is_neon(), a.mix(th.ink, lift), b.mix(th.ink, lift));
        ui.cv.pop();
    }

    pub(crate) fn next_wave(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let (key, animated) = logic::wave_next(&cx.settings.music_wave, cx.settings.animated_visualizer);
        cx.settings.music_wave = key.to_string();
        cx.settings.animated_visualizer = animated;
        ui.tween_restart(id("music.viz.reveal"), 0.);
        ui.animate();
        cx.cmds.push(Cmd::SettingsChanged);
        pixo_sound::play("Tap");
        self.say(ui, t(logic::wave_name(key, animated)));
    }

    // ───────────────────────────── the progress ─────────────────────────────

    fn draw_progress(&mut self, ui: &mut Ui, cx: &mut Cx, snap: &Snapshot, p: Rect, pos: Duration) {
        let th = cx.th;
        let dur = snap.duration;
        let total = dur.as_secs_f32();
        let st = TextStyle::new(11.0, th.label).font(th.font_body).tabular().middle();
        let bar = rect(p.x + 52.0, p.y, p.w - 104.0, p.h);
        let can = snap.can_seek && total > 0.0;

        // the wheel steps a few seconds (before the bar sees it: its own wheel moves by a share of the song)
        let step = logic::seek_step(cx.settings.music_seek_step);
        if can {
            let wheel = pixo_kit::wheel_step(ui, id("music.seek.step"), bar.inset_xy(0.0, -6.0));
            if wheel != 0.0 {
                self.seek(logic::wheel_seek(pos, dur, wheel, step));
            }
        }
        let mut v = if self.seeking { self.seek_v } else if total > 0.0 { self.playhead.fraction(snap, pos.as_secs_f64(), ui.st.time) } else { 0.0 };
        let live = snap.playing && cx.current && !ui.st.reduce_motion && total > 0.0;
        let accent = self.accent(th, snap).mix(th.ink,0.16);
        let fill = Paint::horizontal(&[stop(0., accent), stop(1., self.palette.map_or(th.accent, |p|p[1]).mix(th.ink,0.15))]);
        if total <= 0.0 {
            // no timeline (nothing playing, a live stream): no bar, rather than one stuck at its start
            self.seeking = false;
            return;
        }
        ui.push_disabled(!can);
        let progress_id = mix(id("music.progress"), snap.track_serial);
        let slide = slider(ui, th, progress_id, bar, &mut v, &fill, SliderLook::Wave, live);
        ui.pop();
        if !can && slide.hovered {
            ui.cursor(Cursor::Arrow);
        }
        self.seeking = slide.dragging;
        self.seek_v = v;
        if slide.committed && can {
            self.seek(dur.mul_f32(v));
        }
        // A second, fine cue shows the seek destination without moving playback.
        let inspecting = can && slide.hovered && !slide.dragging;
        let reveal = ui.fade(id("music.inspect"), inspecting, 0.115);
        let fraction = ((ui.mouse().x - bar.x) / bar.w.max(1.)).clamp(0., 1.);
        if inspecting { *ui.keep(id("music.cue"), 0.) = fraction; }
        if reveal > 0.01 && can && !slide.dragging {
            let x = bar.x + bar.w * *ui.keep(id("music.cue"), 0.);
            let h = 6. * reveal;
            ui.cv.fill_rrect(rect(x - 0.6, bar.cy() - h, 1.2, h * 2.), 0.6, th.ink.a(0.85 * reveal));
            ui.cv.fill_circle(pt(x, bar.cy() - h), 1.75, accent.a(reveal));
        }
        let tip = Response { id: progress_id, hovered: slide.hovered && can, ..Default::default() };
        if inspecting {
            let hint = fmt("Click or drag to move in the song · the wheel steps {0} s", &[&step]);
            ui.tip(&tip, bar, &format!("{} · {hint}", logic::clock(dur.mul_f32(fraction))));
        }

        if total > 0.0 {
            let at = if slide.dragging { dur.mul_f32(v) } else { pos };
            ui.cv.text(&logic::clock(at), rect(p.x, p.y, 48.0, p.h), &st);
            // a click on the time: what's left, or the song's length
            let right = rect(p.right() - 48.0, p.y, 48.0, p.h);
            let resp = ui.interact(id("music.left"), right);
            if resp.hovered {
                ui.cursor(Cursor::Hand);
            }
            ui.tip(&resp, right, &t("Click: time left or the song's length"));
            ui.cv.text(&logic::right_time(at, dur, cx.settings.music_remaining), right, &st.right().color(if resp.hovered { th.ink } else { th.label }));
            if resp.clicked {
                cx.settings.music_remaining = !cx.settings.music_remaining;
                cx.cmds.push(Cmd::SettingsChanged);
            }
            // the time changes with the second (the wave keeps frames coming while it plays, otherwise a wake)
            if snap.playing && !live {
                ui.wake_in(0.22);
            }
        }
    }

    // ───────────────────────────── the controls ─────────────────────────────

    /// A round button: the pointer lights it, a press squeezes it a little. `on` false: dimmed, deaf.
    pub(crate) fn button(ui: &mut Ui, th: &Theme, bid: Id, r: Rect, glyph: &str, size: f32, color: Color, tip: &str, on: bool) -> Response {
        ui.push_disabled(!on);
        ui.push_alpha(if on { 1.0 } else { 0.3 });
        let resp = circle_button_in(ui, th, bid, r, glyph, size, color);
        ui.pop();
        ui.pop();
        ui.tip(&resp, r, tip);
        resp
    }

    fn play_button(ui: &mut Ui, th: &Theme, r: Rect, snap: &Snapshot, on: bool) -> bool {
        let bid = mix(id("music.play"), snap.track_serial);
        let playing = snap.playing;
        ui.push_disabled(!on);
        let resp = ui.interact(bid, r);
        ui.pop();
        if resp.hovered {
            ui.cursor(Cursor::Hand);
        }
        let k = press_scale(ui, bid, resp.held || resp.pressed, 0.88);
        let hover = ui.feedback(mix(bid, 1), &resp, 0.78);
        ui.push_alpha(if on { 1.0 - 0.12 * hover } else { 0.3 });
        ui.push_zoom(k, r.center());
        let fill = if th.quiet { th.ink } else { th.accent.mix(th.ink, if th.is_neon() { 0.30 } else { 0.60 }) };
        let ink = if fill.luma() > 0.52 { Color::BLACK } else { Color::WHITE };
        if th.is_neon() {
            ui.cv.fill_rrect(r.inset(1.), 8., fill);
            ui.cv.stroke_rrect(r.inset(1.5), 7.5, th.accent.mix(th.ink, 0.22).a(0.62), 1.);
        } else {
            ui.cv.fill_oval(r, fill);
        }
        // (the play triangle's weight sits left of its box: nudged so it looks centred)
        let g = if playing { r } else { r.offset(1.0, 0.0) };
        ui.cv.text(if playing { "\u{E769}" } else { "\u{E768}" }, g, &TextStyle::icon(15.0, ink));
        ui.pop();
        ui.pop();
        ui.tip(&resp, r, &t("Play or pause"));
        resp.clicked
    }

    fn set_volume(&mut self, app: &pixo_audio::App, v: f32) {
        let v = v.clamp(0.0, 1.0);
        if let Some(a) = &self.audio {
            a.set_app_volume(&app.key, v);
        } else if let Some(d) = &mut self.demo {
            if let Some(a) = d.audio.apps.first_mut() {
                a.volume = v;
            }
        }
        if v > 0.02 {
            self.vol_before = v;
        }
    }

    /// Returns ⋯'s box (the sheet doesn't close on a click there: the button itself does it).
    fn draw_controls(&mut self, ui: &mut Ui, cx: &mut Cx, snap: &Snapshot, row: Rect, view: View) -> Rect {
        let th = cx.th;
        let (ink, soft) = (th.ink, th.label);
        let has = snap.has_session() && !snap.title.is_empty();
        let cy = row.cy();
        let accent = self.accent(th, snap);

        // the playing app's own volume (not Windows' whole sound): the speaker mutes it, the wheel steps it
        if let Some(app) = self.player_app(snap) {
            let level = if self.vol_drag { self.vol_v } else if app.muted { 0.0 } else { app.volume };
            if level > 0.02 && !self.vol_drag {
                self.vol_before = level;
            }
            let b = rect(row.x - 7.0, cy - 14.0, 28.0, 28.0);
            let mute_id = mix(id("music.vol.mute"), id(&app.key));
            let wheel = pixo_kit::wheel_step(ui, mute_id, b);
            let resp = Self::button(ui, th, mute_id, b, logic::vol_glyph(level), 13.0, soft, &t("Mute this app · the wheel changes its volume"), true);
            if wheel != 0.0 {
                self.set_volume(&app, level + if wheel > 0.0 { 0.05 } else { -0.05 });
            }
            if resp.clicked {
                self.set_volume(&app, logic::mute_toggle(level, self.vol_before));
            }
            let s = rect(b.right() + 2.0, cy - 10.0, 66.0, 20.0);
            let mut v = level;
            let volume_id = mix(id("music.vol"), id(&app.key));
            let slide = slider(ui, th, volume_id, s, &mut v, &Paint::Solid(ink), SliderLook::Pill, false);
            if slide.changed {
                self.set_volume(&app, v);
            }
            self.vol_drag = slide.dragging;
            self.vol_v = v;
            let tip = Response { id: volume_id, hovered: slide.hovered, ..Default::default() };
            ui.tip(&tip, s, &t("The volume of the app that's playing"));
        } else {
            self.vol_drag = false;
        }

        // the song's buttons, in the middle (a little air between the circles, so one's hover never touches the next)
        let (shuffle, repeat) = (snap.can_shuffle, snap.can_repeat);
        let w = 32.0 + 8.0 + 34.0 + 8.0 + 32.0 + if shuffle { 36.0 } else { 0.0 } + if repeat { 36.0 } else { 0.0 };
        let mut x = (row.cx() - w / 2.0).round();
        if shuffle {
            let b = rect(x, cy - 15.0, 30.0, 30.0);
            let on = snap.shuffle == Some(true);
            if Self::button(ui, th, mix(id("music.shuffle"), snap.track_serial), b, "\u{E8B1}", 13.0, if on { accent } else { soft }, &t("Shuffle"), true).clicked {
                if let Some(m) = &self.media {
                    m.toggle_shuffle();
                }
            }
            x += 36.0;
        }
        if Self::button(ui, th, mix(id("music.prev"), snap.track_serial), rect(x, cy - 16.0, 32.0, 32.0), "\u{E892}", 14.0, ink, &t("Previous"), has && snap.can_previous).clicked {
            if let Some(m) = &self.media {
                m.previous();
            }
        }
        x += 40.0;
        if Self::play_button(ui, th, rect(x, cy - 17.0, 34.0, 34.0), snap, has) {
            self.toggle_play();
        }
        x += 42.0;
        if Self::button(ui, th, mix(id("music.next"), snap.track_serial), rect(x, cy - 16.0, 32.0, 32.0), "\u{E893}", 14.0, ink, &t("Next"), has && snap.can_next).clicked {
            if let Some(m) = &self.media {
                m.next();
            }
        }
        x += 38.0;
        if repeat {
            let b = rect(x, cy - 15.0, 30.0, 30.0);
            let on = matches!(snap.repeat, Repeat::All | Repeat::One);
            let resp = Self::button(ui, th, mix(id("music.repeat"), snap.track_serial), b, "\u{E8EE}", 13.0, if on { accent } else { soft }, &t("Repeat"), true);
            if snap.repeat == Repeat::One {
                ui.cv.text("1", rect(b.right() - 12.0, b.y + 3.0, 8.0, 10.0), &TextStyle::new(7.5, accent).bold().center());
            }
            if resp.clicked {
                if let Some(m) = &self.media {
                    m.cycle_repeat();
                }
            }
        }

        // lyrics on or off, the view, ⋯ (which ends where the time above ends)
        let right = row.right() + 8.0;
        let online = cx.settings.lyrics_online;
        let mic = rect(right - 94.0, cy - 14.0, 28.0, 28.0);
        if Self::button(ui, th, id("music.mic"), mic, if online { "\u{E720}" } else { "\u{EC54}" }, 13.0, if online { ink } else { soft }, &t("Lyrics on or off"), true).clicked {
            self.toggle_lyrics(ui, cx);
        }
        let vb = rect(right - 62.0, cy - 14.0, 28.0, 28.0);
        if Self::button(ui, th, id("music.view"), vb, view.glyph(), 13.0, soft, &t("Lyrics, Stage, Cover or Disc"), true).clicked {
            self.set_view(ui, cx, view.next());
        }
        let more = rect(right - 30.0, cy - 14.0, 28.0, 28.0);
        let open = self.sheet != Sheet::Closed;
        if Self::button(ui, th, id("music.more"), more, "\u{E712}", 13.0, if open { ink } else { soft }, &t("More"), true).clicked {
            self.sheet = if open { Sheet::Closed } else { Sheet::Main };
            if !open {
                pixo_sound::play("Tap");
            }
        }
        more
    }

    // ───────────────────────────── choices ─────────────────────────────

    pub(crate) fn toggle_lyrics(&mut self, ui: &mut Ui, cx: &mut Cx) {
        cx.settings.lyrics_online = !cx.settings.lyrics_online;
        cx.cmds.push(Cmd::SettingsChanged);
        self.shift_jump = true;
        self.say(ui, t(if cx.settings.lyrics_online { "Lyrics on" } else { "Lyrics off" }));
    }

    pub(crate) fn set_view(&mut self, ui: &mut Ui, cx: &mut Cx, view: View) {
        cx.settings.music_view = view.key().to_string();
        if view.has_words() && !cx.settings.lyrics_online {
            // (you asked for the words: they come back on)
            self.toggle_lyrics(ui, cx);
        } else {
            cx.cmds.push(Cmd::SettingsChanged);
        }
        self.shift_jump = true;
        pixo_sound::play("Tap");
    }

    pub(crate) fn sleep_mode(&self) -> (Sleep, Option<Instant>) {
        let s = lock(&self.sleep);
        (s.mode, s.at)
    }

    /// Sets the sleep timer: a thread of its own looks once a second, for as long as the timer is set (the page
    /// isn't drawn while the notch is closed), and pauses the music when it's time.
    pub(crate) fn set_sleep(&mut self, ui: &mut Ui, snap: &Snapshot, mode: Sleep) {
        let source = snap.current;
        let mode = if mode == Sleep::Song && source.is_none() { Sleep::Off } else { mode };
        let run = {
            let mut s = lock(&self.sleep);
            s.mode = mode;
            // Metadata can arrive before the duration. A corrected duration
            // isn't a new track and must not end the sleep timer early.
            s.song = lyrics::key(&snap.title, &snap.artist, Duration::ZERO);
            s.at = match mode {
                Sleep::Minutes(m) => Some(Instant::now() + Duration::from_secs(m as u64 * 60)),
                _ => None,
            };
            s.run += 1;
            s.run
        };
        if let (Some(media), true) = (self.media.clone(), mode != Sleep::Off) {
            let (shared, wake) = (self.sleep.clone(), self.wake.clone());
            let _ = std::thread::Builder::new().name("pixo-music-sleep".into()).spawn(move || loop {
                std::thread::sleep(Duration::from_secs(1));
                let mut s = lock(&shared);
                if s.run != run {
                    return; // set again, or switched off
                }
                let m = media.snapshot();
                let left = s.at.map_or(Duration::ZERO, |at| at.saturating_duration_since(Instant::now()));
                let switched = s.mode == Sleep::Song && m.current != source;
                let song = if s.mode == Sleep::Song {
                    lyrics::key(&m.title, &m.artist, Duration::ZERO)
                } else {
                    String::new()
                };
                if switched || logic::sleep_due(s.mode, left, m.playing, m.position_now(), m.duration, &song, &s.song) {
                    s.mode = Sleep::Off;
                    s.at = None;
                    drop(s);
                    if !switched && m.current.is_some_and(|id| media.pause_if_current(id)) {
                        pixo_core::log!("music: pause requested by the sleep timer");
                    }
                    wake();
                    return;
                }
            });
        }
        self.say(
            ui,
            match mode {
                Sleep::Off => t("Won't pause"),
                Sleep::Song => t("Pauses after this song"),
                Sleep::Minutes(m) => fmt("Pauses in {0} min", &[&m]),
            },
        );
    }
}

/// `valign(0)` by name, for a style that was centred.
trait Top {
    fn valign_top(self) -> Self;
}

impl Top for TextStyle {
    fn valign_top(mut self) -> Self {
        self.valign = 0.0;
        self
    }
}

impl Page for MusicPage {
    fn music_beat(&self) -> f32 {
        self.meter.beat.clamp(0., 1.)
    }

    fn release_graphics(&mut self) {
        self.art_serial = None;
        self.art = None;
        self.art_px = None;
        self.soft = None;
        self.soft_key = None;
        self.icons.clear();
        self.find_img = None;
        self.find_cover = Default::default();
    }

    fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let snap = self.snapshot();
        self.sync_target(&snap);
        self.sync_song(&snap, cx.settings);
        self.sync_art(ui, &snap, cx.settings);
        let view = logic::view_of(&cx.settings.music_view, cx.settings.lyrics_online);
        let pos = snap.position_now();
        self.frame_position=pos;
        self.sync_palette(ui,cx.th,&snap);
        let active=snap.has_session() && snap.playing && cx.current;
        let use_meter=view==View::Disc || self.lyrics_disc || self.cover_pending.is_some() || self.soft.is_some();
        if self.run_meter(ui,active,cx.settings.animated_visualizer && use_meter){ui.animate();}
        let line = self.line_now(pos);
        if line != self.line {
            if self.line == -2 {
                self.shift_jump = true; // (the first look at these words: no glide from nowhere)
            }
            self.line = line;
        }

        ui.push_clip(r);
        if cx.settings.music_cover_bg {
            self.draw_backdrop(ui, r, cx.settings);
        }
        let mut root = if cx.th.is_neon() { r.margin(21.0, 3.0, 21.0, 6.0) } else { r.margin(22.0, 4.0, 22.0, 6.0) };
        let controls = root.cut_bottom(36.0);
        root.cut_bottom(2.0);
        let progress = root.cut_bottom(16.0);
        root.cut_bottom(6.0);

        // the content: each view shows its part; a change of view comes in softly. "What's this song?" takes
        // its place while it listens and answers
        if self.view_seen != Some(view) {
            if self.view_seen.is_some() && !matches!((self.view_seen, view),
                (Some(View::Cover), View::Disc) | (Some(View::Disc), View::Cover)) {
                ui.tween_restart(id("music.view.in"), 0.25);
            }
            self.view_seen = Some(view);
            self.shift_jump = true;
        }
        let finding = ui.fade(id("music.finding"), self.find_open, 0.18);
        let a = ui.tween(id("music.view.in"), 1.0, 0.24, Ease::OutCubic);
        if finding < 0.99 {
            ui.push_disabled(self.find_open);
            ui.push_alpha(a * (1.0 - finding));
            self.draw_content(ui, cx, &snap, root, view);
            ui.pop();
            ui.pop();
        }
        if finding > 0.01 {
            ui.push_alpha(finding);
            ui.push_offset(0.0, (1.0 - finding) * 8.0);
            self.draw_finder(ui, cx, root);
            ui.pop();
            ui.pop();
        }

        self.draw_progress(ui, cx, &snap, progress, pos);
        let more = self.draw_controls(ui, cx, &snap, controls, view);
        self.draw_sheet(ui, cx, &snap, r, more);
        ui.pop();
    }

    fn height(&self) -> f32 {
        PAGE_H
    }

    fn shown(&mut self, _cx: &mut Cx) {
        if let Some(media) = &self.media {
            media.refresh_missing_art();
        }
        self.shift_jump = true;
        self.view_seen = None;
    }

    fn hidden(&mut self) {
        // Preserve the mixer, search result and lyric position. sync_song
        // resets browsing if the track changed while the page was away.
        self.cover_double = false;
        self.seeking = false;
        self.vol_drag = false;
        self.mixer_drag = false;
    }
}

impl Drop for MusicPage {
    fn drop(&mut self) {
        lock(&self.sleep).run += 1; // the sleep watcher, if any, leaves
        if let Some(f) = &self.finder {
            f.cancel();
        }
        for (_, raw) in lock(&self.icon_inbox).drain(..) {
            sys::free_icon(raw);
        }
    }
}

#[test]
fn switching_mid_drag_drops_only_the_gestures_whose_target_changed() {
    let mut page = MusicPage::sample_of(Sample::Mixer);
    let mut snap = Snapshot { current: Some(7), track_serial: 3, ..Default::default() };
    page.sync_target(&snap);
    page.vol_drag = true;
    page.seeking = true;
    page.sync_target(&snap);
    assert!(page.vol_drag && page.seeking);
    snap.track_serial += 1;
    page.sync_target(&snap);
    assert!(page.vol_drag && !page.seeking);
    snap.current = Some(14);
    page.sync_target(&snap);
    assert!(!page.vol_drag);
}

#[test]
fn reopen_keeps_mixer_and_song_result_without_drag() {
    let mut p = MusicPage::sample_of(Sample::Mixer);
    p.mixer_drag = true;
    p.hidden();
    assert!(p.sheet == Sheet::Mixer && !p.mixer_drag);
    let mut p = MusicPage::sample_of(Sample::Found);
    p.hidden();
    assert!(p.find_open);
}
