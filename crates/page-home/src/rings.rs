//! The mouse, headset and controller batteries as tiny rings beside the clock (Home only). The status line is the
//! shell's, so the shell calls [`device_rings`] there with [`crate::HomePage::batteries`].
//!
//! The ring fills with the level (green, yellow under 50 %, red under 20 %), the device's icon sits inside, a
//! little bolt breathes while it charges. A reading too old to trust is drawn grey. Rest the pointer for details.

use std::collections::HashMap;

use pixo_core::loc::t;
use pixo_kit::{ring, sys, Theme};
use pixo_power::devices::{BatteryState, DeviceBattery, DeviceKind};
use pixo_ui::{id, mix, pt, rect, Point, Stroke, TextStyle, Ui};

const SIZE: f32 = 17.0;
const STROKE: f32 = 1.7;

pub fn kind_glyph(k: DeviceKind) -> &'static str {
    match k {
        DeviceKind::Mouse => "\u{E962}",
        DeviceKind::Headset | DeviceKind::Earbuds => "\u{E7F6}",
        DeviceKind::Keyboard => "\u{E765}",
        DeviceKind::Controller => "\u{E7FC}",
        DeviceKind::Speaker => "\u{E7F5}",
        DeviceKind::Phone => "\u{E8EA}",
        DeviceKind::Other => "\u{E772}",
    }
}

fn live(d: &DeviceBattery) -> bool {
    d.state == BatteryState::Live && d.level.is_some()
}

/// The words in a ring's hint.
pub fn hint(d: &DeviceBattery) -> String {
    let state = match d.state {
        BatteryState::Off => t("off"),
        BatteryState::Stale => match d.level {
            Some(l) => format!("{} ({} {l}%)", t("no recent report"), t("last")),
            None => t("waiting for the first report"),
        },
        BatteryState::Live => t(if d.charging { "charging" } else { "on battery" }),
    };
    match d.level.filter(|_| live(d)) {
        Some(l) => format!("{} · {l}% · {state}", d.name),
        None => format!("{} · {state}", d.name),
    }
}

/// Which devices get a ring when only `fit` fit, and which go behind the "+N": the ones running lowest first.
pub fn split(devices: &[DeviceBattery], fit: usize) -> (Vec<DeviceBattery>, Vec<DeviceBattery>) {
    if devices.len() <= fit {
        return (devices.to_vec(), Vec::new());
    }
    let mut ordered = devices.to_vec();
    ordered.sort_by_key(|d| if d.state == BatteryState::Live { d.level.map(u32::from).unwrap_or(101) } else { 102 });
    let shown = fit.saturating_sub(1).max(1); // the "+N" takes a ring's place
    let rest = ordered.split_off(shown.min(ordered.len()));
    (ordered, rest)
}

fn capacity(room: f32) -> usize {
    ((room + 4.) / (SIZE + 4.)) as usize
}

/// Draws the rings from `at` (left edge, vertical middle) in at most `room` pixels. Returns the width used.
pub fn device_rings(ui: &mut Ui, th: &Theme, at: Point, room: f32, devices: &[DeviceBattery]) -> f32 {
    if devices.is_empty() {
        return 0.0;
    }
    let fit = capacity(room);
    if fit == 0 { return 0.; }
    // Avoid copying every device name every animation frame. Rank readings
    // only when the row actually overflows.
    let ranked;
    let (shown, rest) = if devices.len() <= fit {
        (devices, &devices[..0])
    } else if fit == 1 {
        (&devices[..0], devices)
    } else {
        ranked = split(devices, fit);
        (ranked.0.as_slice(), ranked.1.as_slice())
    };
    let mut x = at.x;
    for (i, d) in shown.iter().enumerate() {
        let live = live(d);
        let level = d.level.unwrap_or(0) as f32 / 100.0;
        let color = if !live {
            th.ink.a(0.44)
        } else if d.charging || level >= 0.5 {
            th.c(sys::GREEN)
        } else if level < 0.2 {
            th.c(sys::RED)
        } else {
            th.c(sys::YELLOW)
        };
        let c = pt(x + SIZE / 2.0, at.y);
        let low = live && level < 0.2 && !d.charging;
        let mut w = SIZE;
        let charge = mix(id("home.battery.charge"), mix(id(&d.name), i as u64));
        let shown_level = if d.level.is_some() {
            ui.spring_fine(charge, level, 0.21, 1.).clamp(0., 1.)
        } else {
            ui.spring_snap(charge, 0.);
            0.
        };
        ring(ui, th, c, (SIZE - STROKE) / 2.0, STROKE, shown_level, color);
        ui.cv.text(kind_glyph(d.kind), rect(x, at.y - SIZE / 2.0, SIZE, SIZE), &TextStyle::icon(8.5, if live { th.ink } else { th.dim }));
        if live && d.charging {
            // a small bolt on the ring's corner, breathing while it charges
            let breath = if ui.st.reduce_motion {
                1.0
            } else {
                ui.wake_in(0.05);
                0.725 + 0.275 * ((ui.st.time * std::f64::consts::PI / 0.9).cos() as f32)
            };
            let b = pt(x + SIZE - 1.5, at.y + SIZE / 2.0 - 2.5);
            ui.cv.push_alpha(breath);
            ui.cv.fill_circle(b, 4.5, th.c(sys::GREEN));
            ui.cv.stroke_circle(b, 4.5, th.top, &Stroke::new(1.0));
            ui.cv.text("\u{E945}", rect(b.x - 4.5, b.y - 4.5, 9.0, 9.0), &TextStyle::icon(5.5, th.top));
            ui.cv.pop();
        }
        if low {
            // running low: say it without hovering
            let text = format!("{}%", d.level.unwrap_or(0));
            let st = th.number(11.0).color(th.c(sys::RED)).middle();
            let tw = ui.cv.measure(&text, &st, f32::INFINITY).w.ceil();
            let remaining = shown.len() - i - 1 + usize::from(!rest.is_empty());
            if x + SIZE + 3. + tw + remaining as f32 * (SIZE + 4.) <= at.x + room {
                ui.cv.text(&text, rect(x + SIZE + 3.0, at.y - 9.0, tw + 1.0, 18.0), &st);
                w += 3.0 + tw;
            }
        }
        let hit = rect(x - 2.0, at.y - 11.0, w + 4.0, 22.0);
        let resp = ui.interact(mix(id("home.ring"), i as u64), hit);
        ui.tip(&resp, hit, &hint(d));
        x += w + 4.0;
    }
    if !rest.is_empty() {
        let text = format!("+{}", rest.len());
        let st = th.text(10.0).semibold().color(th.ink.fade(0.85)).center().middle();
        let w = (ui.cv.measure(&text, &st, f32::INFINITY).w + 9.0).ceil().max(SIZE).min(at.x + room - x);
        let b = rect(x, at.y - SIZE / 2.0, w, SIZE);
        let rad = if th.is_neon() { 0.0 } else { SIZE / 2.0 };
        ui.cv.fill_rrect(b, rad, th.ink.a(0.12));
        ui.cv.stroke_rrect(b, rad, th.ink.a(0.15), 1.0);
        ui.cv.text(&text, b, &st.trim());
        let resp = ui.interact(id("home.ring.more"), b);
        let lines: Vec<String> = rest.iter().map(hint).collect();
        ui.tip(&resp, b, &lines.join("\n"));
        x += w + 4.0;
    }
    x - at.x - 4.0
}

/// Low battery (20 / 10 / 5 %): each step is announced once on the way down; charging or getting back to 25 %
/// re-arms them. Old readings never alert.
#[derive(Default)]
pub struct LowWatch {
    done: HashMap<String, u8>,
}

impl LowWatch {
    /// The step to announce for this device now (20, 10 or 5), if it's a new one.
    pub fn check(&mut self, d: &DeviceBattery) -> Option<u8> {
        let level = d.level.filter(|_| d.state == BatteryState::Live)?;
        if d.charging || level >= 25 {
            self.done.remove(&d.name);
            return None;
        }
        let step = crate::words::low_step(level);
        if step == 0 || self.done.get(&d.name).is_some_and(|done| *done <= step) {
            return None;
        }
        self.done.insert(d.name.clone(), step);
        Some(step)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(name: &str, level: Option<u8>, state: BatteryState, charging: bool) -> DeviceBattery {
        DeviceBattery { kind: DeviceKind::Mouse, name: name.into(), level, charging, state, at: None }
    }

    #[test]
    fn capacity_tracks_available_header_space() {
        assert_eq!(capacity(16.), 0);
        assert_eq!(capacity(17.), 1);
        assert_eq!(capacity(100.), 4);
        assert_eq!(capacity(101.), 5);
    }

    #[test]
    fn lowest_first_when_they_do_not_all_fit() {
        let all = [dev("a", Some(80), BatteryState::Live, false), dev("b", Some(9), BatteryState::Live, false), dev("c", Some(40), BatteryState::Stale, false), dev("d", Some(30), BatteryState::Live, false)];
        let (shown, rest) = split(&all, 3);
        assert_eq!(shown.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["b", "d"]);
        assert_eq!(rest.len(), 2);
        let (shown, rest) = split(&all, 4);
        assert_eq!((shown.len(), rest.len()), (4, 0));
        let (shown, _) = split(&all, 1);
        assert_eq!(shown.len(), 1);
    }

    #[test]
    fn each_low_step_once_until_recharged() {
        let mut w = LowWatch::default();
        assert_eq!(w.check(&dev("m", Some(30), BatteryState::Live, false)), None);
        assert_eq!(w.check(&dev("m", Some(19), BatteryState::Live, false)), Some(20));
        assert_eq!(w.check(&dev("m", Some(15), BatteryState::Live, false)), None);
        assert_eq!(w.check(&dev("m", Some(8), BatteryState::Live, false)), Some(10));
        assert_eq!(w.check(&dev("m", Some(8), BatteryState::Stale, false)), None, "old readings never alert");
        assert_eq!(w.check(&dev("m", Some(4), BatteryState::Live, false)), Some(5));
        assert_eq!(w.check(&dev("m", Some(4), BatteryState::Live, true)), None, "charging re-arms");
        assert_eq!(w.check(&dev("m", Some(4), BatteryState::Live, false)), Some(5));
    }

    #[test]
    fn hints_say_what_is_known() {
        assert_eq!(hint(&dev("Mouse", Some(62), BatteryState::Live, true)), "Mouse · 62% · charging");
        assert_eq!(hint(&dev("Mouse", Some(62), BatteryState::Stale, false)), "Mouse · no recent report (last 62%)");
        assert_eq!(hint(&dev("Mouse", None, BatteryState::Stale, false)), "Mouse · waiting for the first report");
    }
}
