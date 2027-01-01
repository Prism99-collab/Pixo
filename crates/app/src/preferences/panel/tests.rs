use super::*;

#[test]
fn resetting_appearance_uses_the_same_theme_and_shape_as_first_launch() {
    let mut s = Settings {
        theme: "neon".into(), neon: true, closed_style: "line".into(),
        island_look: false, island_style: "mercury".into(), line_length: 306.,
        notch_width: 390., body_opacity: 55, ui_sounds: false, page_slide: false,
        ..Settings::default()
    };
    reset_appearance(&mut s);
    assert_eq!(Theme::from_settings(&s, 12).key, "original");
    assert_eq!(pixo_page_settings::shape_prefs::closed_style(&s), "capsule");
    assert_eq!(s.island_style, "classic");
    assert_eq!((s.line_length, s.notch_width, s.body_opacity), (118., 0., 100));
    assert!(!s.ui_sounds && !s.page_slide);
}

#[test]
fn history_tracks_delayed_menu_picks_and_quick_reply_removal() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let off = g.offscreen(906, 710, 1.).unwrap();
    let mut panel = Panel::default();
    let mut s = Settings { dl_quality: "best".into(), ..Default::default() };
    let mut st = pixo_ui::UiState::default();
    let mut input = pixo_ui::Input::default();
    input.focused = true;
    input.mouse_in = true;
    let mut time = 0.;
    let mut click = |panel: &mut Panel, s: &mut Settings, x, y| {
        for frame in 0..4 {
            input.mouse = pixo_ui::pt(x, y);
            input.down[0] = frame == 1;
            input.pressed[0] = frame == 1;
            input.released[0] = frame == 2;
            let mut ui = Ui::begin(off.begin(&g), &mut input, &mut st, time);
            panel.draw(&mut ui, s, 906., 710., false);
            off.end(&g, ui.end()).unwrap();
            input.end_frame();
            time += 0.1;
        }
    };
    panel.filter = "video quality".into();
    click(&mut panel, &mut s, 782., 157.);
    assert!(panel.menu.is_open());
    click(&mut panel, &mut s, 782., 223.);
    assert_eq!(s.dl_quality, "2160");
    click(&mut panel, &mut s, 737., 32.);
    assert_eq!(s.dl_quality, "best");
    click(&mut panel, &mut s, 772., 32.);
    assert_eq!(s.dl_quality, "2160");
    panel.filter = "quick replies".into();
    let old = s.call_replies.clone();
    click(&mut panel, &mut s, 841., 157.);
    assert_eq!(s.call_replies, old[1..]);
    click(&mut panel, &mut s, 737., 32.);
    assert_eq!(s.call_replies, old);
}

#[test]
fn sound_tabs_consume_wheel_and_reset_body_without_mutating_preferences() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let off = g.offscreen(660, 360, 1.).unwrap();
    let mut panel = Panel::default();
    panel.select("Sounds");
    let mut s = Settings::default();
    let before = s.clone();
    let mut st = pixo_ui::UiState::default();
    let mut input = pixo_ui::Input::default();
    input.focused = true;
    input.mouse_in = true;
    for (i, tab) in [0, 1, 2, 3, 2].into_iter().enumerate() {
        st.scroll(id("prefs.body")).jump(120.);
        input.mouse = pixo_ui::pt(362., 110.);
        input.wheel = match i { 0 => 0., 4 => 1., _ => -1. };
        let mut ui = Ui::begin(off.begin(&g), &mut input, &mut st, i as f64 * 0.06);
        assert!(!panel.draw(&mut ui, &mut s, 660., 360., false));
        assert_eq!(*ui.keep(id("prefs.sounds.tab"), 0.) as usize, tab);
        if i != 0 { assert_eq!(ui.st.scroll(id("prefs.body")).target, 0.); }
        off.end(&g, ui.end()).unwrap();
        input.end_frame();
    }
    assert_eq!(before, s);
}

#[test]
fn numeric_slider_wheel_is_precise_reversible_and_undoable() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let off = g.offscreen(660, 360, 1.).unwrap();
    let mut panel = Panel::default();
    panel.filter = "custom notch width".into();
    let mut s = Settings { closed_style: "capsule".into(), notch_width: 300., ..Default::default() };
    let mut st = pixo_ui::UiState::default();
    let mut input = pixo_ui::Input::default();
    input.focused = true;
    input.mouse_in = true;
    for (i, (wheel, key, expected)) in [
        (0., 0, 300.), (0.5, 0, 300.), (-0.5, 0, 300.), (-0.5, 0, 299.),
        (0., 90, 300.), (0., 89, 299.), (1., 0, 300.),
    ].into_iter().enumerate() {
        input.mouse = pixo_ui::pt(425., 167.);
        input.wheel = wheel;
        if key != 0 {
            input.keys.push(pixo_ui::KeyPress { vk: key, ctrl: true, shift: false, alt: false, repeat: false });
        }
        let mut ui = Ui::begin(off.begin(&g), &mut input, &mut st, i as f64 * 0.06);
        panel.draw(&mut ui, &mut s, 660., 360., false);
        off.end(&g, ui.end()).unwrap();
        assert_eq!(s.notch_width, expected, "frame {i}");
        input.end_frame();
    }
}

#[test]
fn compact_dimension_control_supports_drag_and_pixel_adjustment() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let off = g.offscreen(660, 360, 1.).unwrap();
    let mut panel = Panel::default();
    panel.filter = "custom notch width".into();
    let mut s = Settings { closed_style: "capsule".into(), ..Default::default() };
    let mut state = pixo_ui::UiState::default();
    let mut input = pixo_ui::Input::default();
    input.focused = true;
    input.mouse_in = true;
    for (i, expected) in [0., 268., 512., 512., 511.].into_iter().enumerate() {
        input.mouse = pixo_ui::pt(if i < 2 { 427. } else { 610. }, 167.);
        input.down[0] = i == 1 || i == 2;
        input.pressed[0] = i == 1;
        input.released[0] = i == 3;
        if i == 4 {
            input.keys.push(pixo_ui::KeyPress {
                vk: 37, ctrl: false, shift: false, alt: false, repeat: false,
            });
        }
        let mut ui = Ui::begin(off.begin(&g), &mut input, &mut state, i as f64 * 0.06);
        panel.draw(&mut ui, &mut s, 660., 360., false);
        off.end(&g, ui.end()).unwrap();
        input.end_frame();
        assert_eq!(s.notch_width, expected, "frame {i}");
    }
}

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
        (80., -0.5, 1), (80., -0.5, PROFILES_PAGE), (80., -1., 2),
        (80., 1., PROFILES_PAGE), (350., -1., PROFILES_PAGE),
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
fn compact_gif_sliders_match_actual_export_limits_and_leave_old_values_alone_until_edit() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let off = g.offscreen(544, 360, 1.).unwrap();
    let mut panel = Panel::default();
    let mut st = pixo_ui::UiState::default();
    let mut input = pixo_ui::Input::default();
    input.focused = true;
    input.mouse_in = true;
    let mut s = Settings {
        toolbox_gif_seconds: 60,
        toolbox_gif_fps: 1,
        toolbox_gif_width: 1920,
        ..Settings::default()
    };
    let mut time = 0.;
    for (query, start, end) in [
        ("gif seconds", 97., 499.),
        ("gif frame rate", 499., 97.),
        ("gif width", 97., 499.),
    ] {
        panel.filter = query.into();
        let before = s.clone();
        for i in 0..4 {
            input.mouse = pixo_ui::pt(if i < 2 { start } else { end }, 167.);
            input.pressed[0] = i == 1;
            input.down[0] = i == 1 || i == 2;
            input.released[0] = i == 3;
            let mut ui = Ui::begin(off.begin(&g), &mut input, &mut st, time);
            panel.draw(&mut ui, &mut s, 544., 360., false);
            off.end(&g, ui.end()).unwrap();
            input.end_frame();
            time += 0.06;
            if i == 0 {
                assert_eq!(s, before);
                continue;
            }
            let export = pixo_tools::toolbox::ToolboxOptions::from_settings(&s);
            match query {
                "gif seconds" => assert_eq!((s.toolbox_gif_seconds, export.gif_seconds), if i == 1 { (3, 3) } else { (30, 30) }),
                "gif frame rate" => assert_eq!((s.toolbox_gif_fps, export.gif_fps), if i == 1 { (30, 30) } else { (5, 5) }),
                _ => assert_eq!((s.toolbox_gif_width, export.gif_width), if i == 1 { (160, 160) } else { (1280, 1280) }),
            }
        }
    }
}

#[test]
fn compact_music_picker_reaches_the_last_visualizer() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let off = g.offscreen(544, 360, 1.).unwrap();
    let mut panel = Panel::default();
    let mut st = pixo_ui::UiState::default();
    let mut input = pixo_ui::Input::default();
    input.focused = true;
    input.mouse_in = true;
    let mut s = Settings { music_wave: "legacy".into(), ..Settings::default() };
    panel.filter = "music visualization".into();
    let last = pixo_core::visualizer::WAVES.len() - 1;
    for frame in 0..8 {
        input.mouse = pixo_ui::pt(398., if frame < 4 { 157. } else { 22. + last as f32 * 28. });
        input.down[0] = frame % 4 == 1;
        input.pressed[0] = frame % 4 == 1;
        input.released[0] = frame % 4 == 2;
        let mut ui = Ui::begin(off.begin(&g), &mut input, &mut st, frame as f64 * 0.1);
        panel.draw(&mut ui, &mut s, 544., 360., false);
        off.end(&g, ui.end()).unwrap();
        input.end_frame();
        if frame == 3 {
            assert!(panel.menu.is_open());
            assert_eq!(s.music_wave, "legacy");
        }
    }
    assert_eq!(s.music_wave, pixo_core::visualizer::WAVES[last].0);
    assert!(!panel.menu.is_open());
}

#[test]
fn idle_controls_keep_choices_when_switched_off_and_back_on() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let surface = g.offscreen(906, 710, 1.).unwrap();
    let mut s = Settings::default();
    let mut panel = Panel::default();
    panel.select("Idle");
    let mut input = pixo_ui::Input::default();
    let mut state = pixo_ui::UiState::default();
    input.mouse_in = true;
    input.focused = true;
    let mut time = 0.;
    let mut click = |s: &mut Settings, x, y| {
        input.mouse = pixo_ui::pt(x, y);
        for frame in 0..4 {
            time += 0.1;
            input.down[0] = frame == 1;
            input.pressed[0] = frame == 1;
            input.released[0] = frame == 2;
            let mut ui = Ui::begin(surface.begin(&g), &mut input, &mut state, time);
            panel.draw(&mut ui, s, 906., 710., false);
            surface.end(&g, ui.end()).unwrap();
            input.end_frame();
        }
    };
    click(&mut s, 300., 475.);
    assert!(s.idle_part("clock"));
    click(&mut s, 460., 692.);
    assert!(s.idle_part("ram"));
    click(&mut s, 832., 385.);
    assert!(s.notch_face && !s.closed_face());
    click(&mut s, 832., 333.);
    assert!(!s.idle_info());
    click(&mut s, 832., 333.);
    assert!(s.idle_info());
    assert_eq!(s.closed_parts, ["clock", "ram"]);
    click(&mut s, 812., 437.);
    assert_eq!((s.notch_width, s.notch_height), (132., 28.));
    click(&mut s, 755., 32.);
    assert_eq!((s.notch_width, s.notch_height), (0., 0.));
}

#[test]
fn idle_preview_drag_order_and_undo() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let surface = g.offscreen(906,710,1.).unwrap();
    for style in ["capsule","notch"] {
        let mut s = Settings { closed_style:style.into(), notch_width:280., notch_height:26.,
            closed_parts: vec!["clock".into(),"date".into()], ..Default::default() };
        let mut panel=Panel::default();
        panel.select("Idle");
        let mut input=pixo_ui::Input::default();
        let mut state=pixo_ui::UiState::default();
        input.mouse_in=true;
        input.focused=true;
        let mut time=0.;
        let mut drag=|s:&mut Settings,x:f32,y:f32,dx:f32,dy:f32|{
            for frame in 0..6 {
                time+=0.1;
                let t=((frame as f32-1.)/2.).clamp(0.,1.);
                input.mouse=pixo_ui::pt(x+dx*t,y+dy*t);
                input.down[0]=(1..=3).contains(&frame);
                input.pressed[0]=frame==1;
                input.released[0]=frame==4;
                let mut ui=Ui::begin(surface.begin(&g),&mut input,&mut state,time);
                panel.draw(&mut ui,s,906.,710.,false);
                surface.end(&g,ui.end()).unwrap();
                input.end_frame();
            }
        };
        // Drag over the face, then undo as one gesture.
        drag(&mut s,480.,146.,140.,0.);
        assert_eq!(s.closed_part_order,["date","clock"]);
        assert_eq!((s.notch_width,s.notch_height,s.pos_x),(280.,26.,0.));
        drag(&mut s,755.,32.,0.,0.);
        assert!(s.closed_part_order.is_empty());
        drag(&mut s,480.,146.,140.,110.);
        assert!(s.closed_part_order.is_empty());
        drag(&mut s,690.,148.,15.,0.);
        assert_eq!(s.notch_width,310.);
        drag(&mut s,550.,146.,0.,9.);
        assert_eq!(s.notch_height,35.);
        drag(&mut s,755.,32.,0.,0.);
        assert_eq!((s.notch_width,s.notch_height),(310.,26.));
        s.hide_closed_face=true;
        s.closed_parts.push("weather".into());
        drag(&mut s,645.,146.,-190.,0.);
        assert_eq!(s.closed_part_order,["weather","clock","date"]);
        assert_eq!((s.notch_width,s.notch_height,s.pos_x),(310.,26.,0.));
        drag(&mut s,755.,32.,0.,0.);
        assert!(s.closed_part_order.is_empty());
        s.closed_parts.pop();
        s.hide_closed_face=false;
        drag(&mut s,813.,281.,0.,0.);
        drag(&mut s,836.,515.,0.,0.);
        assert_eq!(s.closed_part_order,["date","clock"]);
        drag(&mut s,755.,32.,0.,0.);
        assert!(s.closed_part_order.is_empty());
        s.closed_parts = crate::idle::FIELDS.iter().map(|f| f.0.to_owned()).collect();
        crate::idle::adjust(&mut s);
        drag(&mut s, 341., 150., 0., 28.);
        assert_eq!(s.closed_part_order[8], "clock");
        drag(&mut s, 755., 32., 0., 0.);
        assert!(s.closed_part_order.is_empty());
        s.closed_style = "line".into();
        s.line_gap = 5.;
        drag(&mut s, 609., 142., 25., 0.);
        assert_eq!(s.line_length, 168.);
        drag(&mut s, 550., 150., 0., 5.);
        assert_eq!(s.line_thickness, 11.);
        assert_eq!((s.notch_width, s.notch_height), (512., 56.));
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
    s.closed_parts = ["clock","date","battery","devices"].map(String::from).to_vec();
    let original = s.clone();
    for section in ["Idle", "Themes", "Salat clock", "Music", "Game overlay", "Appearance"] {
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
fn compact_sections_are_read_only_and_motion_settles_after_quick_navigation() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let off = g.offscreen(544, 420, 1.).unwrap();
    let mut panel = Panel::default();
    let mut s = Settings {
        phone_keep_code: false,
        phone_token: "sample-session".into(),
        ..Settings::default()
    };
    let initial = s.clone();
    let mut st = pixo_ui::UiState::default();
    let mut input = pixo_ui::Input::default();
    let mut time = 0.;
    for reduced in [false, true] {
        st.reduce_motion = reduced;
        for (i, (label, _, _)) in SECTIONS.iter().enumerate().chain(std::iter::once((0, &SECTIONS[0]))) {
            panel.select(label);
            let mut ui = Ui::begin(off.begin(&g), &mut input, &mut st, time);
            assert!(!panel.draw(&mut ui, &mut s, 544., 420., false), "{label}");
            off.end(&g, ui.end()).unwrap();
            if reduced {
                if let Some(dir) = std::env::var_os("PIXO_COMPACT_RENDER") {
                    off.save_png(&g, &std::path::PathBuf::from(dir).join(format!("compact-{i}.png"))).unwrap();
                }
            }
            input.end_frame();
            time += 1. / 60.;
        }
        assert_eq!(s, initial);
        if reduced {
            assert!(!st.animating);
        } else {
            assert!(st.animating);
            for _ in 0..24 {
                if !st.animating { break; }
                let mut ui = Ui::begin(off.begin(&g), &mut input, &mut st, time);
                assert!(!panel.draw(&mut ui, &mut s, 544., 420., false));
                off.end(&g, ui.end()).unwrap();
                input.end_frame();
                time += 1. / 60.;
            }
            assert!(!st.animating, "resting General page should not request continuous frames");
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
fn page_slide_is_on_in_layout_and_search_edits_the_same_preference() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let surface = g.offscreen(906, 710, 1.).unwrap();
    let mut state = pixo_ui::UiState::default();
    let mut input = pixo_ui::Input::default();
    input.focused = true;
    input.mouse_in = true;
    let mut panel = Panel::default();
    panel.select("Appearance");
    let mut s = Settings::default();
    assert!(s.page_slide);
    for (i, (query, y)) in [("", 410.), ("slide between pages", 157.)].into_iter().enumerate() {
        panel.filter = query.into();
        for frame in 0..4 {
            input.mouse = pixo_ui::pt(832., y);
            input.pressed[0] = frame == 1;
            input.down[0] = frame == 1;
            input.released[0] = frame == 2;
            let mut ui = Ui::begin(surface.begin(&g), &mut input, &mut state, (i * 4 + frame) as f64 * 0.1);
            panel.draw(&mut ui, &mut s, 906., 710., false);
            surface.end(&g, ui.end()).unwrap();
            input.end_frame();
        }
        assert_eq!(s.page_slide, i == 1);
    }
}

#[test]
fn find_setting_then_change_it() {
    change_search_result("battery on home", |s| s.show_battery_tile);
    change_search_result("caps lock", |s| s.system_alerts);
}

fn change_search_result(query: &str, value: fn(&Settings) -> bool) {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let off = g.offscreen(906, 710, 1.).unwrap();
    let mut panel = Panel::default();
    let mut s = Settings::default();
    let mut input = pixo_ui::Input::default();
    let mut st = pixo_ui::UiState::default();
    input.focused = true;
    input.mouse_in = true;
    let before = value(&s);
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
            input.text = query.into();
        }
        let mut ui = Ui::begin(off.begin(&g), &mut input, &mut st, i as f64);
        panel.draw(&mut ui, &mut s, 906., 710., false);
        off.end(&g, ui.end()).unwrap();
        input.end_frame();
    }
    assert_eq!(panel.filter, query);
    assert_ne!(value(&s), before, "{query}");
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

#[test]
fn mixer_uses_exact_percentages_and_keeps_the_list_still() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let off = g.offscreen(906, 710, 1.).unwrap();
    for width in [560., 660., 906.] {
        let mut panel = Panel::default();
        panel.select("Sounds");
        let mut s = Settings { ui_sounds: false, ..Default::default() };
        let mut state = pixo_ui::UiState::default();
        let mut input = pixo_ui::Input::default();
        input.focused = true;
        input.mouse_in = true;
        for i in 0..10 {
            if i > 0 {
                assert_eq!(panel.volume_tracks.len(), 4);
                let track = panel.volume_tracks[0];
                let x = track.x + 6. + (track.w - 12.) * 0.535;
                input.mouse = pixo_ui::pt(x, track.cy());
                input.down[0] = i == 2;
                input.pressed[0] = i == 2;
                input.released[0] = i == 3;
                if i == 4 || i == 5 {
                    input.keys.push(pixo_ui::KeyPress {vk: if i == 4 { 39 } else { 37 }, ctrl:false, shift:false, alt:false, repeat:false });
                }
                input.wheel = match i { 6 | 7 => 0.5, 8 => -1., 9 => -2., _ => 0. };
            }
            let mut ui = Ui::begin(off.begin(&g), &mut input, &mut state, i as f64 * 0.06);
            panel.draw(&mut ui, &mut s, width, 360., false);
            off.end(&g, ui.end()).unwrap();
            input.end_frame();
            assert_eq!(s.ui_volume, [100,100,107,107,108,107,107,108,107,105][i], "width {width} frame {i}");
            assert_eq!(state.scroll(id("prefs.body")).target, 0.);
        }
    }
}

#[test]
fn idle_preview_sizes_render_without_mutating_geometry() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    for (style, width, n) in [("capsule", 906, 0), ("notch", 906, 16), ("line", 700, 0),
                              ("capsule", 700, 16), ("capsule", 906, 5)] {
        let mut s = Settings { closed_style: style.into(), notch_width: 24., notch_height: 24.,
            idle_icon_size: 22, idle_text_size: 14, line_thickness: 2., line_length: 24.,
            ..Default::default() };
        s.closed_parts = crate::idle::FIELDS[..n].iter().map(|f| f.0.to_owned()).collect();
        if n > 0 { crate::idle::adjust(&mut s); }
        let before = crate::shape::Sizes::from(&s);
        let off = g.offscreen(width, 710, 1.).unwrap();
        let mut panel = Panel::default();
        panel.select("Idle");
        let mut input = pixo_ui::Input::default();
        let mut st = pixo_ui::UiState::default();
        for i in 0..3 {
            let mut ui = Ui::begin(off.begin(&g), &mut input, &mut st, 1. + i as f64 * 0.1);
            assert!(!panel.draw(&mut ui, &mut s, width as f32, 710., false));
            off.end(&g, ui.end()).unwrap();
        }
        assert_eq!(before, crate::shape::Sizes::from(&s));
        if let Some(dir) = std::env::var_os("PIXO_IDLE_PREVIEW_DIR") {
            off.save_png(&g, &std::path::PathBuf::from(dir).join(format!("{style}-{width}-{n}.png"))).unwrap();
        }
    }
}


#[test]
fn escape_from_filtered_results_resets_the_section_scroll() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let off = g.offscreen(560, 360, 1.).unwrap();
    let mut panel = Panel::default();
    let mut s = Settings::default();
    let mut input = pixo_ui::Input::default();
    let mut state = pixo_ui::UiState::default();
    panel.filter = "appearance".into();
    let body = id("prefs.body");
    input.focused = true;
    for frame in 0..2 {
        if frame == 1 {
            state.scroll(body).jump(120.);
            input.keys.push(pixo_ui::KeyPress {
                vk: 27, ctrl: false, shift: false, alt: false, repeat: false,
            });
        }
        let mut ui = Ui::begin(off.begin(&g), &mut input, &mut state, frame as f64);
        panel.draw(&mut ui, &mut s, 560., 360., false);
        off.end(&g, ui.end()).unwrap();
        input.end_frame();
    }
    assert!(panel.filter.is_empty());
    assert_eq!(state.scroll(body).y, 0.);
    assert_eq!(state.scroll(body).target, 0.);
}

#[test]
fn background_motion_edits_the_active_theme_with_one_degree_steps() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let surface = g.offscreen(906, 710, 1.).unwrap();
    for key in ["mono", "neon", "abyss"] {
        let mut s = Settings { theme: key.into(), neon: key == "neon", ..Default::default() };
        let mut panel = Panel::default();
        panel.select("Themes");
        panel.filter = "rotation (°/s)".into();
        let mut input = pixo_ui::Input::default();
        let mut state = pixo_ui::UiState::default();
        input.mouse_in = true;
        input.focused = true;
        for frame in 0..4 {
            input.mouse = pixo_ui::pt(795., 262.);
            input.down[0] = frame == 1;
            input.pressed[0] = frame == 1;
            input.released[0] = frame == 2;
            if frame == 3 {
                input.keys.push(pixo_ui::KeyPress {
                    vk: 37, ctrl: false, alt: false, shift: false, repeat: false,
                });
            }
            let mut ui = Ui::begin(surface.begin(&g), &mut input, &mut state, frame as f64 * 0.05);
            panel.draw(&mut ui, &mut s, 906., 710., false);
            surface.end(&g, ui.end()).unwrap();
            input.end_frame();
        }
        assert_eq!(s.mono_particles.spin, if key == "mono" {179} else {0});
        assert_eq!(s.neon_particles.spin, if key == "neon" {179} else {0});
        assert_eq!(s.particles.spin, if key == "abyss" {179} else {0});
    }
}

#[test]
fn background_tabs_preview_without_mutating_choices() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let surface = g.offscreen(906, 710, 1.).unwrap();
    let mut s = Settings { theme: "abyss".into(), neon: false, ..Default::default() };
    s.particles.horizontal = 32;
    s.particles.vertical = 70;
    s.particles.depth = -24;
    s.particles.spin = 45;
    s.particles.lighting = "Aurora".into();
    let original = s.clone();
    let mut panel = Panel::default();
    panel.select("Themes");
    let mut input = pixo_ui::Input::default();
    let mut state = pixo_ui::UiState::default();
    for tab in 0..3 {
        panel.effects_tab = tab;
        for frame in 0..8 {
            if frame > 0 { state.scroll(id("prefs.body")).jump(290.); }
            let mut ui = Ui::begin(surface.begin(&g), &mut input, &mut state, (8 * tab + frame) as f64 * 0.1);
            panel.draw(&mut ui, &mut s, 906., 710., false);
            surface.end(&g, ui.end()).unwrap();
            input.end_frame();
        }
        assert_eq!(original, s);
        if let Some(dir) = std::env::var_os("PIXO_EFFECTS_RENDER") {
            surface.save_png(&g, &std::path::PathBuf::from(dir).join(format!("effects-{tab}.png"))).unwrap();
        }
    }
}

#[test]
fn compact_sidebar_reveals_direct_links_and_search_can_enable_audio() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let off = g.offscreen(660, 360, 1.).unwrap();
    let mut panel = Panel::default();
    let mut s = Settings::default();
    let mut input = pixo_ui::Input::default();
    let mut st = pixo_ui::UiState::default();
    input.focused = true;
    input.mouse_in = true;
    panel.select("About");
    for frame in 0..5 {
        if frame == 1 {
            panel.select("General");
            panel.filter = "show audio page".into();
        }
        input.mouse = pixo_ui::pt(595., 157.);
        input.pressed[0] = frame == 2;
        input.down[0] = frame == 2;
        input.released[0] = frame == 3;
        let mut ui = Ui::begin(off.begin(&g), &mut input, &mut st, frame as f64);
        panel.draw(&mut ui, &mut s, 660., 360., false);
        off.end(&g, ui.end()).unwrap();
        let nav = st.scroll(id("prefs.nav"));
        if frame == 0 {
            assert!(nav.y + nav.viewport >= SIDEBAR.len() as f32 * 36.);
        } else {
            assert_eq!(nav.y, 0.);
        }
        input.end_frame();
    }
    assert!(!pixo_page_settings::page_hidden(&s, pages::AUDIO));
}
