//! Windows mixer, local player and opt-in live monitoring between playback devices.
mod dsp;
mod engine;
mod live;
mod route;
use pixo_audio::{Audio, Snapshot};
use pixo_core::settings::{AudioFx, Settings};
use pixo_kit::{capsule, slider, tab_segment, Cmd, Cx, MenuItem, Page, SliderLook, Theme, Tone};
use pixo_ui::{id, mix, rect, rgb, Color, Cursor, Ease, Paint, Rect, Ui};
use route::{Session, DONE, FAILED, LIVE, READY};
use std::{
    path::PathBuf,
    sync::{mpsc, Arc},
};
pub struct Studio {
    audio: Option<Arc<Audio>>,
    tab: usize,
    player: Option<Session>,
    pick: Option<mpsc::Receiver<Option<PathBuf>>>,
    last: AudioFx,
    dirty: bool,
    problem: bool,
    outputs: Vec<String>,
    dropped: Option<PathBuf>,
    routed: String,
    source: String,
    sources: Vec<String>,
    route_changed: bool,
}
fn color(th: &Theme, t: f32) -> Color {
    if th.quiet {
        return th.ink;
    }
    if t <= 0.5 {
        rgb(0x53ebd2).mix(rgb(0x94aaff), 2. * t)
    } else {
        rgb(0x94aaff).mix(rgb(0xff93be), 2. * t - 1.)
    }
}
impl Studio {
    pub fn new(audio: Option<Arc<Audio>>) -> Self {
        Self {
            audio,
            tab: 0,
            player: None,
            pick: None,
            last: AudioFx::default(),
            dirty: false,
            problem: false,
            outputs: Vec::new(),
            dropped: None,
            routed: String::new(),
            source: String::new(),
            sources: Vec::new(),
            route_changed: false,
        }
    }
    pub fn sample(mode: Option<&str>, s: &mut Settings) -> Self {
        let mut a = Self::new(None);
        a.tab = match mode {
            Some("live-audio") => 4,
            Some("studio") => 1,
            Some("tone") => 2,
            Some("effects") => 3,
            _ => 0,
        };
        if a.tab > 0 {
            s.audio_fx.bands = dsp::PRESETS[2].1;
            s.audio_fx.bass = 3;
            s.audio_fx.width_delta = 18;
        }
        a
    }
    fn sync(&mut self, f: AudioFx) {
        if self.last != f {
            self.last = f;
            if let Some(p) = &self.player {
                p.update(f);
            }
        }
    }
    fn deck(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect, s: &Snapshot) {
        let th = cx.th;
        let player = self.player.as_ref();
        let state = player.map_or(0, Session::status);
        let active = matches!(state, LIVE | READY | route::START);
        let bridge = player.is_some_and(|p| p.live_source.is_some());
        let (name, desc) = if bridge && state == FAILED {
            (
                "Live route stopped".into(),
                "Check devices and shared mode".into(),
            )
        } else if self.route_changed && player.is_none() {
            (
                "Output changed".into(),
                "Choose the route again in Live".into(),
            )
        } else if self.problem || state == FAILED {
            (
                "Can't play this file".to_string(),
                "Check the format and output".into(),
            )
        } else if let Some(p) = player.filter(|_| bridge) {
            let status = match state {
                READY => "Paused",
                route::START => "Starting…",
                _ if p.levels()[0] < 0.0001 => "Waiting for sound",
                _ if cx.settings.audio_fx.bypass => "Bypassed",
                _ => "Processing",
            };
            ("Live audio".into(), format!("{status} · {}", s.output_name))
        } else if let Some(p) = player {
            let seconds = p.seconds();
            (
                p.name.clone(),
                format!(
                    "{}   {:02}:{:02}",
                    match state {
                        DONE => "Finished",
                        READY => "Paused",
                        LIVE => "Playing",
                        _ => "Opening",
                    },
                    seconds / 60,
                    seconds % 60
                ),
            )
        } else {
            (
                if self.tab == 0 {
                    "Windows mixer"
                } else {
                    "Player effects · idle"
                }
                .into(),
                if self.tab == 0 {
                    "Volume and mute for running apps"
                } else {
                    "For other apps, choose Live"
                }
                .into(),
            )
        };
        ui.cv.fill_rect(rect(r.x, r.y, r.w, 1.), th.line);
        ui.cv.text(
            &name,
            rect(r.x, r.y + 5., 194., 17.),
            &th.title(12.).trim().middle(),
        );
        ui.cv.text(
            &desc,
            rect(r.x, r.y + 22., 200., 16.),
            &th.text_dim(10.5).middle().trim(),
        );
        if bridge && active {
            if capsule(
                ui,
                th,
                id("live.toggle"),
                rect(r.x + 206., r.y + 6., 105., 30.),
                if cx.settings.audio_fx.bypass {
                    "Enable FX"
                } else {
                    "Bypass"
                },
                Tone::Plain,
            )
            .clicked
            {
                cx.settings.audio_fx.bypass = !cx.settings.audio_fx.bypass;
                self.sync(cx.settings.audio_fx);
                cx.cmds.push(Cmd::SettingsChanged);
            }
            if capsule(
                ui,
                th,
                id("live.stop"),
                rect(r.right() - 88., r.y + 6., 88., 30.),
                "Stop live",
                Tone::Accent,
            )
            .clicked
            {
                self.player = None;
            }
            ui.wake_in(0.15);
            return;
        }
        if active {
            if capsule(
                ui,
                th,
                id("eq.play"),
                rect(r.x + 201., r.y + 6., 62., 30.),
                if state == READY { "Play" } else { "Pause" },
                Tone::Plain,
            )
            .clicked
            {
                if let Some(p) = player {
                    p.pause()
                }
            }
            if capsule(
                ui,
                th,
                id("eq.stop"),
                rect(r.x + 268., r.y + 6., 48., 30.),
                "Stop",
                Tone::Plain,
            )
            .clicked
            {
                self.player = None;
            }
        } else if self.tab != 0 && s.has_output {
            let test = capsule(
                ui,
                th,
                id("eq.test"),
                rect(r.x + 204., r.y + 6., 108., 30.),
                "Sound check",
                Tone::Plain,
            );
            ui.tip(
                &test,
                r,
                "30 s test signal · For other apps, set up Live",
            );
            if test.clicked && self.audio.is_some() && self.pick.is_none() {
                self.problem = false;
                self.routed = s.output_id.clone();
                self.player = Some(Session::preview(self.routed.clone(), cx.settings.audio_fx));
            }
        } else if capsule(
            ui,
            th,
            id("eq.prefs"),
            rect(r.x + 204., r.y + 6., 98., 30.),
            "Preferences",
            Tone::Plain,
        )
        .clicked
        {
            cx.cmds.push(Cmd::OpenPrefs("Audio".into()));
        }
        ui.push_disabled(self.pick.is_some() || !s.has_output);
        if capsule(
            ui,
            th,
            id("eq.open"),
            rect(r.right() - 86., r.y + 6., 86., 30.),
            "Open file",
            Tone::Accent,
        )
        .clicked
            && self.audio.is_some()
        {
            let (tx, rx) = mpsc::channel();
            let wake = crate::notch::waker();
            if std::thread::Builder::new()
                .name("pixo-song-picker".into())
                .spawn(move || {
                    let _ = tx.send(
                        crate::picker::choose_named(false, false, "Play a local audio file")
                            .ok()
                            .and_then(|v| v.into_iter().next()),
                    );
                    wake();
                })
                .is_ok()
            {
                self.pick = Some(rx);
            } else {
                self.problem = true;
            }
        }
        ui.pop();
        if self.pick.is_some() {
            ui.wake_in(0.15);
        }
        if active {
            ui.wake_in(0.18);
        }
    }
    fn poll_file(&mut self, fx: AudioFx) {
        if let Some(path) = self.dropped.take() {
            self.play_file(path, fx);
        }
        if let Some(rx) = &self.pick {
            match rx.try_recv() {
                Ok(Some(path)) => {
                    self.play_file(path, fx);
                    self.pick = None;
                }
                Ok(None) => self.pick = None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.pick = None;
                    self.problem = true;
                }
                _ => (),
            }
        }
    }
    fn play_file(&mut self, path: PathBuf, fx: AudioFx) {
        if let Some(a) = &self.audio {
            self.route_changed = false;
            self.routed = a.snapshot().output_id.clone();
            self.player.take();
            self.player = Some(Session::new(path, self.routed.clone(), fx));
            self.problem = false;
        }
    }
    fn mixer(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect, s: &Snapshot) {
        let th = cx.th;
        let key = id("studio.outputs");
        let b = rect(r.x, r.y, 300., 27.);
        let label = if s.has_output {
            format!("{}   ▾", s.output_name)
        } else {
            "No output device".into()
        };
        if capsule(ui, th, key, b, &label, Tone::Plain).clicked {
            self.outputs = s.outputs.iter().map(|d| d.id.clone()).collect();
            cx.menu.open(
                ui,
                key,
                b,
                s.outputs
                    .iter()
                    .map(|d| MenuItem::new(&d.name).checked(d.is_default))
                    .collect(),
            );
        }
        if let Some(device) = cx.menu.picked(key).and_then(|i| self.outputs.get(i)) {
            if let Some(a) = &self.audio {
                if s.outputs.iter().any(|d| d.id == *device) && s.output_id != *device {
                    a.set_default_device(device);
                }
            }
        }
        if capsule(
            ui,
            th,
            id("studio.sound"),
            rect(r.right() - 101., r.y, 101., 27.),
            "Windows",
            Tone::Plain,
        )
        .clicked
        {
            crate::search_page::launch("ms-settings:sound");
        }
        let area = rect(r.x, r.y + 63., 408., 69.);
        let scroll = id("studio.sessions");
        for i in 0..=s.apps.len() {
            if i == 1 {
                ui.scroll_begin(scroll, area);
            }
            let app = i.checked_sub(1).and_then(|j| s.apps.get(j));
            let (mut vol, mute, name, key) = match app {
                Some(a) => (
                    a.volume,
                    a.muted,
                    if a.is_system {
                        "System sounds"
                    } else {
                        a.name.as_str()
                    },
                    mix(id("studio.app"), id(&a.key)),
                ),
                None => (s.volume, s.muted, "Output", id("studio.master")),
            };
            let y = if i == 0 {
                r.y + 29.
            } else {
                area.y + (i - 1) as f32 * 34.
            };
            let row = rect(r.x, y, 400., 32.);
            if !ui.visible(row) {
                continue;
            }
            let c = color(th, (i % 5) as f32 / 4.);
            let hit = ui.interact(key, rect(r.x, y, 129., 32.));
            if hit.hovered {
                ui.cursor(Cursor::Hand);
            }
            ui.tip(&hit, row, "Mute or unmute");
            ui.cv.text(
                if mute { "\u{E74F}" } else { "\u{E767}" },
                rect(r.x + 2., y, 22., 32.),
                &th.icon(14.).middle().color(if mute { th.dim } else { c }),
            );
            ui.cv.text(
                name,
                rect(r.x + 25., y, 101., 32.),
                &th.text(11.5)
                    .middle()
                    .trim()
                    .color(if mute { th.dim } else { th.ink }),
            );
            let track = rect(r.x + 137., y + 6., 218., 20.);
            let wheel = ui.wheel_over(track.inset_xy(0., -6.));
            if wheel != 0. {
                vol = ((vol * 100.).round() + wheel.signum()).clamp(0., 100.) / 100.;
            }
            let moved = slider(
                ui,
                th,
                mix(key, 2),
                track,
                &mut vol,
                &Paint::from(c),
                SliderLook::Pill,
                false,
            );
            ui.cv.text(
                &format!("{:.0}%", 100. * vol),
                rect(r.x + 357., y, 42., 32.),
                &th.number(11.).right().middle(),
            );
            if let Some(a) = &self.audio {
                if hit.clicked {
                    if let Some(app) = app {
                        a.set_app_muted(&app.key, !mute)
                    } else {
                        a.toggle_mute()
                    }
                }
                if moved.changed || wheel != 0. {
                    if let Some(app) = app {
                        a.set_app_volume(&app.key, vol)
                    } else {
                        a.set_volume(vol)
                    }
                }
            }
        }
        if s.apps.is_empty() {
            ui.cv.text(
                "Apps appear here when they play sound.",
                area,
                &th.text_dim(11.).middle().center(),
            );
        } else {
            ui.scroll_end(
                scroll,
                area,
                s.apps.len() as f32 * 34.,
                &Paint::from(th.dim),
            );
        }
    }
    fn equalizer(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) -> bool {
        let th = cx.th;
        let f = &mut cx.settings.audio_fx;
        let key = id("eq.preset");
        let b = rect(r.x, r.y, 143., 26.);
        let name = dsp::PRESETS
            .iter()
            .find(|(_, v)| *v == f.bands)
            .map_or("Custom", |p| p.0);
        if capsule(ui, th, key, b, &format!("{name}   ▾"), Tone::Selected).clicked {
            cx.menu.open(
                ui,
                key,
                b,
                dsp::PRESETS
                    .iter()
                    .map(|(n, v)| MenuItem::new(n).checked(*v == f.bands))
                    .collect(),
            );
        }
        if let Some(i) = cx.menu.picked(key) {
            f.bands = dsp::PRESETS[i].1;
            f.bypass = false;
        }
        ui.cv.text(
            "±12 dB",
            rect(r.x + 153., r.y, 57., 26.),
            &th.text_dim(11.).middle(),
        );
        if capsule(
            ui,
            th,
            id("eq.bypass"),
            rect(r.x + 221., r.y, 101., 26.),
            if f.bypass {
                "Bypassed"
            } else if self.player.as_ref().is_some_and(|p| {
                p.status() == LIVE && (p.live_source.is_none() || p.levels()[0] >= 0.0001)
            }) {
                "EQ live"
            } else {
                "EQ ready"
            },
            if f.bypass {
                Tone::Plain
            } else {
                Tone::Selected
            },
        )
        .clicked
        {
            f.bypass = !f.bypass;
        }
        if capsule(
            ui,
            th,
            id("eq.reset"),
            rect(r.x + 330., r.y, 78., 26.),
            "Flat",
            Tone::Plain,
        )
        .clicked
        {
            f.bands = [0; 10];
        }
        let mut held = false;
        for (i, value) in f.bands.iter_mut().enumerate() {
            let k = mix(id("studio.fader"), i as u64);
            let x = r.x + (i as f32 + 0.5) * 40.8;
            let center = r.y + 81.;
            let cell = rect(x - 19., r.y + 30., 38., 102.);
            let hit = ui.drag_interact(k, cell);
            if hit.hovered || hit.held {
                ui.cursor(Cursor::Hand);
            }
            let wheel = ui.wheel_over(cell);
            if hit.held || hit.pressed {
                *value = ((center - ui.mouse().y) * 0.4).round().clamp(-12., 12.) as i8;
                held = true;
            }
            if wheel != 0. {
                *value = (*value + wheel.signum() as i8).clamp(-12, 12);
            }
            if hit.held || hit.pressed || wheel != 0. {
                f.bypass = false;
            }
            if hit.right_clicked || hit.double_clicked {
                *value = 0;
            }
            ui.tip(&hit, cell, "Drag or scroll · Right-click to reset");
            let c = if f.bypass {
                th.dim
            } else {
                color(th, i as f32 / 9.)
            };
            let v = ui.tween(
                mix(k, 1),
                *value as f32,
                if hit.held || th.quiet { 0. } else { 0.13 },
                Ease::OutCubic,
            );
            let y = center - v * 2.5;
            let touch = ui.feedback(mix(k, 4), &hit, 0.7);
            if touch > 0.01 {
                ui.cv.fill_rrect(cell, 7., c.a(0.10 * touch));
                for step in [-2., -1., 1., 2.] {
                    let tick = center + step * 15.;
                    for dx in [-10., 6.] {
                        ui.cv.fill_rect(rect(x + dx, tick - 0.5, 4., 1.), c.a(touch * 0.60));
                    }
                }
            }
            ui.cv
                .fill_rrect(rect(x - 2., center - 30., 4., 60.), 2., th.ink.a(0.13));
            ui.cv
                .fill_rect(rect(x - 7., center - 0.5, 14., 1.), th.ink.a(0.24));
            ui.cv
                .fill_rrect(rect(x - 2., center.min(y), 4., (center - y).abs()), 2., c);
            let w = 7. + touch * 1.6;
            ui.cv.fill_rrect(rect(x - w, y - 2., w * 2., 7.), 2., th.top.a(0.75));
            ui.cv.fill_rrect(rect(x - w, y - 3., w * 2., 6.), 2., c);
            ui.cv.fill_rect(rect(x - w + 2., y - 0.5, w * 2. - 4., 1.), th.top.a(0.63));
            let txt = if *value == 0 {
                "0".into()
            } else {
                format!("{value:+}")
            };
            ui.cv.text(
                &txt,
                rect(x - 19., r.y + 28., 38., 16.),
                &th.number(11.).middle().center().color(c),
            );
            ui.cv.text(
                [
                    "31", "63", "125", "250", "500", "1k", "2k", "4k", "8k", "16k",
                ][i],
                rect(x - 19., r.y + 116., 38., 16.),
                &th.number(10.5).middle().center(),
            );
        }
        held
    }
}
fn tone(fx: bool, ui: &mut Ui, th: &Theme, r: Rect, f: &mut AudioFx) -> bool {
    let mut held = false;
    let [space, warm, compress, pulse, low, high] = &mut f.effects;
    let controls = if fx {
        [
            ("Space", space, 0, 100, "%"),
            ("Warmth", warm, 0, 24, " dB"),
            ("Compression", compress, 0, 36, " dB"),
            ("Tremolo", pulse, 0, 12, " Hz"),
            ("Low cut", low, 0, 100, " Hz"),
            ("High cut", high, 0, 100, " Hz"),
        ]
    } else {
        [
            ("Bass", &mut f.bass, 0, 12, " dB"),
            ("Treble", &mut f.treble, -12, 12, " dB"),
            ("Pitch", &mut f.pitch, -12, 12, " st"),
            ("Preamp", &mut f.gain, -18, 6, " dB"),
            ("Balance", &mut f.balance, -100, 100, "%"),
            ("Width", &mut f.width_delta, -100, 100, "%"),
        ]
    };
    for (i, (name, v, lo, hi, unit)) in controls.into_iter().enumerate() {
        let x = r.x + (i % 2) as f32 * 212.;
        let y = r.y + (i / 2) as f32 * 44.;
        let c = color(th, i as f32 / 5.);
        let mut n = (*v as f32 - lo as f32) / (hi - lo) as f32;
        let track = rect(x + 4., y + 19., 185., 16.);
        let wheel = ui.wheel_over(track.inset_xy(0., -6.));
        if wheel != 0. {
            *v = (*v as i32 + wheel.signum() as i32).clamp(lo, hi) as i8;
            f.bypass = false;
            n = (*v as f32 - lo as f32) / (hi - lo) as f32;
        }
        let slide = slider(
            ui,
            th,
            mix(id("studio.tone"), i as u64 + 6 * fx as u64),
            track,
            &mut n,
            &Paint::from(c),
            SliderLook::Pill,
            false,
        );
        if slide.changed {
            f.bypass = false;
            *v = (lo as f32 + n * (hi - lo) as f32).round() as i8;
        }
        held |= slide.dragging;
        ui.cv
            .text(name, rect(x, y, 98., 18.), &th.text(11.5).middle());
        let value = match i {
            _ if fx && *v == 0 => "Off".into(),
            4 if fx => format!("{} Hz", 20 + *v as i32 * 2),
            5 if fx => format!("{} Hz", 20000 - *v as i32 * 175),
            2 if fx => format!("-{v} dB"),
            _ if fx => format!("{v}{unit}"),
            5 => format!("{}%", 100 + *v as i32),
            4 if *v == 0 => "Center".into(),
            4 => format!("{} {}%", if *v < 0 { "L" } else { "R" }, v.abs()),
            _ => format!("{v}{unit}"),
        };
        ui.cv.text(
            &value,
            rect(x + 99., y, 93., 18.),
            &th.number(11.).middle().right().color(c),
        );
    }
    held
}
impl Page for Studio {
    fn face_signal(&self) -> pixo_kit::page::FaceSignal {
        use pixo_kit::page::FaceSignal::*;
        if self.player.as_ref().is_some_and(|p| p.status() == LIVE) { Playing } else { Quiet }
    }
    fn shown(&mut self, _: &mut Cx) {
        if let Some(a) = &self.audio {
            a.refresh_devices();
        }
    }
    fn restart_blocked(&self) -> bool {
        self.pick.is_some()
            || self
                .player
                .as_ref()
                .is_some_and(|p| matches!(p.status(), LIVE | READY | route::START))
    }
    fn drop_files(&mut self, files: Vec<PathBuf>, _: Option<String>) {
        if self.pick.is_none() {
            self.dropped = files.into_iter().find(|path| {
                path.extension()
                    .and_then(|v| v.to_str())
                    .is_some_and(|ext| {
                        matches!(
                            ext.to_ascii_lowercase().as_str(),
                            "wav"
                                | "mp3"
                                | "m4a"
                                | "aac"
                                | "wma"
                                | "flac"
                                | "ogg"
                                | "opus"
                                | "aif"
                                | "aiff"
                                | "mp4"
                                | "webm"
                                | "m4b"
                        )
                    })
            });
            self.problem = self.dropped.is_none();
        }
    }
    fn background(&mut self, s: &mut Settings) {
        // Disabling Audio in Preferences removes the only Stop button. End
        // monitoring and discard pending file requests before processing them.
        // Simply navigating away or collapsing the notch keeps playback alive.
        if s.hidden_pages.contains(&pixo_core::settings::AUDIO_PAGE_ID) {
            self.player = None;
            self.pick = None;
            self.dropped = None;
            self.problem = false;
            self.route_changed = false;
            return;
        }
        if let (Some(p), Some(audio)) = (&self.player, &self.audio) {
            let out = audio.snapshot();
            if let Some(src) = &p.live_source {
                // Never silently re-route a live stream, especially back to its source.
                if !out.has_output
                    || self.routed != out.output_id
                    || !out.outputs.iter().any(|d| d.id == *src)
                {
                    self.player = None;
                    self.route_changed = true;
                }
            } else if out.has_output && !out.output_id.is_empty() && self.routed != out.output_id {
                p.switch_output(&out.output_id);
                self.routed.clone_from(&out.output_id);
            }
        }
        self.poll_file(s.audio_fx);
        self.sync(s.audio_fx);
    }
    fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let snap = self
            .audio
            .as_ref()
            .map(|a| a.snapshot())
            .unwrap_or_else(|| {
                Arc::new(Snapshot {
                    has_output: true,
                    output_name: "Studio headphones".into(),
                    output_id: "phones".into(),
                    outputs: vec![
                        pixo_audio::Device {
                            id: "phones".into(),
                            name: "Studio headphones".into(),
                            is_default: true,
                            ..Default::default()
                        },
                        pixo_audio::Device {
                            id: "monitor".into(),
                            name: "Monitor".into(),
                            ..Default::default()
                        },
                    ],
                    volume: 0.62,
                    apps: ["Browser", "System sounds"]
                        .into_iter()
                        .enumerate()
                        .map(|(i, n)| pixo_audio::App {
                            name: n.into(),
                            key: n.into(),
                            volume: 0.7 - i as f32 * 0.46,
                            ..Default::default()
                        })
                        .collect(),
                    ..Default::default()
                })
            });
        let top = rect(r.x + 16., r.y + 4., 408., 27.);
        if let Some(i) = tab_segment(
            ui,
            th,
            id("studio.tabs"),
            top,
            &["Mixer", "Equalizer", "Tone", "Effects", "Live"],
            self.tab,
        ) {
            self.tab = i;
        }
        let body = rect(top.x, top.bottom() + 5., 408., 132.);
        if self.tab == 4 {
            self.live(ui, cx, body, &snap);
            return;
        }
        let prev = cx.settings.audio_fx;
        dsp::normalize(&mut cx.settings.audio_fx);
        let held = match self.tab {
            1 => self.equalizer(ui, cx, body),
            2 | 3 => tone(self.tab == 3, ui, th, body, &mut cx.settings.audio_fx),
            _ => {
                self.mixer(ui, cx, body, &snap);
                false
            }
        };
        self.dirty |= prev != cx.settings.audio_fx;
        if self.dirty && !held {
            cx.cmds.push(Cmd::SettingsChanged);
            self.dirty = false;
        }
        self.sync(cx.settings.audio_fx);
        self.deck(ui, cx, rect(top.x, r.bottom() - 44., 408., 42.), &snap);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabling_audio_discards_pending_playback_and_releases_session() {
        let mut studio = Studio::new(None);
        // Same endpoint fails before a worker opens any devices.
        studio.player = Some(Session::bridge("test".into(), "test".into(), AudioFx::default()));
        let (tx, rx) = mpsc::channel();
        studio.pick = Some(rx);
        let mut s = Settings::default();
        s.hidden_pages.clear();
        studio.background(&mut s);
        assert!(studio.player.is_some() && studio.restart_blocked());
        s.hidden_pages.push(pixo_core::settings::AUDIO_PAGE_ID);
        studio.dropped = Some("pending.wav".into());
        studio.background(&mut s);
        assert!(studio.player.is_none() && studio.dropped.is_none() && !studio.restart_blocked());
        assert!(tx.send(Some("pending.wav".into())).is_err());
    }
}
