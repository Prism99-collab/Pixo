//! Home (page 0): what's playing, the quick toggles, volume and brightness, the sound picker, and the Wi-Fi and
//! Bluetooth sheets.
//!
//! The page draws from plain snapshots ([`State`]) that it refreshes from the services at the start of every frame
//! (each snapshot is instant). What you do goes straight back to the services, which are all instant too; the slow
//! things (joining a network, scanning, connecting or pairing a Bluetooth device) run on the page's own threads.

mod looks;
mod outputs;
mod player;
pub mod rings;
mod sheet;
mod shell;
mod saver;
pub use saver::toggle as toggle_energy_saver;
pub use shell::{has_window, act_on_window};
mod tiles;
pub mod words;

use std::collections::HashMap;
use std::sync::Arc;

use pixo_audio::{Audio, VoiceGate};
use pixo_core::loc::t;
use pixo_core::Wake;
use pixo_kit::{circle_button, sys, Cmd, Cx, Page, Theme, PAGE_INSET};
use pixo_media::songid::{FindState, Finder};
use pixo_media::Media;
use pixo_power::bluetooth::{BluetoothService, BtSnapshot};
use pixo_power::brightness::{Brightness, BrightnessSnapshot, MonitorBrightness, MonitorSnapshot};
use pixo_power::devices::{all_batteries, DeviceBattery, DeviceBatteryService};
use pixo_power::focus::{FocusService, FocusSnapshot};
use pixo_power::power::{PowerMode, PowerService, PowerSnapshot};
use pixo_power::radio::{RadioService, RadioSnapshot};
use pixo_ui::{id, pt, rect, Rect, TextStyle, Ui};

use looks::{level_slider, Look};
use tiles::Tile;

pub use rings::{device_rings, LowWatch};

/// The services Home reads and drives. All of them are the app's own; the page only keeps handles.
#[derive(Clone)]
pub struct Services {
    pub media: Media,
    pub audio: Arc<Audio>,
    pub power: Arc<PowerService>,
    pub brightness: Arc<Brightness>,
    pub monitor: Arc<MonitorBrightness>,
    pub radio: Arc<RadioService>,
    pub bluetooth: Arc<BluetoothService>,
    pub focus: Arc<FocusService>,
    pub devices: Arc<DeviceBatteryService>,
}

impl Services {
    fn set_active(&self, active: bool) {
        self.power.set_active(active);
        self.radio.set_active(active);
        self.bluetooth.set_active(active);
        self.devices.set_active(active);
    }
}

/// Everything Home shows, as the services last reported it.
#[derive(Clone, Default)]
pub struct State {
    pub media: Arc<pixo_media::Snapshot>,
    pub audio: Arc<pixo_audio::Snapshot>,
    pub power: PowerSnapshot,
    pub brightness: BrightnessSnapshot,
    pub monitor: MonitorSnapshot,
    pub radio: RadioSnapshot,
    pub bt: BtSnapshot,
    pub focus: FocusSnapshot,
    /// Mouse, headset, controller batteries (the receivers' and Bluetooth's), for the rings beside the clock.
    pub batteries: Vec<DeviceBattery>,
    /// The playing app's own volume, when it has a sound session: (the mixer's key, 0..1).
    pub app_volume: Option<(String, f32)>,
}

/// A call in progress, for the card that takes the music's place. Filled in by the shell (the calls part).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CallCard {
    /// The app or the person: "Discord", "Teams".
    pub name: String,
    /// How long the call has lasted.
    pub seconds: u64,
    pub muted: bool,
    /// The app's icon (encoded picture bytes), and a number that changes when the picture does.
    pub icon: Option<Arc<Vec<u8>>>,
    pub icon_serial: u64,
    /// Your voice's level 0..1, used only when the page has no audio service of its own (screenshots).
    pub voice: f32,
}

/// What Home shows that belongs to parts of the app it doesn't own. The shell fills it in with [`HomePage::set_feed`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HomeFeed {
    /// On a call: the call card (the music stays one flip away).
    pub call: Option<CallCard>,
    /// Saving power (battery saver, weak graphics): the song's wave and the record's glow rest.
    pub eco: bool,
    /// The assistant is set up: a found song offers "Ask the AI about it".
    pub ai_chat: bool,
}

/// A card of Home's deck: the call, or one of the players.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Card {
    Call,
    /// A player's id ([`pixo_media::Player::id`]).
    Player(u32),
}

/// Things Home asks of parts it doesn't own. The shell takes them after each frame with [`HomePage::take_events`].
#[derive(Clone, Debug, PartialEq)]
pub enum HomeEvent {
    /// The call card's mute button.
    CallMute,
    /// "Back to the call": bring the call's window forward.
    CallBack,
    /// You flipped to this card: the closed notch should show it too.
    Pinned(Card),
    /// Put this on the clipboard (a found song's title).
    CopyText(String),
    /// Open the assistant with this question.
    AskAi(String),
}

/// A state to build the page in without any service (screenshots, the gallery).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sample {
    Playing,
    /// Nothing playing, no brightness control, no battery: a desktop PC.
    Idle,
    /// A laptop on an external monitor: three sliders, every tile.
    Monitor,
    Call,
    Outputs,
    Mixer,
    Wifi,
    WifiPassword,
    WifiOff,
    Bluetooth,
    SongListening,
    SongFound,
}

pub struct HomePage {
    start: Option<Box<dyn FnOnce() -> Services>>,
    svc: Option<Services>,
    finder: Option<Finder>,
    wake: Wake,
    s: State,
    feed: HomeFeed,
    events: Vec<HomeEvent>,
    shown: bool,
    devices_dirty: bool,
    controls_checked: Option<std::time::Instant>,
    devices_at: f64,

    // ── under the hand: what you set stands for a moment, whatever a late reading says
    vol_touch: Option<(f32, f64)>,
    bri_touch: Option<(f32, f64)>,
    ext_touch: Option<(f32, f64)>,
    app_touch: Option<(f32, f64)>,
    vol_tick: f32,
    seek: Option<f32>,
    playhead: pixo_media::playhead::Playhead,
    /// Wi-Fi, Bluetooth, airplane: what was asked of the radio, and when.
    radio_want: [Option<(bool, f64)>; 3],
    shake_at: [f64; 3],
    /// A tile being held: which, since when, and whether the hold already opened its sheet.
    hold: Option<(u8, f64, bool)>,

    // ── the cards
    card_media: bool,
    flip: (f64, f32),
    art: player::Pic,
    call_pic: player::Pic,
    disc_angle: f32,
    hud_angle: f32,
    beat: f32,
    voice: f32,
    voice_at: f64,
    song: player::Song,

    // ── the mic tile, live
    gate: VoiceGate,
    mic_level: f32,
    mic_at: f64,

    // ── the sound picker
    dev_open: bool,
    dev_tab: u8,
    mix_order: Vec<String>,
    mix_touch: HashMap<String, (f32, bool, f64)>,
    mix_drag: Option<String>,

    sheet: sheet::Sheet,
    resume_sheet: Option<(sheet::Kind, pixo_ui::Point)>,
    /// The sheet went away with the page while a password box had the keyboard: give it back at the next frame.
    release_keyboard: bool,
}

impl HomePage {
    /// Home on the app's services. `wake` is called (from the page's own threads) when something it waited for
    /// arrived: a list of networks, a connection made, a song named.
    pub fn new(svc: Services, wake: Wake) -> HomePage {
        let finder = Finder::new(wake.clone());
        HomePage::build(Some(svc), Some(finder), wake)
    }

    /// Only start Home's device watchers on first use. The shared power,
    /// media and audio services keep serving the closed notch independently.
    pub fn deferred(wake: Wake, start: impl FnOnce() -> Services + 'static) -> HomePage {
        let mut page = HomePage::build(None, None, wake);
        page.start = Some(Box::new(start));
        page
    }

    fn build(svc: Option<Services>, finder: Option<Finder>, wake: Wake) -> HomePage {
        HomePage {
            start: None,
            svc,
            finder,
            wake,
            s: State::default(),
            feed: HomeFeed::default(),
            events: Vec::new(),
            shown: false,
            devices_dirty: true,
            controls_checked: None,
            devices_at: -1.,
            vol_touch: None,
            bri_touch: None,
            ext_touch: None,
            app_touch: None,
            vol_tick: -1.0,
            seek: None,
            playhead: Default::default(),
            radio_want: [None; 3],
            shake_at: [-10.0; 3],
            hold: None,
            card_media: false,
            flip: (-10.0, 1.0),
            art: player::Pic::default(),
            call_pic: player::Pic::default(),
            disc_angle: 24.0,
            hud_angle: 0.0,
            beat: 0.0,
            voice: 0.0,
            voice_at: 0.0,
            song: player::Song::default(),
            gate: VoiceGate::new(),
            mic_level: 0.0,
            mic_at: 0.0,
            dev_open: false,
            dev_tab: 0,
            mix_order: Vec::new(),
            mix_touch: HashMap::new(),
            mix_drag: None,
            sheet: sheet::Sheet::default(),
            resume_sheet: None,
            release_keyboard: false,
        }
    }

    /// Home without services, showing `state` as it is: nothing it does reaches Windows.
    pub fn with_state(state: State) -> HomePage {
        let mut p = HomePage::build(None, None, pixo_core::no_wake());
        p.s = state;
        p.shown = true;
        p
    }

    /// Home with made-up data in one of its states, for screenshots.
    pub fn sample(kind: Sample) -> HomePage {
        sample::page(kind)
    }

    /// What the shell knows that Home shows (a call in progress, power saving).
    pub fn set_feed(&mut self, feed: HomeFeed) {
        if feed.call.is_none() {
            self.card_media = false;
        }
        self.feed = feed;
    }

    /// What Home asked for since the last call.
    pub fn take_events(&mut self) -> Vec<HomeEvent> {
        std::mem::take(&mut self.events)
    }

    /// The wireless batteries, for [`device_rings`] in the status line (fresh as of the last frame drawn).
    pub fn batteries(&self) -> &[DeviceBattery] {
        &self.s.batteries
    }

    /// The song finder (so the shell can announce an answer that arrives while the notch is closed).
    pub fn song_state(&self) -> FindState {
        self.find_state()
    }

    /// A sheet or a list is open over the page (the shell may want Back / a click outside to close it first).
    pub fn overlay_open(&self) -> bool {
        self.sheet.open || self.dev_open
    }

    fn pull(&mut self, now: f64) {
        let Some(svc) = &self.svc else { return };
        let media = svc.media.snapshot();
        let audio = svc.audio.snapshot();
        if self.s.media.current != media.current || self.s.media.track_serial != media.track_serial {
            self.seek = None;
        }
        // Matching a session scans mixer paths. A changing playhead doesn't
        // invalidate that mapping, but a new player or mixer snapshot does.
        if self.s.media.source_app != media.source_app || self.s.media.current != media.current
            || !Arc::ptr_eq(&self.s.audio, &audio)
        {
            let app_volume = if media.has_session() {
                svc.audio.find_app(&media.source_app).map(|a| (a.key, a.volume))
            } else {
                None
            };
            if self.s.app_volume.as_ref().map(|a| &a.0) != app_volume.as_ref().map(|a| &a.0) {
                self.app_touch = None;
            }
            self.s.app_volume = app_volume;
        }
        self.s.media = media;
        self.s.audio = audio;
        self.s.power = svc.power.snapshot();
        self.s.brightness = svc.brightness.snapshot();
        self.s.monitor = svc.monitor.snapshot();
        self.s.radio = svc.radio.snapshot();
        self.s.focus = svc.focus.snapshot();
        // Rebuild the merged Bluetooth and receiver list on service updates,
        // not for every frame of a playing record. No extra timer is required.
        if self.devices_dirty || now - self.devices_at >= 1.0 {
            self.devices_dirty = false;
            self.devices_at = now;
            self.s.bt = svc.bluetooth.snapshot();
            self.s.batteries = all_batteries(&svc.devices.snapshot(), &self.s.bt.connected);
        }
    }

    fn app_vol_now(&self, now: f64) -> Option<f32> {
        let (_, v) = self.s.app_volume.as_ref()?;
        Some(self.app_touch.filter(|t| now - t.1 < 0.9).map(|t| t.0).unwrap_or(*v))
    }

    fn set_app_volume(&mut self, v: f32, now: f64) {
        self.app_touch = Some((v, now));
        if let (Some(svc), Some((key, _))) = (&self.svc, &self.s.app_volume) {
            svc.audio.set_app_volume(key, v);
        }
        self.tick(v);
    }

    /// The volume sliders: a light tick every few percent as you move them, higher the louder.
    fn tick(&mut self, v: f32) {
        if self.vol_tick < 0.0 || (v - self.vol_tick).abs() >= 0.04 {
            self.vol_tick = v;
            pixo_sound::tick(v as f64);
        }
    }

    /// A radio as the tile shows it: what you asked for until Windows agrees; a refusal shakes the tile.
    fn radio_shown(&mut self, i: usize, real: bool, now: f64) -> bool {
        match self.radio_want[i] {
            Some((want, _)) if want == real => {
                self.radio_want[i] = None;
                real
            }
            Some((want, at)) if now - at < 1.2 => want,
            Some(_) => {
                self.radio_want[i] = None;
                if self.svc.is_some() {
                    self.shake_at[i] = now;
                    pixo_sound::play("Oops");
                }
                real
            }
            None => real,
        }
    }

    fn tiles(&mut self, cx: &Cx, now: f64) -> Vec<(u8, Tile)> {
        let th = cx.th;
        let s = self.s.clone();
        let mut out = Vec::with_capacity(7);
        let shake = |at: f64| tiles::shake_at((now - at) as f32);
        let blue = match th.key {
            "minimal" => pixo_ui::rgb(0x49775F),
            "liquid" => pixo_ui::rgb(0x506EB9),
            "crystal" => pixo_ui::rgb(0x7851C6),
            "abyss" => pixo_ui::rgb(0x007D82),
            "g6" => pixo_ui::rgb(0xB63873),
            "coffee" => th.accent.mix(pixo_ui::rgb(0x482511), 0.58),
            _ => th.c(sys::BLUE),
        };
        // (tiles say more than on / off: Wi-Fi on but not connected, Bluetooth on with nothing connected)
        let idle = blue.mix(th.c(pixo_ui::rgb(0x26262A)), 0.55).a(1.0);
        if s.radio.has_wifi {
            let on = self.radio_shown(0, s.radio.wifi_on, now);
            let (label, tip) = words::wifi(&pixo_power::radio::RadioSnapshot { wifi_on: on, ..s.radio.clone() }, cx.settings.show_wifi_name);
            let connected = on && s.radio.network_name.as_deref().is_some_and(|n| !n.is_empty());
            out.push((0, Tile { id: id("home.tile.wifi"), glyph: "\u{E701}", label, on, color: if connected { blue } else { idle }, tip, battery: None, live: None, shake: shake(self.shake_at[0]) }));
        }
        if s.radio.has_bluetooth {
            let on = self.radio_shown(1, s.radio.bluetooth_on, now);
            let (label, tip) = words::bluetooth(&pixo_power::radio::RadioSnapshot { bluetooth_on: on, ..s.radio.clone() }, &s.bt);
            let device = on && s.bt.primary.is_some();
            out.push((1, Tile { id: id("home.tile.bt"), glyph: "\u{E702}", label, on, color: if device { blue } else { idle }, tip, battery: None, live: None, shake: shake(self.shake_at[1]) }));
        }
        let air = self.radio_shown(2, s.radio.airplane_on, now);
        out.push((2, Tile { id: id("home.tile.air"), glyph: "\u{E709}", label: t("Airplane"), on: air, color: th.c(sys::ORANGE), tip: t("Airplane mode"), battery: None, live: None, shake: shake(self.shake_at[2]) }));
        out.push((3, Tile { id: id("home.tile.focus"), glyph: "\u{E708}", label: if s.focus.on { pixo_core::loc::t_key("tile:Focus on", "Focus on") } else { pixo_core::loc::t_key("tile:Focus", "Focus") }, on: s.focus.on, color: th.c(sys::INDIGO), tip: t("Focus · do not disturb"), battery: None, live: None, shake: 0.0 }));
        if s.audio.has_mic {
            let muted = s.audio.mic_muted;
            let live = (!muted).then_some((self.mic_level, self.gate.voiced));
            out.push((4, Tile { id: id("home.tile.mic"), glyph: if muted { "\u{EC54}" } else { "\u{E720}" }, label: t(if muted { "Muted" } else { "Live" }), on: muted, color: th.c(sys::RED), tip: t(if muted { "Microphone muted" } else { "Microphone live" }), battery: None, live, shake: 0.0 }));
        }
        if s.power.has_battery && cx.settings.show_battery_tile {
            let p = &s.power;
            out.push((5, Tile { id: id("home.tile.battery"), glyph: "\u{E83F}", label: format!("{}%", p.percent), on: p.saver || p.charging || p.on_battery && p.percent <= 20, color: if p.saver { pixo_ui::rgb(0xFFCC20) } else { th.c(if p.charging { sys::GREEN } else { sys::RED }) }, tip: format!("{}\n{}", words::battery_tip(p), t(if p.saver { "Battery details · Ctrl+click to turn off energy saver" } else { "Battery details · Ctrl+click to turn on energy saver" })), battery: Some((p.percent as f32 / 100.0, p.charging, p.saver)), live: None, shake: 0.0 }));
        }
        let (glyph, name) = words::power_mode(s.power.mode);
        let label = t(name);
        out.push((6, Tile { id: id("home.tile.power"), glyph, tip: format!("{} · {label}", t("Power mode")), label, on: s.power.mode != PowerMode::Balanced, color: th.c(if s.power.mode == PowerMode::Efficiency { sys::GREEN } else { sys::ORANGE }), battery: None, live: None, shake: 0.0 }));
        out
    }

    /// The mic icon's glow follows your voice: twenty readings a second, only while Home is on screen.
    fn mic_live(&mut self, ui: &mut Ui) {
        let Some(svc) = &self.svc else { return };
        if !self.s.audio.has_mic || self.s.audio.mic_muted || !self.shown {
            self.mic_level = 0.0;
            self.gate.reset();
            return;
        }
        let now = ui.st.time;
        ui.wake_in(0.05);
        if now - self.mic_at < 0.05 {
            return;
        }
        self.mic_at = now;
        let Some(peak) = svc.audio.mic_peak() else { return };
        self.gate.feed(peak as f64, 0.05);
        let target = if self.gate.voiced { 0.35 + 0.65 * self.gate.level as f32 } else { 0.0 };
        // quick to light, gentle to fade: it follows the voice without flicker
        self.mic_level += (target - self.mic_level) * if target > self.mic_level { 0.6 } else { 0.22 };
        if self.mic_level < 0.02 {
            self.mic_level = 0.0;
        }
    }

    fn draw_tiles(&mut self, ui: &mut Ui, cx: &mut Cx, row: Rect) {
        let now = ui.st.time;
        let tiles = self.tiles(cx, now);
        let n = tiles.len().max(1) as f32;
        let w = row.w / n;
        if tiles.iter().any(|t| t.1.shake != 0.0) {
            ui.animate();
        }
        let mut held_any = false;
        for (i, (kind, tile)) in tiles.iter().enumerate() {
            let cell = rect(row.x + i as f32 * w, row.y, w, row.h);
            let resp = tiles::tile(ui, cx.th, cell, tile);
            // hold the Wi-Fi or Bluetooth tile: its sheet zooms out of it (and the tile doesn't toggle)
            let mut fired = false;
            if *kind <= 1 {
                if resp.pressed {
                    self.hold = Some((*kind, now, false));
                }
                if let Some((k, since, done)) = self.hold {
                    if k == *kind {
                        held_any = true;
                        fired = done;
                        if resp.held && resp.hovered && !done {
                            if now - since >= 0.42 {
                                self.hold = Some((k, since, true));
                                fired = true;
                                let key = tiles::key_rect(cx.th, cell);
                                self.open_sheet(if k == 0 { sheet::Kind::Wifi } else { sheet::Kind::Bt }, pt(key.cx(), cell.y + 21.0), now);
                            } else {
                                ui.wake_in(0.42 - (now - since));
                            }
                        }
                        if !resp.held {
                            self.hold = None;
                        }
                    }
                }
            }
            let settings = match kind {
                0 => "ms-settings:network-wifi",
                1 => "ms-settings:bluetooth",
                2 => "ms-settings:network-airplanemode",
                3 => "ms-settings:quietmomentshome",
                4 => "ms-settings:privacy-microphone",
                _ => "ms-settings:powersleep",
            };
            if resp.right_clicked {
                // right-click a tile: the matching Windows settings page
                shell::launch(settings);
                cx.cmds.push(Cmd::Close);
            }
            if !resp.clicked || fired {
                continue;
            }
            if *kind != 5 { pixo_sound::play(if tile.on { "Off" } else { "On" }); }
            match kind {
                0..=2 => {
                    let want = !tile.on;
                    self.radio_want[*kind as usize] = Some((want, now));
                    ui.wake_in(1.25);
                    if let Some(svc) = &self.svc {
                        match kind {
                            0 => svc.radio.set_wifi(want),
                            1 => svc.radio.set_bluetooth(want),
                            _ => svc.radio.set_airplane(want),
                        }
                    }
                }
                3 => {
                    self.s.focus.on = !self.s.focus.on;
                    if let Some(svc) = &self.svc {
                        svc.focus.toggle();
                    }
                }
                4 => {
                    if let Some(svc) = &self.svc {
                        svc.audio.toggle_mic();
                    }
                }
                5 => cx.cmds.push(Cmd::battery_click(ui.input.ctrl)),
                _ => {
                    self.s.power.mode = self.s.power.mode.next();
                    if let Some(svc) = &self.svc {
                        svc.power.cycle_mode();
                    }
                }
            }
        }
        if !held_any {
            self.hold = None;
        }
    }

    /// One slider row: an icon or a button on the left, the slider, a number or a button on the right.
    // Layout only. Every level sits directly on the theme, even on glass.
    fn level_row(th: &Theme, row: Rect) -> (Rect, Rect, Rect) {
        let pad = if th.is_neon() { 8.0 } else { 6.0 };
        let h = (row.h - 6.0).min(24.0);
        (rect(row.x, row.y, 30.0, row.h), rect(row.x + 30.0 + pad, row.cy() - h / 2.0, row.w - 60.0 - 2.0 * pad, h), rect(row.right() - 30.0, row.y, 30.0, row.h))
    }

    fn draw_levels(&mut self, ui: &mut Ui, cx: &mut Cx, area: Rect) {
        let th = cx.th;
        let now = ui.st.time;
        let (bri, ext) = (self.s.brightness.supported, self.s.monitor.supported);
        let rows = 1 + bri as usize + ext as usize;
        // three sliders only fit with slightly tighter rows; with two, keep the roomier layout
        let (rh, gap) = if rows == 3 { (24.0, 2.0) } else { (30.0, 4.0) };
        let mut y = area.bottom() - rows as f32 * rh - (rows as f32 - 1.0) * gap;

        // ── volume: mute · bars · where the sound goes
        let (left, mid, right) = Self::level_row(th, rect(area.x, y, area.w, rh));
        let audio = self.s.audio.clone();
        let mut v = self.vol_touch.filter(|t| now - t.1 < 0.9).map(|t| t.0).unwrap_or(if audio.muted { 0.0 } else { audio.volume });
        let b = (rh - 0.0).min(30.0);
        let mute = circle_button(ui, th, id("home.mute"), left.place(b, b, 0.5, 0.5), words::level_glyph(v), 15.0);
        ui.tip(&mute, left, &t(if audio.muted { "Unmute" } else { "Mute" }));
        if mute.clicked {
            self.vol_touch = Some((if audio.muted { audio.volume } else { 0.0 }, now));
            if let Some(svc) = &self.svc {
                svc.audio.toggle_mute();
            }
            pixo_sound::play(if audio.muted { "On" } else { "Hush" });
        }
        let s = level_slider(ui, th, id("home.volume"), mid, &mut v, Look::Bars, 7.0);
        if s.changed {
            self.vol_touch = Some((v, now));
            if let Some(svc) = &self.svc {
                svc.audio.set_volume(v);
            }
            self.tick(v);
        }
        let out_glyph = if audio.output_is_headphones { "\u{E7F6}" } else { "\u{E7F5}" };
        // its button stays lit while the list is open
        let lit = if self.dev_open { th.accent.mix(pixo_ui::Color::WHITE, 0.3) } else { th.ink };
        let out = pixo_kit::circle_button_in(ui, th, id("home.output"), right.place(b, b, 0.5, 0.5), out_glyph, 15.0, lit);
        ui.tip(&out, right, &audio.output_name);
        if out.clicked {
            self.dev_open = !self.dev_open;
            if self.dev_open {
                // always opens on speakers / headphones; one list at a time
                self.dev_tab = 0;
                self.mix_order.clear();
                self.close_sheet(cx);
                if let Some(svc) = &self.svc {
                    svc.audio.refresh_devices();
                }
            }
        }
        y += rh + gap;

        // ── brightness: the laptop's screen, then the monitor's (told apart by their icons when both show)
        let sun = |ui: &mut Ui, y: f32, key: &str, glyph: &str, tip: &str, level: u8, touch: &mut Option<(f32, f64)>| -> Option<i32> {
            let (left, mid, right) = Self::level_row(th, rect(area.x, y, area.w, rh));
            let mut v = touch.filter(|t| now - t.1 < 0.9).map(|t| t.0).unwrap_or(level as f32 / 100.0);
            let lr = ui.interact(pixo_ui::mix(id(key), 9), left);
            // the icon glows with the level: dim when the screen is dim
            ui.cv.text(glyph, left, &TextStyle::icon(15.0, th.ink.fade(0.5 + 0.5 * v)));
            ui.tip(&lr, left, tip);
            let s = level_slider(ui, th, id(key), mid, &mut v, Look::Sun, 4.0);
            ui.cv.text(&format!("{}", (v * 100.0).round() as i32), right, &th.text_dim(12.0).medium().tabular().center().middle());
            if s.changed {
                *touch = Some((v, now));
                return Some((v * 100.0).round() as i32);
            }
            None
        };
        if bri {
            let level = self.s.brightness.level;
            let mut touch = self.bri_touch;
            if let Some(set) = sun(ui, y, "home.brightness", if ext { "\u{E7F8}" } else { "\u{E706}" }, &t(if ext { "Laptop screen brightness" } else { "Brightness" }), level, &mut touch) {
                if let Some(svc) = &self.svc {
                    svc.brightness.set(set);
                }
            }
            self.bri_touch = touch;
            y += rh + gap;
        }
        if ext {
            let level = self.s.monitor.level;
            let mut touch = self.ext_touch;
            if let Some(set) = sun(ui, y, "home.monitor", "\u{E7F4}", &t("Monitor brightness"), level, &mut touch) {
                if let Some(svc) = &self.svc {
                    svc.monitor.set(set);
                }
            }
            self.ext_touch = touch;
        }
    }
}

impl Page for HomePage {
    fn music_beat(&self) -> f32 {
        if self.s.media.playing && !self.feed.eco { self.beat } else { 0. }
    }
    fn draw_status(&self, ui: &mut Ui, th: &Theme, room: Rect) -> f32 {
        device_rings(ui, th, pt(room.x, room.cy()), room.w, self.batteries())
    }

    fn release_graphics(&mut self) {
        self.art = Default::default();
        self.call_pic = Default::default();
        self.song.cover = Default::default();
        self.song.pic = None;
    }

    fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        self.pull(ui.st.time);
        if std::mem::take(&mut self.release_keyboard) {
            cx.cmds.push(Cmd::WantKeyboard(false));
            cx.cmds.push(Cmd::HoldOpen(false));
        }
        if cx.current && self.shown {
            if let Some((kind, origin)) = self.resume_sheet.take() {
                *ui.edit_state(id("home.sheet.password")) = Default::default();
                self.restore_sheet(kind, origin, ui.st.time);
            }
            self.mic_live(ui);
        }
        let area = rect(r.x + PAGE_INSET, r.y, r.w - 2.0 * PAGE_INSET, r.h);
        let ext = self.s.monitor.supported && self.s.brightness.supported;
        let (gap1, gap2) = if ext { (8.0, 4.0) } else { (12.0, 8.0) };
        let cards = rect(area.x, area.y, area.w, 64.0);
        let toggles = rect(area.x, cards.bottom() + gap1, area.w, 64.0);
        let levels = rect(area.x, toggles.bottom() + gap2, area.w, area.bottom() - toggles.bottom() - gap2);

        // a sheet or the sound list is up: what's under it makes way (the sliders stay under the sound list)
        let sheet = ui.tween(id("home.under.sheet"), if self.sheet.open { 1.0 } else { 0.0 }, if self.sheet.open { 0.12 } else { 0.18 }, pixo_ui::Ease::OutCubic);
        let list = ui.tween(id("home.under.list"), if self.dev_open { 1.0 } else { 0.0 }, if self.dev_open { 0.12 } else { 0.18 }, pixo_ui::Ease::OutCubic);
        let top = (1.0 - sheet) * (1.0 - list);
        if top > 0.01 {
            ui.push_alpha(top);
            ui.push_disabled(self.sheet.open || self.dev_open);
            self.draw_cards(ui, cx, cards);
            self.draw_tiles(ui, cx, toggles);
            ui.pop();
            ui.pop();
        }
        if sheet < 0.99 {
            ui.push_alpha(1.0 - sheet);
            ui.push_disabled(self.sheet.open);
            self.draw_levels(ui, cx, levels);
            ui.pop();
            ui.pop();
        }
        self.draw_outputs(ui, cx, rect(area.x, area.y, area.w, toggles.bottom() - area.y));
        self.draw_sheet(ui, cx, area);
    }

    fn shown(&mut self, _cx: &mut Cx) {
        self.shown = true;
        self.devices_dirty = true;
        if let Some(start) = self.start.take() {
            self.svc = Some(start());
            self.finder = Some(Finder::new(self.wake.clone()));
        }
        if let Some(svc) = &self.svc {
            svc.set_active(true);
            // Activation already refreshes power. Avoid accumulating hardware scans
            // when swiping through Home or briefly dipping in and out of the notch.
            let now = std::time::Instant::now();
            if controls_due(self.controls_checked, now) {
                self.controls_checked = Some(now);
                svc.brightness.refresh();
                svc.radio.refresh();
                svc.monitor.refresh(0, false);
            }
        }
    }

    fn background(&mut self, _: &mut pixo_core::settings::Settings) {
        self.devices_dirty = true;
    }

    fn hidden(&mut self) {
        self.shown = false;
        if let Some(svc) = &self.svc {
            svc.set_active(false);
        }
        self.hold = None;
        self.mix_drag = None;
        self.seek = None;
        // Keep only the route. Disconnect discovery and discard passwords,
        // in-flight actions and stale device data while hidden.
        if self.sheet.open {
            let old = std::mem::take(&mut self.sheet);
            self.release_keyboard = old.typing();
            self.resume_sheet = Some((old.kind, old.origin()));
            old.cancel_all();
        }
        self.gate.reset();
        self.mic_level = 0.0;
    }
}

mod sample;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_radio_shows_what_was_asked_until_windows_agrees() {
        let mut p = HomePage::with_state(State::default());
        p.radio_want[0] = Some((true, 10.0));
        assert!(p.radio_shown(0, false, 10.5), "asked on: shown on");
        assert!(p.radio_shown(0, true, 10.6), "Windows agreed");
        assert_eq!(p.radio_want[0], None);
        p.radio_want[0] = Some((true, 20.0));
        assert!(!p.radio_shown(0, false, 21.5), "it never came on: back to the truth");
        assert_eq!(p.radio_want[0], None);
    }

    #[test]
    fn the_deck_holds_the_call_and_every_player() {
        let mut p = HomePage::sample(Sample::Playing);
        assert_eq!(p.deck().len(), 1);
        p.set_feed(HomeFeed { call: Some(CallCard { name: "Discord".into(), ..Default::default() }), ..Default::default() });
        let deck = p.deck();
        assert_eq!(deck[0], Card::Call);
        assert!(p.call_in_front());
        assert_eq!(p.front(&deck), 0);
        p.step_card(1, 5.0);
        assert!(!p.call_in_front(), "flipped to the music");
        assert_eq!(p.take_events(), vec![HomeEvent::Pinned(deck[1])]);
        p.step_card(1, 6.0);
        assert!(p.call_in_front(), "and round again");
        p.set_feed(HomeFeed::default());
        assert!(!p.call_in_front());
    }

    #[test]
    fn every_sample_builds() {
        for k in [Sample::Playing, Sample::Idle, Sample::Monitor, Sample::Call, Sample::Outputs, Sample::Mixer, Sample::Wifi, Sample::WifiPassword, Sample::WifiOff, Sample::Bluetooth, Sample::SongListening, Sample::SongFound] {
            let p = HomePage::sample(k);
            assert_eq!(p.overlay_open(), matches!(k, Sample::Outputs | Sample::Mixer | Sample::Wifi | Sample::WifiPassword | Sample::WifiOff | Sample::Bluetooth), "{k:?}");
        }
    }
}

#[test]
fn reopen_keeps_radio_route_without_password() {
    let mut p = HomePage::sample(Sample::WifiPassword);
    assert!(p.sheet.net_open.is_some());
    p.hidden();
    assert!(!p.sheet.open && p.sheet.net_open.is_none());
    let (kind, origin) = p.resume_sheet.take().unwrap();
    p.restore_sheet(kind, origin, 1.);
    assert!(p.sheet.open && p.sheet.kind == sheet::Kind::Wifi);
    assert!(p.sheet.net_open.is_none() && !p.sheet.typing());
}

fn controls_due(last: Option<std::time::Instant>, now: std::time::Instant) -> bool {
    last.is_none_or(|t| now.saturating_duration_since(t).as_secs() >= 2)
}

#[test]
fn rapid_reopening_shares_one_controls_scan() {
    let start=std::time::Instant::now();
    assert!(controls_due(None,start));
    assert!(!controls_due(Some(start),start+std::time::Duration::from_millis(250)));
    assert!(controls_due(Some(start),start+std::time::Duration::from_secs(2)));
}
