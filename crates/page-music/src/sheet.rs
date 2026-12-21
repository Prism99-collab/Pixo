//! ⋯: everything else, in a sheet over the right side of the page; and the mixer (every app's own volume).

use pixo_core::loc::{fmt, t};
use pixo_kit::{capsule_shell, fill_shape, segment, slider, stroke_shape, switch, sys as hue, Cmd, Cx, SliderLook, Theme, Tone};
use pixo_media::lyrics;
use pixo_media::Snapshot;
use pixo_ui::{id, mix, rect, vk, Color, Id, Paint, Rect, Response, TextStyle, Ui, LEFT};

use crate::logic::{self, Sleep, View};
use crate::{lock, sys, MusicPage, Sheet, Words};

const ROW: f32 = 25.0;
const CHIP: f32 = 22.0;

/// How wide a chip is for its glyph and label.
fn chip_width(ui: &Ui, th: &Theme, glyph: &str, text: &str) -> f32 {
    let w = if text.is_empty() { 0.0 } else { ui.cv.measure(text, &th.text(11.5), f32::INFINITY).w };
    if text.is_empty() {
        return 26.0;
    }
    (if glyph.is_empty() { 9.0 } else { 23.0 } + w + 9.0).ceil()
}

/// A small button with an icon and a label, in the theme's control material.
pub(crate) fn chip(ui: &mut Ui, th: &Theme, cid: Id, r: Rect, glyph: &str, text: &str, tone: Tone) -> Response {
    let resp = capsule_shell(ui, th, cid, r, tone);
    let k = pixo_kit::press_scale(ui, cid, resp.held || resp.pressed, 0.96);
    ui.push_zoom(k, r.center());
    let filled = tone == Tone::Accent || tone == Tone::Selected && th.family != pixo_kit::Family::Plain;
    let ink = pixo_kit::capsule_ink(th, tone);
    let mut x = r.x + 9.0;
    if text.is_empty() {
        ui.cv.text(glyph, r, &TextStyle::icon(11.0, ink));
    } else if !glyph.is_empty() {
        ui.cv.text(glyph, rect(r.x + 7.0, r.y + 0.5, 12.0, r.h), &TextStyle::icon(10.5, if filled { ink } else { th.label }));
        x = r.x + 23.0;
    }
    if !text.is_empty() {
        ui.cv.text(text, rect(x, r.y, r.right() - x - 4.0, r.h), &TextStyle::new(11.5, ink).font(th.font_body).middle().trim());
    }
    ui.pop();
    resp
}

impl MusicPage {
    pub(crate) fn draw_sheet(&mut self, ui: &mut Ui, cx: &mut Cx, snap: &Snapshot, page: Rect, more: Rect) {
        let th = cx.th;
        let open = self.sheet != Sheet::Closed;
        if open {
            self.sheet_last = self.sheet;
        }
        let a = ui.fade(id("music.sheet"), open, 0.2);
        if a <= 0.01 {
            return;
        }
        let frame = rect(page.right() - 18.0 - 336.0, page.y + 3.0, 336.0, page.h - 46.0);
        ui.push_disabled(!open);
        ui.push_alpha(a);
        ui.push_offset(((1.0 - a) * 12.0).round(), 0.0);
        let rad = if th.is_neon() { 9.0 } else { th.radius(14.0) };
        ui.cv.glow_rrect(frame.offset(0.0, 4.0), rad, Color::BLACK.a(0.45), 9.0);
        // (opaque under it: the words must not show through in the translucent themes)
        if th.is_neon() {
            ui.cv.fill_rrect(frame, rad, th.sheet.a(1.));
            ui.cv.stroke_rrect(frame.inset(0.5), rad - 0.5, th.sheet_edge.fade(0.58), 1.);
        } else {
            fill_shape(ui, th, frame, rad, th.sheet.a(1.));
            stroke_shape(ui, th, frame, rad, th.sheet_edge, 1.);
        }
        ui.solid(id("music.sheet.body"), frame);
        let inner = frame.margin(12.0, 6.0, 5.0, 6.0);
        match self.sheet_last {
            Sheet::Mixer => self.draw_mixer(ui, cx, inner),
            _ => self.draw_rows(ui, cx, snap, inner),
        }
        ui.pop();
        ui.pop();
        ui.pop();
        if !open {
            return;
        }
        // a click anywhere else puts it away (⋯ itself does its own)
        let away = ui.input.pressed[LEFT] && !frame.contains(ui.mouse()) && !more.contains(ui.mouse()) && !cx.menu.is_open();
        if away || ui.take_key(vk::ESCAPE, false, false) {
            self.sheet = Sheet::Closed;
        }
    }

    fn draw_rows(&mut self, ui: &mut Ui, cx: &mut Cx, snap: &Snapshot, inner: Rect) {
        let th = cx.th;
        let sid = id("music.sheet.scroll");
        let o = ui.scroll_begin(sid, inner);
        let w = inner.w - 11.0;
        let mut y = o.y;
        let label = TextStyle::new(11.5, th.label).font(th.font_body).middle().trim();
        // a row: its name on the left, its control (this wide) on the right
        let mut row = |ui: &mut Ui, name: &str, cw: f32, ch: f32| -> Rect {
            let r = rect(o.x, y, w, ROW);
            y += ROW;
            ui.cv.text(name, rect(r.x, r.y, (r.w - cw - 8.0).max(0.0), r.h), &label);
            rect(r.right() - cw, r.cy() - ch / 2.0, cw, ch)
        };

        // the view
        let view = logic::view_of(&cx.settings.music_view, cx.settings.lyrics_online);
        let views = [View::Lyrics, View::Stage, View::Cover, View::Disc];
        let names = [t("Lyrics"), t("Stage"), t("Cover"), t("Disc")];
        let c = row(ui, &t("View"), 216.0, 21.0);
        let at = views.iter().position(|v| *v == view).unwrap_or(0);
        if let Some(i) = pixo_kit::tab_segment(ui, th, id("music.sheet.view"), c, &[&names[0], &names[1], &names[2], &names[3]], at) {
            self.set_view(ui, cx, views[i]);
        }

        if view == View::Disc {
            // the visualizer's style (the closed notch wears it too)
            let said = format!("{}  \u{203A}", t(logic::wave_name(&cx.settings.music_wave, cx.settings.animated_visualizer)));
            let cw = chip_width(ui, th, "", &said);
            let c = row(ui, &t("Visualizer"), cw, CHIP);
            let resp = chip(ui, th, id("music.sheet.wave"), c, "", &said, Tone::Plain);
            ui.tip(&resp, c, &t("How the music moves in the closed notch and on the Disc view: click for the next style"));
            if resp.clicked {
                self.next_wave(ui, cx);
            }
        } else {
            // the words' size
            let c = row(ui, &t("Text"), 108.0, 21.0);
            let at = match cx.settings.music_size.as_str() {
                "s" => 0,
                "l" => 2,
                _ => 1,
            };
            if let Some(i) = segment(ui, th, id("music.sheet.size"), c, &["S", "M", "L"], at) {
                cx.settings.music_size = ["s", "m", "l"][i].to_string();
                cx.cmds.push(Cmd::SettingsChanged);
            }

            // the sync nudge, this song only (kept with its words)
            let timed = matches!(&self.words, Words::Have(l) if !l.synced.is_empty());
            ui.push_disabled(!timed);
            ui.push_alpha(if timed { 1.0 } else { 0.4 });
            let c = row(ui, &t("Sync"), 102.0, 22.0);
            let hint = ui.interact(id("music.sheet.sync"), rect(o.x, c.y, w - 106.0, c.h));
            ui.tip(&hint, c, &t("The words ahead of or behind the song? Nudge them (this song only)"));
            if Self::button(ui, th, id("music.sync.earlier"), rect(c.x, c.y, 22.0, 22.0), "\u{E738}", 9.0, th.label, &t("Words earlier"), timed).clicked {
                self.nudge(250);
            }
            let value = rect(c.x + 22.0, c.y, 58.0, 22.0);
            let resp = ui.interact(id("music.sync.value"), value);
            if resp.hovered && self.offset != 0 {
                ui.cursor(pixo_ui::Cursor::Hand);
                ui.tip(&resp, value, &t("Click: back in time"));
            }
            let text = logic::nudge_label(self.offset).unwrap_or_else(|| t("In time"));
            ui.cv.text(&text, value, &th.text(11.5).tabular().center().middle().trim());
            if resp.clicked {
                self.nudge(-self.offset);
            }
            if Self::button(ui, th, id("music.sync.later"), rect(c.right() - 22.0, c.y, 22.0, 22.0), "\u{E710}", 9.0, th.label, &t("Words later"), timed).clicked {
                self.nudge(-250);
            }
            ui.pop();
            ui.pop();
        }

        // the cover as the page's background
        let c = row(ui, &t("Cover as background"), 36.0, 21.0);
        if switch(ui, th, id("music.sheet.bg"), c, cx.settings.music_cover_bg) {
            cx.settings.music_cover_bg = !cx.settings.music_cover_bg;
            cx.cmds.push(Cmd::SettingsChanged);
        }

        // the sleep timer
        let (mode, at) = self.sleep_mode();
        let said = match mode {
            Sleep::Off => t("Off"),
            Sleep::Song => t("End of song"),
            Sleep::Minutes(m) => fmt("{0} min", &[&m]),
        };
        let cw = chip_width(ui, th, "\u{E708}", &said);
        let c = row(ui, &t("Pause after"), cw, CHIP);
        let resp = chip(ui, th, id("music.sheet.sleep"), c, "\u{E708}", &said, if mode == Sleep::Off { Tone::Plain } else { Tone::Selected });
        let tip = match (mode, at) {
            (Sleep::Off, _) => t("The music pauses by itself: after some minutes, or at the end of this song"),
            (Sleep::Song, _) => t("Pauses at the end of this song"),
            (_, Some(at)) => {
                let left = at.saturating_duration_since(std::time::Instant::now()).as_secs_f32();
                ui.wake_in(20.0);
                fmt("Pauses in {0} min", &[&((left / 60.0).ceil().max(1.0) as u32)])
            }
            _ => String::new(),
        };
        ui.tip(&resp, c, &tip);
        if resp.clicked {
            self.set_sleep(ui, snap, mode.next());
        }

        // what can be done with the words, and the two side rooms
        y += 4.0;
        let line_now = match &self.words {
            Words::Have(l) if self.line >= 0 => l.synced.get(self.line as usize).map(|l| l.text.clone()).filter(|s| !s.is_empty()),
            _ => None,
        };
        let all = match &self.words {
            Words::Have(l) if !l.synced.is_empty() => l.synced.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\r\n"),
            Words::Have(l) => l.plain.clone(),
            _ => String::new(),
        };
        let all = all.trim();
        let mut acts: Vec<(u64, &str, String)> = Vec::new();
        if line_now.is_some() {
            acts.push((0, "", t("Copy the line")));
        }
        if !all.is_empty() {
            acts.push((1, "", t("Copy all")));
        }
        if !snap.title.is_empty() && snap.has_session() {
            acts.push((2, "", t("On the web")));
        }
        // (the two side rooms: icons alone, so the line of chips stays one line)
        acts.push((3, "\u{E9E9}", String::new()));
        if self.finder.is_some() || self.demo.is_some() {
            acts.push((4, "\u{E8D6}", String::new()));
        }
        let mut x = o.x;
        for (n, glyph, text) in &acts {
            let cw = chip_width(ui, th, glyph, text);
            if x + cw > o.x + w && x > o.x {
                x = o.x;
                y += CHIP + 5.0;
            }
            let c = rect(x, y, cw, CHIP);
            x += cw + 6.0;
            let resp = chip(ui, th, mix(id("music.sheet.act"), *n), c, glyph, text, Tone::Plain);
            match n {
                2 => ui.tip(&resp, c, &t("Looks the words up with your web search")),
                3 => ui.tip(&resp, c, &t("Mixer: every app's own volume")),
                4 => ui.tip(&resp, c, &t("What's this song? Listens to the PC, or to the room, and names it")),
                _ => {}
            }
            if !resp.clicked {
                continue;
            }
            match n {
                0 => {
                    self.copy(ui, line_now.as_deref().unwrap_or(""), "Line copied");
                    self.sheet = Sheet::Closed;
                }
                1 => {
                    self.copy(ui, all, "Words copied");
                    self.sheet = Sheet::Closed;
                }
                2 => {
                    // with the web search chosen in Settings → Search
                    let q = format!("{} {} lyrics", lyrics::clean(&snap.artist, true), lyrics::clean(&snap.title, false));
                    sys::open(&format!("{}{}", logic::engine_url(&cx.settings.search_engine), pixo_core::http::url_encode(q.trim())));
                    self.sheet = Sheet::Closed;
                }
                3 => {
                    self.mixer_order.clear();
                    self.sheet = Sheet::Mixer;
                    pixo_sound::play("Tap");
                }
                _ => {
                    self.sheet = Sheet::Closed;
                    self.find_start();
                }
            }
        }
        y += CHIP + 2.0;
        ui.scroll_end(sid, inner, y - o.y, &Paint::Solid(th.ink.fade(0.3)));
    }

    // ───────────────────────────── the mixer ─────────────────────────────

    /// Every app making sound on the current output: its icon (a click mutes just that app), its name and its
    /// own volume. Apps playing right now come first; the list follows what changes elsewhere while it's open.
    fn draw_mixer(&mut self, ui: &mut Ui, cx: &mut Cx, inner: Rect) {
        let th = cx.th;
        let snap = self.audio_snapshot();
        // the order is set when the list is built (an app that starts or stops would otherwise reorder it under
        // the pointer), and never while a finger drags one of its sliders
        if !self.mixer_drag {
            logic::mixer_keep(&mut self.mixer_order, &snap.apps);
        }
        self.take_icons(ui);

        let head = rect(inner.x - 5.0, inner.y - 2.0, inner.w, 24.0);
        if Self::button(ui, th, id("music.mixer.back"), rect(head.x, head.y + 1.0, 22.0, 22.0), "\u{E72B}", 10.0, th.label, &t("Back"), true).clicked {
            self.sheet = Sheet::Main;
            pixo_sound::play("Tap");
        }
        ui.cv.text(&t("Mixer"), rect(head.x + 27.0, head.y, 120.0, head.h), &th.text(12.0).semibold().middle());
        let out = if snap.output_name.is_empty() { String::new() } else { snap.output_name.clone() };
        ui.cv.text(&out, rect(head.x + 100.0, head.y, head.w - 112.0, head.h), &TextStyle::new(11.0, th.label.fade(0.8)).font(th.font_body).middle().right().trim());

        let list = rect(inner.x, inner.y + 22.0, inner.w, inner.h - 22.0);
        if self.mixer_order.is_empty() {
            ui.cv.text(&t("No app is making sound right now"), list, &TextStyle::new(12.0, th.dim).font(th.font_body).center().middle().wrap());
            return;
        }
        let sid = id("music.mixer.scroll");
        let o = ui.scroll_begin(sid, list);
        let w = list.w - 11.0;
        let mut y = o.y;
        let mut dragging = false;
        let fill = pixo_kit::accent_fill(th);
        for key in self.mixer_order.clone() {
            let Some(app) = snap.apps.iter().find(|a| a.key.eq_ignore_ascii_case(&key)) else { continue };
            let r = rect(o.x, y, w, 34.0);
            y += 34.0;
            if !ui.visible(r) {
                continue;
            }
            let rid = id(&format!("music.mixer.{}", key.to_lowercase()));
            let quiet = if app.muted { 0.45 } else { 1.0 };

            // the app's icon doubles as its mute button
            let ib = rect(r.x, r.cy() - 11.0, 22.0, 22.0);
            let resp = ui.interact(rid, ib.inset(-3.0));
            if resp.hovered {
                ui.cursor(pixo_ui::Cursor::Hand);
            }
            ui.tip(&resp, ib, &t("Mute or unmute"));
            let k = pixo_kit::press_scale(ui, rid, resp.held || resp.pressed, 0.88);
            ui.push_zoom(k, ib.center());
            ui.cv.push_alpha(quiet);
            match self.icon_for(app) {
                Some(img) => ui.cv.image(&img, ib, th.radius(5.0), 1.0, pixo_ui::Fit::Contain),
                None => {
                    fill_shape(ui, th, ib, th.radius(6.0), &th.tile);
                    ui.cv.text(if app.is_system { "\u{E7F5}" } else { "\u{E8D6}" }, ib, &TextStyle::icon(11.0, th.dim));
                }
            }
            ui.cv.pop();
            if app.muted {
                let m = rect(ib.right() - 9.0, ib.bottom() - 9.0, 13.0, 13.0);
                fill_shape(ui, th, m, th.radius(4.0), th.c(hue::RED));
                ui.cv.text("\u{E74F}", m, &TextStyle::icon(8.0, Color::WHITE));
            }
            ui.pop();
            if resp.clicked {
                if let Some(a) = &self.audio {
                    a.set_app_muted(&app.key, !app.muted);
                } else if let Some(d) = &mut self.demo {
                    if let Some(x) = d.audio.apps.iter_mut().find(|a| a.key == app.key) {
                        x.muted = !x.muted;
                    }
                }
                pixo_sound::play(if app.muted { "On" } else { "Off" });
            }

            let name = if app.is_system { t("System sounds") } else if app.name.is_empty() { t("App") } else { app.name.clone() };
            let ns = TextStyle::new(12.0, if app.active || app.is_system { th.ink } else { th.dim }).font(th.font_body).middle().trim();
            Self::hint_line(ui, &format!("music.mixer.name.{}", key.to_lowercase()), &name, rect(r.x + 32.0, r.y, 102.0, r.h), &ns);

            let s = rect(r.x + 142.0, r.cy() - 14.0, (r.w - 142.0 - 34.0).max(20.0), 28.0);
            let mut v = app.volume;
            ui.cv.push_alpha(quiet);
            let slide = slider(ui, th, mix(rid, 7), s, &mut v, &fill, SliderLook::Pill, false);
            ui.cv.pop();
            dragging |= slide.dragging;
            if slide.changed {
                // (dragging up unmutes, like Windows' own mixer)
                if let Some(a) = &self.audio {
                    a.set_app_volume(&app.key, v);
                } else if let Some(d) = &mut self.demo {
                    if let Some(x) = d.audio.apps.iter_mut().find(|a| a.key == app.key) {
                        x.volume = v;
                        x.muted &= v <= 0.0;
                    }
                }
            }
            let ps = TextStyle::new(12.0, th.dim).font(th.font_body).medium().tabular().middle().right();
            ui.cv.text(&format!("{}", (v * 100.0).round() as i32), rect(r.right() - 34.0, r.y, 34.0, r.h), &ps);
        }
        self.mixer_drag = dragging;
        ui.scroll_end(sid, list, y - o.y, &Paint::Solid(th.ink.fade(0.3)));
    }

    /// Icons fetched by the worker arrive as raw handles: made into pictures here, on the interface thread.
    fn take_icons(&mut self, ui: &mut Ui) {
        let arrived: Vec<(String, isize)> = lock(&self.icon_inbox).drain(..).collect();
        for (key, raw) in arrived {
            if raw != 0 {
                let img = ui.cv.g.image_from_hicon(sys::icon(raw));
                sys::free_icon(raw);
                self.icons.insert(key, img);
            }
        }
    }

    /// The app's icon if it's here; asked for (once, on a thread of its own) if not.
    fn icon_for(&mut self, app: &pixo_audio::App) -> Option<pixo_ui::Image> {
        if let Some(have) = self.icons.get(&app.key) {
            return have.clone();
        }
        self.icons.insert(app.key.clone(), None);
        let (Some(path), true) = (app.path.clone(), self.demo.is_none()) else { return None };
        let (key, inbox, wake) = (app.key.clone(), self.icon_inbox.clone(), self.wake.clone());
        let _ = std::thread::Builder::new().name("pixo-music-icon".into()).spawn(move || {
            let raw = sys::exe_icon(&path);
            if raw != 0 {
                lock(&inbox).push((key, raw));
                wake();
            }
        });
        None
    }
}
