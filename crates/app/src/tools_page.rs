use pixo_core::{loc::t, settings::Settings, time::tick_ms};
use pixo_kit::{capsule, fill_shape, tab_segment, Cmd, Cx, Page, Tone};
use pixo_page_settings::loupe;
use pixo_power::keepalive;
use pixo_tools::timer::{format_clock, format_lap, Timer, TimerDone, TimerMode, TimerOptions};
use pixo_ui::{id, pt, rect, Rect, Stroke, Ui};
use windows::Win32::{
    Foundation::POINT,
    UI::{
        Input::KeyboardAndMouse::GetAsyncKeyState,
        WindowsAndMessaging::{GetCursorPos, GetForegroundWindow},
    },
};

#[link(name = "PowrProf")]
extern "system" {
    fn SetSuspendState(hibernate: u8, force: u8, disable_wake: u8) -> u8;
}
#[link(name = "User32")]
extern "system" {
    fn LockWorkStation() -> i32;
}

#[derive(Default)]
struct DialWheel {
    remainder: i32,
    last: f64,
}
impl DialWheel {
    // One minute per whole Windows detent, including fractional touchpad updates.
    fn turn(&mut self, delta: f32, now: f64) -> i32 {
        let ticks = (delta * 120.).round() as i32;
        if now - self.last > 0.4 || ticks.signum() != self.remainder.signum() {
            self.remainder = 0;
        }
        self.last = now;
        self.remainder += ticks;
        let steps = self.remainder / 120;
        self.remainder %= 120;
        steps
    }
}

#[test]
fn timer_wheel_accumulates_fractional_turns_without_carrying_stale_input() {
    let mut wheel = DialWheel::default();
    assert_eq!(wheel.turn(0.25, 1.), 0);
    assert_eq!(wheel.turn(0.75, 1.1), 1);
    assert_eq!(wheel.turn(2.5, 1.2), 2);
    assert_eq!(wheel.turn(-0.75, 1.3), 0);
    assert_eq!(wheel.turn(-0.25, 2.), 0);
    assert_eq!(wheel.turn(-0.75, 2.1), -1);
}

pub struct ToolsPage {
    wheel: DialWheel,
    timer: Timer,
    sleep_until: f64,
    picker: Option<loupe::Screen>,
}
impl ToolsPage {
    pub fn new(s: &Settings) -> Self {
        Self {
            wheel: DialWheel::default(),
            timer: Timer::new(TimerOptions::from_settings(s)),
            sleep_until: 0.,
            picker: None,
        }
    }
    fn action(&mut self, i: usize, ui: &mut Ui, cx: &mut Cx) {
        let success = match i {
            0 | 2 | 3 => {
                let key = [83, 0, 86, 69][i];
                let mods: &'static [u16] = if i == 0 { &[91, 16] } else { &[91] };
                pixo_notify::calls::press(
                    unsafe { GetForegroundWindow() }.0 as isize,
                    pixo_notify::calls::Shortcut { mods, key },
                )
            }
            1 => {
                keepalive::set_keep_awake(!keepalive::keep_awake());
                true
            }
            4 => {
                self.picker = loupe::Screen::capture();
                if self.picker.is_some() {
                    cx.cmds.push(Cmd::HoldOpen(true));
                    ui.animate();
                    true
                } else {
                    false
                }
            }
            5 | 6 => std::process::Command::new(if i == 5 { "calc.exe" } else { "taskmgr.exe" })
                .spawn()
                .is_ok(),
            7 => unsafe { LockWorkStation() != 0 },
            8 if ui.st.time < self.sleep_until => {
                self.sleep_until = 0.;
                unsafe { SetSuspendState(0, 0, 0) != 0 }
            }
            8 => {
                self.sleep_until = ui.st.time + 3.;
                ui.wake_in(3.01);
                true
            }
            _ => false,
        };
        if success {
            if matches!(i, 0 | 2 | 3 | 5 | 6 | 7) { cx.cmds.push(Cmd::Close); }
            pixo_sound::play(if i == 1 {
                if keepalive::keep_awake() { "On" } else { "Off" }
            } else { "Press" });
        } else {
            cx.cmds.push(Cmd::Notice {
                glyph: "\u{E7BA}".into(),
                title: t("Tools"),
                sub: t("Action unavailable"),
            });
        }
    }
}
impl Page for ToolsPage {
    fn face_signal(&self) -> pixo_kit::page::FaceSignal {
        use pixo_kit::page::FaceSignal::*;
        if self.running_seconds().is_some() { Busy } else { Quiet }
    }

    fn picker_open(&self) -> bool { self.picker.is_some() }

    fn hidden(&mut self) {
        self.picker = None;
        self.wheel = DialWheel::default();
        self.sleep_until = 0.;
    }
    fn running_seconds(&self) -> Option<u64> {
        self.timer.running_seconds(tick_ms())
    }
    fn start_timer(&mut self, seconds:u64)->bool {
        if self.timer.is_running() || !(1..=86400).contains(&seconds){return false;}
        self.timer.set_mode(false);
        self.timer.set(seconds*1000);
        self.timer.start(tick_ms());
        true
    }
    fn timed_action(&mut self, s: &Settings) -> Option<Cmd> {
        self.timer.settings_changed(TimerOptions::from_settings(s));
        let done = self.timer.tick(tick_ms())?;
        let (title, sub) = match done {
            TimerDone::Focus { break_min, .. } => (
                t("Focus complete"),
                format!("{} · {} min", t("Break"), break_min),
            ),
            TimerDone::Break { focus_min, .. } => (
                t("Break complete"),
                format!("{} · {} min", t("Focus"), focus_min),
            ),
        };
        Some(Cmd::Notice {
            glyph: "\u{E916}".into(),
            title,
            sub,
        })
    }
    fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let x = r.x + 14.;
        let y = r.y + 8.;
        let now = tick_ms();
        let mode = self.timer.mode();
        let sw = mode == TimerMode::Stopwatch;
        let br = mode == TimerMode::Break;
        let tabs = rect(x, y, 206., 26.);
        // Switching modes resets the countdown and stopwatch laps. A stray
        // wheel event must never discard an active or paused session.
        let guard = id("timer.mode.guard");
        let frame_time = ui.st.time as f32;
        if ui.input.wheel != 0. && ui.contains_mouse(tabs) {
            let current = self.timer.snapshot(now);
            if (current.running || current.started) && ui.wheel_over(tabs) != 0. {
                ui.input.wheel_h = 0.;
                *ui.keep(guard, 0.) = frame_time + 1.4;
                ui.wake_in(1.4);
            }
        }
        if let Some(m) = tab_segment(
            ui,
            th,
            id("timer.mode"),
            tabs,
            &[&t("Focus"), &t("Break"), &t("Stopwatch")],
            if sw { 2 } else { br as usize },
        ) {
            *ui.keep(guard, 0.) = 0.;
            if m == 2 {
                self.timer.set_stopwatch_mode()
            } else {
                self.timer.set_mode(m == 1)
            }
        }
        let dial = rect(x + 37., y + 29., 132., 132.);
        let wheel = ui.wheel_over(dial);
        if wheel != 0. {
            let steps = self.wheel.turn(wheel, ui.st.time);
            for _ in 0..steps.unsigned_abs() {
                if !self.timer.nudge(steps.signum(), now) { break; }
            }
        }
        let a = self.timer.snapshot(now);
        let p = pt(x + 103., y + 95.);
        ui.cv
            .arc(p, 62., 0., 359.99, th.tile_flat, &Stroke::round(4.));
        // A stopped timer always has a full ring. The inner marker points
        // to the actual minute setting, with one full turn per hour.
        let shown = (a.fraction as f32).clamp(0., 1.);
        if shown > 0. {
            ui.cv.arc(
                p,
                62.,
                0.,
                359.99 * shown,
                th.accent,
                &Stroke::round(3.),
            );
            if a.started && !sw {
                pixo_kit::motion::dial_tip(ui, p, 62., 359.99 * shown, th.accent, th.top);
            }
        }
        for n in 0..60 {
            let angle = n as f32 * std::f32::consts::TAU / 60.;
            let (dx, dy) = angle.sin_cos();
            let at = |d: f32| pt(p.x + d * dx, p.y - d * dy);
            ui.cv.line(
                at(if n % 5 == 0 { 51. } else { 55. }),
                at(57.),
                if (n as f32) < shown * 60. {
                    th.accent.a(if n % 5 == 0 { 0.88 } else { 0.42 })
                } else { th.dim.a(if n % 5 == 0 { 0.45 } else { 0.19 }) },
                &Stroke::round(1.),
            );
        }
        if !sw && !a.started {
            let minutes = a.total_ms as f32 / 60_000.;
            let detent = ui.spring_fine(id("timer.detent"), minutes, 0.19, 1.);
            let angle = detent * 6.;
            ui.cv.line(
                pixo_kit::motion::dial_point(p, 49., angle),
                pixo_kit::motion::dial_point(p, 57., angle),
                th.ink, &Stroke::round(2.4),
            );
        }
        let time = if sw {
            format_lap(a.shown_ms)
        } else {
            format_clock(a.shown_ms)
        };
        ui.cv.text(
            &time,
            rect(x + 47., y + 69., 112., 38.),
            &th.title(if time.len() > 6 { 21. } else { 29. })
                .middle()
                .center(),
        );
        let hint = if *ui.keep(guard, 0.) > frame_time {
            t("Click to switch")
        } else if sw {
            a.laps_ms
                .last()
                .map(|ms| format!("{} · {}", a.laps_ms.len(), format_lap(*ms)))
                .unwrap_or_else(|| t("Stopwatch"))
        } else if br {
            t("Break")
        } else {
            format!(
                "{}  {}/{}",
                t("Focus"),
                a.focus_rounds + 1,
                a.rounds_per_set
            )
        };
        ui.cv.text(
            &hint,
            rect(x + 58., y + 105., 90., 17.),
            &th.text_dim(10.).center().middle().trim(),
        );
        if a.running {
            ui.wake_in(if sw {
                0.1
            } else {
                (a.left_ms.saturating_sub(1) % 1000 + 1) as f64 / 1000.
            });
        }
        if !sw {
            for (i, m) in self.timer.chips(br).into_iter().enumerate() {
                if capsule(
                    ui,
                    th,
                    id("timer.preset") + i as u64,
                    rect(x + i as f32 * 28., y + 169., 26., 26.),
                    &m.to_string(),
                    if a.total_ms == m as u64 * 60000 {
                        Tone::Selected
                    } else {
                        Tone::Plain
                    },
                )
                .clicked
                {
                    self.timer.set(m as u64 * 60000);
                    pixo_sound::play("Pick");
                }
            }
        }
        let left = if sw { 0. } else { 114. };
        if capsule(
            ui,
            th,
            id("timer.run"),
            rect(x + left, y + 169., (202. - left) / 2., 26.),
            &t(if a.running { "Pause" } else { "Start" }),
            Tone::Accent,
        )
        .clicked
        {
            self.timer.toggle(now);
            pixo_sound::play(if self.timer.is_running() {
                "Start"
            } else {
                "Pause"
            });
        }
        if capsule(
            ui,
            th,
            id("timer.reset"),
            rect(x + 105. + left / 2., y + 169., (202. - left) / 2., 26.),
            &t(if sw && a.running { "Lap" } else { "Reset" }),
            Tone::Plain,
        )
        .clicked
        {
            self.timer.reset(now);
            pixo_sound::play(if sw && a.running { "Pick" } else { "Reset" });
        }
        let labels = [
            "Snip", "Awake", "History", "Files", "Pick", "Calc", "Tasks", "Lock", "Sleep",
        ];
        let icons = [
            "\u{E8C6}", "\u{E706}", "\u{E77F}", "\u{E8B7}", "\u{EF3C}", "\u{E8EF}", "\u{E9D9}",
            "\u{E72E}", "\u{E708}",
        ];
        for i in 0..9 {
            let b = rect(
                x + 218. + (i % 3) as f32 * 66.,
                y + (i / 3) as f32 * 67.,
                62.,
                61.,
            );
            let hit = ui.interact(id("tools.action") + i as u64, b);
            let active =
                (i == 1 && keepalive::keep_awake()) || (i == 8 && ui.st.time < self.sleep_until);
            fill_shape(
                ui,
                th,
                b,
                th.radius(13.),
                if active {
                    th.accent.a(0.32)
                } else if hit.hovered {
                    th.accent.a(0.16)
                } else {
                    th.tile_flat
                },
            );
            ui.cv.text(
                icons[i],
                rect(b.x, b.y + 7., 62., 25.),
                &th.icon(17.).center().middle(),
            );
            ui.cv.text(
                &t(if active && i == 8 { "Again" } else { labels[i] }),
                rect(b.x + 2., b.y + 32., 58., 20.),
                &th.text(10.5).middle().center().trim(),
            );
            if hit.hovered {
                ui.cursor(pixo_ui::Cursor::Hand);
                let hint = match i {
                    2 => "Right-click for Pixo clipboard history",
                    3 => "Right-click to open Downloads",
                    4 => "Right-click for Windows Terminal",
                    8 => "Click twice within three seconds to sleep",
                    _ => labels[i],
                };
                ui.tip(&hit, b, &t(hint));
            }
            if hit.right_clicked && cx.current && self.picker.is_none() {
                let opened = match i {
                    2 => { cx.cmds.push(Cmd::GoPage(pixo_kit::pages::CLIPBOARD)); continue; }
                    3 => std::process::Command::new("explorer.exe")
                        .arg(pixo_core::paths::downloads_dir()).spawn(),
                    4 => std::process::Command::new("wt.exe").spawn()
                        .or_else(|_| std::process::Command::new("powershell.exe").spawn()),
                    _ => continue,
                };
                if opened.is_ok() {
                    pixo_sound::play("Open");
                    cx.cmds.push(Cmd::Close);
                } else {
                    cx.cmds.push(Cmd::Notice {
                        glyph: "\u{E7BA}".into(), title:t("Tools"), sub:t("Action unavailable"),
                    });
                }
            }
            if hit.clicked && cx.current && self.picker.is_none() {
                self.action(i, ui, cx);
            }
        }
        if let Some(screen) = &self.picker {
            let mut pos = POINT::default();
            let cancel = unsafe {
                GetCursorPos(&mut pos).is_err()
                    || GetAsyncKeyState(27) < 0
                    || GetAsyncKeyState(2) < 0
            };
            let rgb = screen.rgb(pos.x, pos.y);
            let copy = !cancel && unsafe { GetAsyncKeyState(1) < 0 };
            if cancel || copy {
                if copy && pixo_ui::win::set_clipboard_text(&loupe::hex(rgb)) {
                    cx.cmds.push(loupe::picked(rgb));
                }
                self.picker = None;
                cx.cmds.push(Cmd::HoldOpen(false));
            } else {
                loupe::draw(ui, screen, pos.x, pos.y, pt(x + 305., y + 97.), r);
                ui.wake_in(0.03);
            }
        }
    }
}
