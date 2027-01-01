use super::*;
use pixo_core::settings::Settings;
use pixo_kit::{capsule, circle_button, Tone};

fn pinned(v: View, s: &Settings) -> bool {
    s.hardware_pins.iter().any(|k| k == v.name())
}

impl HardwarePage {
    fn all_sections(s: &Settings) -> Vec<View> {
        let mut all = vec![
            View::Overview,
            View::Cpu,
            View::Gpu,
            View::Memory,
            View::Drives,
            View::Network,
            View::Battery,
            View::Apps,
            View::Alerts,
            View::Overlay,
        ];
        all.sort_by_key(|v| {
            (
                !pinned(*v, s),
                s.hardware_order
                    .iter()
                    .position(|k| k == v.name())
                    .unwrap_or(usize::MAX),
            )
        });
        all
    }

    pub(super) fn ordered(&self, s: &Settings) -> Vec<View> {
        let mut views = Self::all_sections(s);
        views.retain(|v| self.had_battery || *v != View::Battery);
        views
    }

    fn move_section(&self, s: &mut Settings, v: View, by: isize) {
        let mut all = Self::all_sections(s);
        let Some(i) = all.iter().position(|a| *a == v) else {
            return;
        };
        let visible = self.ordered(s);
        let Some(target) = visible
            .iter()
            .position(|a| *a == v)
            .and_then(|a| a.checked_add_signed(by))
            .and_then(|j| visible.get(j).copied())
        else {
            return;
        };
        if pinned(target, s) != pinned(v, s) {
            return;
        }
        if let Some(j) = all.iter().position(|a| *a == target) {
            all.swap(i, j);
            s.hardware_order = all.iter().map(|a| a.name().into()).collect();
        }
    }

    pub(super) fn gear(&mut self, ui: &mut Ui, th: &Theme, r: Rect) {
        let b = ui.interact(id("hw.layout"), r);
        if b.hovered || self.editing {
            fill_shape(ui, th, r, th.radius(5.), th.surface(0.10));
        }
        if b.hovered {
            ui.cursor(Cursor::Hand);
        }
        ui.cv.text(
            "\u{e713}",
            rect(r.x, r.y, 19., r.h),
            &pixo_ui::TextStyle::icon(13., th.accent).middle().center(),
        );
        ui.cv.text(
            &t(if self.editing { "Done" } else { "Layout" }),
            rect(r.x + 20., r.y, 44., r.h),
            &th.text(11.).middle().trim(),
        );
        ui.tip(&b, r, &t("Hardware layout"));
        if b.clicked {
            self.editing = !self.editing;
            self.apps.armed = None;
            if let Some(m) = &self.monitor {
                m.set_app_view(self.app_view());
            }
        }
    }

    pub(super) fn layout_editor(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let s = &mut *cx.settings;
        let mut edited = false;
        ui.cv.text(
            &t("Hardware layout"),
            rect(r.x, r.y, 112., 22.),
            &th.title(12.).middle().trim(),
        );
        let pos = rect(r.x + 116., r.y, 145., 22.);
        let toggle = capsule(
            ui,
            th,
            id("hw.apps.position"),
            pos,
            &t(if s.hardware_apps_top {
                "Apps at top"
            } else {
                "Apps at bottom"
            }),
            Tone::Plain,
        );
        ui.tip(&toggle, pos, &t("Move the Apps row in Overview"));
        if toggle.clicked {
            s.hardware_apps_top = !s.hardware_apps_top;
            edited = true;
        }
        if capsule(
            ui,
            th,
            id("hw.reset"),
            rect(r.x + 266., r.y, 66., 22.),
            &t("Reset"),
            Tone::Plain,
        )
        .clicked
        {
            s.hardware_apps_top = false;
            s.hardware_order.clear();
            s.hardware_pins.clear();
            edited = true;
        }
        let views = self.ordered(s);
        let h = (r.h - 26.) / views.len() as f32;
        for (i, &v) in views.iter().enumerate() {
            let pin = pinned(v, s);
            let y = r.y + 26. + i as f32 * h;
            let key = id(v.name());
            if pin {
                fill_shape(
                    ui,
                    th,
                    rect(r.x, y, r.w, h - 1.),
                    th.radius(4.),
                    th.surface(0.07),
                );
            }
            ui.cv.text(
                &t(v.name()),
                rect(r.x + 6., y, 130., h),
                &th.text(11.).middle().trim(),
            );
            let rr = rect(r.x + 144., y, 80., h);
            let b = ui.interact(mix(id("hw.pin"), key), rr);
            let color = if pin || b.hovered { th.accent } else { th.dim };
            if b.hovered {
                ui.cursor(Cursor::Hand);
            }
            ui.cv.text(
                if pin { "\u{e77a}" } else { "\u{e718}" },
                rect(rr.x, rr.y, 18., h),
                &pixo_ui::TextStyle::icon(11., color).middle().center(),
            );
            ui.cv.text(
                &t(if pin { "Unpin" } else { "Pin" }),
                rect(rr.x + 21., y, 58., h),
                &th.text(10.5).color(color).middle().trim(),
            );
            if b.clicked {
                s.hardware_pins.retain(|k| k != v.name());
                if !pin {
                    s.hardware_pins.push(v.name().into());
                }
                edited = true;
            }
            for (x, by, glyph, label) in [
                (242., -1, "\u{e70e}", "Move up"),
                (293., 1, "\u{e70d}", "Move down"),
            ] {
                if !i
                    .checked_add_signed(by)
                    .and_then(|j| views.get(j))
                    .is_some_and(|a| pinned(*a, s) == pin)
                {
                    continue;
                }
                let rr = rect(r.x + x, y, 34., h);
                let b = circle_button(ui, th, mix(id(label), key), rr, glyph, 11.);
                ui.tip(&b, rr, &t(label));
                if b.clicked {
                    self.move_section(s, v, by);
                    edited = true;
                }
            }
        }
        if edited {
            changed(cx);
        }
    }
}

#[test]
fn layout_persists_and_handles_absent_battery_and_old_settings() {
    let mut s = Settings::default();
    assert!(serde_json::to_value(&s)
        .unwrap()
        .get("HardwareOrder")
        .is_none());
    let mut p = HardwarePage::sample(Sample::Idle);
    p.move_section(&mut s, View::Apps, -1);
    assert_eq!(p.ordered(&s)[5], View::Apps);
    s.hardware_pins = vec!["Apps".into(), "Apps".into(), "Obsolete".into()];
    s.hardware_apps_top = true;
    let s: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
    assert!(s.hardware_apps_top);
    assert_eq!(p.ordered(&s)[0], View::Apps);
    assert_eq!(p.ordered(&s).len(), 9);
    p.had_battery = true;
    assert!(p.ordered(&s).contains(&View::Battery));
}

#[test]
fn gear_and_apps_sort_are_clickable_without_touching_processes() {
    pixo_ui::win::init_com();
    let gfx = pixo_ui::Gfx::new(true).unwrap();
    let off = gfx.offscreen(440, 216, 1.).unwrap();
    for key in ["mono", "neon", "crystal"] {
        let mut p = HardwarePage::sample(Sample::Busy);
        let th = Theme::for_key(key, 12);
        let mut s = Settings::default();
        let mut input = pixo_ui::Input::default();
        input.mouse_in = true;
        let mut state = pixo_ui::UiState::default();
        let mut cmds = vec![];
        let mut menu = Default::default();
        for (n, (x, y)) in [(38., 198.), (250., 17.), (38., 198.), (250., 27.), (381., 20.), (381., 40.), (298., 40.)]
            .into_iter()
            .enumerate()
        {
            input.mouse = pixo_ui::pt(x, y);
            for i in 0..3 {
                input.pressed[0] = i == 1;
                input.down[0] = i == 1;
                input.released[0] = i == 2;
                let mut cv = off.begin(&gfx);
                cv.fill_rect(rect(0., 0., 440., 216.), &th.body);
                let mut ui = Ui::begin(cv, &mut input, &mut state, (n * 3 + i) as f64 * 0.04);
                p.draw(
                    &mut ui,
                    &mut Cx {
                        th: &th,
                        settings: &mut s,
                        cmds: &mut cmds,
                        menu: &mut menu,
                        current: true,
                    },
                    rect(0., 0., 440., 216.),
                );
                off.end(&gfx, ui.end()).unwrap();
                input.end_frame();
            }
            match n {
                0 => assert!(p.editing),
                1 => assert!(s.hardware_apps_top && cmds.contains(&Cmd::SettingsChanged)),
                2 => {
                    assert!(!p.editing);
                    p.set_view(View::Apps);
                }
                3 => assert_eq!(p.apps.sort, 1),
                4 => {
                    assert_eq!(p.apps.sort, 3);
                    p.set_view(View::Network);
                }
                5 => assert_eq!(p.network_range, 2),
                _ => assert_eq!(p.network_range, 0),
            }
        }
    }
}

#[test]
fn idle_charts_do_not_request_frames_for_other_metrics() {
    let p = HardwarePage::sample(Sample::Busy);
    assert!(p.hist.moving(View::Cpu));
    assert!(p.hist.moving(View::Network));
    let mut quiet = HardwarePage::sample(Sample::Idle);
    quiet.hist.cpu.push_at(60_400, 55.);
    assert!(!quiet.hist.moving(View::Network));
    for view in [
        View::Memory,
        View::Battery,
        View::Apps,
        View::Alerts,
    ] {
        assert!(!p.hist.moving(view));
    }
}

#[test]
fn instrument_views_render_without_actions() {
    pixo_ui::win::init_com();
    let gfx = pixo_ui::Gfx::new(true).unwrap();
    let off = gfx.offscreen(880, 432, 2.).unwrap();
    for (key, sample) in [("abyss", Sample::Busy), ("mono", Sample::Unavailable)] {
        let mut page = HardwarePage::sample(sample);
        let th = Theme::for_key(key, 12);
        let mut settings = Settings::default();
        let mut input = pixo_ui::Input::default();
        let mut cmds = vec![];
        let mut menu = Default::default();
        for (label, view) in [("overview",View::Overview), ("network",View::Network),
            ("apps",View::Apps), ("io",View::Apps), ("gpu", View::Gpu), ("cpu", View::Cpu),
            ("memory", View::Memory), ("drives", View::Drives), ("battery", View::Battery),
            ("dual", View::Gpu), ("overlay", View::Overlay), ("report", View::Alerts)] {
            if label == "battery" {
                page.had_battery = true;
                page.snap.battery_ready = true;
            }
            if label == "dual" && !page.snap.gpus.is_empty() {
                page.snap.gpus[0].discrete = true;
                page.snap.gpus.push(pixo_hw::Gpu {
                    luid: 1, name: "Integrated graphics with a long adapter name".into(),
                    shared_used: 2 << 30, shared_total: 16 << 30,
                    ..Default::default()
                });
            }
            page.set_view(view);
            if label == "io" { page.sort_apps(3); }
            if label == "report" { page.preview_report(); }
            let mut state = pixo_ui::UiState::default();
            for i in 0..5 {
                let mut cv = off.begin(&gfx);
                let r = rect(0.,0.,440.,216.);
                cv.fill_rect(r, &th.body);
                let mut ui = Ui::begin(cv, &mut input, &mut state, i as f64 * 0.2);
                page.draw(&mut ui, &mut Cx { th:&th, settings:&mut settings,
                    cmds:&mut cmds, menu:&mut menu, current:true }, r);
                off.end(&gfx, ui.end()).unwrap();
                input.end_frame();
            }
            assert_eq!(page.view(), view, "{label}");
            assert!(cmds.is_empty());
            if let Some(dir) = std::env::var_os("PIXO_HW_RENDER") {
                off.save_png(&gfx, &std::path::PathBuf::from(dir).join(format!("{key}-{label}.png"))).unwrap();
            }
        }
    }
}

#[test]
fn inspection_follows_the_pointer_and_keeps_overview_clickable() {
    use pixo_ui::{pt, Gfx, Input, UiState};
    pixo_ui::win::init_com();
    let gfx = Gfx::new(true).unwrap();
    let off = gfx.offscreen(880, 432, 2.).unwrap();
    let th = Theme::for_key("abyss", 12);
    let mut settings = Settings::default();
    let mut page = HardwarePage::sample(Sample::Busy);
    page.network_range = 1; // The demo feed contains exactly one minute.
    let mut cmds = vec![];
    let mut menu = Default::default();
    let r = rect(0., 0., 440., 216.);
    for (label, view, x, y) in [
        ("cpu", View::Cpu, 310., 51.), ("heat", View::Gpu, 300., 188.),
        ("battery", View::Battery, 376., 73.), ("memory", View::Memory, 280., 60.),
        ("network", View::Network, 305., 99.), ("overview", View::Overview, 155., 127.),
    ] {
        page.set_view(view);
        let mut state = UiState::default();
        state.reduce_motion = true;
        let mut input = Input::default();
        input.mouse_in = true;
        input.focused = true;
        let mut inspect = |x, frame| {
            input.mouse = pt(x, y);
            input.pressed[0] = frame == 6;
            input.down[0] = frame == 6;
            input.released[0] = frame == 7;
            let mut cv = off.begin(&gfx);
            cv.fill_rect(r, &th.body);
            let mut ui = Ui::begin(cv, &mut input, &mut state, frame as f64 * 0.25);
            page.draw(&mut ui, &mut Cx { th:&th, settings:&mut settings, cmds:&mut cmds,
                menu:&mut menu, current:true }, r);
            off.end(&gfx, ui.end()).unwrap();
            input.end_frame();
        };
        inspect(x - 12., 0);
        inspect(x - 12., 1);
        let first = off.pixels(&gfx).unwrap();
        inspect(x, 2);
        inspect(x, 3);
        assert!(first != off.pixels(&gfx).unwrap(), "{label} should change under the cursor");
        if let Some(dir) = std::env::var_os("PIXO_HW_RENDER") {
            off.save_png(&gfx, &std::path::PathBuf::from(dir).join(format!("inspect-{label}.png"))).unwrap();
        }
        if view == View::Overview {
            inspect(x, 6);
            inspect(x, 7);
            assert_eq!(page.view(), View::Network);
        } else {
            assert_eq!(page.view(), view);
        }
        assert!(cmds.is_empty());
    }
}
