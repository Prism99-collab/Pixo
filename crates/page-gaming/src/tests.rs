use super::*;

#[test]
fn first_press_requests_the_keyboard_before_windows_activates_the_notch() {
    pixo_ui::win::init_com();
    let gfx = pixo_ui::Gfx::new(true).unwrap();
    let surface = gfx.offscreen(440, 216, 1.).unwrap();
    let mut settings = pixo_core::settings::Settings::default();
    let th = Theme::from_settings(&settings, 12);
    for (view, x, y, name, value) in [
        (View::Library, 170., 13., "games.find", "wild"),
        (View::Library, 126., 13., "games.find", "wild"),
        (View::Steam, 70., 92., "game.steam.id", "123"),
        (View::Steam, 70., 128., "game.key", "test"),
    ] {
        let mut page = GamingPage::sample("gaming");
        page.view = view;
        let mut state = pixo_ui::UiState::default();
        let mut input = pixo_ui::Input::default();
        let mut menu = pixo_kit::Menu::default();
        input.mouse_in = true;
        input.mouse = pt(x, y);
        for frame in 0..4 {
            input.down[0] = frame == 1;
            input.pressed[0] = frame == 1;
            input.released[0] = frame == 2;
            if frame == 3 { input.text.push_str(value); }
            let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, frame as f64 / 60.);
            let mut commands = Vec::new();
            let mut cx = Cx { th: &th, cmds: &mut commands, settings: &mut settings, menu: &mut menu, current: true };
            page.draw(&mut ui, &mut cx, rect(0., 0., 440., 216.));
            surface.end(&gfx, ui.end()).unwrap();
            if frame == 1 {
                assert_eq!(state.engaged_editor, id(name));
                assert!(commands.iter().any(|c| matches!(c, Cmd::WantKeyboard(true))), "{name}");
                assert!(commands.iter().any(|c| matches!(c, Cmd::HoldOpen(true))));
                input.focused = true;
            }
            input.end_frame();
        }
        match name {
            "games.find" => {
                assert_eq!(page.query, value);
                assert_eq!(page.order.len(), 1);
                assert_eq!(page.db.games[page.order[0]].name, "Wildwood");
            }
            "game.key" => assert_eq!(page.steam_key, value),
            _ => assert_eq!(page.steam_id, value),
        }
    }
}

#[test]
fn library_and_profile_mouse_navigation_uses_the_real_widgets() {
    pixo_ui::win::init_com();
    let gfx = pixo_ui::Gfx::new(true).unwrap();
    let surface = gfx.offscreen(440, 216, 1.).unwrap();
    let mut s = pixo_core::settings::Settings::default();
    let mut state = pixo_ui::UiState::default();
    let mut input = pixo_ui::Input::default();
    let mut menu = pixo_kit::Menu::default();
    let th = Theme::for_key("neon", 12);
    let mut page = GamingPage::sample("gaming");
    input.mouse_in = true;
    input.focused = true;
    let mut frame = 0;
    let mut click = |page: &mut GamingPage, x, y| {
        for step in 0..4 {
            input.mouse = pt(x, y);
            input.down[0] = step == 1;
            input.pressed[0] = step == 1;
            input.released[0] = step == 2;
            let mut ui = Ui::begin(
                surface.begin(&gfx),
                &mut input,
                &mut state,
                frame as f64 / 60.,
            );
            let mut cmds = Vec::new();
            let mut cx = Cx {
                th: &th,
                cmds: &mut cmds,
                settings: &mut s,
                menu: &mut menu,
                current: true,
            };
            page.draw(&mut ui, &mut cx, rect(0., 0., 440., 216.));
            surface.end(&gfx, ui.end()).unwrap();
            input.end_frame();
            frame += 1;
        }
    };
    click(&mut page, 112., 63.);
    assert!(page.view == View::Details);
    click(&mut page, 286., 13.);
    assert!(page.view == View::Recap);
    click(&mut page, 373., 195.);
    assert!(page.view == View::Reset);
    click(&mut page, 84., 185.);
    assert!(page.view == View::Recap);
    click(&mut page, 248., 195.);
    assert!(page.view == View::Awards);
    click(&mut page, 32., 14.);
    assert!(page.view == View::Recap);
    click(&mut page, 32., 14.);
    assert!(page.view == View::Details);
    click(&mut page, 105., 195.);
    assert!(page.view == View::Stats);
    click(&mut page, 32., 14.);
    assert!(page.view == View::Details);
    click(&mut page, 308., 195.);
    assert!(page.view == View::Profile);
    click(&mut page, 87., 45.);
    assert!(page.db.profiles[&page.selected].dnd);
    click(&mut page, 226., 111.);
    assert!(matches!(
        page.db.profiles[&page.selected].volume,
        Some(43..=51)
    ));
    click(&mut page, 315., 196.);
    assert!(!page.db.profiles.contains_key(&page.selected));
    click(&mut page, 32., 14.);
    click(&mut page, 32., 14.);
    assert!(page.view == View::Library);
    click(&mut page, 65., 127.);
    assert!(page.view == View::Details);
    assert_eq!(page.selected, "Wildwood");
    click(&mut page, 32., 14.);
    click(&mut page, 285., 14.);
    assert!(page.compact_grid);
    click(&mut page, 54., 53.);
    assert!(page.view == View::Details);
    assert_eq!(page.selected, "Orbital Drift");
    let mut achievements = GamingPage::sample("gaming-awards");
    click(&mut achievements, 289., 72.);
    assert!(achievements.recap.stats);
    click(&mut achievements, 95., 72.);
    assert!(!achievements.recap.stats);
    let mut recap = GamingPage::sample("gaming-recap");
    click(&mut recap, 360., 195.);
    assert!(recap.view == View::Reset);
    click(&mut recap, 90., 185.);
    assert!(recap.view == View::Recap);
}
#[test]
fn protected_process_names_need_one_matching_install() {
    let mut db = Library::default();
    for (id, name, file) in [
        (
            "riot:valorant.live",
            "VALORANT",
            "VALORANT-Win64-Shipping.exe",
        ),
        (
            "riot:league_of_legends.live",
            "League of Legends",
            "League of Legends.exe",
        ),
        ("epic:a", "Grand Theft Auto V", "GTA5.exe"),
        ("epic:b", "Grand Theft Auto V Enhanced", "GTA5_Enhanced.exe"),
    ] {
        let mut g = game(id, true);
        g.name = name.into();
        g.store = if id.starts_with("epic:") {
            "Epic Games"
        } else {
            "Riot Games"
        }
        .into();
        g.folder = format!(r"D:\Games\{name}");
        assert!(library::matches_process(
            &g,
            &format!(r"{}\game\{file}", g.folder)
        ));
        assert!(!library::matches_process(
            &g,
            &format!(r"{}\Launcher.exe", g.folder)
        ));
        db.games.push(g);
        assert_eq!(tracked(&db, file).unwrap().id, id);
        assert!(tracked(&db, &format!(r"D:\Unrelated\{file}")).is_none());
        assert!(lookup(&db, file).is_none());
    }
    for file in [
        "valorant.exe",
        "LeagueClient.exe",
        "PlayGTAV.exe",
        "GTA5_BE.exe",
        "GTA5_Enhanced_BE.exe",
    ] {
        assert!(tracked(&db, file).is_none())
    }
    db.games.push(game("riot:league_of_legends.pbe", true));
    assert!(tracked(&db, "League of Legends.exe").is_none());
}

fn game(id: &str, installed: bool) -> Game {
    Game {
        id: id.into(),
        name: id.into(),
        store: "Steam".into(),
        installed,
        ..Default::default()
    }
}

#[test]
fn scan_prefers_install_and_falls_back_to_import_on_removal() {
    let mut db = Library::default();
    db.imports.push(game("steam:42", false));
    let mut copy = game("steam:42", true);
    copy.description = "A saved description".into();
    db.rebuild(vec![copy]);
    assert_eq!(db.games.len(), 1);
    assert!(db.games[0].installed);
    db.rebuild(Vec::new());
    assert!(!db.games[0].installed);
    assert_eq!(db.games[0].description, "A saved description");
}
#[test]
fn scanning_a_registered_game_again_keeps_the_store_route() {
    let mut db = Library::default();
    let mut registered = game("steam:123", true);
    registered.folder = r"D:\Games\Example".into();
    db.rebuild(vec![registered]);
    let mut local = game("manual:example", true);
    local.store = "Local".into();
    local.folder = "d:/games/example/".into();
    db.import(vec![local]);
    assert_eq!(db.games.len(), 1);
    assert_eq!(db.games[0].id, "steam:123");
}

#[test]
fn folder_scan_upgrades_an_owned_game_without_losing_its_pin() {
    let mut db = Library::default();
    let key = "steam:123";
    db.import(vec![game(key, false)]);
    db.pinned.insert(key.into());
    for folder in [r"D:\One", r"E:\Two"] {
        let mut found = game(key, true);
        found.folder = folder.into();
        db.import(vec![found]);
        db.import(vec![game(key, false)]);
        assert_eq!(db.games.len(), 1);
        assert_eq!(db.imports.len(), 1);
        assert!(db.games[0].installed && db.pinned.contains(key));
        assert_eq!(db.games[0].folder, folder);
    }
}

#[test]
fn favorite_filter_hidden_and_selected_use_stable_ids() {
    let mut page = GamingPage::sample("gaming");
    page.filter();
    assert_eq!(page.order.len(), 9);
    let mut db = page.db.as_ref().clone();
    db.hidden.insert("Orbital Drift".into());
    db.games.reverse();
    page.db = Arc::new(db);
    page.sort = 1;
    page.filter();
    assert_eq!(page.order.len(), 1);
    assert_eq!(page.db.games[page.order[0]].name, "Wildwood");
    page.query = "ORBIT".into();
    page.hidden_only = true;
    page.filter();
    assert_eq!(page.order.len(), 1);
    assert_eq!(page.db.games[page.order[0]].id, page.selected);
}
#[test]
fn a_saved_session_and_an_open_report_do_not_count_twice() {
    let mut page = GamingPage::sample("gaming");
    let s = page.sessions[0].clone();
    page.feed.borrow_mut().report = Some(s);
    page.open_section("report", &Default::default());
    assert_eq!(page.records().len(), 2);
    assert!(page.view == View::Stats);
    assert!(page.feed.borrow().report.is_none());
}
#[test]
fn manual_links_do_not_match_unrelated_games_in_same_directory() {
    let mut db = Library::default();
    db.games.push(Game {
        store: "Manual".into(),
        executable: r"C:\Games\First.exe".into(),
        folder: r"C:\Games".into(),
        installed: true,
        ..Default::default()
    });
    assert!(lookup(&db, r"C:\games\FIRST.exe").is_some());
    assert!(lookup(&db, r"C:\Games\Second.exe").is_none());
}
