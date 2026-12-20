use super::*;

#[test]
fn notification_sliders_accept_endpoints_and_enable_shared_timing() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let off = g.offscreen(906, 710, 1.).unwrap();
    let mut panel = Panel::default();
    panel.select("Sounds");
    let mut s = Settings::default();
    s.alert_sound = "none".into();
    let audio = (s.face_volume, s.ui_volume, s.typing_volume);
    let mut state = pixo_ui::UiState::default();
    let mut input = pixo_ui::Input::default();
    input.focused = true;
    input.mouse_in = true;
    // Search returns the duration switch above its slider. Click the
    // default 3.0 s first to enable the override without moving the thumb.
    for (i, (query, x, y, volume, seconds, shared)) in [
        ("notification volume", 565., 157., 0, 3., false),
        ("notification volume", 795., 157., 100, 3., false),
        ("notification duration", 700., 209., 100, 3., true),
        ("notification duration", 565., 209., 100, 0.1, true),
        ("notification duration", 795., 209., 100, 5., true),
    ].into_iter().enumerate() {
        panel.filter = query.into();
        for frame in 0..3 {
            input.mouse = pixo_ui::pt(x, y);
            input.down[0] = frame == 1;
            input.pressed[0] = frame == 1;
            input.released[0] = frame == 2;
            let mut ui = Ui::begin(off.begin(&g), &mut input, &mut state, (i * 3 + frame) as f64);
            panel.draw(&mut ui, &mut s, 906., 710., false);
            off.end(&g, ui.end()).unwrap();
            input.end_frame();
        }
        assert_eq!((s.alert_volume, s.alert_seconds, s.alert_same), (volume, seconds, shared), "click {i}");
        assert_eq!((s.face_volume, s.ui_volume, s.typing_volume), audio);
    }
}

#[test]
fn sidebar_wheel_navigates_sections_without_moving_the_body() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let off = g.offscreen(906, 710, 1.).unwrap();
    let mut panel = Panel::default();
    let mut s = Settings::default();
    let mut input = pixo_ui::Input::default();
    let mut st = pixo_ui::UiState::default();
    input.mouse_in = true;
    input.focused = true;
    panel.select("Updates");
    for (i, (x, wheel, expected)) in [
        (80., -0.5, 1), (80., -0.5, 2), (80., -1., 4), (80., 1., 2), (350., -1., 2),
    ].into_iter().enumerate() {
        input.mouse = pixo_ui::pt(x, 175.);
        input.wheel = wheel;
        let mut ui = Ui::begin(off.begin(&g), &mut input, &mut st, i as f64 * 0.06);
        assert!(!panel.draw(&mut ui, &mut s, 906., 710., false));
        off.end(&g, ui.end()).unwrap();
        assert_eq!(panel.page, expected);
        if x < 200. { assert_eq!(st.scroll(id("prefs.body")).target, 0.); }
        input.end_frame();
    }
}

#[test]
fn appearance_picker_previews_without_modifying_settings() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let surface = g.offscreen(906, 710, 1.).unwrap();
    let mut s = Settings::default();
    s.theme = "g6".into();
    s.neon = false;
    let original = s.clone();
    for section in ["Themes", "Salat clock", "Music", "Game overlay", "Appearance"] {
        let mut input = pixo_ui::Input::default();
        let mut state = pixo_ui::UiState::default();
        let mut panel = Panel::default();
        panel.select(section);
        input.mouse_in = true;
        input.focused = true;
        for frame in 0..5 {
            if section == "Appearance" {
                input.mouse = pixo_ui::pt(770., 157.);
                input.down[0] = frame == 1;
                input.pressed[0] = frame == 1;
                input.released[0] = frame == 2;
            }
            let mut ui = Ui::begin(surface.begin(&g), &mut input, &mut state, frame as f64 * 0.2);
            assert!(!panel.draw(&mut ui, &mut s, 906., 710., false));
            surface.end(&g, ui.end()).unwrap();
            input.end_frame();
        }
        assert_eq!(panel.menu.is_open(), section == "Appearance");
        assert_eq!(s, original);
        if let Some(dir) = std::env::var_os("PIXO_STYLE_RENDER") {
            surface.save_png(&g, &std::path::PathBuf::from(dir).join(format!("{section}.png"))).unwrap();
        }
    }
}

#[test]
fn every_preferences_section_draws_without_changing_settings() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let off = g.offscreen(906, 710, 1.).unwrap();
    let mut panel = Panel::default();
    let mut s = Settings::default();
    let mut input = pixo_ui::Input::default();
    let mut st = pixo_ui::UiState::default();
    let initial = s.clone();
    for (i, (label, _, _)) in SECTIONS.iter().enumerate() {
        panel.select(label);
        assert_eq!(panel.page, i);
        let mut ui = Ui::begin(off.begin(&g), &mut input, &mut st, i as f64);
        assert!(!panel.draw(&mut ui, &mut s, 906., 710., false));
        off.end(&g, ui.end()).unwrap();
        if let Some(dir) = std::env::var_os("PIXO_STYLE_RENDER") {
            if matches!(i, 2 | 4 | 10) {
                off.save_png(&g, &std::path::PathBuf::from(dir).join(format!("preferences-{i}.png"))).unwrap();
            }
        }
        if i == 7 {
            if let Some(dir)=std::env::var_os("PIXO_PROVIDER_RENDER"){
                off.save_png(&g,&std::path::PathBuf::from(dir).join("prefs-provider-review.png")).unwrap();
            }
        }
        assert_eq!(s, initial);
    }
}

#[test]
fn find_setting_then_change_it() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let off = g.offscreen(906, 710, 1.).unwrap();
    let mut panel = Panel::default();
    let mut s = Settings::default();
    let mut input = pixo_ui::Input::default();
    let mut st = pixo_ui::UiState::default();
    input.focused = true;
    input.mouse_in = true;
    let before = s.show_battery_tile;
    for i in 0..10 {
        input.mouse = if i < 5 {
            pixo_ui::pt(340., 34.)
        } else {
            pixo_ui::pt(325., 154.)
        };
        input.pressed[0] = matches!(i, 2 | 7);
        input.down[0] = input.pressed[0];
        input.released[0] = matches!(i, 3 | 8);
        if i == 4 {
            input.text = "battery on home".into();
        }
        let mut ui = Ui::begin(off.begin(&g), &mut input, &mut st, i as f64);
        panel.draw(&mut ui, &mut s, 906., 710., false);
        off.end(&g, ui.end()).unwrap();
        input.end_frame();
    }
    assert_eq!(panel.filter, "battery on home");
    assert_ne!(s.show_battery_tile, before);
}

#[test]
fn overlay_clicks_change_one_metric_and_reset_only_its_color() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let surface = g.offscreen(906, 710, 1.).unwrap();
    let mut state = pixo_ui::UiState::default();
    let mut input = pixo_ui::Input::default();
    let mut panel = Panel::default();
    panel.select("Game overlay");
    let mut s = Settings::default();
    s.game_stats = true;
    s.fps_gpu_color = Some("#FFAA68".into());
    input.mouse_in = true;
    input.focused = true;
    for (index, (x, y)) in [(315., 296.), (508., 535.), (844., 535.)].into_iter().enumerate() {
        for frame in 0..4 {
            input.mouse = pixo_ui::pt(x, y);
            input.down[0] = frame == 1;
            input.pressed[0] = frame == 1;
            input.released[0] = frame == 2;
            let mut ui = Ui::begin(surface.begin(&g), &mut input, &mut state, (index * 4 + frame) as f64);
            panel.draw(&mut ui, &mut s, 906., 710., false);
            surface.end(&g, ui.end()).unwrap();
            input.end_frame();
        }
        assert!(s.fps_cpu);
        assert_eq!(s.fps_cpu_color.as_deref(), (index == 1).then_some("#78DEFF"));
        assert_eq!(s.fps_gpu_color.as_deref(), Some("#FFAA68"));
    }
}

#[test]
fn game_overlay_preview() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let mut s = Settings::default();
    s.game_stats = true;
    s.fps_cpu = true;
    s.fps_gpu = true;
    s.fps_cpu_temp = true;
    s.fps_gpu_temp = true;
    s.fps_cpu_color = Some("#78DEFF".into());
    s.fps_gpu_color = Some("#FFAA68".into());
    s.fps_ram = true;
    s.fps_ping = true;
    s.fps_ram_color = Some("#CA91FF".into());
    s.fps_ping_color = Some("#61EBB2".into());
    s.fps_color = Some("#FFE36B".into());
    s.fps_gpu_temp_color = Some("#FF8DBA".into());
    s.fps_scale = 1.25;
    for width in [906, 700] {
        let off = g.offscreen(width, 710, 1.).unwrap();
        let mut panel = Panel::default();
        panel.select("Game overlay");
        assert_eq!(panel.page, FPS_PAGE);
        assert!(panel.filter.is_empty());
        let mut input = pixo_ui::Input::default();
        let mut st = pixo_ui::UiState::default();
        let mut ui = Ui::begin(off.begin(&g), &mut input, &mut st, 1.);
        assert!(!panel.draw(&mut ui, &mut s, width as f32, 710., false));
        off.end(&g, ui.end()).unwrap();
        if let Some(dir) = std::env::var_os("PIXO_OVERLAY_PREVIEW_DIR") {
            off.save_png(&g, &std::path::PathBuf::from(dir).join(format!("fps-{width}.png"))).unwrap();
        }
    }
}
