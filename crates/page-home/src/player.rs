//! Home's top row: what's playing (the cover as a record, title, progress, the buttons), the call card that takes
//! its place while you're on a call, the dots that say there's another card, and the "what's this song?" card.

use std::sync::Arc;
use std::time::Duration;

use pixo_core::loc::t;
use pixo_kit::theme::{NEON_CYAN, NEON_YELLOW};
use pixo_kit::{accent_fill, circle_button, press_scale, slider, sys, Cmd, Cx, SliderLook, Theme};
use pixo_media::songid::{CoverRequest, CoverUpdate, FindState, SongMatch, Source};
use pixo_ui::{argb, id, mix, pt, rect, rgb, stop, Color, Cursor, Ease, Fit, Id, Image, Paint, Rect, Response, Stroke, TextStyle, Ui};

use crate::looks::{level_slider, Look};
use crate::{words, Card, HomeEvent, HomePage};

const PLAY: &str = "M7,4.5 L19.5,12 L7,19.5 Z";
const PAUSE: &str = "M6,4 L10,4 L10,20 L6,20 Z M14,4 L18,4 L18,20 L14,20 Z";
const PREV: &str = "M21,6 L12.5,12 L21,18 Z M12,6 L3.5,12 L12,18 Z";
const NEXT: &str = "M3,6 L11.5,12 L3,18 Z M12,6 L20.5,12 L12,18 Z";
const SONG_ID: &str = "M3,10 L3,14 M7.5,6.5 L7.5,17.5 M12,3 L12,21 M16.5,7.5 L16.5,16.5 M21,10.5 L21,13.5";

/// A picture made from bytes once, remade when its serial changes.
#[derive(Default)]
pub(crate) struct Pic {
    serial: u64,
    img: Option<Image>,
}

impl Pic {
    pub(crate) fn get(&mut self, ui: &Ui, serial: u64, bytes: Option<&[u8]>) -> Option<&Image> {
        if self.serial != serial || (self.img.is_none() && serial == 0 && bytes.is_some()) {
            self.serial = serial;
            self.img = bytes.and_then(|b| ui.cv.g.image_from_bytes(b, 256));
        }
        if bytes.is_none() {
            self.img = None;
        }
        self.img.as_ref()
    }
}

/// The "what's this song?" card's own state.
#[derive(Default)]
pub(crate) struct Song {
    /// The card is up (it stays after an answer until closed).
    pub shown: bool,
    /// A state to show without a finder (screenshots).
    pub sample: Option<FindState>,
    pub cover: CoverRequest,
    pub pic: Option<Image>,
    last_source: Source,
    last_state: u8,
}

/// A round button holding a drawn icon. `filled`: stroke-free shapes (play, skip); else a line drawing.
fn path_button(ui: &mut Ui, th: &Theme, bid: Id, r: Rect, d: &str, icon_w: f32, color: Color, enabled: bool, lines: bool) -> Response {
    ui.push_disabled(!enabled);
    ui.push_alpha(if enabled { 1.0 } else { 0.38 });
    let resp = circle_button(ui, th, bid, r, "", 0.0);
    let k = press_scale(ui, bid, resp.held || resp.pressed, 0.86);
    let into = Rect::centered(r.center(), icon_w * k, icon_w * k);
    let paint = Paint::Solid(color);
    if lines {
        ui.cv.fit_path(d, into, None, Some((&paint, &Stroke::round(2.2))));
    } else {
        ui.cv.fit_path(d, into, Some(&paint), Some((&paint, &Stroke::round(1.4))));
    }
    ui.pop();
    ui.pop();
    resp
}

fn chip_width(ui: &Ui, th: &Theme, text: Option<&str>) -> f32 {
    match text {
        Some(s) => (ui.cv.measure(s, &th.text(11.0), f32::INFINITY).w + 6.0 + 10.0 + 5.0 + 7.0).ceil(),
        None => 26.0,
    }
}

/// A small action under a found song: an icon, maybe a word. 24 high.
fn chip(ui: &mut Ui, th: &Theme, cid: Id, r: Rect, glyph: &str, text: Option<&str>, strong: bool, tip: &str) -> bool {
    let resp = ui.interact(cid, r);
    if resp.hovered {
        ui.cursor(Cursor::Hand);
    }
    let hot = ui.feedback(mix(cid, 1), &resp, 0.78);
    let acc = th.accent;
    let ink = if strong { acc.mix(Color::WHITE, 0.35) } else { th.ink.fade(0.88) };
    pixo_kit::faded_surface(ui, r, th.pills.unwrap_or(acc), if strong { 0.22 + 0.16 * hot } else { 0.05 + 0.1 * hot }, strong);
    match text {
        Some(s) => {
            ui.cv.text(glyph, rect(r.x + 6.0, r.y + 0.5, 11.0, r.h), &TextStyle::icon(10.0, ink));
            ui.cv.text(s, rect(r.x + 22.0, r.y, r.w - 28.0, r.h), &th.text(11.0).color(ink).middle());
        }
        None => {
            ui.cv.text(glyph, r, &TextStyle::icon(10.0, ink));
        }
    }
    ui.tip(&resp, r, tip);
    resp.clicked
}

impl HomePage {
    /// The cards on Home: the call (when there is one), then every player.
    pub(crate) fn deck(&self) -> Vec<Card> {
        let mut d: Vec<Card> = self.feed.call.iter().map(|_| Card::Call).collect();
        d.extend(self.s.media.players.iter().map(|p| Card::Player(p.id)));
        if !d.iter().any(|c| matches!(c, Card::Player(_))) && self.s.media.has_session() {
            d.push(Card::Player(self.s.media.current.unwrap_or(0)));
        }
        d
    }

    /// The call card is the one in front.
    pub(crate) fn call_in_front(&self) -> bool {
        self.feed.call.is_some() && !(self.card_media && self.s.media.has_session())
    }

    pub(crate) fn front(&self, deck: &[Card]) -> usize {
        if self.call_in_front() {
            return deck.iter().position(|c| *c == Card::Call).unwrap_or(0);
        }
        let cur = self.s.media.current.unwrap_or(0);
        deck.iter().position(|c| *c == Card::Player(cur)).or_else(|| deck.iter().position(|c| matches!(c, Card::Player(_)))).unwrap_or(0)
    }

    /// The next (+1) or previous (−1) card comes to the front.
    pub(crate) fn step_card(&mut self, dir: i32, now: f64) {
        let deck = self.deck();
        if deck.len() < 2 {
            return;
        }
        let at = (self.front(&deck) as i32 + dir).rem_euclid(deck.len() as i32) as usize;
        match deck[at] {
            Card::Call => self.card_media = false,
            Card::Player(pid) => {
                self.card_media = true;
                if let Some(s) = &self.svc {
                    s.media.select(pid);
                } else {
                    Arc::make_mut(&mut self.s.media).current = Some(pid);
                }
            }
        }
        self.flip = (now, dir as f32);
        self.events.push(HomeEvent::Pinned(deck[at]));
        pixo_sound::play("Pick");
    }

    /// The top row, whichever card is in front. `row` is 396 × 64.
    pub(crate) fn draw_cards(&mut self, ui: &mut Ui, cx: &mut Cx, row: Rect) {
        let now = ui.st.time;
        let deck = self.deck();
        // the wheel or a vertical drag on the card flips to the next one
        let back = ui.interact(id("home.card"), row);
        if deck.len() >= 2 {
            if back.held && back.drag_total.y.abs() >= 14.0 && back.drag_total.y.abs() > back.drag_total.x.abs() * 1.3 && now - self.flip.0 > 0.4 {
                self.step_card(if back.drag_total.y < 0.0 { 1 } else { -1 }, now);
            }
            self.draw_dots(ui, cx.th, row, &deck);
        }
        // the card that came to the front rises in on a spring
        let age = (now - self.flip.0) as f32;
        let (mut dy, mut alpha) = (0.0, 1.0);
        if age < 0.63 && !ui.st.reduce_motion {
            let p = ((age - 0.07) / 0.56).clamp(0.0, 1.0);
            dy = 22.0 * self.flip.1 * (1.0 - Ease::Spring(0.62).at(p));
            alpha = ((age - 0.07) / 0.22).clamp(0.0, 1.0);
            ui.animate();
        }
        ui.push_offset(0.0, dy);
        ui.push_alpha(alpha);
        let song_up = self.song.shown || self.song.sample.is_some();
        if song_up {
            self.draw_song(ui, cx, row);
        } else if self.call_in_front() {
            self.draw_call(ui, cx, row);
        } else {
            self.draw_media(ui, cx, row);
        }
        ui.pop();
        ui.pop();

        // Volume and seek consume the wheel first. Only unused input flips the deck.
        if deck.len() >= 2 {
            let w = ui.wheel_over(row);
            if w != 0.0 && now - self.flip.0 > 0.2 {
                self.step_card(if w < 0.0 { 1 } else { -1 }, now);
                ui.animate();
            }
        }
    }

    fn draw_dots(&mut self, ui: &mut Ui, th: &Theme, row: Rect, deck: &[Card]) {
        let n = deck.len().min(6);
        let front = self.front(deck).min(n - 1);
        let hs: Vec<f32> = (0..n).map(|i| ui.tween(mix(id("home.dot"), i as u64), if i == front { 14.0 } else { 4.0 }, 0.28, Ease::OutCubic)).collect();
        let total: f32 = hs.iter().sum::<f32>() + 3.0 * (n as f32 - 1.0);
        let mut y = row.cy() - total / 2.0;
        for (i, h) in hs.iter().enumerate() {
            let c = if i != front {
                th.ink.a(0.33)
            } else if deck[i] == Card::Call {
                th.c(if self.feed.call.as_ref().is_some_and(|c| c.muted) { sys::RED } else { sys::GREEN })
            } else {
                self.song_color(th)
            };
            ui.cv.fill_rrect(rect(row.x - 12.0, y, 4.0, *h), if th.is_neon() { 0.0 } else { 2.0 }, c);
            y += h + 3.0;
        }
    }

    /// The cover's own colour when it has one, else the theme's accent.
    pub(crate) fn song_color(&self, th: &Theme) -> Color {
        let a = self.s.media.art_info.accent;
        if self.s.media.art.is_some() && a != [255, 255, 255] && !th.quiet && !th.is_neon() {
            Color::rgba(a[0] as f32 / 255.0, a[1] as f32 / 255.0, a[2] as f32 / 255.0, 1.0)
        } else {
            th.accent
        }
    }

    // ───────────────────────────── now playing ─────────────────────────────

    fn draw_media(&mut self, ui: &mut Ui, cx: &mut Cx, row: Rect) {
        let th = cx.th;
        let neon = th.is_neon();
        let m = self.s.media.clone();
        let has = m.has_session();
        let (title, artist) = words::now_playing(&m);
        let live = m.playing && cx.current && self.shown && !self.feed.eco && !ui.st.reduce_motion;

        // the cover, as a record
        let art = rect(row.x, row.y, 64.0, 64.0);
        self.draw_record(ui, th, art, has, m.playing, live);
        let art_resp = ui.interact(mix(id("home.art"), m.track_serial), art);

        // the buttons on the right
        let (w_id, w_skip, w_play, gap) = if neon { (34.0, 34.0, 44.0, 0.0) } else { (34.0, 32.0, 40.0, 0.0) };
        let cw = w_id + w_skip * 2.0 + w_play + gap;
        let app_vol = self.app_vol_now(ui.st.time).filter(|_| has);
        let controls = rect(row.right() - cw, row.y + if app_vol.is_some() { 1.0 } else { 12.0 }, cw, 40.0);
        if !neon {
            ui.cv.fill_rrect(controls, pixo_kit::control_radius(th, controls), th.ink.a(0.063));
        }
        let mut x = controls.x;
        let finder_on = self.finding();
        let ink = th.ink;
        let r_id = rect(x + if neon { 0.0 } else { 3.0 }, controls.cy() - 15.0, 30.0, 30.0);
        let song = path_button(ui, th, id("home.songid"), r_id, SONG_ID, 14.0, if finder_on { th.accent.mix(Color::WHITE, 0.3) } else { ink }, true, true);
        ui.tip(&song, r_id, &t(if finder_on { "Stop listening" } else { "What's this song?" }));
        if song.clicked {
            self.toggle_song_find();
        }
        x += w_id;
        let r_prev = rect(x, controls.cy() - w_skip / 2.0, w_skip, w_skip);
        let prev = path_button(ui, th, mix(id("home.prev"), m.track_serial), r_prev, PREV, 17.0, ink, has && m.can_previous, false);
        ui.tip(&prev, r_prev, &t("Previous track"));
        x += w_skip;
        let r_play = rect(x + (w_play - 40.0) / 2.0, controls.y, 40.0, 40.0);
        let play = {
            ui.push_disabled(!has);
            let resp = ui.interact(mix(id("home.play"), m.track_serial), r_play);
            if resp.hovered {
                ui.cursor(Cursor::Hand);
            }
            let k = press_scale(ui, mix(id("home.play"), m.track_serial), resp.held || resp.pressed, 0.9);
            let hover = ui.feedback(id("home.play.h"), &resp, 0.78);
            let d = if neon { 38.0 } else { 34.0 };
            let disc = Rect::centered(r_play.center(), d * k, d * k);
            let (fill, icon) = if neon {
                (th.ink.a(0.14 + 0.06 * hover), th.ink)
            } else if has {
                (th.accent.mix(Color::WHITE, 0.78 + 0.1 * hover), rgb(0x0F1014))
            } else {
                (th.ink.a(0.14), th.ink)
            };
            ui.cv.fill_oval(disc, fill);
            let iw = if neon { 15.0 } else { 12.0 } * k;
            let p = Paint::Solid(icon);
            if m.playing {
                ui.cv.fit_path(PAUSE, Rect::centered(disc.center(), iw, iw * 1.2), Some(&p), Some((&p, &Stroke::round(1.4))));
            } else {
                ui.cv.fit_path(PLAY, Rect::centered(pt(disc.cx() + 1.5, disc.cy()), iw, iw * 1.3), Some(&p), Some((&p, &Stroke::round(1.6))));
            }
            ui.pop();
            resp
        };
        ui.tip(&play, r_play, &t(if m.playing { "Pause" } else { "Play" }));
        x += w_play;
        let r_next = rect(x, controls.cy() - w_skip / 2.0, w_skip, w_skip);
        let next = path_button(ui, th, mix(id("home.next"), m.track_serial), r_next, NEXT, 17.0, ink, has && m.can_next, false);
        ui.tip(&next, r_next, &t("Next track"));
        if play.clicked {
            if let Some(s) = &self.svc {
                s.media.toggle_play_pause();
            } else {
                Arc::make_mut(&mut self.s.media).playing = !m.playing;
            }
        }
        if let Some(s) = &self.svc {
            if next.clicked {
                s.media.next();
            }
            if prev.clicked {
                s.media.previous();
            }
        }

        // the volume of just the app that's playing
        if let Some(mut v) = app_vol {
            let r = rect(controls.x, controls.bottom() + 2.0, cw, 20.0);
            ui.cv.text(words::level_glyph(v), rect(r.x, r.y, 18.0, 20.0), &TextStyle::icon(11.0, th.dim));
            let volume_id = mix(id("home.appvol"), self.s.app_volume.as_ref().map_or(0, |a| id(&a.0)));
            let s = level_slider(ui, th, volume_id, rect(r.x + 22.0, r.y, r.w - 26.0, 20.0), &mut v, Look::Dots, 6.0);
            if s.changed {
                self.set_app_volume(v, ui.st.time);
            }
        }

        // the words, and the song's bar
        let tx = art.right() + 12.0;
        let tw = (controls.x - 12.0 - tx).max(40.0);
        let (ts, as_) = if neon { (16.0, 12.0) } else { (15.0, 11.5) };
        let timeline = has && !m.duration.is_zero();
        let wrap = !has && !neon;
        let (th_h, a_h, p_h) = ((ts * 1.34f32).ceil(), if wrap { 31.0 } else { (as_ * 1.36f32).ceil() }, if timeline { 20.0 + if neon { 4.0 } else { 2.0 } } else { 0.0 });
        let mut y = (row.cy() - (th_h + 1.0 + a_h + p_h) / 2.0).round();
        let t_rect = rect(tx, y, tw, th_h);
        let title_resp = ui.interact(mix(id("home.title"), m.track_serial), t_rect);
        ui.cv.text(&title, t_rect, &th.title(ts).color(th.ink.fade(if has || neon { 1.0 } else { 0.83 })).middle().trim());
        if has && !m.title.is_empty() {
            ui.tip(&title_resp, t_rect, &m.title);
        }
        y += th_h + 1.0;
        let mut a_st = th.text_dim(as_).trim();
        if wrap {
            a_st = a_st.wrap().max_lines(2).line_height(15.0);
        }
        ui.cv.text(&artist, rect(tx, y, tw, a_h), &a_st);
        y += a_h;
        if has && (art_resp.hovered || title_resp.hovered) {
            ui.cursor(Cursor::Hand);
        }
        if has && (art_resp.clicked || title_resp.clicked) {
            // the player itself comes to the front (the app, or the browser tab), and the notch steps aside
            if let Some(s) = &self.svc {
                if !s.media.focus_tab() {
                    crate::shell::open_player(&m.source_app, &m.exe);
                }
            }
            cx.cmds.push(Cmd::Close);
        }
        if timeline {
            y += p_h - 20.0;
            let total = m.duration.as_secs_f64();
            let pos = m.position_now().as_secs_f64();
            let shown = self.seek.unwrap_or_else(|| self.playhead.fraction(&m, pos, ui.st.time));
            let shown_secs = self.seek.map_or(pos, |v| v as f64 * total);
            let st = th.text_dim(11.0).tabular().middle();
            let (el, rem) = (words::clock(shown_secs), format!("-{}", words::clock(total - shown_secs)));
            let (ew, rw) = (ui.cv.measure(&el, &st, f32::INFINITY).w.ceil(), ui.cv.measure(&rem, &st, f32::INFINITY).w.ceil());
            ui.cv.text(&el, rect(tx, y, ew + 1.0, 20.0), &st);
            ui.cv.text(&rem, rect(tx + tw - rw - 1.0, y, rw + 1.0, 20.0), &st.right());
            let bar = rect(tx + ew + 8.0, y, (tw - ew - rw - 16.0).max(10.0), 20.0);
            let colourful = self.song_color(th) != th.accent;
            let fill = if colourful { Paint::Solid(self.song_color(th)) } else { accent_fill(th) };
            let mut v = shown.clamp(0.0, 1.0);
            ui.push_disabled(!m.can_seek); // a player that can't seek: the bar only shows
            let s = slider(ui, th, mix(id("home.progress"), m.track_serial), bar, &mut v, &fill, SliderLook::Wave, live);
            ui.pop();
            if s.dragging || s.changed {
                self.seek = Some(v);
            }
            if s.committed {
                self.playhead = Default::default();
                if let Some(svc) = &self.svc {
                    svc.media.seek(Duration::from_secs_f64(v as f64 * total));
                }
                self.seek = None;
            } else if !s.dragging {
                self.seek = None;
            }
            if m.playing && !live {
                ui.wake_in(1.0); // the numbers still tick while the wave rests
            }
        }
    }

    /// The album cover as a record: it turns while the music plays, a tonearm swings onto it, a glow in the
    /// album's colour pulses with the sound. Neon wears a dashed HUD ring turning the other way.
    fn draw_record(&mut self, ui: &mut Ui, th: &Theme, r: Rect, has: bool, playing: bool, live: bool) {
        let neon = th.is_neon();
        let c = r.center();
        let m = &self.s.media;
        let color = if has && m.art.is_some() { self.song_color(th) } else if neon { NEON_CYAN } else { th.dim.a(1.0) };
        // spin up when the music starts, slow to a stop at pause
        let speed = ui.spring_fine(id("home.disc.speed"), if has && playing && self.shown && !ui.st.reduce_motion { 1.0 } else { 0.0 }, 0.7, 1.0);
        if speed > 0.003 {
            self.disc_angle = (self.disc_angle + ui.st.dt * speed * 360.0 / 14.0) % 360.0;
            self.hud_angle = (self.hud_angle - ui.st.dt * speed * 360.0 / 30.0) % 360.0;
            if live || speed < 0.999 {
                ui.animate();
            } else {
                ui.wake_in(1.0 / 30.0);
            }
        }
        if !th.quiet {
            let mut level = 0.0;
            if live {
                let now = self.svc.as_ref().and_then(|s| s.audio.peaks()).map(|(l, r)| l.max(r).sqrt()).unwrap_or(0.0);
                self.beat += (now - self.beat) * if now > self.beat { 0.6 } else { 0.18 };
                level = self.beat;
            }
            let k = 44.0 * (1.0 + 0.09 * level);
            ui.cv.push_alpha(if live { 0.5 + 0.5 * level } else { 0.7 });
            ui.cv.fill_oval(Rect::centered(c, k * 2.0, k * 2.0), Paint::radial(&[stop(0.52, color.a(0.0)), stop(0.62, color.a(0.4)), stop(0.78, color.a(0.13)), stop(1.0, color.a(0.0))]));
            ui.cv.pop();
        }
        // the ring and its tick
        ui.cv.push_rotate(self.hud_angle, c);
        if neon {
            ui.cv.stroke_circle(c, 31.4, NEON_CYAN.a(0.55), &Stroke::new(1.2).dash(&[5.0, 3.0], 0.0));
        } else {
            ui.cv.stroke_circle(c, 31.4, color.a(0.44), &Stroke::new(1.2));
        }
        ui.cv.stroke_path("M 52.2,7.95 A 31.4,31.4 0 0 1 61.5,21.26", r.pos(), 1.0, if neon { NEON_YELLOW } else { th.ink.a(0.82) }, &Stroke::new(2.2));
        ui.cv.pop();
        // the record
        let disc = Rect::centered(c, 54.0, 54.0);
        ui.cv.fill_oval(disc, rgb(0x0A0F14));
        let serial = m.art_serial;
        let bytes = m.art.clone().filter(|_| has);
        if let Some(img) = self.art.get(ui, serial, bytes.as_deref().map(|b| b.as_slice())).cloned() {
            ui.cv.push_rotate(self.disc_angle, c);
            ui.cv.image_oval(&img, disc, 1.0);
            ui.cv.pop();
        }
        for (d, a) in [(54.0, 0.19), (44.0, 0.13), (34.0, 0.11)] {
            ui.cv.stroke_circle(c, d / 2.0 - 0.5, Color::BLACK.a(a), &Stroke::new(1.0));
        }
        // the light stays put while the record turns under it
        ui.cv.fill_oval(disc, Paint::diagonal(&[stop(0.0, argb(0x30FFFFFF)), stop(0.42, argb(0x00FFFFFF)), stop(0.62, argb(0x00FFFFFF)), stop(1.0, argb(0x16FFFFFF))]));
        ui.cv.fill_circle(c, 6.0, rgb(0x05080C));
        ui.cv.stroke_circle(c, 5.4, if neon { NEON_CYAN.a(0.69) } else { Color::WHITE.a(0.31) }, &Stroke::new(1.2));
        ui.cv.fill_circle(c, 1.75, if neon { NEON_YELLOW } else { rgb(0xE8E8EC) });
        // the tonearm: from its pivot at the top right, down onto the record
        let arm = ui.tween(id("home.disc.arm"), if has && playing { 0.0 } else { -30.0 }, 0.52, Ease::OutBack(0.17));
        let o = r.pos();
        ui.cv.push_rotate(arm, pt(o.x + 58.0, o.y + 5.0));
        let (line, head, pivot, pivot_edge) = if neon { (NEON_CYAN.a(0.88), NEON_YELLOW, rgb(0x05080C), NEON_CYAN) } else { (rgb(0xC9CDD6), rgb(0xE8E8EC), rgb(0x3A3C42), rgb(0xC9CDD6)) };
        ui.cv.stroke_path("M 58,5 L 57,20 L 47,37", o, 1.0, line, &Stroke::round(1.8));
        ui.cv.push_rotate(35.0, pt(o.x + 46.75, o.y + 38.25));
        ui.cv.fill_rrect(rect(o.x + 44.5, o.y + 35.0, 4.5, 6.5), 1.0, head);
        ui.cv.pop();
        ui.cv.fill_circle(pt(o.x + 58.0, o.y + 5.0), 3.5, pivot);
        ui.cv.stroke_circle(pt(o.x + 58.0, o.y + 5.0), 3.0, pivot_edge, &Stroke::new(1.0));
        ui.cv.pop();
    }

    // ───────────────────────────── on a call ─────────────────────────────

    fn draw_call(&mut self, ui: &mut Ui, cx: &mut Cx, row: Rect) {
        let th = cx.th;
        let Some(call) = self.feed.call.clone() else { return };
        let color = th.c(if call.muted { sys::RED } else { sys::GREEN });
        // your voice moves the bars and the ring (30 steps a second, resting when it's quiet)
        let now = ui.st.time;
        if now - self.voice_at >= 1.0 / 30.0 {
            self.voice_at = now;
            let peak = if call.muted { 0.0 } else { self.svc.as_ref().and_then(|s| s.audio.mic_peak()).unwrap_or(call.voice) };
            self.voice += ((peak.sqrt() * 1.5).clamp(0.0, 1.0) - self.voice) * 0.35;
        }
        if self.svc.is_none() {
            self.voice = call.voice;
        }
        if self.svc.is_some() && !self.feed.eco && self.shown {
            ui.wake_in(if self.voice < 0.01 { 0.2 } else { 1.0 / 30.0 });
        }
        let art = rect(row.x, row.y, 64.0, 64.0);
        let rad = th.radius(14.0);
        ui.cv.fill_rrect(art, rad, th.c(rgb(0x1E1E21)));
        match self.call_pic.get(ui, call.icon_serial, call.icon.as_deref().map(|b| b.as_slice())).cloned() {
            Some(img) => ui.cv.image(&img, art, rad, 1.0, Fit::Cover),
            None => {
                ui.cv.text("\u{E717}", art, &TextStyle::icon(22.0, th.faint));
            }
        }
        ui.cv.stroke_rrect(art.inset(-2.0), if th.is_neon() { 0.0 } else { rad + 2.0 }, color.a(0.3 + 0.7 * self.voice), 2.0);

        let mute = rect(row.right() - 84.0, row.cy() - 21.0, 42.0, 42.0);
        let back = rect(row.right() - 36.0, row.cy() - 18.0, 36.0, 36.0);
        let tx = art.right() + 12.0;
        let tw = mute.x - 12.0 - tx;
        let y = row.y + 4.0;
        ui.cv.text(&call.name, rect(tx, y, tw, 19.0), &th.title(14.0).middle().trim());
        ui.cv.fill_circle(pt(tx + 3.5, y + 29.0), 3.5, color);
        let sub = format!("{} · {}", t(if call.muted { "Muted" } else { "On a call" }), words::timer(call.seconds));
        ui.cv.text(&sub, rect(tx + 13.0, y + 21.0, tw - 13.0, 16.0), &th.text_dim(12.0).tabular().middle().trim());
        // a little "spoken" waveform: centre bars tallest, each with its own wobble
        const BARS: usize = 14;
        for i in 0..BARS {
            let centre = 1.0 - (i as f32 - (BARS as f32 - 1.0) / 2.0).abs() / BARS as f32;
            let wob = 0.7 + 0.3 * ((now * (5.0 + i as f64 * 1.3) + i as f64).sin() as f32);
            let h = 14.0 * (0.18 + 0.82 * self.voice * centre * wob).clamp(0.0, 1.0);
            ui.cv.fill_rrect(rect(tx + i as f32 * 5.0, y + 45.0 + (14.0 - h) / 2.0, 3.0, h.max(2.0)), if th.is_neon() { 0.0 } else { 1.5 }, color);
        }
        // mute, and back to the call
        let resp = ui.interact(id("home.call.mute"), mute);
        if resp.hovered {
            ui.cursor(Cursor::Hand);
        }
        let k = press_scale(ui, id("home.call.mute"), resp.held || resp.pressed, 0.88);
        let disc = Rect::centered(mute.center(), 42.0 * k, 42.0 * k);
        if call.muted {
            pixo_kit::fill_shape(ui, th, disc, 21.0, th.c(sys::RED));
        } else {
            pixo_kit::fill_shape(ui, th, disc, 21.0, &th.tile);
        }
        ui.cv.text(if call.muted { "\u{F781}" } else { "\u{E720}" }, disc, &TextStyle::icon(16.0, if call.muted { Color::BLACK } else { th.ink }));
        ui.tip(&resp, mute, &t(if call.muted { "Unmute the call" } else { "Mute the call (the notch still hears you)" }));
        if resp.clicked {
            self.events.push(HomeEvent::CallMute);
        }
        let b = circle_button(ui, th, id("home.call.back"), back, "\u{E8A7}", 14.0);
        ui.tip(&b, back, &t("Back to the call"));
        if b.clicked {
            self.events.push(HomeEvent::CallBack);
        }
    }

    // ───────────────────────────── what's this song? ─────────────────────────────

    pub(crate) fn find_state(&self) -> FindState {
        match (&self.song.sample, &self.finder) {
            (Some(s), _) => s.clone(),
            (None, Some(f)) => f.state(),
            _ => FindState::Idle,
        }
    }

    pub(crate) fn finding(&self) -> bool {
        matches!(self.find_state(), FindState::Listening(_))
    }

    fn toggle_song_find(&mut self) {
        if self.finding() {
            self.close_song();
        } else if let Some(f) = &self.finder {
            f.start(true);
            self.song.shown = true;
            self.song.last_state = 0;
            pixo_sound::play("On");
        }
    }

    pub(crate) fn close_song(&mut self) {
        if let Some(f) = &self.finder {
            f.cancel();
        }
        self.song.shown = false;
        self.song.sample = None;
        self.song.cover = CoverRequest::default();
        self.song.pic = None;
    }

    fn draw_song(&mut self, ui: &mut Ui, cx: &mut Cx, row: Rect) {
        let th = cx.th;
        let state = self.find_state();
        let acc = th.accent;
        let art = rect(row.x, row.y, 64.0, 64.0);
        let tx = art.right() + 14.0;
        let close = rect(row.right() - 20.0, row.y - 4.0, 26.0, 26.0);
        let tw = close.x - 8.0 - tx;
        // one sound per outcome
        let code = match &state {
            FindState::Found(_) => 2,
            FindState::NotFound(_) | FindState::Failed(_) => 3,
            _ => 1,
        };
        if code != self.song.last_state && self.song.sample.is_none() {
            if self.song.last_state != 0 || code != 1 {
                pixo_sound::play(if code == 2 { "Done" } else if code == 3 { "Oops" } else { "Tap" });
            }
            self.song.last_state = code;
        }
        let (title, sub): (String, String);
        let mut chips: Vec<(&str, Option<String>, bool, String, u8)> = Vec::new();
        match &state {
            FindState::Idle => {
                self.song.shown = false;
                return;
            }
            FindState::Listening(p) => {
                self.song.last_source = p.source;
                // rings ripple out while it listens; louder sound, brighter rings
                let level = ((p.level as f32).clamp(0.0, 1.0) * 4.0).round() / 4.0;
                for i in 0..3 {
                    let ph = (((ui.st.time - i as f64 * 0.6) / 1.8).rem_euclid(1.0)) as f32;
                    let (scale, o) = if ui.st.reduce_motion { (0.7 + i as f32 * 0.15, 0.5 - i as f32 * 0.15) } else { (0.42 + 0.58 * Ease::OutCubic.at(ph), if ph < 0.14 { 0.85 * ph / 0.14 } else { 0.85 * (1.0 - Ease::InCubic.at((ph - 0.14) / 0.86)) }) };
                    ui.cv.stroke_circle(art.center(), 32.0 * scale, acc.a((0.38 + 0.62 * level) * o), &Stroke::new(1.6));
                }
                if !ui.st.reduce_motion {
                    ui.animate();
                }
                let p_ink = Paint::Solid(th.ink);
                ui.cv.fit_path(SONG_ID, Rect::centered(art.center(), 20.0, 20.0), None, Some((&p_ink, &Stroke::round(2.2))));
                title = t("Listening…");
                sub = if p.seconds >= 1.0 {
                    format!("{} · {:.0}s", t(if p.source == Source::Pc { "Hearing your PC" } else { "Hearing the room (mic)" }), p.seconds)
                } else {
                    t(if p.source == Source::Pc { "Hearing your PC" } else { "Nothing playing here: listening to the room" })
                };
            }
            FindState::Found(m) => {
                let m: &SongMatch = m;
                if self.svc.is_some() {
                    match self.song.cover.poll(m.cover_url.as_deref(), &self.wake) {
                        CoverUpdate::Clear => self.song.pic = None,
                        CoverUpdate::Ready(bytes) => self.song.pic = ui.cv.g.image_from_bytes(&bytes, 256),
                        CoverUpdate::Unchanged => {}
                    }
                }
                let rad = th.radius(14.0);
                ui.cv.fill_rrect(art, rad, th.c(rgb(0x1E1E21)));
                match self.song.pic.as_ref() {
                    Some(img) => ui.cv.image(img, art, rad, 1.0, Fit::Cover),
                    None => {
                        ui.cv.text("\u{E8D6}", art, &TextStyle::icon(22.0, th.faint));
                    }
                }
                let cover = ui.interact(id("home.song.cover"), art);
                if cover.hovered {
                    ui.cursor(Cursor::Hand);
                }
                ui.tip(&cover, art, &t("Open it in Shazam"));
                if cover.clicked && m.url.starts_with("https://") {
                    crate::shell::launch(&m.url);
                    cx.cmds.push(Cmd::Close);
                }
                title = m.title.clone();
                sub = match m.album.as_deref().filter(|a| !a.is_empty() && !a.eq_ignore_ascii_case(&m.title)) {
                    Some(a) => format!("{} · {a}", m.artist),
                    None => m.artist.clone(),
                };
                chips.push(("\u{E8A7}", Some("Shazam".into()), true, String::new(), 0));
                chips.push(("\u{E714}", Some("YouTube".into()), false, String::new(), 1));
                chips.push(("\u{E8D6}", Some("Spotify".into()), false, String::new(), 2));
                chips.push(("\u{E8C8}", None, false, t("Copy the title"), 3));
                if self.feed.ai_chat {
                    chips.push(("\u{E8BD}", None, false, t("Ask the AI about it"), 4));
                }
            }
            FindState::NotFound(_) | FindState::Failed(_) => {
                ui.cv.text("\u{E8D6}", art, &TextStyle::icon(22.0, th.faint));
                (title, sub) = match &state {
                    FindState::Failed(msg) => (t(msg), t("Try again in a moment")),
                    _ => (t("Couldn't catch that song"), t(if self.song.last_source == Source::Mic { "Bring it closer to the sound, then try again" } else { "Let it play a little more, then try again" })),
                };
                chips.push(("\u{E72C}", Some(t("Try again")), true, String::new(), 5));
            }
        }
        let with_chips = !chips.is_empty();
        let y = row.y + if with_chips { 1.0 } else { 13.0 };
        let t_rect = rect(tx, y, tw, 19.0);
        let tr = ui.interact(id("home.song.title"), t_rect);
        ui.cv.text(&title, t_rect, &th.title(14.0).middle().trim());
        if matches!(state, FindState::Found(_)) {
            ui.tip(&tr, t_rect, &title);
        }
        ui.cv.text(&sub, rect(tx, y + 20.0, tw + 20.0, 16.0), &th.text_dim(12.0).middle().trim());
        let mut x = tx;
        let mut picked = None;
        for (i, (glyph, text, strong, tip, what)) in chips.iter().enumerate() {
            let w = chip_width(ui, th, text.as_deref());
            if x + w > row.right() {
                break;
            }
            // they arrive one after the other
            let a = ui.tween_from(mix(id("home.song.chip.in"), *what as u64), 0.0, 1.0, 0.2, 0.05 * i as f32, Ease::OutCubic);
            ui.push_alpha(a);
            if chip(ui, th, mix(id("home.song.chip"), *what as u64), rect(x, y + 39.0, w, 24.0), glyph, text.as_deref(), *strong, tip) {
                picked = Some(*what);
            }
            ui.pop();
            x += w + 4.0;
        }
        if let (Some(what), FindState::Found(m)) = (picked, &state) {
            pixo_sound::play("Tap");
            let q = pixo_core::http::url_encode(&format!("{} {}", m.title, m.artist));
            match what {
                0 if m.url.starts_with("https://") => crate::shell::launch(&m.url),
                0 => {}
                1 => crate::shell::launch(&format!("https://www.youtube.com/results?search_query={q}")),
                2 => cx.cmds.push(Cmd::PlaySpotify { title: m.title.clone(), artist: m.artist.clone() }),
                3 => {
                    self.events.push(HomeEvent::CopyText(format!("{} - {}", m.title, m.artist)));
                    pixo_sound::play("Copy");
                }
                _ => self.events.push(HomeEvent::AskAi(format!("Tell me about the song \"{}\" by {}: what it's about, when it came out, and similar songs I'd like.", m.title, m.artist))),
            }
            if what < 3 {
                cx.cmds.push(Cmd::Close);
            }
        } else if picked == Some(5) {
            if let Some(f) = &self.finder {
                f.start(true);
                self.song.last_state = 0;
            }
        }
        let c = ui.interact(id("home.song.close"), close);
        if c.hovered {
            ui.cursor(Cursor::Hand);
        }
        ui.cv.text("\u{E711}", close, &TextStyle::icon(10.0, if c.hovered { th.ink } else { th.dim }));
        ui.tip(&c, close, &t("Close"));
        if c.clicked {
            self.close_song();
        }
    }
}

#[cfg(test)]
mod wheel_tests {
    use super::*;
    use crate::{CallCard, HomeFeed, Sample};

    #[test]
    fn reduced_motion_stops_record_redraws_during_playback() {
        pixo_ui::win::init_com();
        let gfx = pixo_ui::Gfx::new(true).unwrap();
        let off = gfx.offscreen(96, 96, 1.).unwrap();
        let mut state = pixo_ui::UiState::default();
        let mut input = pixo_ui::Input::default();
        let mut page = HomePage::sample(Sample::Playing);
        page.shown = true;
        let th = Theme::for_key("original", 9);
        for frame in 1..=3 {
            let before = (page.disc_angle, page.hud_angle);
            state.reduce_motion = frame > 1;
            let mut ui = Ui::begin(off.begin(&gfx), &mut input, &mut state, frame as f64 / 60.);
            page.draw_record(&mut ui, &th, rect(16., 16., 64., 64.), true, true, frame == 1);
            assert_eq!(ui.st.animating, frame == 1);
            if frame > 1 { assert_eq!(before, (page.disc_angle, page.hud_angle)); }
            off.end(&gfx, ui.end()).unwrap();
        }
    }

    #[test]
    fn releasing_play_after_a_source_switch_never_pauses_the_new_player() {
        pixo_ui::win::init_com();
        let gfx = pixo_ui::Gfx::new(true).unwrap();
        let off = gfx.offscreen(396, 64, 1.).unwrap();
        let mut page = HomePage::sample(Sample::Playing);
        let mut cx = Cx {
            th: &Theme::for_key("original", 9),
            settings: &mut Default::default(),
            cmds: &mut Vec::new(),
            menu: &mut Default::default(),
            current: true,
        };
        let mut input = pixo_ui::Input::default();
        let mut state = pixo_ui::UiState::default();
        for frame in 0..6 {
            input.mouse_in = true;
            input.mouse = pt(341., 23.);
            input.pressed[0] = frame % 3 == 1;
            input.down[0] = input.pressed[0];
            input.released[0] = frame % 3 == 2;
            if frame == 2 {
                Arc::make_mut(&mut page.s.media).track_serial += 1;
            }
            let mut ui = Ui::begin(off.begin(&gfx), &mut input, &mut state, frame as f64 * 0.1);
            page.draw_media(&mut ui, &mut cx, rect(0., 0., 396., 64.));
            off.end(&gfx, ui.end()).unwrap();
            input.end_frame();
            assert_eq!(page.s.media.playing, frame < 5);
        }
    }

    #[test]
    fn wheel_adjusts_app_volume_before_flipping_cards() {
        pixo_ui::win::init_com();
        let gfx = pixo_ui::Gfx::new(true).unwrap();
        let off = gfx.offscreen(396, 64, 1.0).unwrap();
        let mut page = HomePage::sample(Sample::Playing);
        page.set_feed(HomeFeed { call: Some(CallCard::default()), ..Default::default() });
        page.card_media = true;
        let mut cx = Cx {
            th: &Theme::for_key("original", 9),
            settings: &mut Default::default(),
            cmds: &mut Vec::new(),
            menu: &mut Default::default(),
            current: true,
        };
        let mut input = pixo_ui::Input::default();
        let mut state = pixo_ui::UiState::default();
        let before = page.app_vol_now(1.0).unwrap();
        // Scroll over the app slider, then over the cover.
        for (now, mouse) in [(1.0, pt(350.0, 53.0)), (2.0, pt(32.0, 32.0))] {
            input.mouse_in = true;
            input.mouse = mouse;
            input.wheel = -1.0;
            let mut ui = Ui::begin(off.begin(&gfx), &mut input, &mut state, now);
            page.draw_cards(&mut ui, &mut cx, rect(0.0, 0.0, 396.0, 64.0));
            off.end(&gfx, ui.end()).unwrap();
            input.end_frame();
            if now == 1.0 {
                assert_eq!(page.app_vol_now(now), Some(before - 0.04));
                assert!(!page.call_in_front());
            }
        }
        assert!(page.call_in_front());
        assert_eq!(page.take_events(), vec![HomeEvent::Pinned(Card::Call)]);
    }
}
