//! Consume edge-triggered device events even when alerts are suppressed.
//! A snapshot alone is never reason to show a connection notice.
mod launches;
mod smart;
pub use smart::open_downloads;
pub(crate) use smart::idle_ms;

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Page(usize),
    Settings(&'static str),
    Reply(String),
    Snooze(pixo_tools::reminders::Fired),
    ShowFile(std::path::PathBuf),
    DownloadIssue(u64),
    DownloadsFolder,
    TaskManager,
}
impl Action {
    pub fn available(&self, order: &[usize]) -> bool {
        match self {
            Self::Page(page) => order.contains(page),
            Self::DownloadIssue(_) => order.contains(&pages::DOWNLOADS),
            Self::Reply(_) => order.contains(&pages::FLOW),
            Self::DownloadsFolder | Self::Settings(_) | Self::TaskManager | Self::Snooze(_) => true,
            Self::ShowFile(path) => path.is_absolute(),
        }
    }
}

/// Tag actions at the source, before localisation. A toast's text cannot select a URL.
#[derive(Clone, Copy, Debug)]
pub enum Kind {
    Break,
    Tidy,
    Connection(bool),
    Launch,
    Download,
    DownloadFailed(u64),
    Strain,
    Copy,
    BatteryLow,
    Power,
    Full,
    SmartCharge,
    SmartDrain,
    Wifi(bool),
    Bluetooth(bool),
}
impl Kind {
    pub fn history_kind(self) -> Option<&'static str> {
        Some(match self {
            Self::Download => "download",
            Self::DownloadFailed(_) => "download-failed",
            Self::Strain => "strain",
            Self::BatteryLow => "battery",
            Self::Full => "full-charge",
            Self::SmartCharge => "smart-charge",
            Self::SmartDrain => "smart-drain",
            _ => return None,
        })
    }

    pub fn presentation(self, s: &Settings) -> (f64, Option<Action>) {
        use Action::{Page, Settings as Open};
        let (seconds, action) = match self {
            Self::Break => (7., None),
            Self::Tidy => (6., Some(Action::DownloadsFolder)),
            Self::Connection(good) => (if good { 2.5 } else { 5. }, Some(Page(pages::HARDWARE))),
            Self::Launch => (1.8, None),
            Self::Download => (5., None),
            Self::DownloadFailed(id) => (5., Some(Action::DownloadIssue(id))),
            Self::Strain => (
                if s.neon || s.theme == "neon" { 5. } else { 4.5 },
                Some(Action::TaskManager),
            ),
            Self::Copy => (1.4, Some(Page(pages::CLIPBOARD))),
            Self::BatteryLow => (5., Some(Open("ms-settings:batterysaver"))),
            Self::Power => (2.2, Some(Page(pages::HARDWARE))),
            Self::Full => (3.5, Some(Page(pages::HARDWARE))),
            Self::SmartCharge | Self::SmartDrain => (6., Some(Page(pages::HARDWARE))),
            Self::Wifi(connected) => (
                if connected { 2. } else { 2.4 },
                Some(Open("ms-settings:network-wifi")),
            ),
            Self::Bluetooth(low) => (
                if low { 5. } else { 2.6 },
                Some(Open("ms-settings:bluetooth")),
            ),
        };
        let duration = if s.calm_alerts && !matches!(self, Self::BatteryLow | Self::Strain) {
            f64::max(1.5, seconds * 0.8)
        } else {
            seconds
        };
        (s.alert_duration(duration), action)
    }
}

pub struct DeviceNotice {
    pub kind: Kind,
    pub title: String,
    pub sub: String,
    pub glyph: String,
}

use crate::services::Services;
use pixo_core::loc::t;
use pixo_core::settings::Settings;
use pixo_kit::pages;
use pixo_power::{
    bluetooth::{BtEvent, BtSnapshot},
    power::{PowerEvent, PowerSnapshot},
};
use pixo_tools::clipboard::{ClipboardHistory, CopiedKind};
use std::sync::Arc;

#[derive(Default)]
pub struct DeviceFeedback {
    output: Option<(u32, bool)>,
    quiet_until: f64,
    clipboard: Option<Arc<ClipboardHistory>>,
    copied: u64,
    battery: Battery,
    wifi: Wifi,
    launches: launches::Launches,
    smart: smart::Smart,
}

impl DeviceFeedback {
    pub fn new(clipboard: Option<Arc<ClipboardHistory>>) -> Self {
        Self {
            clipboard,
            quiet_until: 5.,
            ..Default::default()
        }
    }

    pub fn tick(
        &mut self,
        services: &Services,
        s: &Settings,
        now: f64,
        allowed: bool,
        busy: bool,
    ) -> Option<DeviceNotice> {
        let eligible = allowed && now >= self.quiet_until;
        let allowed = eligible && !busy;
        let power = self.battery.update(&services.power.snapshot(), s, now);
        let radio = services.radio.snapshot();
        let wifi = self.wifi.update_named(
            radio.wifi_on && !radio.airplane_on,
            radio.wifi_connected,
            radio.network_name.filter(|n| !n.trim().is_empty()),
            now,
            allowed && s.system_alerts,
            s.show_wifi_name,
        );
        let copy = self.clipboard.as_ref().and_then(|history| {
            let snap = history.snapshot();
            copy_notice(
                &mut self.copied,
                snap.last_copy.as_ref()?,
                pixo_core::time::tick_ms(),
                s.clipboard_alerts && allowed,
            )
        });
        let priority = power.or(if s.system_alerts { wifi } else { None }).or(copy);
        let launch = self.launches.poll(
            eligible && now > 8. && s.app_launch_alerts,
            busy || priority.is_some(),
        );
        if !allowed {
            return None;
        }
        priority.or_else(|| {
            launch.map(|app| DeviceNotice {
                kind: Kind::Launch,
                title: app,
                sub: t("Opening"),
                glyph: "\u{E8A7}".into(),
            })
        })
    }

    pub fn resume(&mut self, now: f64) {
        self.smart = smart::Smart::default();
        self.wifi = Wifi::default();
        self.battery.high = 0;
        self.quiet_until = now + 3.0;
    }

    pub fn poll(&mut self, services: &Services, now: f64, allowed: bool) -> Option<DeviceNotice> {
        let audio = services.audio.snapshot();
        if audio.ready {
            let next = (audio.output_rev, audio.has_output);
            match self.output.replace(next) {
                None if audio.has_output => pixo_sound::prepare_interaction(),
                Some(old) if old != next => pixo_sound::device_changed(),
                _ => {}
            }
        }
        let power = services.power.take_events();
        let bluetooth = services.bluetooth.take_events();
        if !allowed || now < self.quiet_until {
            return None;
        }
        if !bluetooth.is_empty() {
            let snapshot = services.bluetooth.snapshot();
            // Prefer the low-battery warning over the simultaneous connection.
            for low in [true, false] {
                for event in bluetooth.iter().rev() {
                    if matches!(event, BtEvent::BatteryLow(_)) == low {
                        if let Some(cmd) = bluetooth_notice(event, &snapshot) {
                            return Some(cmd);
                        }
                    }
                }
            }
        }
        power_notice(*power.last()?, &services.power.snapshot())
    }
}

// Classify confirmed copies without projecting clipboard contents onto the screen.
fn copy_notice(
    seen: &mut u64,
    c: &pixo_tools::clipboard::Copied,
    now: u64,
    enabled: bool,
) -> Option<DeviceNotice> {
    if *seen == c.count {
        return None;
    }
    *seen = c.count;
    if !enabled || now.checked_sub(c.tick)? > 1800 {
        return None;
    }
    let sub = match c.kind {
        CopiedKind::Image => t("Image"),
        CopiedKind::Files(0) => return None,
        CopiedKind::Files(1) => t("File"),
        CopiedKind::Files(n) => format!("{n} {}", t("files")),
        CopiedKind::Text => t("Text"),
    };
    Some(notice(Kind::Copy, "Copied", sub, "\u{e8c8}"))
}

fn notice(kind: Kind, title: &str, sub: String, glyph: &str) -> DeviceNotice {
    DeviceNotice {
        kind,
        title: t(title),
        sub,
        glyph: glyph.into(),
    }
}

#[derive(Default)]
struct Battery {
    previous: Option<u8>,
    low: u8,
    charging_seen: bool,
    charged: bool,
    reminded: bool,
    typical: Option<f32>,
    last_sample: Option<u32>,
    last_drain: Option<f64>,
    high: u8,
}
impl Battery {
    fn update(&mut self, p: &PowerSnapshot, s: &Settings, now: f64) -> Option<DeviceNotice> {
        if !p.has_battery || p.percent > 100 || p.on_battery == p.plugged_in {
            self.previous = None;
            self.high = 0;
            return None;
        }
        let pct = p.percent;
        if p.plugged_in {
            self.previous = None;
            self.low = 0;
            self.high = 0;
            self.reminded = false;
            self.last_sample = None;
            self.charging_seen |= pct < 98 && p.charging;
            if pct == 100 && self.charging_seen && !self.charged {
                self.charged = true;
                if s.system_alerts {
                    return Some(notice(
                        Kind::Full,
                        "Fully charged",
                        t("You can unplug the charger"),
                        "\u{E945}",
                    ));
                }
            }
            return None;
        }
        self.charging_seen = false;
        self.charged = false;
        let previous = self.previous.replace(pct);
        let threshold = if pct <= 10 {
            10
        } else if pct <= 20 {
            20
        } else {
            0
        };
        if threshold > 0 && (self.low == 0 || threshold < self.low) {
            self.low = threshold;
            if s.system_alerts && previous.is_some_and(|old| old > threshold) {
                return Some(notice(
                    Kind::BatteryLow,
                    if threshold == 10 {
                        "Battery critically low"
                    } else {
                        "Battery low"
                    },
                    format!("{pct}% · {}", t("Plug in your charger")),
                    "\u{E850}",
                ));
            }
        }
        if p.charging || p.settled_secs < 30 {
            self.high = 0;
            self.last_sample = None;
            return None;
        }
        if self
            .last_sample
            .is_some_and(|last| p.settled_secs >= last && p.settled_secs - last < 30)
        {
            return None;
        }
        self.last_sample = Some(p.settled_secs);
        let Some(w) = p.watts.filter(|w| w.is_finite() && *w > 0.) else {
            self.high = 0;
            return None;
        };
        let typical = self.typical.unwrap_or(w);
        if w >= (1.6 * typical).max(13.) && s.smart_battery_drain {
            self.high = self.high.saturating_add(1);
        } else {
            self.high = 0;
            self.typical = Some(typical * 0.92 + w * 0.08);
        }
        if let Some(secs) = p.time_left_secs.filter(|v| (1..=2700).contains(v)) {
            if !self.reminded && pct > 10 && s.smart_charge_reminder {
                self.reminded = true;
                return Some(notice(
                    Kind::SmartCharge,
                    "Plug in soon",
                    format!("{pct}% · ~{} min", secs.div_ceil(60)),
                    "\u{E850}",
                ));
            }
        }
        if self.high >= 3 && self.last_drain.is_none_or(|at| now - at >= 1800.) {
            self.high = 0;
            self.last_drain = Some(now);
            return Some(notice(
                Kind::SmartDrain,
                "Battery draining fast",
                format!("{pct}% · {w:.0} W"),
                "\u{E945}",
            ));
        }
        None
    }
}

#[derive(Default)]
struct Wifi {
    connected: Option<bool>,
    pending: Option<f64>,
    name: Option<String>,
    candidate: Option<String>,
}
impl Wifi {
    #[cfg(test)]
    fn update(&mut self, on: bool, connected: Option<bool>, now: f64) -> Option<DeviceNotice> {
        self.update_named(on, connected, None, now, true, false)
    }
    fn update_named(
        &mut self,
        on: bool,
        connected: Option<bool>,
        name: Option<String>,
        now: f64,
        allowed: bool,
        named: bool,
    ) -> Option<DeviceNotice> {
        if !on {
            *self = Self::default();
            return None;
        }
        let Some(current) = connected else {
            self.pending = None;
            return None;
        };
        let previous = *self.connected.get_or_insert(current);
        let changed_name = current
            && previous
            && self
                .name
                .as_ref()
                .zip(name.as_ref())
                .is_some_and(|(a, b)| a != b);
        if !allowed || (previous == current && !changed_name) {
            self.connected = Some(current);
            self.pending = None;
            self.candidate = None;
            if name.is_some() || !current {
                self.name = name;
            }
            return None;
        }
        if self.candidate != name {
            self.candidate = name.clone();
            self.pending = Some(now);
        }
        let since = *self.pending.get_or_insert(now);
        if now - since < 3. {
            return None;
        }
        self.connected = Some(current);
        self.pending = None;
        self.candidate = None;
        let before = std::mem::replace(&mut self.name, name.clone());
        let sub = if named {
            if current {
                name
            } else {
                before
            }
        } else {
            None
        };
        Some(notice(
            Kind::Wifi(current),
            if current {
                "Wi-Fi connected"
            } else {
                "Wi-Fi disconnected"
            },
            sub.unwrap_or_default(),
            "\u{E701}",
        ))
    }
}

fn power_notice(event: PowerEvent, s: &PowerSnapshot) -> Option<DeviceNotice> {
    let PowerEvent::Plugged(plugged) = event;
    if !s.has_battery || s.plugged_in != plugged || s.on_battery == plugged || s.percent > 100 {
        return None;
    }
    Some(DeviceNotice {
        kind: Kind::Power,
        glyph: if plugged { "\u{E945}" } else { "\u{E850}" }.into(),
        title: t(s.status),
        sub: format!("{}%", s.percent),
    })
}

fn bluetooth_notice(event: &BtEvent, s: &BtSnapshot) -> Option<DeviceNotice> {
    if !s.ready {
        return None;
    }
    let (device, connected) = match event {
        BtEvent::Connection(d, on) => (d, *on),
        BtEvent::BatteryLow(d) => (d, true),
    };
    let live = s.paired.iter().find(|d| d.same_device(device))?;
    if live.connected != connected || live.name.trim().is_empty() {
        return None;
    }
    let sub = match event {
        BtEvent::BatteryLow(_) => {
            let pct = live.battery.filter(|p| *p <= 15 && !live.charging)?;
            format!("{} · {pct}%", t("Battery low"))
        }
        BtEvent::Connection(_, _) if live.is_quiet_input() => return None,
        BtEvent::Connection(_, false) => t("Disconnected"),
        BtEvent::Connection(_, true) => match live.battery {
            Some(pct) => format!("{} · {pct}%", t("Connected")),
            None => t("Connected"),
        },
    };
    Some(DeviceNotice {
        kind: Kind::Bluetooth(matches!(event, BtEvent::BatteryLow(_))),
        glyph: "\u{E702}".into(),
        title: live.name.clone(),
        sub,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixo_power::bluetooth::BtDevice;

    #[test]
    fn per_type_durations_and_routes_obey_the_common_duration_override() {
        let mut s = Settings::default();
        s.alert_same = false;
        s.calm_alerts = true;
        assert_eq!(Kind::Copy.presentation(&s).0, 1.5);
        assert_eq!(Kind::Download.presentation(&s).0, 4.);
        assert_eq!(Kind::BatteryLow.presentation(&s).0, 5.);
        assert_eq!(Kind::Download.history_kind(), Some("download"));
        assert_eq!(Kind::DownloadFailed(47).history_kind(), Some("download-failed"));
        assert!(!Action::DownloadIssue(47).available(&[pages::HOME]));
        assert!(Action::DownloadIssue(47).available(&[pages::DOWNLOADS]));
        assert_eq!(Kind::Copy.history_kind(), None);
        assert_eq!(Kind::SmartDrain.history_kind(), Some("smart-drain"));
        s.calm_alerts = false;
        use Action::{Page, Settings as Open};
        let cases = [
            (Kind::Copy, 1.4, Some(Page(pages::CLIPBOARD))),
            (Kind::Download, 5., None),
            (Kind::DownloadFailed(47), 5., Some(Action::DownloadIssue(47))),
            (Kind::Strain, 4.5, Some(Action::TaskManager)),
            (Kind::Launch, 1.8, None),
            (Kind::Power, 2.2, Some(Page(pages::HARDWARE))),
            (Kind::Full, 3.5, Some(Page(pages::HARDWARE))),
            (Kind::SmartCharge, 6., Some(Page(pages::HARDWARE))),
            (Kind::SmartDrain, 6., Some(Page(pages::HARDWARE))),
            (Kind::BatteryLow, 5., Some(Open("ms-settings:batterysaver"))),
            (
                Kind::Bluetooth(true),
                5.,
                Some(Open("ms-settings:bluetooth")),
            ),
            (
                Kind::Bluetooth(false),
                2.6,
                Some(Open("ms-settings:bluetooth")),
            ),
            (Kind::Wifi(true), 2., Some(Open("ms-settings:network-wifi"))),
            (
                Kind::Wifi(false),
                2.4,
                Some(Open("ms-settings:network-wifi")),
            ),
        ];
        for (kind, duration, route) in cases {
            s.alert_same = false;
            assert_eq!(kind.presentation(&s), (duration, route.clone()));
            s.alert_same = true;
            for seconds in [0.1, 2.3, 5.] {
                s.alert_seconds = seconds;
                assert_eq!(kind.presentation(&s), (seconds, route.clone()));
            }
        }
        assert!(!Page(pages::HARDWARE).available(&[pages::CLIPBOARD]));
        assert!(!Action::Reply("id".into()).available(&[pages::HOME]));
    }

    #[test]
    fn wifi_respects_privacy_and_does_not_replay_suppressed_transitions() {
        let mut w = Wifi::default();
        for (name, time, allowed) in [
            ("A", 0., true),
            ("B", 2., false),
            ("B", 6., true),
            ("C", 9., true),
        ] {
            assert!(w
                .update_named(true, Some(true), Some(name.into()), time, allowed, false)
                .is_none());
        }
        let Some(DeviceNotice { sub, .. }) =
            w.update_named(true, Some(true), Some("C".into()), 12., true, false)
        else {
            panic!()
        };
        assert!(sub.is_empty());
    }

    #[test]
    fn wifi_requires_a_confirmed_stable_transition() {
        let mut w = Wifi::default();
        assert!(w.update(true, None, 0.).is_none());
        assert!(w.update(true, Some(true), 5.).is_none());
        assert!(w.update(true, Some(false), 6.).is_none());
        assert!(w.update(true, None, 11.).is_none());
        assert!(w.update(true, Some(true), 16.).is_none());
        assert!(w.update(true, Some(false), 17.).is_none());
        assert!(w.update(true, Some(false), 20.).is_some());
        assert!(w.update(true, Some(false), 21.).is_none());
        assert!(w.update(true, Some(true), 25.).is_none());
        assert!(w.update(true, Some(true), 28.).is_some());
        assert!(w.update(false, Some(false), 36.).is_none());
    }

    #[test]
    fn stale_or_suppressed_copies_are_never_replayed() {
        let mut seen = 0;
        let mut c = pixo_tools::clipboard::Copied {
            count: 1,
            tick: 100,
            preview: "private words".into(),
            ..Default::default()
        };
        assert!(copy_notice(&mut seen, &c, 102, false).is_none());
        assert!(copy_notice(&mut seen, &c, 110, true).is_none());
        c.count = 2;
        assert!(copy_notice(&mut seen, &c, 2400, true).is_none());
        c.count = 3;
        c.tick = 2500;
        let Some(DeviceNotice { sub, .. }) = copy_notice(&mut seen, &c, 2600, true) else {
            panic!()
        };
        assert!(!sub.contains("private"));
        assert!(copy_notice(&mut seen, &c, 2650, true).is_none());
    }

    #[test]
    fn drain_requires_three_distinct_samples_then_cools_down() {
        let s = Settings::default();
        let mut b = Battery::default();
        let mut p = PowerSnapshot {
            has_battery: true,
            on_battery: true,
            percent: 64,
            watts: Some(8.),
            settled_secs: 60,
            ..Default::default()
        };
        assert!(b.update(&p, &s, 60.).is_none());
        p.watts = Some(16.);
        for t in [120, 120, 120, 180, 240, 300, 360, 420] {
            p.settled_secs = t;
            assert_eq!(b.update(&p, &s, t as f64).is_some(), t == 240);
        }
    }

    #[test]
    fn low_and_full_need_real_transitions_and_reminders_reset_on_ac() {
        let s = Settings::default();
        let mut b = Battery::default();
        let mut p = PowerSnapshot {
            has_battery: true,
            plugged_in: true,
            percent: 100,
            ..Default::default()
        };
        assert!(b.update(&p, &s, 1.).is_none());
        p.percent = 94;
        p.charging = true;
        assert!(b.update(&p, &s, 2.).is_none());
        p.percent = 100;
        p.charging = false;
        assert!(b.update(&p, &s, 3.).is_some());
        assert!(b.update(&p, &s, 4.).is_none());
        p.on_battery = true;
        p.plugged_in = false;
        p.percent = 30;
        p.watts = Some(12.);
        p.time_left_secs = Some(2700);
        assert!(b.update(&p, &s, 5.).is_none());
        p.settled_secs = 60;
        assert!(b.update(&p, &s, 65.).is_some());
        p.settled_secs = 120;
        assert!(b.update(&p, &s, 125.).is_none());
        for pct in [20, 10] {
            p.percent = pct;
            assert!(b.update(&p, &s, 130.).is_some());
            assert!(b.update(&p, &s, 135.).is_none());
        }
        p.plugged_in = true;
        p.on_battery = false;
        assert!(b.update(&p, &s, 140.).is_none());
        assert!(!b.reminded);
    }

    #[test]
    fn a_stale_disconnect_cannot_overrule_the_connected_transport() {
        let d = BtDevice {
            id: "one".into(),
            name: "Pods".into(),
            address: 42,
            ..Default::default()
        };
        let mut s = BtSnapshot {
            ready: true,
            paired: vec![BtDevice {
                id: "two".into(),
                connected: true,
                ..d.clone()
            }],
            ..Default::default()
        };
        assert!(bluetooth_notice(&BtEvent::Connection(d.clone(), false), &s).is_none());
        assert!(bluetooth_notice(&BtEvent::Connection(d.clone(), true), &s).is_some());
        let low = BtEvent::BatteryLow(d);
        assert!(bluetooth_notice(&low, &s).is_none());
        s.paired[0].battery = Some(10);
        assert!(bluetooth_notice(&low, &s).is_some());
        s.paired[0].charging = true;
        assert!(bluetooth_notice(&low, &s).is_none());
        s.ready = false;
        assert!(bluetooth_notice(&low, &s).is_none());
    }

    #[test]
    fn unknown_or_reversed_power_changes_stay_quiet() {
        let mut s = PowerSnapshot {
            has_battery: true,
            percent: 54,
            status: "Charging",
            ..Default::default()
        };
        assert!(power_notice(PowerEvent::Plugged(false), &s).is_none());
        s.plugged_in = true;
        assert!(power_notice(PowerEvent::Plugged(false), &s).is_none());
        assert!(power_notice(PowerEvent::Plugged(true), &s).is_some());
    }
}
