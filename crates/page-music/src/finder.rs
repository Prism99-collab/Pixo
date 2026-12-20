//! "What's this song?": listens to what the PC is playing or, when the PC is silent, to the room through the
//! microphone, and names the song (`pixo_media::songid`). While it listens the page's content makes way for a
//! card: rings that follow the sound. Found: the cover, title and artist, with Shazam, YouTube, Spotify and copy.

use pixo_core::loc::t;
use pixo_kit::theme::NEON_CYAN;
use pixo_kit::{fill_shape, Cx, Tone};
use pixo_media::songid::{FindState, Source};
use pixo_ui::anim::{ease_in_cubic, ease_out_cubic};
use pixo_ui::{id, mix, rect, Ease, Fit, Rect, Stroke, TextStyle, Ui};

use crate::sheet::chip;
use crate::{lock, logic, sys, MusicPage};

/// The state's kind, to notice when it changes.
pub(crate) fn kind(s: &FindState) -> u8 {
    match s {
        FindState::Idle => 0,
        FindState::Listening(_) => 1,
        FindState::Found(_) => 2,
        FindState::NotFound(_) => 3,
        FindState::Failed(_) => 4,
    }
}

impl MusicPage {
    pub(crate) fn find_state(&self) -> FindState {
        match (&self.demo, &self.finder) {
            (Some(d), _) => d.find.clone(),
            (None, Some(f)) => f.state(),
            _ => FindState::Idle,
        }
    }

    pub(crate) fn find_start(&mut self) {
        self.find_open = true;
        self.find_seen = 1;
        self.find_img = None;
        self.find_cover_url.clear();
        if let Some(f) = &self.finder {
            f.start(true);
        } else if let Some(d) = &mut self.demo {
            d.find = FindState::Listening(Default::default());
        }
        pixo_sound::play("On");
    }

    pub(crate) fn find_close(&mut self) {
        self.find_open = false;
        self.find_seen = 0;
        if let Some(f) = &self.finder {
            f.cancel();
        } else if let Some(d) = &mut self.demo {
            d.find = FindState::Idle;
        }
    }

    /// The found song's cover, fetched on a thread of its own.
    fn find_cover(&mut self, ui: &mut Ui, url: Option<&str>) {
        let arrived = lock(&self.find_cover).take();
        if let Some((from, bytes)) = arrived {
            if from == self.find_cover_url {
                self.find_img = ui.cv.g.image_from_bytes(&bytes, 256);
                ui.tween_restart(id("music.find.cover"), 0.0);
            }
        }
        let Some(url) = url.filter(|u| !u.is_empty() && *u != self.find_cover_url) else { return };
        self.find_cover_url = url.to_string();
        self.find_img = None;
        let (url, inbox, wake) = (url.to_string(), self.find_cover.clone(), self.wake.clone());
        let _ = std::thread::Builder::new().name("pixo-music-cover".into()).spawn(move || {
            if let Ok(resp) = pixo_core::http::send(&pixo_core::http::Request::get(&url).timeout(8000)) {
                if resp.ok() && !resp.body.is_empty() {
                    *lock(&inbox) = Some((url, resp.body));
                    wake();
                }
            }
        });
    }

    pub(crate) fn draw_finder(&mut self, ui: &mut Ui, cx: &mut Cx, content: Rect) {
        let th = cx.th;
        let state = self.find_state();
        let now = kind(&state);
        if now != self.find_seen {
            // the answer came (perhaps while the notch was closed)
            match now {
                2 => pixo_sound::play("Done"),
                3 | 4 => pixo_sound::play("Oops"),
                _ => {}
            }
            if now == 1 || self.find_seen == 0 {
                self.find_since = ui.st.time;
            }
            self.find_seen = now;
            ui.tween_restart(id("music.find.words"), 0.0);
        }
        if now == 0 {
            self.find_open = false;
            return;
        }
        let accent = if th.is_neon() { NEON_CYAN } else { th.accent };
        let card = rect(content.x, (content.cy() - 36.0).round(), content.w, 72.0);
        let art = rect(card.x + 4.0, card.y + 4.0, 64.0, 64.0);
        let rad = th.radius(14.0);

        // the left square: rings while listening, the cover once found
        let (title, sub): (String, String);
        let mut chips: Vec<(u64, &str, String, Tone, String)> = Vec::new();
        match &state {
            FindState::Listening(p) => {
                // the rings ripple out of the middle; louder sound, brighter rings (a few steps, not every frame)
                let step = (p.level.clamp(0.0, 1.0) * 4.0).round() as f32 / 4.0;
                let pen = accent.a(0.376 + step * 0.62);
                let age = (ui.st.time - self.find_since) as f32;
                for i in 0..3 {
                    let (scale, light) = if ui.st.reduce_motion {
                        (0.7 + i as f32 * 0.15, 0.5 - i as f32 * 0.15)
                    } else {
                        let at = age - i as f32 * 0.6;
                        if at < 0.0 {
                            continue;
                        }
                        let u = (at / 1.8).fract();
                        (0.42 + 0.58 * ease_out_cubic(u), if u < 0.139 { 0.85 * u / 0.139 } else { 0.85 * (1.0 - ease_in_cubic((u - 0.139) / 0.861)) })
                    };
                    ui.cv.push_alpha(light);
                    if th.is_neon() {
                        ui.cv.stroke_rrect(art.scaled(scale), 0.0, pen, 1.6);
                    } else {
                        ui.cv.stroke_circle(art.center(), 32.0 * scale - 0.8, pen, &Stroke::new(1.6));
                    }
                    ui.cv.pop();
                }
                if !ui.st.reduce_motion {
                    ui.animate();
                }
                let beat = if ui.st.reduce_motion { 1.0 } else { 0.72 + 0.28 * ((ui.st.time * 6.0).sin() as f32) };
                ui.cv.text("\u{E8D6}", art, &TextStyle::icon(20.0, accent.mix(th.ink, 0.35).fade(beat)));
                title = t("Listening…");
                sub = match (p.source, p.seconds >= 1.0) {
                    (Source::Pc, false) => t("Hearing your PC"),
                    (Source::Mic, false) => t("Nothing playing here: listening to the room"),
                    (Source::Pc, true) => format!("{} · {:.0}s", t("Hearing your PC"), p.seconds),
                    (Source::Mic, true) => format!("{} · {:.0}s", t("Hearing the room (mic)"), p.seconds),
                };
            }
            FindState::Found(m) => {
                self.find_cover(ui, m.cover_url.as_deref());
                let resp = ui.interact(id("music.find.art"), art);
                if resp.hovered && !m.url.is_empty() {
                    ui.cursor(pixo_ui::Cursor::Hand);
                    ui.tip(&resp, art, &t("Open it in Shazam"));
                }
                if resp.clicked && !m.url.is_empty() {
                    sys::open(&m.url);
                }
                match &self.find_img {
                    Some(img) => {
                        // the cover springs in
                        let k = ui.tween(id("music.find.cover"), 1.0, 0.52, Ease::Spring(0.6));
                        ui.cv.push_alpha(k.clamp(0.0, 1.0));
                        ui.cv.image(img, art.scaled(0.84 + 0.16 * k), rad, 1.0, Fit::Cover);
                        ui.cv.pop();
                    }
                    None => {
                        fill_shape(ui, th, art, rad, accent.a(0.16));
                        ui.cv.text("\u{E8D6}", art, &TextStyle::icon(22.0, accent.mix(th.ink, 0.35)));
                    }
                }
                title = m.title.clone();
                sub = logic::found_sub(&m.title, &m.artist, m.album.as_deref());
                if !m.url.is_empty() || self.demo.is_some() {
                    chips.push((0, "\u{E8A7}", "Shazam".into(), Tone::Selected, String::new()));
                }
                chips.push((1, "\u{E714}", "YouTube".into(), Tone::Plain, String::new()));
                chips.push((2, "\u{E8D6}", "Spotify".into(), Tone::Plain, String::new()));
                chips.push((3, "\u{E8C8}", String::new(), Tone::Plain, t("Copy the title")));
            }
            FindState::NotFound(source) => {
                fill_shape(ui, th, art, rad, th.ink.a(0.06));
                ui.cv.text("\u{E8D6}", art, &TextStyle::icon(22.0, th.dim));
                title = t("Couldn't catch that song");
                sub = if *source == Source::Mic { t("Bring it closer to the sound, then try again") } else { t("Let it play a little more, then try again") };
                chips.push((9, "\u{E72C}", t("Try again"), Tone::Selected, String::new()));
            }
            FindState::Failed(why) => {
                fill_shape(ui, th, art, rad, th.ink.a(0.06));
                ui.cv.text("\u{E8D6}", art, &TextStyle::icon(22.0, th.dim));
                title = t(why);
                sub = t("Try again in a moment");
                chips.push((9, "\u{E72C}", t("Try again"), Tone::Selected, String::new()));
            }
            FindState::Idle => return,
        }

        // the words, and what can be done with the answer
        let words = rect(art.right() + 14.0, card.y, card.right() - art.right() - 14.0 - 28.0, card.h);
        let block = if chips.is_empty() { 36.0 } else { 66.0 };
        let top = (words.cy() - block / 2.0).round();
        let a = ui.tween(id("music.find.words"), 1.0, 0.22, Ease::OutCubic);
        ui.push_alpha(a);
        Self::hint_line(ui, "music.find.title", &title, rect(words.x, top, words.w, 19.0), &th.text(14.0).semibold().trim());
        Self::hint_line(ui, "music.find.sub", &sub, rect(words.x, top + 20.0, words.w, 16.0), &TextStyle::new(12.0, th.dim).font(th.font_body).trim());
        let mut x = words.x;
        let mut act = None;
        for (i, (n, glyph, text, tone, tip)) in chips.iter().enumerate() {
            let w = if text.is_empty() { 26.0 } else { (ui.cv.measure(text, &th.text(11.5), f32::INFINITY).w + 32.0).ceil() };
            let c = rect(x, top + 42.0, w, 24.0);
            x += w + 5.0;
            // each comes in a moment after the one before
            let pop = ui.tween_from(mix(mix(id("music.find.chip"), self.find_seen as u64), i as u64), 0.0, 1.0, 0.42, 0.06 + i as f32 * 0.045, Ease::Spring(0.6));
            ui.push_alpha(pop.clamp(0.0, 1.0));
            ui.push_zoom(0.92 + 0.08 * pop, c.center());
            let resp = chip(ui, th, mix(id("music.find.act"), *n), c, glyph, text, *tone);
            ui.pop();
            ui.pop();
            ui.tip(&resp, c, tip);
            if resp.clicked {
                act = Some(*n);
            }
        }
        ui.pop();

        let close = rect(card.right() - 24.0, card.y - 2.0, 26.0, 26.0);
        let label = if now == 1 { t("Stop listening") } else { t("Close") };
        if Self::button(ui, th, id("music.find.close"), close, "\u{E711}", 10.0, th.dim, &label, true).clicked || ui.take_key(pixo_ui::vk::ESCAPE, false, false) {
            self.find_close();
            return;
        }

        let FindState::Found(m) = &state else {
            if act.is_some() {
                self.find_start();
            }
            return;
        };
        let Some(n) = act else { return };
        pixo_sound::play("Tap");
        let q = format!("{} {}", m.title, m.artist);
        match n {
            0 => sys::open(&m.url),
            1 => sys::open(&format!("https://www.youtube.com/results?search_query={}", pixo_core::http::url_encode(&q))),
            2 => {
                cx.cmds.push(pixo_kit::Cmd::PlaySpotify { title: m.title.clone(), artist: m.artist.clone() });
                cx.cmds.push(pixo_kit::Cmd::Close);
            }
            _ => self.copy(ui, &format!("{} - {}", m.title, m.artist), "Title copied"),
        }
    }
}
