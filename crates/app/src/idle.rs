//! Compact readouts. Only the slow service snapshots live beyond a frame.
//! The face and the media artwork have dedicated space, even during a spring.
use crate::view::{battery_icon, Live};
use pixo_core::{settings::Settings, time::LocalTime};
use pixo_kit::{sys, Theme};
use pixo_power::devices::{all_batteries, BatteryState, DeviceKind};
use pixo_ui::{pt, rect, Rect, Ui};

pub const FIELDS: [(&str, &str); 16] = [
    ("clock", "Time"),
    ("date", "Date"),
    ("weekday", "Weekday"),
    ("weather", "Temperature"),
    ("battery", "PC battery"),
    ("devices", "Devices"),
    ("volume", "Volume"),
    ("mic", "Microphone"),
    ("cpu", "CPU usage"),
    ("ram", "RAM usage"),
    ("uptime", "Uptime"),
    ("focus", "Focus"),
    ("battery_time", "Battery time"),
    ("watts", "Battery watts"),
    ("saver", "Energy saver"),
    ("bluetooth", "Bluetooth"),
];
#[derive(Clone, Copy, Default, PartialEq)]
struct Extras {
    ram: Option<u8>,
    volume: Option<(u8, bool)>,
    mic_muted: Option<bool>,
    focus: Option<bool>,
    uptime: u64,
    battery_time: Option<(u32, bool)>,
    watts: Option<i32>,
    saver: Option<bool>,
    bluetooth: Option<bool>,
}
const CELL: f32 = 54.;
const CENTER: f32 = 40.;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Device(DeviceKind, u8, bool);

#[derive(Default)]
pub struct Data {
    extra: Extras,
    pub weather: Option<(i16, bool)>,
    devices: Vec<Device>,
    last_poll: Option<f64>,
}

impl Data {
    pub fn refresh(
        &mut self,
        s: &Settings,
        services: &crate::services::Services,
        now: f64,
    ) -> bool {
        let mut extra = Extras::default();
        if s.idle_part("battery_time") || s.idle_part("watts") || s.idle_part("saver") {
            let p = services.power.snapshot();
            if p.has_battery {
                if s.idle_part("battery_time") {
                    let secs = if p.charging {
                        p.time_to_full_secs
                    } else if p.on_battery {
                        p.time_left_secs
                    } else {
                        None
                    };
                    extra.battery_time = secs
                        .filter(|v| *v > 0 && *v != u32::MAX)
                        .map(|v| (v.div_ceil(60), p.charging));
                }
                if s.idle_part("watts") {
                    extra.watts = p
                        .watts
                        .filter(|v| v.is_finite())
                        .map(|v| (v.abs() * 10.).round() as i32);
                }
                if s.idle_part("saver") {
                    extra.saver = Some(p.saver);
                }
            }
        }
        if s.idle_part("bluetooth") {
            let radio = services.radio.snapshot();
            extra.bluetooth = radio.has_bluetooth.then_some(radio.bluetooth_on);
        }
        if s.idle_part("ram") {
            extra.ram = services.hw.memory_percent();
        }
        if s.idle_part("focus") {
            extra.focus = Some(services.focus.is_on());
        }
        if s.idle_part("uptime") {
            extra.uptime = pixo_core::time::tick_ms() / 60000;
        }
        if s.idle_part("volume") || s.idle_part("mic") {
            let a = services.audio.snapshot();
            if a.ready && a.has_output && s.idle_part("volume") {
                extra.volume = Some(((a.volume.clamp(0., 1.) * 100.).round() as u8, a.muted));
            }
            if a.ready && a.has_mic && s.idle_part("mic") {
                extra.mic_muted = Some(a.mic_muted);
            }
        }
        let changed = self.extra != extra;
        self.extra = extra;
        if !s.idle_part("devices") {
            self.devices.clear();
            self.last_poll = None;
            return changed;
        }
        if self.last_poll.is_some_and(|t| now - t < 10.) {
            return changed;
        }
        self.last_poll = Some(now);
        let mut next: Vec<_> = all_batteries(
            &services.devices.snapshot(),
            &services.bluetooth.snapshot().connected,
        )
        .into_iter()
        .filter(|d| d.state == BatteryState::Live)
        .filter_map(|d| Some(Device(d.kind, d.level.filter(|v| *v <= 100)?, d.charging)))
        .collect();
        next.sort_by_key(|d| d.1);
        if next == self.devices {
            return changed;
        }
        self.devices = next;
        true
    }
    pub fn sample() -> Self {
        Self {
            weather: Some((21, false)),
            extra: Extras {
                ram: Some(43),
                volume: Some((75, false)),
                mic_muted: Some(false),
                focus: Some(true),
                uptime: 131,
                battery_time: Some((163, false)),
                watts: Some(126),
                saver: Some(false),
                bluetooth: Some(true),
            },
            devices: vec![
                Device(DeviceKind::Mouse, 64, false),
                Device(DeviceKind::Headset, 83, true),
            ],
            ..Self::default()
        }
    }
}

pub fn minimum(face: bool) -> f32 {
    if face {
        168.
    } else {
        110.
    }
}
pub fn adjust(s: &mut Settings) {
    let count = FIELDS.iter().filter(|(key, _)| s.idle_part(key)).count();
    let face = s.closed_face();
    let two = count > capacity(crate::shape::MAX_WIDTH, face, false);
    let per_row = if two { count.div_ceil(2) } else { count };
    let columns = if face { per_row.next_multiple_of(2) } else { per_row };
    let padding = if two { 40. } else { 24. } + if face { CENTER } else { 0. };
    s.notch_width = (columns as f32 * CELL + padding).clamp(minimum(face), crate::shape::MAX_WIDTH) as f64;
    s.notch_height = if two { 56. } else { 28. };
}

pub fn suggested(s: &Settings) -> f32 {
    let count = FIELDS.iter().filter(|(key, _)| s.idle_part(key)).count();
    let face = s.closed_face();
    let n = if face { count.div_ceil(2) * 2 } else { count };
    (n as f32 * CELL + if face { 64. } else { 24. }).clamp(minimum(face), 400.)
}

#[derive(Clone, Copy)]
enum Item {
    Clock,
    Date,
    Battery(f32, bool),
    Weather(i16, bool),
    Metric(&'static str, u8),
    Status(&'static str, bool),
    Weekday,
    Uptime(u64),
    Estimate(u32, bool),
    Watts(i32),
    Devices(usize),
    Timer(u64),
}

pub(crate) fn capacity(width: f32, face: bool, media: bool) -> usize {
    let available = width - if media { 84. } else { 20. };
    if face {
        (((available - CENTER) / (CELL * 2.)).floor() as usize) * 2
    } else {
        (available / CELL).floor() as usize
    }
}

// Keep preview hit testing, rotation and painting on the same grid.
// A second row needs more inset at the rounded ends of the capsule.
fn grid(body: Rect, face: bool, media: bool) -> (usize, f32) {
    if !media && body.h >= 55.9 {
        let inset = (body.h * 0.17).max(10.);
        let columns = capacity(body.w - inset * 2. + 0.1, face, false);
        if columns > 0 { return (columns, inset); }
    }
    (capacity(body.w + 0.1, face, media), 0.)
}

pub(crate) fn visible_capacity(body: Rect, face: bool, media: bool) -> usize {
    let (columns, inset) = grid(body, face, media);
    if inset > 0. { columns * 2 } else { columns }
}

pub(crate) fn slot(body: Rect, face: bool, media: bool, i: usize, count: usize) -> Rect {
    let (columns, inset) = grid(body, face, media);
    if inset > 0. && count > columns {
        let first = count.div_ceil(2);
        let mut row = body.inset_xy(inset, 0.);
        row.h *= 0.5;
        if i < first { return row_slot(row, face, false, i, first); }
        row.y += row.h;
        return row_slot(row, face, false, i-first, count-first);
    }
    row_slot(body, face, media, i, count)
}

fn row_slot(body: Rect, face: bool, media: bool, i: usize, count: usize) -> Rect {
    let pad = if media { 42. } else { 10. };
    let (start, end, k, n) = if !face {
        (body.x + pad, body.right() - pad, i, count)
    } else {
        let left = count.div_ceil(2);
        if i < left {
            (body.x + pad, body.cx() - CENTER / 2., i, left)
        } else {
            (
                body.cx() + CENTER / 2.,
                body.right() - pad,
                i - left,
                count - left,
            )
        }
    };
    let w = (end - start) / n as f32;
    rect((start + w * k as f32).round(), body.y, w.floor(), body.h)
}

pub fn draw(
    ui: &mut Ui,
    th: &Theme,
    body: Rect,
    s: &Settings,
    now: &LocalTime,
    live: &Live,
    data: &Data,
    timer: Option<u64>,
    media: bool,
) {
    draw_layout(ui, th, body, s, now, live, data, timer, media, None);
}

// Preview entries carry a sample index and the exact animated cell to draw.
pub(crate) fn draw_layout(
    ui: &mut Ui,
    th: &Theme,
    body: Rect,
    s: &Settings,
    now: &LocalTime,
    live: &Live,
    data: &Data,
    timer: Option<u64>,
    media: bool,
    preview: Option<&[(usize, Rect)]>,
) {
    if !s.idle_info() || body.h < 20. {
        return;
    }
    let face = s.closed_face();
    let cap = visible_capacity(body, face, media);
    if cap == 0 {
        return;
    }
    let timer = timer.filter(|_| !s.hide_idle_timer);
    let mut items = [Item::Clock; FIELDS.len()];
    let mut len = 0;
    let mut seen = 0u16;
    for key in s
        .closed_part_order
        .iter()
        .chain(&s.closed_parts)
        .map(String::as_str)
    {
        let Some(index) = FIELDS.iter().position(|p| p.0 == key) else {
            continue;
        };
        if seen & (1 << index) != 0 || !s.idle_part(key) {
            continue;
        }
        seen |= 1 << index;
        let item = match key {
            "battery_time" => {
                if let Some((m, c)) = data.extra.battery_time {
                    Item::Estimate(m, c)
                } else {
                    continue;
                }
            }
            "watts" => {
                if let Some(w) = data.extra.watts {
                    Item::Watts(w)
                } else {
                    continue;
                }
            }
            "saver" => {
                if let Some(on) = data.extra.saver {
                    Item::Status("\u{EBAA}", on)
                } else {
                    continue;
                }
            }
            "bluetooth" => {
                if let Some(on) = data.extra.bluetooth {
                    Item::Status("\u{E702}", on)
                } else {
                    continue;
                }
            }
            "clock" => Item::Clock,
            "date" => Item::Date,
            "weekday" => Item::Weekday,
            "uptime" => Item::Uptime(data.extra.uptime),
            "ram" => {
                if let Some(r) = data.extra.ram {
                    Item::Metric("RAM", r)
                } else {
                    continue;
                }
            }
            "focus" => {
                if let Some(f) = data.extra.focus {
                    Item::Status("\u{E708}", f)
                } else {
                    continue;
                }
            }
            "mic" => {
                if let Some(m) = data.extra.mic_muted {
                    Item::Status(if m { "\u{EC54}" } else { "\u{E720}" }, !m)
                } else {
                    continue;
                }
            }
            "volume" => match data.extra.volume {
                Some((_, true)) => Item::Status("\u{E74F}", false),
                Some((v, false)) => Item::Metric("\u{E767}", v),
                None => continue,
            },
            "cpu" => {
                if let Some(c) = live.cpu {
                    Item::Metric("CPU", c.clamp(0., 100.).round() as u8)
                } else {
                    continue;
                }
            }
            "battery" => {
                if let Some((v, c)) = live.battery {
                    Item::Battery(v, c)
                } else {
                    continue;
                }
            }
            "weather" => {
                if let Some((v, f)) = data.weather {
                    Item::Weather(v, f)
                } else {
                    continue;
                }
            }
            "devices" if !data.devices.is_empty() => Item::Devices(data.devices.len()),
            _ => continue,
        };
        items[len] = item;
        len += 1;
    }
    let pinned = usize::from(timer.is_some());
    let slots = (cap - pinned).min(len);
    let period = s.idle_rotate_seconds.clamp(3, 30) as f64;
    let turn = (ui.st.time / period) as usize;
    let offset = if slots < len {
        turn.wrapping_mul(slots) % len
    } else {
        0
    };
    if preview.is_none()
        && (slots < len && slots > 0 || data.devices.len() > 2 && s.idle_part("devices"))
    {
        ui.wake_in(period + 0.01 - ui.st.time % period);
    }
    for i in 0..preview.map_or(slots + pinned, |cells| cells.len()) {
        let b = if let Some(cells) = preview {
            cells[i].1
        } else {
            slot(body, face, media, i, slots + pinned)
        };
        let item = if let Some(cells) = preview {
            let index = cells[i].0;
            if index >= len {
                continue;
            }
            items[index]
        } else if i < pinned {
            Item::Timer(timer.unwrap())
        } else {
            items[(offset + i - pinned) % len]
        };
        let size = (s.idle_text_size.clamp(10, 14) as f32).min(b.h * 0.54);
        let icon = (s.idle_icon_size.clamp(14, 22) as f32).min(b.h - 4.);
        let text = th.number(size).middle().center();
        match item {
            Item::Clock | Item::Date => {
                let label = if matches!(item, Item::Clock) {
                    format!("{:02}:{:02}", now.hour, now.minute)
                } else {
                    format!(
                        "{} {}",
                        now.day,
                        [
                            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct",
                            "Nov", "Dec"
                        ][(now.month as usize + 11) % 12]
                    )
                };
                ui.cv.text(&label, b, &text.trim());
                ui.wake_in(60.05 - now.second as f64);
            }
            Item::Timer(seconds) => {
                let label = if seconds >= 3600 {
                    format!("{}h{:02}", seconds / 3600, seconds / 60 % 60)
                } else {
                    format!("{:02}:{:02}", seconds / 60, seconds % 60)
                };
                ui.cv
                    .text(&label, b, &text.color(th.ink.mix(th.accent, 0.38)).trim());
                ui.cv.fill_rrect(
                    rect(b.cx() - 9., b.cy() + size * 0.68, 18., 1.5),
                    0.75,
                    th.accent,
                );
                ui.wake_in(1.);
            }
            Item::Battery(v, c) => {
                let level = (v.clamp(0., 1.) * 100.).round() as u8;
                ui.cv.text(
                    &format!("{level}%"),
                    rect(b.cx() - 27., b.y, 33., b.h),
                    &th.number(size.min(11.)).middle().right().trim(),
                );
                battery_icon(
                    ui,
                    th,
                    rect(
                        b.cx() + 8.,
                        b.cy() - icon * 0.28,
                        icon.min(19.),
                        icon * 0.56,
                    ),
                    v,
                    c,
                    live.saver,
                );
            }
            Item::Weather(temp, f) => {
                ui.cv.text(
                    &format!("{}°{}", temp, if f { "F" } else { "C" }),
                    b,
                    &text.trim(),
                );
            }
            Item::Weekday => {
                ui.cv.text(
                    ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][now.weekday as usize % 7],
                    b,
                    &text,
                );
                ui.wake_in(60.05 - now.second as f64);
            }
            Item::Estimate(m, charging) => {
                let label = if m < 60 {
                    format!("{m}m")
                } else {
                    format!("{}h{:02}", m / 60, m % 60)
                };
                let icon = if charging { "\u{E945}" } else { "\u{E823}" };
                ui.cv.text(
                    icon,
                    rect(b.cx() - 26., b.y, 14., b.h),
                    &th.icon(11.).middle().center().color(if charging {
                        th.c(sys::GREEN)
                    } else {
                        th.ink
                    }),
                );
                ui.cv.text(
                    &label,
                    rect(b.cx() - 11., b.y, 38., b.h),
                    &th.number(size.min(11.)).middle().center().trim(),
                );
            }
            Item::Watts(w) => {
                let label = if w >= 1000 {
                    format!("{} W", w / 10)
                } else {
                    format!("{:.1} W", w as f32 / 10.)
                };
                ui.cv.text(
                    &label,
                    b,
                    &th.number(size.min(12.)).middle().center().trim(),
                );
            }
            Item::Uptime(m) => {
                let label = if m >= 1440 {
                    format!("{}d {}h", m / 1440, m / 60 % 24)
                } else {
                    format!("{}h{:02}", m / 60, m % 60)
                };
                ui.cv.text(&label, b, &text.trim());
            }
            Item::Status(glyph, on) => {
                ui.cv.text(
                    glyph,
                    rect(b.cx() - 24., b.y, 22., b.h),
                    &th.icon(icon * 0.78).center().middle().color(if on {
                        th.c(sys::GREEN)
                    } else {
                        th.ink
                    }),
                );
                ui.cv.text(
                    if on { "On" } else { "Off" },
                    rect(b.cx(), b.y, 26., b.h),
                    &th.text(size.min(12.)).middle().center().trim(),
                );
            }
            Item::Metric(label, v) => {
                let font = if label.is_ascii() {
                    th.text(9.)
                } else {
                    th.icon(icon * 0.78)
                };
                ui.cv.text(
                    label,
                    rect(b.cx() - 27., b.y, 23., b.h),
                    &font.center().middle().trim(),
                );
                ui.cv.text(
                    &format!("{v}%"),
                    rect(b.cx() - 4., b.y, 31., b.h),
                    &th.number(size.min(10.5)).middle().center().trim(),
                );
            }
            Item::Devices(n) => {
                let count = n.min(2);
                let cycle = if slots < len { turn / len } else { turn };
                for j in 0..count {
                    let Device(kind, level, charging) = data.devices[(cycle * 2 + j) % n];
                    let x = b.cx() + if count == 1 { 0. } else { j as f32 * 22. - 11. };
                    let color = if charging || level >= 50 {
                        sys::GREEN
                    } else if level < 20 {
                        sys::RED
                    } else {
                        sys::YELLOW
                    };
                    pixo_kit::ring(
                        ui,
                        th,
                        pt(x, b.cy()),
                        (icon - 1.6) * 0.5,
                        1.6,
                        level as f32 / 100.,
                        th.c(color),
                    );
                    ui.cv.text(
                        pixo_page_home::rings::kind_glyph(kind),
                        rect(x - 9., b.cy() - 9., 18., 18.),
                        &th.icon(icon * 0.54).center().middle(),
                    );
                    if charging {
                        ui.cv.fill_circle(
                            pt(x + icon * 0.35, b.cy() + icon * 0.35),
                            2.,
                            sys::GREEN,
                        );
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shape::{target, Bend, Mode, Sizes};
    use pixo_ui::{win, Gfx, Input, UiState};

    #[test]
    fn layout_reserves_face_and_edges_at_every_width() {
        for face in [false, true] {
            for media in [false, true] {
                for w in 110..=416 {
                    let b = rect(0., 0., w as f32, 26.);
                    let cap = capacity(b.w, face, media);
                    for n in 1..=cap {
                        let mut edge = if media { 42. } else { 10. };
                        for i in 0..n {
                            let cell = slot(b, face, media, i, n);
                            assert!(cell.w >= CELL && cell.x >= edge);
                            assert!(
                                !face || cell.right() <= b.cx() - 19. || cell.x >= b.cx() + 19.
                            );
                            edge = cell.right();
                        }
                        assert!(edge <= b.right() - if media { 42. } else { 10. });
                    }
                }
            }
        }
    }

    #[test]
    fn every_choice_works_alone_and_respects_the_master_switch() {
        for (key, _) in FIELDS {
            let mut s = Settings::default();
            s.closed_parts = vec![key.to_owned()];
            assert!(s.idle_info() && s.idle_part(key), "{key}");
            s.hide_idle_info = true;
            assert!(!s.idle_info() && !s.idle_part(key));
            assert_eq!(s.closed_parts, [key]);
        }
    }

    #[test]
    fn adjust_fits_every_selection_without_rotation() {
        for face in [true, false] {
            for n in 1..=FIELDS.len() {
                let mut s = Settings { hide_closed_face: !face, ..Default::default() };
                s.closed_parts = FIELDS[..n].iter().map(|f| f.0.to_owned()).collect();
                adjust(&mut s);
                let size = Sizes::from(&s).idle;
                let body = rect(0., 0., size.w, size.h);
                assert!(visible_capacity(body, face, false) >= n);
                for i in 0..n {
                    let b = slot(body, face, false, i, n);
                    assert!(b.w >= CELL && b.h >= 26. && b.x >= 0. && b.right() <= body.w);
                    for j in 0..i {
                        let prev = slot(body, face, false, j, n);
                        assert!(prev.right() <= b.x || prev.bottom() <= b.y);
                    }
                }
            }
        }
    }

    #[test]
    fn compact_modes_and_line_are_independent() {
        let mut s = Settings::default();
        s.closed_parts = FIELDS.iter().map(|f| f.0.to_owned()).collect();
        for style in ["notch", "capsule"] {
            s.closed_style = style.into();
            s.hide_closed_face = false;
            s.notch_width = 110.;
            let z = Sizes::from(&s);
            assert_eq!(z.idle.w, 110.);
            let bend = Bend {
                parts_w: z.idle.w,
                rest: true,
                ..Default::default()
            };
            assert!(capacity(target(Mode::Media, &z, &bend).0.w, true, true) >= 2);
            s.hide_closed_face = true;
            assert!(s.notch_face && !s.closed_face());
            assert_eq!(Sizes::from(&s).idle.w, 110.);
        }
        s.closed_style = "line".into();
        assert!(!s.idle_info() && s.closed_face());
        assert_eq!(Sizes::from(&s).slim, Sizes::from(&Settings::default()).slim);
    }

    #[test]
    fn idle_readouts_render_across_themes() {
        win::init_com();
        let g = Gfx::new(true).unwrap();
        let surface = g.offscreen(880, 460, 2.).unwrap();
        let mut input = Input::default();
        let mut state = UiState::default();
        let mut s = Settings::default();
        s.closed_parts = FIELDS.iter().map(|f| f.0.to_owned()).collect();
        let mut ui = Ui::begin(surface.begin(&g), &mut input, &mut state, 1.);
        let live = Live {
            battery: Some((1., true)),
            cpu: Some(100.),
            ..Default::default()
        };
        let mut now = pixo_core::time::local_now();
        now.hour = 23;
        now.minute = 59;
        now.day = 28;
        now.month = 12;
        for (i, (width, face, media)) in [
            (388., true, false),
            (280., true, false),
            (168., true, false),
            (348., false, false),
            (252., true, true),
        ]
        .into_iter()
        .enumerate()
        {
            let th = Theme::for_key(if i % 2 == 0 { "neon" } else { "mono" }, 12);
            s.hide_closed_face = !face;
            if i == 3 {
                s.closed_parts.rotate_left(6);
                s.idle_icon_size = 22;
                s.idle_text_size = 14;
            }
            let b = rect(220. - width / 2., 8. + 44. * i as f32, width, 30.);
            ui.cv.fill_rrect(b, 15., th.top);
            if face {
                crate::face::draw(
                    &mut ui,
                    &th,
                    b,
                    false,
                    0.,
                    crate::outfit::current("none", 1, 1),
                    &Default::default(),
                );
            }
            draw(
                &mut ui,
                &th,
                b,
                &s,
                &now,
                &live,
                &Data::sample(),
                media.then_some(923),
                media,
            );
        }
        surface.end(&g, ui.end()).unwrap();
        if let Some(path) = std::env::var_os("PIXO_IDLE_PREVIEW") {
            surface.save_png(&g, std::path::Path::new(&path)).unwrap();
        }
    }
}
