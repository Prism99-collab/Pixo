//! A picture of the notch drawn off screen, to check its looks without showing it on the user's screen.

use pixo_core::settings::Settings;
use pixo_kit::pages;
use pixo_ui::{pt, rect, rgb, Gfx, Input, Ui, UiState};

use crate::shape::{self, Mode};
use crate::view::{Live, Song, View};

pub fn run(args: &[String]) -> Result<(), String> {
    let out = args.first().ok_or("usage: --shot out.png [theme] [page] [closed|media|…]")?;
    let mut view = sample_view(args)?;
    let g = Gfx::new(false).map_err(|e| e.to_string())?;
    // A tight, high-DPI preview uses the same Direct2D layout as the notch.
    let (win, scale) = if args.get(3).is_some_and(|s| matches!(s.as_str(), "timer" | "toolbox-fan" | "gaming" | "gaming-detail" | "gaming-awards" | "gaming-recap" | "gaming-profile" | "gaming-stats" | "live-audio" | "studio" | "tone" | "mix" | "effects" | "music-cover" | "music-disc" | "music-lyrics" | "music-stage" | "desk-profile" | "clip-library" | "routines" | "clean-ram" | "clean-disk" | "clean-drives" | "hardware" | "cpu" | "network" | "gpu" | "apps" | "io" | "report" | "cost" | "chart" | "flow-home" | "flow-badge" | "flow-preview" | "flow-chats" | "flow-activity" | "flow-day" | "flow-projects" | "flow-project" | "flow-empty" | "flow-inbox" | "download-queue" | "download-preview" | "download-error" | "desk-home" | "desk-edit" | "desk-empty" | "detail" | "ask-ai" | "search-results" | "launcher" | "launcher-results" | "launcher-preview" | "update-welcome" | "update-offer" | "update-progress")) {
        let panel = view.body_target(660.);
        (pixo_ui::size((panel.w + 32.).ceil(), (panel.bottom() + 10.).ceil()), 2.)
    } else {
        (pixo_ui::size(660., shape::WINDOW.h), 1.)
    };
    let off = g.offscreen((win.w * scale) as u32, (win.h * scale) as u32, scale).map_err(|e| e.to_string())?;
    view.measure_parts(&g);
    let (mut input, mut st) = (Input::default(), UiState::default());
    input.mouse = pt(-100.0, -100.0);
    if (view.launcher && args.get(3).is_some_and(|s| matches!(s.as_str(),"launcher-results"|"launcher-preview")))
        || (args.get(2).and_then(|p| p.parse().ok()) == Some(pages::SEARCH)
            && args.get(3).is_some_and(|s| s == "search-results")) {
        input.focused = true;
        input.text = "studio".into();
    }
    if args.get(3).is_some_and(|a| a == "hover") { input.mouse_in = true; input.mouse = pt(199., 88.); }
    if args.get(3).is_some_and(|a| a == "toolbox-fan") {
        input.mouse_in = true;
        input.mouse = pt(win.w * 0.5 - 155., 103.);
    }
    // a few frames far apart: every spring and fade has landed by the last one
    // A click in a sample page uses only the demo player/radio. Step the
    // transition at display cadence after the notch has finished opening.
    let click = match (args.get(2).and_then(|p| p.parse::<usize>().ok()), args.get(3).map(String::as_str)) {
        (Some(pages::MUSIC), Some("record")) => Some(pt(174., 82.)),
        (Some(pages::HOME), Some("flight")) => Some(pt(273., 133.)),
        _ => None,
    };
    let frames = if click.is_some() {
        args.get(7).and_then(|v| v.parse::<u32>().ok()).unwrap_or(32).min(120) + 9
    } else { 6 };
    for frame in 0..frames {
        if let Some(point) = click.filter(|_| frame >= 6) {
            input.focused = true;
            input.mouse_in = true;
            input.mouse = if frame > 9 { pt(-100., -100.) } else { point };
            input.down[0] = frame == 7;
            input.pressed[0] = frame == 7;
            input.released[0] = frame == 8;
        }
        if frame == 1 && view.launcher && args.get(3).is_some_and(|s| s=="launcher-preview") {
            input.keys.push(pixo_ui::KeyPress { vk:80, ctrl:true, shift:false, alt:false, repeat:false });
        }
        let mut cv = off.begin(&g);
        cv.fill_rect(rect(0.0, 0.0, win.w, win.h), rgb(0x4A5568));
        st.animating = true;
        let time = if frame < 6 { frame as f64 * 0.5 } else { 2.5 + (frame - 5) as f64 / 60. };
        let mut ui = Ui::begin(cv, &mut input, &mut st, time);
        view.draw(&mut ui, win);
        let cv = ui.end();
        off.end(&g, cv).map_err(|e| e.to_string())?;
        if frame < 6 { st.settle(); }
        input.end_frame();
        let t = shape::Target { w: view.shape.w.target, h: view.shape.h.target, r: view.shape.r.target };
        view.shape.snap(t);
    }
    eprintln!("animating {} wake {:?}", st.animating, st.wake_at.map(|w| w - st.time));
    off.save_png(&g, std::path::Path::new(out)).map_err(|e| e.to_string())
}

fn sample_view(args: &[String]) -> Result<View, String> {
    let mut settings = Settings::default();
    if let Some(t) = args.get(1) {
        settings.neon = t == "neon";
        settings.theme = t.clone();
    }
    settings.hidden_pages.clear();
    if let Some(mode @ ("music-disc" | "music-cover" | "music-lyrics" | "music-stage")) = args.get(3).map(String::as_str) {
        settings.lyrics_online=true;
        settings.music_view = mode.trim_start_matches("music-").into();
        if let Some(style) = args.get(7) { settings.music_wave = style.clone(); }
    }
    if args.get(3).is_some_and(|s| s == "clock") {
        if let Some(clock) = args.get(7) { settings.salat_clock.clone_from(clock); }
    }
    if args.get(3).is_some_and(|s| s == "particles") {
        if let Some(shape) = args.get(7) { settings.particles.shape.clone_from(shape); }
        if let Some(colors) = args.get(8) { settings.particles.colors.clone_from(colors); }
    }
    if let Some(accent) = args.get(6) {
        settings.color_accent = Some(accent.clone());
    }
    if let Some(key) = args.get(4) { settings.panel_size = key.clone(); }
    if let Some(style)=args.get(5) {settings.island_style=style.clone();settings.notch_face=true;}
    // Offscreen previews can read fixture notes only in an isolated profile.
    let fixture = pixo_core::paths::is_test_copy() && args.get(3).is_some_and(|s|s=="notes");
    settings.search_page_notes=fixture;
    if args.get(3).is_some_and(|s| s == "ask-ai") {
        settings.search_page_ai = true;
        settings.ai_chat = true;
        settings.ai_history = false;
        settings.ai_tools = true;
    }
    if args.get(3).is_some_and(|s| s == "private") { settings.work_recent_hidden = true; }
    let mut view = View::new(settings);
    let search=if fixture {crate::search_page::SearchPage::notes_fixture()}else{crate::search_page::SearchPage::default()};
    if args.get(3).is_some_and(|s|s=="routines")&&pixo_core::paths::is_test_copy(){search.chat.borrow_mut().preview_routines();}
    view.set_page(pixo_kit::pages::SEARCH, Box::new(search));
    view.set_page(pixo_kit::pages::TOOLS, Box::new(crate::tools_page::ToolsPage::new(&view.settings)));
    let mut hardware = pixo_page_hardware::HardwarePage::sample(if args.get(3).is_some_and(|s| s == "cpu") { pixo_page_hardware::Sample::Threads } else { pixo_page_hardware::Sample::Busy });
    use pixo_page_hardware::View as HardwareView;
    hardware.set_view(match args.get(3).map(String::as_str) {
        Some("apps" | "io") => HardwareView::Apps,
        Some("network") => HardwareView::Network,
        Some("gpu") => HardwareView::Gpu,
        Some("cpu") => HardwareView::Cpu,
        Some("alerts") => HardwareView::Alerts,
        Some("overlay") => HardwareView::Overlay,
        _ => HardwareView::Overview,
    });
    match args.get(3).map(String::as_str) {
        Some("io") => hardware.sort_apps(3),
        Some("report") => hardware.preview_report(),
        _ => {}
    }
    view.set_page(pages::HOME, Box::new(pixo_page_home::HomePage::sample(pixo_page_home::Sample::Playing)));
    view.set_page(pages::HARDWARE, Box::new(hardware));
    use pixo_page_desks::DesksPage;
    view.set_page(pages::GAMING, Box::new(pixo_page_gaming::GamingPage::sample(args.get(3).map(String::as_str).unwrap_or(""))));
    view.set_page(pages::DESKS, Box::new(match args.get(3).map(String::as_str) {
        Some("desk-edit") => DesksPage::sample_editor(),
        Some("desk-profile") => DesksPage::sample_profile(),
        Some("desk-empty") => DesksPage::sample_empty(),
        _ => DesksPage::sample(),
    }));
    let studio = crate::studio::Studio::sample(args.get(3).map(String::as_str), &mut view.settings);
    view.set_page(pages::AUDIO, Box::new(studio));
    view.set_page(pages::CLEANUP, Box::new(match args.get(3).map(String::as_str) {
        Some("clean-disk") => crate::cleanup::CleanupPage::sample_tab(1),
        Some("clean-drives") => crate::cleanup::CleanupPage::sample_tab(2),
        _ => crate::cleanup::CleanupPage::sample(),
    }));
    let mode = args.get(3).map(String::as_str).unwrap_or_default();
    view.set_page(pages::FLOW, Box::new(pixo_page_flow::FlowPage::sample_mode(mode)));
    let usage = match args.get(3).map(String::as_str) {
        Some("meter") if pixo_core::paths::is_test_copy() => pixo_page_usage::UsagePage::meter_preview(),
        Some("cost") => pixo_page_usage::UsagePage::sample_cost(false),
        Some("chart") => pixo_page_usage::UsagePage::sample_cost(true),
        _ => pixo_page_usage::UsagePage::sample(),
    };
    view.set_page(pages::AI_USAGE, Box::new(usage));
    view.set_page(pages::CALLS, Box::new(pixo_page_calls::CallsPage::sample()));
    view.set_page(pages::PHONE, Box::new(crate::phone::PhonePage::sample()));
    view.set_page(pages::TERMINAL, Box::new(pixo_page_terminal::TerminalPage::sample()));
    view.set_page(pages::WEATHER, Box::new(pixo_page_weather::WeatherPage::sample()));
    view.set_page(pages::SALAT, Box::new(pixo_page_weather::SalatPage::sample()));
    view.set_page(pages::CLIPBOARD, Box::new(if mode=="clip-library" {pixo_page_clipboard::ClipboardPage::sample_library()}else{pixo_page_clipboard::ClipboardPage::sample()}));
    let toolbox = match args.get(3).map(String::as_str) {
        Some("pictures") => pixo_page_toolbox::ToolboxPage::sample_files(&["Cover.png","Beach.jpg"]),
        Some("video") => pixo_page_toolbox::ToolboxPage::sample_files(&["Sunset.mov"]),
        Some("empty" | "toolbox-fan") => pixo_page_toolbox::ToolboxPage::sample_empty(),
        Some("options") => pixo_page_toolbox::ToolboxPage::sample_options(0),
        _ => pixo_page_toolbox::ToolboxPage::sample(),
    };
    view.set_page(pages::TOOLBOX, Box::new(toolbox));
    view.set_page(pages::DOWNLOADS, Box::new(pixo_page_downloads::DownloadsPage::sample_view(mode)));
    view.set_page(pages::CONVERTER, Box::new(pixo_page_converter::ConverterPage::sample()));
    view.set_page(pages::MUSIC, Box::new(pixo_page_music::MusicPage::sample()));
    let tab = match args.get(3).map(String::as_str) { Some("behaviour") => 1, Some("smart") => 2, _ => 0 };
    view.set_page(pages::SETTINGS, Box::new(pixo_page_settings::SettingsPage::new(pixo_core::no_wake()).sample(tab, "", None)));
    view.set_page(pages::COLORS, Box::new(pixo_page_settings::ColorsPage::new(pixo_core::no_wake())));
    view.live = Live { saver: args.get(3).is_some_and(|s| s == "saver"), battery: Some((0.82, true)), cpu: Some(12.0), level: 0.5, song: Some(Song { playing: true, art: None, track_serial: 1, art_serial: 1, accent: [0xFF, 0x9F, 0x0A] }) };
    match args.get(3).map(String::as_str) {
        Some(style @ ("closed" | "capsule" | "line")) => {
            view.settings.closed_parts = vec!["clock".into(), "battery".into()];
            view.settings.closed_style = if style == "closed" { "notch" } else { style }.into();
            view.settings.notch_face = true;
            view.apply_settings();
        }
        Some("idle") => view.set_mode(Mode::Idle),
        Some("media") => view.set_mode(Mode::Media),
        _ => view.set_mode(Mode::Expanded),
    }
    if let Some(p) = args.get(2).and_then(|p| p.parse::<usize>().ok()) {
        if !view.go_page(p) { return Err(format!("page {p} is hidden")); }
        // The capture settles UI springs independently of the live page transition.
        view.snap_page(p);
        if p == pages::SEARCH && args.get(3).is_some_and(|s| matches!(s.as_str(), "launcher" | "launcher-results" | "launcher-preview")) {
            view.open_launcher();
        }
        if p == pages::SEARCH && args.get(3).is_some_and(|s| matches!(s.as_str(),"chat"|"routines")) && pixo_core::paths::is_test_copy() {
            view.settings.ai_history = false;
            view.resume_chat();
        }
        view.apply_settings();
    }
    use crate::update_page::Sheet;
    view.update_sheet = match args.get(3).map(String::as_str) {
        Some("update-welcome") => Some(Sheet::Welcome),
        Some("update-offer") => Some(Sheet::Offer("3.0.5".into(), 8_200_000)),
        Some("update-progress") => Some(Sheet::Downloading(65)),
        _ => None,
    };
    Ok(view)
}

/// Export the actual page views with fictional titles, no store or account access.
#[test]
#[ignore = "optional local visual review"]
fn gaming_previews(){
    assert!(pixo_core::paths::is_test_copy());
    pixo_ui::win::init_com();
    let root = std::path::PathBuf::from(std::env::var_os("PIXO_DATA").unwrap());
    for (name,mode,theme) in [("Library","gaming","neon"),("Details","gaming-detail","liquid"),("Report","gaming-stats","neon"),("Profile","gaming-profile","mono"),("Recap","gaming-recap","neon"),("Achievements","gaming-awards","liquid")]{
        run(&[root.join(format!("{name}.png")).to_string_lossy().into_owned(),theme.into(),pages::GAMING.to_string(),mode.into()]).unwrap();
    }
}

/// Run with an isolated PIXO_DATA directory. Timings include software drawing
/// and command submission, not display latency or live sensor/service costs.
#[test]
#[ignore = "local offscreen frame timings"]
fn sample_page_frames() {
    assert!(pixo_core::paths::is_test_copy());
    pixo_ui::win::init_com();
    let g = Gfx::new(true).unwrap();
    let win = pixo_ui::size(660., shape::WINDOW.h);
    let off = g.offscreen(win.w as u32, win.h as u32, 1.).unwrap();
    for (page, name) in pages::NAMES.iter().enumerate() {
        let mut view = sample_view(&[String::new(), "neon".into(), page.to_string()]).unwrap();
        view.measure_parts(&g);
        let (mut input, mut state) = (Input::default(), UiState::default());
        input.mouse = pt(-100., -100.);
        let mut times = [0; 10];
        for (i, duration) in times.iter_mut().enumerate() {
            let start = std::time::Instant::now();
            let mut ui = Ui::begin(off.begin(&g), &mut input, &mut state, i as f64 / 60.);
            view.draw(&mut ui, win);
            off.end(&g, ui.end()).unwrap();
            *duration = start.elapsed().as_micros();
            input.end_frame();
            if i == 0 {
                state.settle();
                view.shape.snap(shape::Target {
                    w: view.shape.w.target, h: view.shape.h.target, r: view.shape.r.target,
                });
            }
        }
        times[1..].sort_unstable();
        let name = if page == pages::HOME { "Home" } else { name };
        eprintln!("{name}: first {} us, warm median {} us", times[0], times[5]);
    }
}

/// Sample redraw requests separately from paint time. A delayed wake (clock,
/// caret or service refresh) does not require rendering every intervening frame.
#[test]
#[ignore = "requires isolated PIXO_DATA and Windows offscreen rendering"]
fn resting_page_redraws() {
    assert!(pixo_core::paths::is_test_copy());
    pixo_ui::win::init_com();
    let g = Gfx::new(true).unwrap();
    let win = pixo_ui::size(660., shape::WINDOW.h);
    let off = g.offscreen(win.w as u32, win.h as u32, 1.).unwrap();
    let mut busy = Vec::new();
    for (page, name) in pages::NAMES.iter().enumerate() {
        let mut view = sample_view(&[String::new(), "original".into(), page.to_string()]).unwrap();
        view.measure_parts(&g);
        let (mut input, mut state) = (Input::default(), UiState::default());
        input.mouse = pt(-100., -100.);
        state.reduce_motion = true;
        let mut redraws = 0;
        for frame in 0..12 {
            let mut ui = Ui::begin(off.begin(&g), &mut input, &mut state, frame as f64 / 60.);
            view.draw(&mut ui, win);
            off.end(&g, ui.end()).unwrap();
            input.end_frame();
            if frame >= 4 && state.animating { redraws += 1; }
        }
        if redraws == 8 { busy.push(if page == pages::HOME { "Home" } else { *name }); }
    }
    assert!(busy.is_empty(), "continuous redraws under reduced motion: {busy:?}");
}

/// Exercise the actual layout, hover and wheel paths without interacting with
/// the desktop, invoking commands, or requesting live user data.
#[test]
#[ignore = "requires isolated PIXO_DATA and Windows offscreen rendering"]
fn page_layouts_and_subviews() {
    assert!(pixo_core::paths::is_test_copy());
    pixo_ui::win::init_com();
    let g = Gfx::new(true).unwrap();
    let win = pixo_ui::size(660., shape::WINDOW.h);
    let off = g.offscreen(win.w as u32, win.h as u32, 1.).unwrap();
    let check = |page: usize, mode: &str, size: &str, theme: &str| {
        let mut view = sample_view(&[
            String::new(), theme.into(), page.to_string(), mode.into(), size.into(),
        ]).unwrap();
        view.fit_panel(pixo_ui::size(1920., 1080.));
        view.measure_parts(&g);
        let body = view.body_target(win.w);
        assert!(body.x >= 0. && body.right() <= win.w && body.y >= 0.
            && body.bottom() <= win.h && body.w > 0. && body.h > 0.,
            "invalid panel on {page} {mode} {size}");
        let (mut input, mut state) = (Input::default(), UiState::default());
        input.mouse_in = true;
        input.mouse = pt(win.w * 0.5, body.y + body.h * 0.52);
        for (i, wheel) in [0., -1., 1.].into_iter().enumerate() {
            input.wheel = wheel;
            let mut ui = Ui::begin(off.begin(&g), &mut input, &mut state, i as f64 / 60.);
            view.draw(&mut ui, win);
            off.end(&g, ui.end()).unwrap();
            input.end_frame();
            if i == 0 {
                state.settle();
                view.shape.snap(shape::Target {
                    w: view.shape.w.target, h: view.shape.h.target, r: view.shape.r.target,
                });
            }
        }
        if mode == "cost" && theme == "neon" {
            // Exercise the header and marker when a swipe reverses in flight.
            for frame in 3..20 {
                if frame == 3 { assert!(view.go_page(pages::FLOW)); }
                if frame == 9 { assert!(view.go_page(pages::AI_USAGE)); }
                state.reduce_motion = frame == 19;
                let mut ui = Ui::begin(off.begin(&g), &mut input, &mut state, frame as f64 / 60.);
                view.draw(&mut ui, win);
                off.end(&g, ui.end()).unwrap();
                input.end_frame();
            }
        }
    };
    for page in 0..pages::NAMES.len() {
        for ((key, _, _), theme) in pixo_page_settings::shape_prefs::PANEL_SIZES
            .into_iter().zip(["mono", "neon", "crystal", "neon"])
        {
            check(page, "", key, theme);
            check(page, "", key, "original");
        }
    }
    // Exercise the shorter text and control boundaries at every panel scale.
    for (page, modes) in [
        (pages::GAMING, &["gaming", "gaming-detail", "gaming-stats", "gaming-profile", "gaming-recap", "gaming-awards"][..]),
        (pages::FLOW, &["flow-chats", "flow-badge", "flow-preview", "flow-activity", "flow-day", "flow-projects", "flow-project", "flow-empty", "flow-inbox"][..]),
        (pages::DOWNLOADS, &["download-preview", "download-error"][..]),
        (pages::AI_USAGE, &["cost", "chart"][..]),
        (pages::SEARCH, &["ask-ai"][..]),
        (pages::HARDWARE, &["cpu"][..]),
        (pages::TOOLBOX, &["toolbox-fan"][..]),
    ] {
        for mode in modes {
            for (key, _, _) in pixo_page_settings::shape_prefs::PANEL_SIZES {
                check(page, mode, key, "neon");
            }
        }
    }
    for (page, modes) in [
        (pages::AUDIO, &["live-audio", "studio", "tone", "mix", "effects"][..]),
        (pages::CLEANUP, &["clean-ram", "clean-disk", "clean-drives"][..]),
        (pages::HARDWARE, &["hardware", "network", "apps", "io", "gpu", "report", "alerts", "overlay"][..]),
        (pages::DESKS, &["desk-edit", "desk-profile", "desk-empty"]),
        (pages::MUSIC, &["music-stage","music-disc","music-lyrics"]),
        (pages::CLIPBOARD, &["clip-library"]),
        (pages::TOOLBOX, &["pictures", "video", "empty", "options"]),
        (pages::SETTINGS, &["behaviour", "smart"]),
        (pages::SEARCH, &["launcher", "launcher-results", "search-results", "launcher-preview", "chat", "routines", "notes"]),
        (pages::HOME, &["update-welcome", "update-offer", "update-progress"]),
    ] {
        for mode in modes {
            check(page, mode, "compact", "neon");
        }
    }
}
