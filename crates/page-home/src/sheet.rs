//! Hold the Wi-Fi or Bluetooth tile on Home (like a phone): a compact sheet zooms out of the tile.
//!  • Wi-Fi: the networks around (signal, lock, the one you're on), tap to join; a new secured network opens a
//!    password line right under it (Enter joins, the eye shows it); a wrong password shakes it. The network you're
//!    on: Disconnect / Forget. Windows only names the networks around when Location is on: then a line offers the
//!    switch, and your saved networks are listed meanwhile (they still join).
//!  • Bluetooth: your devices (connected first, battery), tap to connect or disconnect; Nearby: devices in pairing
//!    mode, tap to pair (the code to compare is shown when the device has one).
//! Everything slow (scans, joining, connecting, pairing) runs on its own thread and reports back through `Shared`.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use pixo_core::loc::t;
use pixo_kit::theme::{NEON_CYAN, NEON_NIGHT};
use pixo_kit::{sys, Cmd, Cx, Theme};
use pixo_power::bluetooth::link::{self, BtNearby, Discovery};
use pixo_power::bluetooth::BtDevice;
use pixo_power::devices::DeviceKind;
use pixo_power::wifi::{self, JoinResult, WifiNet};
use pixo_ui::{argb, id, mix, pt, rect, stop, vk, Color, Cursor, Ease, EditStyle, Id, Paint, Point, Rect, TextStyle, Ui};

use crate::looks::dots;
use crate::tiles::shake_at;
use crate::HomePage;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Kind {
    #[default]
    Wifi,
    Bt,
}

/// What the worker threads leave for the next frame.
#[derive(Default)]
pub(crate) struct Shared {
    /// A fresh list: the networks, whether Location is needed to see more, the network we're on.
    nets: Option<(Vec<WifiNet>, bool, Option<String>)>,
    scans: u32,
    joined: Option<(WifiNet, JoinResult, bool)>,
    /// Bluetooth jobs that ended: the device, what was asked (0 connect, 1 disconnect, 2 pair, 3 forget), how it went.
    bt_done: Vec<(String, u8, Result<(), String>)>,
    nearby: Option<Vec<BtNearby>>,
    /// A pairing code to compare: (device, code).
    code: Option<(String, String)>,
}

#[derive(Default)]
pub(crate) struct Sheet {
    pub open: bool,
    pub kind: Kind,
    opened_at: f64,
    /// Where it zooms out of (the tile's middle).
    origin: Point,
    shared: Arc<Mutex<Shared>>,
    cancel: Arc<AtomicBool>,
    last_tick: f64,
    /// The switch was flipped: what it should show until Windows agrees, and when to look again.
    switched: Option<(bool, f64)>,

    pub nets: Vec<WifiNet>,
    pub needs_location: bool,
    pub current: Option<String>,
    /// The row showing its password line or its actions.
    pub net_open: Option<String>,
    pub joining: Option<String>,
    /// A line under a row: (the row, the words).
    pub note: Option<(String, String)>,
    pub scanning: bool,
    pub show_password: bool,
    password: String,
    scanned_at: f64,
    jiggle_at: f64,
    focus_pending: bool,
    typing: bool,
    /// "Forget it?" was asked for this one ("wifi:<ssid>" or a device id).
    pub forget: Option<String>,

    pub nearby: Vec<BtNearby>,
    pub busy: HashSet<String>,
    discovery: Option<Discovery>,
    pub bt_scanning: bool,
    scan_until: f64,
}

impl Sheet {
    /// Tells its threads to stop (the sheet is going away without a frame to close it in).
    pub(crate) fn cancel_all(self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    /// Whether a password box had the keyboard.
    pub(crate) fn typing(&self) -> bool {
        self.typing
    }

    pub(crate) fn origin(&self) -> Point { self.origin }

    /// A sheet already open and settled, showing made-up lists (screenshots).
    pub(crate) fn sample(kind: Kind, origin: Point) -> Sheet {
        Sheet { open: true, kind, opened_at: -10.0, origin, jiggle_at: -10.0, ..Sheet::default() }
    }
}

fn lock(m: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn spawn(f: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name("pixo-home-radio".into()).spawn(f) {
        pixo_core::log!("home: no thread ({e})");
    }
}

fn bt_glyph(kind: DeviceKind) -> &'static str {
    match kind {
        DeviceKind::Other => "\u{E702}",
        k => crate::rings::kind_glyph(k),
    }
}

fn kind_of(category: &str, name: &str) -> DeviceKind {
    BtDevice { category: category.to_string(), name: name.to_string(), ..Default::default() }.kind()
}

/// What happens when a network's row is tapped.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Tap {
    /// Open or close its line (its actions when connected, its password otherwise).
    Toggle,
    /// A work or school network: Windows' own page joins it.
    Settings,
    Join,
    AskPassword,
}

pub(crate) fn wifi_tap(n: &WifiNet, open: bool) -> Tap {
    if n.connected || open {
        Tap::Toggle
    } else if n.enterprise() {
        Tap::Settings
    } else if n.saved || !n.needs_password() {
        Tap::Join
    } else {
        Tap::AskPassword
    }
}

/// A password that can't be right isn't sent: WPA asks for 8 characters (WEP and open-style ones don't).
pub(crate) fn password_problem(n: &WifiNet, p: &str) -> Option<&'static str> {
    if p.is_empty() {
        Some("")
    } else if n.auth != 1 && n.auth != 2 && p.chars().count() < 8 {
        Some("Wi-Fi passwords have at least 8 characters")
    } else {
        None
    }
}

/// The networks as listed: the one we're on marked (and first when the list is the saved ones).
pub(crate) fn arrange(nets: &[WifiNet], on: Option<&str>, located: bool) -> Vec<WifiNet> {
    let mut list: Vec<WifiNet> = nets
        .iter()
        .cloned()
        .map(|mut n| {
            n.connected = n.connected || on.is_some_and(|o| n.ssid == o || n.profile_name.as_deref() == Some(o));
            n
        })
        .collect();
    if !located {
        list.sort_by_key(|n| !n.connected);
    }
    list
}

struct Look {
    acc: Color,
    neon: bool,
}

/// A small button in the sheet (Join, Disconnect, Forget). 24 high; returns its width and whether it was clicked.
fn chip(ui: &mut Ui, th: &Theme, lk: &Look, cid: Id, at: Point, text: &str, strong: bool, danger: bool) -> (f32, bool) {
    let st = th.text(11.0).middle().center();
    let w = (ui.cv.measure(text, &st, f32::INFINITY).w + 21.0).ceil();
    let r = rect(at.x, at.y, w, 24.0);
    let resp = ui.interact(cid, r);
    if resp.hovered {
        ui.cursor(Cursor::Hand);
    }
    let hot = ui.fade(mix(cid, 1), resp.hovered || resp.held, 0.09);
    let acc = if danger { th.c(sys::RED) } else { lk.acc };
    let tinted = strong || danger;
    let rad = pixo_kit::control_radius(th, r);
    ui.cv.fill_rrect(r, rad, if tinted { acc.a(0.25 + 0.16 * hot) } else { th.ink.a(0.094 + 0.08 * hot) });
    ui.cv.stroke_rrect(r, rad, if tinted { acc.a(0.5) } else { th.ink.a(0.125) }, 1.0);
    ui.cv.text(text, r, &st.color(if tinted { acc.mix(Color::WHITE, 0.4) } else { th.ink }));
    (w, resp.clicked)
}

fn section(ui: &mut Ui, th: &Theme, lk: &Look, x: f32, y: f32, w: f32, text: &str, working: bool) -> f32 {
    let text = if lk.neon { text.to_uppercase() } else { text.to_string() };
    let st = th.text_dim(11.0).semibold().middle().trim();
    let tw = ui.cv.measure(&text, &st, w - 40.0).w;
    ui.cv.text(&text, rect(x + 8.0, y + 6.0, w - 40.0, 15.0), &st);
    if working {
        dots(ui, th, pt(x + 8.0 + tw + 6.0, y + 14.0), lk.acc);
    }
    25.0
}

fn note(ui: &mut Ui, th: &Theme, lk: &Look, x: f32, y: f32, w: f32, text: &str) -> f32 {
    let good = text.starts_with("Code");
    let color = if good { lk.acc.mix(Color::WHITE, 0.3) } else { th.c(sys::RED).mix(Color::WHITE, 0.35) };
    let st = th.text(11.0).color(color).wrap().line_height(15.0);
    let h = ui.cv.measure(text, &st, w - 38.0).h.ceil();
    ui.cv.text(text, rect(x + 32.0, y - 1.0, w - 38.0, h + 1.0), &st);
    h + 4.0
}

fn empty(ui: &mut Ui, th: &Theme, x: f32, y: f32, w: f32, glyph: &str, title: &str, line: &str) -> f32 {
    ui.cv.text(glyph, rect(x, y + 22.0, w, 24.0), &TextStyle::icon(20.0, th.ink.a(0.38)));
    ui.cv.text(title, rect(x, y + 54.0, w, 17.0), &th.text(12.0).semibold().center().middle());
    ui.cv.text(line, rect(x, y + 73.0, w, 15.0), &th.text_dim(11.0).center().middle());
    92.0
}

/// A list row: lit when it's the one in use. Returns (hovered, clicked).
fn row(ui: &mut Ui, th: &Theme, lk: &Look, rid: Id, r: Rect, lit: bool) -> (bool, bool) {
    let resp = ui.interact(rid, r);
    if resp.hovered {
        ui.cursor(Cursor::Hand);
    }
    let hot = ui.fade(mix(rid, 1), resp.hovered || resp.held, 0.08);
    let rad = if lk.neon { 0.0 } else { th.radius(9.0) };
    if lit {
        ui.cv.fill_rrect(r, rad, lk.acc.a(0.14 + 0.03 * hot));
        if lk.neon {
            ui.cv.fill_rect(rect(r.x, r.y, 2.0, r.h), lk.acc.a(0.56));
        }
    } else if hot > 0.01 {
        ui.cv.fill_rrect(r, rad, th.ink.a(0.07 * hot));
    }
    (resp.hovered, resp.clicked)
}

impl HomePage {
    fn sheet_look(&self, th: &Theme) -> Look {
        let acc = if th.is_neon() {
            NEON_CYAN
        } else if self.sheet.kind == Kind::Wifi {
            th.c(sys::BLUE)
        } else {
            th.c(sys::INDIGO).mix(Color::WHITE, 0.16)
        };
        Look { acc, neon: th.is_neon() }
    }

    fn radio_on(&self) -> bool {
        let real = if self.sheet.kind == Kind::Wifi { self.s.radio.wifi_on } else { self.s.radio.bluetooth_on };
        self.sheet.switched.map(|s| s.0).unwrap_or(real)
    }

    pub(crate) fn open_sheet(&mut self, kind: Kind, origin: Point, now: f64) {
        self.restore_sheet(kind, origin, now);
        pixo_sound::play("Pick");
    }

    pub(crate) fn restore_sheet(&mut self, kind: Kind, origin: Point, now: f64) {
        self.dev_open = false;
        let old = std::mem::take(&mut self.sheet);
        old.cancel.store(true, Ordering::SeqCst);
        self.sheet = Sheet { open: true, kind, opened_at: now, origin, last_tick: now, scanned_at: -100.0, jiggle_at: -1.0, ..Sheet::default() };
        self.sheet_refresh(true, now);
        if kind == Kind::Bt {
            self.start_bt_scan(now);
        }
    }

    pub(crate) fn close_sheet(&mut self, cx: &mut Cx) {
        if !self.sheet.open {
            return;
        }
        self.sheet.open = false;
        self.sheet.cancel.store(true, Ordering::SeqCst);
        self.sheet.discovery = None;
        self.sheet.bt_scanning = false;
        self.sheet.password.clear();
        self.end_typing(cx);
    }

    fn end_typing(&mut self, cx: &mut Cx) {
        if self.sheet.typing {
            self.sheet.typing = false;
            cx.cmds.push(Cmd::WantKeyboard(false));
            cx.cmds.push(Cmd::HoldOpen(false));
        }
    }

    /// Wi-Fi: reads the list again (and asks the adapter to look around now and then). Bluetooth: checks with Windows.
    fn sheet_refresh(&mut self, scan: bool, now: f64) {
        let Some(svc) = &self.svc else { return };
        if !self.sheet.open {
            return;
        }
        if self.sheet.kind == Kind::Bt {
            if self.s.radio.bluetooth_on {
                svc.bluetooth.resync();
            } else {
                svc.bluetooth.radio_off();
            }
            return;
        }
        // a password being typed or a join in progress: the list holds still
        if !self.s.radio.wifi_on || self.sheet.scanning || self.sheet.net_open.is_some() && self.sheet.typing || self.sheet.joining.is_some() {
            return;
        }
        let look = scan || now - self.sheet.scanned_at > 12.0;
        if look {
            self.sheet.scanned_at = now;
        }
        self.sheet.scanning = true;
        let (shared, cancel, wake) = (self.sheet.shared.clone(), self.sheet.cancel.clone(), self.wake.clone());
        spawn(move || {
            if look {
                wifi::scan();
            }
            let mut nets = wifi::list();
            let needs = wifi::needs_location();
            if look && !needs {
                for _ in 0..26 {
                    if cancel.load(Ordering::SeqCst) {
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                nets = wifi::list();
            }
            if needs {
                nets = wifi::saved();
            }
            let mut s = lock(&shared);
            s.nets = Some((nets, needs, wifi::current_name()));
            s.scans += 1;
            drop(s);
            wake();
        });
    }

    /// Re-reads the list after `wait_ms` (after a disconnect, a forget), running `first` before.
    fn wifi_job(&mut self, wait_ms: u64, first: impl FnOnce() + Send + 'static) {
        if self.svc.is_none() {
            return;
        }
        let (shared, cancel, wake) = (self.sheet.shared.clone(), self.sheet.cancel.clone(), self.wake.clone());
        spawn(move || {
            first();
            std::thread::sleep(Duration::from_millis(wait_ms));
            if cancel.load(Ordering::SeqCst) {
                return;
            }
            let needs = wifi::needs_location();
            let nets = if needs { wifi::saved() } else { wifi::list() };
            lock(&shared).nets = Some((nets, needs, wifi::current_name()));
            wake();
        });
    }

    fn join_wifi(&mut self, n: &WifiNet, password: Option<String>, cx: &mut Cx) {
        if self.sheet.joining.is_some() {
            return;
        }
        self.sheet.joining = Some(n.ssid.clone());
        self.sheet.note = None;
        self.sheet.net_open = None;
        self.sheet.password.clear();
        self.end_typing(cx);
        pixo_sound::play("Tap");
        if self.svc.is_none() {
            return;
        }
        let (shared, cancel, wake, net) = (self.sheet.shared.clone(), self.sheet.cancel.clone(), self.wake.clone(), n.clone());
        spawn(move || {
            let had = password.is_some();
            let r = wifi::join(&net, password.as_deref(), &cancel);
            drop(password);
            let needs = wifi::needs_location();
            let nets = if needs { wifi::saved() } else { wifi::list() };
            let mut s = lock(&shared);
            s.joined = Some((net, r, had));
            s.nets = Some((nets, needs, wifi::current_name()));
            drop(s);
            wake();
        });
    }

    fn start_bt_scan(&mut self, now: f64) {
        self.sheet.discovery = None;
        self.sheet.nearby.clear();
        self.sheet.bt_scanning = false;
        if self.svc.is_none() || !self.s.radio.bluetooth_on {
            return;
        }
        let (shared, wake, cancel) = (self.sheet.shared.clone(), self.wake.clone(), self.sheet.cancel.clone());
        self.sheet.discovery = link::discover(move |list| {
            if !cancel.load(Ordering::SeqCst) {
                lock(&shared).nearby = Some(list);
                wake();
            }
        });
        self.sheet.bt_scanning = self.sheet.discovery.is_some();
        self.sheet.scan_until = now + 60.0; // a minute of looking is plenty (and it's light on the radio)
    }

    fn bt_job(&mut self, dev_id: &str, what: u8, job: impl FnOnce() -> Result<(), String> + Send + 'static) {
        self.sheet.busy.insert(dev_id.to_string());
        self.sheet.note = None;
        self.sheet.forget = None;
        if self.svc.is_none() {
            return;
        }
        let (shared, wake, dev_id) = (self.sheet.shared.clone(), self.wake.clone(), dev_id.to_string());
        spawn(move || {
            let r = job();
            lock(&shared).bt_done.push((dev_id, what, r));
            wake();
        });
    }

    /// What the threads brought back since the last frame.
    fn sheet_collect(&mut self, cx: &mut Cx, now: f64) {
        let (nets, scans, joined, done, nearby, code) = {
            let mut s = lock(&self.sheet.shared);
            (s.nets.take(), std::mem::take(&mut s.scans), s.joined.take(), std::mem::take(&mut s.bt_done), s.nearby.take(), s.code.take())
        };
        if scans > 0 {
            self.sheet.scanning = false;
        }
        if let Some((n, r, had_password)) = joined {
            self.sheet.joining = None;
            match r {
                JoinResult::Joined => pixo_sound::play("Done"),
                JoinResult::WrongPassword => {
                    pixo_sound::play("Oops");
                    // (a saved one whose password changed: type the new one)
                    self.sheet.net_open = (n.saved || n.needs_password() && !(n.saved && !had_password && n.signal < 0)).then(|| n.ssid.clone());
                    self.sheet.note = Some((n.ssid.clone(), t(if n.saved { "Couldn't join: its password may have changed" } else { "Wrong password" })));
                    if self.sheet.net_open.is_some() {
                        self.sheet.focus_pending = true;
                        self.sheet.jiggle_at = now;
                    }
                }
                JoinResult::NeedsSettings => {
                    crate::shell::launch("ms-settings:network-wifi");
                    cx.cmds.push(Cmd::Close);
                }
                JoinResult::Failed => {
                    pixo_sound::play("Oops");
                    self.sheet.note = Some((n.ssid.clone(), t(if n.signal < 0 { "Couldn't join: is it in range?" } else { "Couldn't join it" })));
                }
            }
        }
        if let Some((list, needs, current)) = nets {
            // the list holds still under a password being typed
            if !(self.sheet.net_open.is_some() && self.sheet.typing) {
                self.sheet.nets = list;
            }
            self.sheet.needs_location = needs;
            self.sheet.current = current;
        }
        if let Some(list) = nearby {
            self.sheet.nearby = list;
        }
        if let Some((dev, code)) = code {
            self.sheet.note = Some((dev, pixo_core::loc::fmt("Code {0}: check it matches on the device", &[&code])));
        }
        for (dev, what, r) in done {
            self.sheet.busy.remove(&dev);
            match (what, r) {
                (0, Ok(())) | (2, Ok(())) => {
                    pixo_sound::play(if what == 2 { "Love" } else { "Done" });
                    if what == 2 {
                        self.sheet.nearby.retain(|n| n.id != dev);
                        self.sheet.note = None;
                    }
                }
                (1, Ok(())) => pixo_sound::play("Off"),
                (3, Ok(())) => pixo_sound::play("Eat"),
                (_, Err(why)) => {
                    pixo_sound::play("Oops");
                    self.sheet.note = Some((dev, t(&why)));
                }
                _ => {}
            }
        }
        // the switch: once Windows has had its moment, look again
        if let Some((on, at)) = self.sheet.switched {
            if now >= at {
                self.sheet.switched = None;
                self.sheet_refresh(true, now);
                if self.sheet.kind == Kind::Bt {
                    if on {
                        self.start_bt_scan(now);
                    } else {
                        self.sheet.discovery = None;
                        self.sheet.bt_scanning = false;
                        self.sheet.nearby.clear();
                    }
                }
            }
        }
        if self.sheet.bt_scanning && now >= self.sheet.scan_until {
            self.sheet.discovery = None;
            self.sheet.bt_scanning = false;
        }
        if now - self.sheet.last_tick >= 4.0 {
            self.sheet.last_tick = now;
            self.sheet_refresh(false, now);
        }
    }

    /// Draws the sheet over Home (`area`: the page's content box). Returns how present it is, 0..1.
    pub(crate) fn draw_sheet(&mut self, ui: &mut Ui, cx: &mut Cx, area: Rect) -> f32 {
        let now = ui.st.time;
        let alpha = ui.tween(id("home.sheet.a"), if self.sheet.open { 1.0 } else { 0.0 }, 0.16, Ease::OutCubic);
        if alpha <= 0.004 {
            return 0.0;
        }
        let th = cx.th;
        let lk = self.sheet_look(th);
        if self.sheet.open {
            if self.svc.is_some() {
                self.sheet_collect(cx, now);
                ui.wake_in(1.0);
            }
            // Escape: the password line first, then the sheet
            if ui.take_key(vk::ESCAPE, false, false) {
                if self.sheet.net_open.is_some() {
                    self.sheet.net_open = None;
                    self.sheet.password.clear();
                    self.end_typing(cx);
                } else {
                    self.close_sheet(cx);
                }
            }
        }
        let age = (now - self.sheet.opened_at) as f32;
        let k = if !self.sheet.open {
            0.8 + 0.2 * alpha
        } else if age < 0.42 && !ui.st.reduce_motion {
            ui.animate();
            0.5 + 0.5 * Ease::Spring(0.78).at(age / 0.42)
        } else {
            1.0
        };
        ui.push_alpha(alpha);
        ui.push_zoom(k, self.sheet.origin);
        ui.push_disabled(!self.sheet.open);
        let back = area.margin(-8.0, -4.0, -8.0, -2.0);
        ui.solid(id("home.sheet"), back);
        if lk.neon {
            ui.cv.fill_rect(back, argb(0xF603080C));
            ui.cv.stroke_rrect(back, 0.0, NEON_CYAN.a(0.44), 1.0);
        } else {
            let rad = th.radius(14.0);
            ui.cv.fill_rrect(back, rad, th.c(argb(0xF4121215)));
            ui.cv.stroke_rrect(back, rad, th.ink.a(0.08), 1.0);
        }

        // ── header: back · what it is · title / what it's on · look again · switch
        let head = rect(area.x, area.y, area.w, 28.0);
        let b = rect(head.x, head.y + 2.0, 24.0, 24.0);
        let br = ui.interact(id("home.sheet.back"), b);
        if br.hovered {
            ui.cursor(Cursor::Hand);
        }
        ui.cv.text("\u{E72B}", b, &TextStyle::icon(11.0, th.ink.fade(if br.hovered { 1.0 } else { 0.75 })));
        ui.tip(&br, b, &t("Back"));
        let wifi_kind = self.sheet.kind == Kind::Wifi;
        ui.cv.text(if wifi_kind { "\u{E701}" } else { "\u{E702}" }, rect(head.x + 26.0, head.y, 22.0, 28.0), &TextStyle::icon(13.0, lk.acc));
        let on = self.radio_on();
        let paired = self.s.bt.paired.clone();
        let current = self.sheet.current.clone().or_else(|| self.s.radio.network_name.clone());
        let sub = if !on {
            t("Off")
        } else if wifi_kind {
            current.clone().unwrap_or_else(|| t("Not connected"))
        } else {
            match paired.iter().filter(|d| d.connected).count() {
                0 => t("Nothing connected"),
                1 => paired.iter().find(|d| d.connected).map(|d| d.name.clone()).unwrap_or_default(),
                n => format!("{n} {}", t("connected")),
            }
        };
        let title = match (wifi_kind, lk.neon) {
            (true, false) => "Wi-Fi",
            (true, true) => "WI-FI",
            (false, false) => "Bluetooth",
            (false, true) => "BLUETOOTH",
        };
        let wx = head.x + 52.0;
        ui.cv.text(title, rect(wx, head.y - 1.0, 200.0, 17.0), &th.text(13.0).semibold().middle());
        ui.cv.text(&sub, rect(wx, head.y + 15.0, head.w - 52.0 - 70.0, 13.0), &th.text_dim(10.0).middle().trim());
        let sp = rect(head.right() - 62.0, head.y + 1.0, 22.0, 26.0);
        let spr = ui.interact(id("home.sheet.again"), sp);
        if spr.hovered {
            ui.cursor(Cursor::Hand);
        }
        let spinning = (self.sheet.scanning || self.sheet.bt_scanning) && on;
        if spinning && !ui.st.reduce_motion {
            ui.animate();
            ui.cv.push_rotate(((now / 0.9).fract() * 360.0) as f32, sp.center());
        }
        ui.cv.text("\u{E72C}", sp, &TextStyle::icon(12.0, if spinning { lk.acc } else { th.dim }));
        if spinning && !ui.st.reduce_motion {
            ui.cv.pop();
        }
        ui.tip(&spr, sp, &t("Look again"));
        if spr.clicked {
            self.sheet_refresh(true, now);
            if !wifi_kind {
                self.start_bt_scan(now);
            }
        }
        // the switch (32 × 17)
        let sw = rect(head.right() - 32.0, head.cy() - 8.5, 32.0, 17.0);
        let swr = ui.interact(id("home.sheet.switch"), sw.inset(-3.0));
        if swr.hovered {
            ui.cursor(Cursor::Hand);
        }
        let kx = ui.spring_fine(id("home.sheet.knob"), if on { 1.0 } else { 0.0 }, 0.26, 0.7);
        let (rad_s, rad_k) = if lk.neon { (0.0, 0.0) } else { (8.5, 6.5) };
        ui.cv.fill_rrect(sw, rad_s, th.ink.a(0.22).mix(lk.acc, kx.clamp(0.0, 1.0)));
        ui.cv.fill_rrect(rect(sw.x + 2.0 + 15.0 * kx, sw.y + 2.0, 13.0, 13.0), rad_k, if lk.neon { Color::WHITE.mix(NEON_NIGHT, kx.clamp(0.0, 1.0)) } else { Color::WHITE });
        ui.tip(&swr, sw, &t(if on { "Turn off" } else { "Turn on" }));
        if swr.clicked {
            let want = !on;
            pixo_sound::play(if want { "On" } else { "Off" });
            self.sheet.switched = Some((want, now + 0.7));
            if let Some(svc) = &self.svc {
                if wifi_kind {
                    svc.radio.set_wifi(want);
                } else {
                    svc.radio.set_bluetooth(want);
                }
            }
        }

        // ── the list: glides, its edges fade
        let view = rect(area.x, area.y + 30.0, area.w, area.h - 30.0);
        let sid = id("home.sheet.scroll");
        ui.cv.push_fade(view, &Paint::vertical(&[stop(0.0, Color::WHITE.a(0.19)), stop(0.07, Color::WHITE), stop(0.88, Color::WHITE), stop(1.0, Color::WHITE.a(0.0))]));
        ui.pushed_canvas();
        let o = ui.scroll_begin(sid, view);
        let (x, w) = (o.x, view.w);
        let mut y = o.y + 2.0;
        if wifi_kind {
            y = self.draw_wifi(ui, cx, &lk, x, y, w, on, current.as_deref(), view, o.y);
        } else {
            y = self.draw_bt(ui, cx, &lk, x, y, w, on, &paired);
        }
        ui.scroll_end(sid, view, y - o.y + 10.0, &Paint::Solid(th.ink.a(0.3)));
        ui.pop();
        if br.clicked {
            self.close_sheet(cx);
        }
        ui.pop();
        ui.pop();
        ui.pop();
        alpha
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_wifi(&mut self, ui: &mut Ui, cx: &mut Cx, lk: &Look, x: f32, mut y: f32, w: f32, on: bool, current: Option<&str>, view: Rect, top: f32) -> f32 {
        let th = cx.th;
        let now = ui.st.time;
        if !on {
            return y + empty(ui, th, x, y, w, "\u{EB55}", &t("Wi-Fi is off"), &t("Turn it on with the switch above"));
        }
        let located = !self.sheet.needs_location;
        if !located {
            // Windows only names the networks around when Location is on: say so, once, kindly
            let text = t("Turn on Location to see networks around you");
            let st = th.text(11.0).color(th.ink.fade(0.82)).wrap().line_height(14.0);
            let cw = ui.cv.measure(&t("Turn on"), &th.text(11.0), f32::INFINITY).w.ceil() + 21.0;
            let tw = w - 32.0 - cw - 14.0;
            let h = ui.cv.measure(&text, &st, tw).h.ceil().max(24.0) + 8.0;
            let r = rect(x, y + 2.0, w, h);
            ui.cv.fill_rrect(r, if lk.neon { 0.0 } else { th.radius(10.0) }, lk.acc.a(0.086));
            ui.cv.text("\u{E707}", rect(r.x + 8.0, r.y, 16.0, h), &TextStyle::icon(12.0, lk.acc));
            ui.cv.text(&text, rect(r.x + 32.0, r.y + 4.0, tw, h - 8.0), &st);
            if chip(ui, th, lk, id("home.sheet.location"), pt(r.right() - cw - 6.0, r.cy() - 12.0), &t("Turn on"), true, false).1 {
                crate::shell::launch("ms-settings:privacy-location");
                cx.cmds.push(Cmd::Close);
            }
            y += h + 10.0;
        }
        let list = arrange(&self.sheet.nets, current, located);
        if list.is_empty() {
            if located {
                let looking = self.sheet.scanning;
                y += empty(ui, th, x, y, w, "\u{E701}", &t(if looking { "Looking for networks…" } else { "No networks found" }), &if looking { String::new() } else { t("Tap ↻ to look again") });
            }
            return y;
        }
        if !located {
            y += section(ui, th, lk, x, y, w, &t("Saved networks"), false);
        }
        let any_on = list.iter().any(|n| n.connected);
        let mut sectioned = false;
        for (i, n) in list.iter().enumerate() {
            if located && !n.connected && !sectioned {
                y += section(ui, th, lk, x, y, w, &t(if any_on { "Other networks" } else { "Networks" }), false);
                sectioned = true;
            }
            let key = mix(id("home.sheet.net"), i as u64);
            let r = rect(x, y, w, 32.0);
            let joining = self.sheet.joining.as_deref() == Some(n.ssid.as_str());
            let (_, clicked) = row(ui, th, lk, key, r, n.connected);
            // the bars: the full fan dim, the strength lit over it
            let bars = rect(r.x + 8.0, r.y, 16.0, 32.0);
            ui.cv.text("\u{E701}", bars, &TextStyle::icon(13.0, th.ink.a(0.19)));
            if n.signal >= 0 {
                let g = match n.bars() {
                    4 => "\u{E701}",
                    3 => "\u{E874}",
                    2 => "\u{E873}",
                    _ => "\u{E872}",
                };
                ui.cv.text(g, bars, &TextStyle::icon(13.0, if n.connected { lk.acc } else { th.ink }));
            }
            let mut right = r.right() - 8.0;
            if joining {
                right -= 21.0;
                dots(ui, th, pt(right, r.cy()), lk.acc);
            } else if n.connected {
                right -= 14.0;
                ui.cv.text("\u{E73E}", rect(right, r.y, 14.0, 32.0), &TextStyle::icon(11.0, lk.acc));
            } else {
                if n.secured && n.signal >= 0 {
                    right -= 12.0;
                    ui.cv.text("\u{E72E}", rect(right, r.y, 12.0, 32.0), &TextStyle::icon(9.5, th.dim));
                }
                if n.saved && n.signal >= 0 {
                    let st = th.text_dim(10.0).middle().right();
                    let sw = ui.cv.measure(&t("Saved"), &st, f32::INFINITY).w.ceil() + 1.0;
                    right -= sw + 6.0;
                    ui.cv.text(&t("Saved"), rect(right, r.y, sw, 32.0), &st);
                }
            }
            let mut st = th.text(12.0).middle().trim();
            if n.connected {
                st = st.semibold().color(lk.acc.mix(Color::WHITE, 0.25));
            }
            ui.cv.text(&n.ssid, rect(r.x + 32.0, r.y, right - r.x - 38.0, 32.0), &st);
            y += 34.0;
            let open = self.sheet.net_open.as_deref() == Some(n.ssid.as_str());
            if clicked && self.sheet.joining.is_none() {
                self.sheet.note = None;
                match wifi_tap(n, open) {
                    Tap::Toggle => {
                        self.sheet.net_open = if open { None } else { Some(n.ssid.clone()) };
                        self.sheet.password.clear();
                        self.sheet.focus_pending = !open && !n.connected;
                        if open {
                            self.end_typing(cx);
                        }
                        pixo_sound::play("Tap");
                    }
                    Tap::Settings => {
                        self.sheet.note = Some((n.ssid.clone(), t("A work or school network: Windows' Wi-Fi page joins it")));
                        crate::shell::launch("ms-settings:network-wifi");
                        cx.cmds.push(Cmd::Close);
                    }
                    Tap::Join => self.join_wifi(n, None, cx),
                    Tap::AskPassword => {
                        self.sheet.net_open = Some(n.ssid.clone());
                        self.sheet.show_password = false;
                        self.sheet.password.clear();
                        self.sheet.focus_pending = true;
                        pixo_sound::play("Tap");
                    }
                }
            } else if open && n.connected {
                // Disconnect / Forget
                let (dw, dc) = chip(ui, th, lk, id("home.sheet.disconnect"), pt(x + 24.0, y), &t("Disconnect"), false, false);
                if dc {
                    self.sheet.net_open = None;
                    pixo_sound::play("Off");
                    self.wifi_job(600, wifi::disconnect);
                }
                if let Some(profile) = n.profile_name.clone().or_else(|| n.saved.then(|| n.ssid.clone())) {
                    let tag = format!("wifi:{}", n.ssid);
                    let asking = self.sheet.forget.as_deref() == Some(tag.as_str());
                    if chip(ui, th, lk, id("home.sheet.forget"), pt(x + 24.0 + dw + 6.0, y), &t(if asking { "Forget it?" } else { "Forget" }), false, asking).1 {
                        if asking {
                            self.sheet.forget = None;
                            self.sheet.net_open = None;
                            pixo_sound::play("Eat");
                            self.wifi_job(500, move || {
                                wifi::forget(&profile);
                            });
                        } else {
                            self.sheet.forget = Some(tag);
                        }
                    }
                }
                y += 30.0;
            } else if open {
                // the password line: it opens under its row
                let appear = ui.tween_from(mix(key, 7), 0.0, 1.0, 0.18, 0.0, Ease::OutCubic);
                let jig = shake_at((now - self.sheet.jiggle_at) as f32);
                if jig != 0.0 {
                    ui.animate();
                }
                let jw = ui.cv.measure(&t("Join"), &th.text(11.0), f32::INFINITY).w.ceil() + 21.0;
                let line = rect(x + 24.0, y + 1.0 - 6.0 * (1.0 - appear), w - 26.0, 28.0);
                let frame = rect(line.x + jig, line.y, line.w - jw - 6.0, 28.0);
                ui.push_alpha(appear);
                let rad = if lk.neon { 0.0 } else { 8.0 };
                ui.cv.fill_rrect(frame, rad, if lk.neon { Color::BLACK.a(0.56) } else { th.ink.a(0.15) });
                ui.cv.stroke_rrect(frame, rad, lk.acc.a(0.5), 1.0);
                let fid = id("home.sheet.password");
                if self.sheet.focus_pending {
                    self.sheet.focus_pending = false;
                    // Undo must not bring back the previous network’s password.
                    *ui.edit_state(fid) = Default::default();
                    ui.set_focus(fid);
                    if !self.sheet.typing {
                        self.sheet.typing = true;
                        cx.cmds.push(Cmd::WantKeyboard(true));
                        cx.cmds.push(Cmd::HoldOpen(true));
                    }
                    // the row being typed in stays in view
                    let (row_top, row_bottom) = (y - 34.0 - 36.0 - top, y + 38.0 - top);
                    let sc = ui.st.scroll(id("home.sheet.scroll"));
                    if row_bottom > sc.target + view.h {
                        sc.go(row_bottom - view.h);
                    } else if row_top < sc.target {
                        sc.go(row_top);
                    }
                }
                let mut es = EditStyle::new(th.text(12.0)).placeholder("");
                es.selection = lk.acc.a(0.5);
                es.caret = th.ink;
                es.max_chars = 63;
                if !self.sheet.show_password {
                    es = es.secret();
                }
                let ph = t("Password");
                es.placeholder = &ph;
                es.placeholder_color = th.dim;
                let res = ui.edit(fid, rect(frame.x + 9.0, frame.y, frame.w - 9.0 - 28.0, 28.0), &mut self.sheet.password, &es);
                if res.gained_focus && !self.sheet.typing {
                    self.sheet.typing = true;
                    cx.cmds.push(Cmd::WantKeyboard(true));
                    cx.cmds.push(Cmd::HoldOpen(true));
                }
                let eye = rect(frame.right() - 26.0, frame.y + 2.0, 24.0, 24.0);
                let er = ui.interact(id("home.sheet.eye"), eye);
                if er.hovered {
                    ui.cursor(Cursor::Hand);
                }
                ui.cv.text(if self.sheet.show_password { "\u{ED1A}" } else { "\u{E7B3}" }, eye, &TextStyle::icon(11.0, th.ink.fade(if er.hovered { 1.0 } else { 0.75 })));
                ui.tip(&er, eye, &t(if self.sheet.show_password { "Hide the password" } else { "Show the password" }));
                if er.clicked {
                    self.sheet.show_password = !self.sheet.show_password;
                    ui.set_focus(fid);
                }
                let go = chip(ui, th, lk, id("home.sheet.join"), pt(line.right() - jw, line.y + 2.0), &t("Join"), true, false).1 || res.submitted;
                ui.pop();
                if go {
                    match password_problem(n, &self.sheet.password) {
                        Some(why) => {
                            self.sheet.jiggle_at = now;
                            if !why.is_empty() {
                                self.sheet.note = Some((n.ssid.clone(), t(why)));
                            }
                            ui.animate();
                        }
                        None => {
                            let p = std::mem::take(&mut self.sheet.password);
                            self.join_wifi(n, Some(p), cx);
                        }
                    }
                }
                y += 35.0;
            }
            if let Some((_, words)) = self.sheet.note.clone().filter(|(k, _)| *k == n.ssid) {
                y += note(ui, th, lk, x, y, w, &words);
            }
        }
        y
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_bt(&mut self, ui: &mut Ui, cx: &mut Cx, lk: &Look, x: f32, mut y: f32, w: f32, on: bool, paired: &[BtDevice]) -> f32 {
        let th = cx.th;
        if !on {
            return y + empty(ui, th, x, y, w, "\u{E702}", &t("Bluetooth is off"), &t("Turn it on with the switch above"));
        }
        if !paired.is_empty() {
            y += section(ui, th, lk, x, y, w, &t("My devices"), false);
        }
        for (i, d) in paired.iter().enumerate() {
            let key = mix(id("home.sheet.bt"), i as u64);
            let r = rect(x, y, w, 32.0);
            let busy = self.sheet.busy.contains(&d.id);
            let (hovered, mut clicked) = row(ui, th, lk, key, r, d.connected);
            ui.cv.text(bt_glyph(d.kind()), rect(r.x + 8.0, r.y, 16.0, 32.0), &TextStyle::icon(13.0, if d.connected { lk.acc } else { th.ink }));
            let mut right = r.right() - 8.0;
            // forget: a small × under the pointer, asked twice
            let asking = self.sheet.forget.as_deref() == Some(d.id.as_str());
            let xr_hot = ui.st.hot() == mix(key, 9);
            if (hovered || asking || xr_hot) && !busy {
                let st = th.text(10.0).color(th.c(sys::RED)).middle().right();
                let fw = if asking { ui.cv.measure(&t("Forget?"), &st, f32::INFINITY).w.ceil() + 6.0 } else { 16.0 };
                right -= fw;
                let fr = rect(right, r.y + 6.0, fw, 20.0);
                let xr = ui.interact(mix(key, 9), fr);
                if xr.hovered {
                    ui.cursor(Cursor::Hand);
                }
                if asking {
                    ui.cv.text(&t("Forget?"), fr, &st);
                } else {
                    ui.cv.text("\u{E711}", fr, &TextStyle::icon(8.5, if xr.hovered { th.ink } else { th.dim }));
                }
                ui.tip(&xr, fr, &t(if asking { "Click again to remove the pairing" } else { "Forget this device" }));
                if xr.clicked {
                    clicked = false;
                    if asking {
                        let dev = d.id.clone();
                        self.bt_job(&d.id, 3, move || if link::unpair(&dev) { Ok(()) } else { Err("Couldn't forget it".to_string()) });
                    } else {
                        self.sheet.forget = Some(d.id.clone());
                    }
                }
                right -= 8.0;
            }
            if busy {
                right -= 21.0;
                dots(ui, th, pt(right, r.cy()), lk.acc);
            } else if d.connected {
                let st = th.text(10.0).color(lk.acc.a(0.88)).middle().right();
                let cw = ui.cv.measure(&t("Connected"), &st, f32::INFINITY).w.ceil() + 1.0;
                right -= cw;
                ui.cv.text(&t("Connected"), rect(right, r.y, cw, 32.0), &st);
                if let Some(b) = d.battery {
                    let text = format!("{b}%");
                    let bs = th.text(10.0).color(if b <= 15 { th.c(sys::RED) } else { th.dim }).tabular().middle().right();
                    let bw = ui.cv.measure(&text, &bs, f32::INFINITY).w.ceil() + 1.0;
                    right -= bw + 6.0;
                    ui.cv.text(&text, rect(right, r.y, bw, 32.0), &bs);
                }
            }
            let mut st = th.text(12.0).middle().trim();
            if d.connected {
                st = st.semibold().color(lk.acc.mix(Color::WHITE, 0.3));
            }
            ui.cv.text(&d.name, rect(r.x + 32.0, r.y, right - r.x - 38.0, 32.0), &st);
            y += 34.0;
            if clicked && !busy {
                // a headset or speaker through its sound driver; anything else by waking its link
                pixo_sound::play("Tap");
                let want = !d.connected;
                let job_dev = d.clone();
                let cancel = self.sheet.cancel.clone();
                let bt = self.svc.as_ref().map(|s| s.bluetooth.clone());
                self.bt_job(&d.id, if want { 0 } else { 1 }, move || match bt {
                    Some(bt) => bt.set_connected(&job_dev, want, &cancel).map_err(str::to_string),
                    None => Ok(()),
                });
            }
            if let Some((_, words)) = self.sheet.note.clone().filter(|(k, _)| *k == d.id) {
                y += note(ui, th, lk, x, y, w, &words);
            }
        }
        let known: HashSet<String> = paired.iter().map(|p| p.name.to_lowercase()).collect();
        let nearby: Vec<BtNearby> = self.sheet.nearby.iter().filter(|n| !known.contains(&n.name.to_lowercase())).cloned().collect();
        y += section(ui, th, lk, x, y, w, &t(if nearby.is_empty() { "Nearby · put a device in pairing mode" } else { "Nearby" }), self.sheet.bt_scanning);
        for (i, n) in nearby.iter().enumerate() {
            let key = mix(id("home.sheet.near"), i as u64);
            let r = rect(x, y, w, 32.0);
            let busy = self.sheet.busy.contains(&n.id);
            let (_, clicked) = row(ui, th, lk, key, r, false);
            ui.cv.text(bt_glyph(kind_of(&n.category, &n.name)), rect(r.x + 8.0, r.y, 16.0, 32.0), &TextStyle::icon(13.0, th.ink.fade(0.69)));
            let mut right = r.right() - 8.0;
            if busy {
                right -= 21.0;
                dots(ui, th, pt(right, r.cy()), lk.acc);
            } else {
                let st = th.text(10.0).color(lk.acc.a(0.88)).middle().right();
                let pw = ui.cv.measure(&t("Pair"), &st, f32::INFINITY).w.ceil() + 1.0;
                right -= pw;
                ui.cv.text(&t("Pair"), rect(right, r.y, pw, 32.0), &st);
            }
            ui.cv.text(&n.name, rect(r.x + 32.0, r.y, right - r.x - 38.0, 32.0), &th.text(12.0).color(th.ink.fade(0.88)).middle().trim());
            y += 34.0;
            if clicked && !busy {
                pixo_sound::play("Tap");
                let (dev, shared, wake) = (n.id.clone(), self.sheet.shared.clone(), self.wake.clone());
                self.bt_job(&n.id, 2, move || {
                    let for_code = dev.clone();
                    link::pair(&dev, move |code| {
                        lock(&shared).code = Some((for_code.clone(), code));
                        wake();
                    })
                    .map_err(str::to_string)
                });
            }
            if let Some((_, words)) = self.sheet.note.clone().filter(|(k, _)| *k == n.id) {
                y += note(ui, th, lk, x, y, w, &words);
            }
        }
        y
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn net(ssid: &str) -> WifiNet {
        WifiNet { ssid: ssid.into(), signal: 70, secured: true, auth: 4, connectable: true, ..Default::default() }
    }

    #[test]
    fn a_tap_does_the_obvious_thing() {
        let new = net("Cafe");
        assert_eq!(wifi_tap(&new, false), Tap::AskPassword);
        assert_eq!(wifi_tap(&new, true), Tap::Toggle, "a second tap closes its password line");
        assert_eq!(wifi_tap(&WifiNet { saved: true, ..net("Home") }, false), Tap::Join);
        assert_eq!(wifi_tap(&WifiNet { secured: false, ..net("Open") }, false), Tap::Join);
        assert_eq!(wifi_tap(&WifiNet { connected: true, ..net("Home") }, false), Tap::Toggle);
        assert_eq!(wifi_tap(&WifiNet { auth: 3, ..net("Work") }, false), Tap::Settings);
        assert_eq!(wifi_tap(&WifiNet { auth: 10, ..net("Enhanced open") }, false), Tap::Join);
    }

    #[test]
    fn short_passwords_are_not_sent() {
        let n = net("Cafe");
        assert_eq!(password_problem(&n, ""), Some(""));
        assert!(password_problem(&n, "1234567").is_some_and(|w| !w.is_empty()));
        assert_eq!(password_problem(&n, "12345678"), None);
        assert_eq!(password_problem(&WifiNet { auth: 1, ..net("Old") }, "abcde"), None, "a WEP key can be 5 long");
    }

    #[test]
    fn the_network_in_use_is_marked_and_leads_the_saved_list() {
        let nets = [net("A"), net("B"), WifiNet { profile_name: Some("C-profile".into()), ..net("C") }];
        let located = arrange(&nets, Some("B"), true);
        assert_eq!(located.iter().map(|n| n.connected).collect::<Vec<_>>(), [false, true, false], "the order Windows gave stays");
        let saved = arrange(&nets, Some("C-profile"), false);
        assert_eq!(saved[0].ssid, "C");
        assert!(saved[0].connected);
        assert!(arrange(&nets, None, false).iter().all(|n| !n.connected));
    }
}
