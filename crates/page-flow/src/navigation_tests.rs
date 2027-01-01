use super::*;

fn show(page: &mut FlowPage) {
    let mut s = Settings::default();
    let th = Theme::for_key("mono", 12);
    page.shown(&mut Cx {
        th: &th,
        settings: &mut s,
        menu: &mut Default::default(),
        cmds: &mut Vec::new(),
        current: true,
    });
}

#[test]
fn reopening_keeps_project_inbox_and_chat_despite_new_messages() {
    let dir = std::env::temp_dir().join(format!(
        "pixo-flow-navigation-{}-{}",
        std::process::id(),
        tick_ms()
    ));
    let h = Arc::new(History::in_folder(&dir));
    let mut p = FlowPage::sample().with_history(h.clone());
    let now = now_unix() * 1000;
    show(&mut p);
    p.switch(2);
    p.pick(0);
    p.offset = 1;
    p.hidden();
    assert!(h.add(now - 3000, "Discord", "Sam", "Can you check this?"));
    let sam = h.recent()[0].id.clone();
    show(&mut p);
    assert_eq!(
        (p.tab, p.project, p.offset, p.unread_heads.len()),
        (2, Some(0), 1, 1)
    );

    p.switch(3);
    p.filter = 1;
    p.query = "Sam".into();
    p.detail = Some(sam.clone());
    p.hidden();
    assert!(h.add(now - 2000, "Discord", "Alex", "Hi"));
    show(&mut p);
    assert_eq!((p.tab, p.filter, p.query.as_str()), (3, 1, "Sam"));
    assert_eq!(p.detail.as_ref(), Some(&sam));

    // Only an explicit alert should now jump to the conversation.
    assert!(p.open_reply(&sam) && p.focus_reply);
    p.reply = "Unsent for Sam".into();
    p.query = "Sam".into();
    p.hidden();
    assert!(h.add(now - 1000, "Discord", "Alex", "Are you there?"));
    show(&mut p);
    assert_eq!(p.tab, 1);
    assert_eq!(p.detail.as_ref(), Some(&sam));
    assert_eq!(
        (p.query.as_str(), p.reply.as_str()),
        ("Sam", "Unsent for Sam")
    );
    assert!(!p.focus_reply);
    // A missing record returns to the filtered list and never changes the recipient.
    p.hidden();
    h.remove_where(|e| e.id == sam);
    show(&mut p);
    assert_eq!(p.tab, 1);
    assert_eq!(p.query, "Sam");
    assert!(p.detail.is_none() && p.reply.is_empty() && p.reply_key.is_none());
    assert!(p.results_dirty && p.results.is_empty());
    assert_eq!(
        p.drafts.get("discord|sam").map(String::as_str),
        Some("Unsent for Sam")
    );
    assert!(h.flush(2000));
    drop(p);
    drop(h);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn hidden_project_reopens_to_project_list() {
    let mut p = FlowPage::sample();
    p.switch(2);
    p.pick(0);
    p.hidden();
    p.log.projects[0].hidden = true;
    show(&mut p);
    assert_eq!((p.tab, p.project, p.offset), (2, None, 0));
}

#[test]
fn empty_flow_actions_route_to_real_views() {
    pixo_ui::win::init_com();
    let gfx = pixo_ui::Gfx::new(true).unwrap();
    let off = gfx.offscreen(440, 218, 1.).unwrap();
    for (tab, row, expected) in [
        (0, 0, 2),
        (1, 0, 1),
        (2, 0, 2),
        (3, 0, 1),
        (3, 1, 3),
        (0, 2, 0),
    ] {
        let mut p = FlowPage::default();
        p.preview = true;
        p.visible = true;
        p.loaded = true;
        p.switch(tab);
        let th = Theme::for_key("mono", 12);
        let mut s = Settings::default();
        let mut cmds = vec![];
        let mut menu = Default::default();
        let mut input = pixo_ui::Input::default();
        input.mouse_in = true;
        input.mouse = if row == 2 {
            p.active = Some(Item {
                name: "Draft".into(),
                app: "Writer".into(),
                ..Default::default()
            });
            pixo_ui::pt(308., 185.)
        } else if tab == 0 {
            pixo_ui::pt(260., 130.)
        } else if tab == 2 {
            pixo_ui::pt(407., 28.)
        } else if row == 1 {
            pixo_ui::pt(370., 28.)
        } else {
            // Empty Chats only shows Pixo. Alerts provides compact icon actions.
            pixo_ui::pt(239., 175.)
        };
        let mut st = pixo_ui::UiState::default();
        for i in 0..if row == 2 {6} else {3} {
            if i == 3 {
                assert!(p.dashboard.live);
                input.mouse = pixo_ui::pt(405.,59.);
            }
            input.pressed[0] = i % 3 == 1;
            input.down[0] = i % 3 == 1;
            input.released[0] = i % 3 == 2;
            let mut cv = off.begin(&gfx);
            cv.fill_rect(rect(0., 0., 440., 218.), &th.body);
            let mut ui = Ui::begin(cv, &mut input, &mut st, i as f64 * 0.04);
            p.draw(
                &mut ui,
                &mut Cx {
                    th: &th,
                    settings: &mut s,
                    cmds: &mut cmds,
                    menu: &mut menu,
                    current: true,
                },
                rect(0., 0., 440., 218.),
            );
            off.end(&gfx, ui.end()).unwrap();
            input.end_frame();
        }
        assert_eq!(p.tab, expected, "tab {tab}, action {row}");
        if expected == 2 {
            assert_eq!(p.project, Some(0));
        }
        if row == 2 {
            assert!(cmds
                .iter()
                .any(|c| matches!(c,Cmd::AskContext(q) if q.contains("Draft (Writer)"))));
        }
        if row == 1 {
            assert!(cmds.contains(&Cmd::OpenPrefs("Alerts".into())));
        }
    }
}

#[test]
fn rail_targets_stay_in_place_when_recent_work_is_hidden_or_disclosed() {
    pixo_ui::win::init_com();
    let gfx = pixo_ui::Gfx::new(true).unwrap();
    let off = gfx.offscreen(880, 432, 2.).unwrap();
    let th = Theme::for_key("neon", 12);
    let mut p = FlowPage::sample();
    let mut s = Settings::default();
    s.work_recent_hidden = true;
    let mut input = pixo_ui::Input::default();
    input.mouse_in = true;
    let mut st = pixo_ui::UiState::default();
    let mut frame = 0;
    for (step, (x, y, tab)) in [
        (30., 132., 2),
        (30., 85., 1),
        (30., 177., 3),
        (30., 36., 0),
        (154., 177., 0),
        (30., 132., 2),
        (189., 61., 2),
        (30., 132., 2),
        (30., 36., 0),
    ]
    .into_iter()
    .enumerate()
    {
        input.mouse = pixo_ui::pt(x, y);
        for i in 0..4 {
            input.pressed[0] = i == 1;
            input.down[0] = i == 1;
            input.released[0] = i == 2;
            let mut cv = off.begin(&gfx);
            cv.fill_rect(rect(0., 0., 440., 216.), &th.body);
            let mut ui = Ui::begin(cv, &mut input, &mut st, frame as f64 * 0.1);
            p.draw(
                &mut ui,
                &mut Cx {
                    th: &th,
                    settings: &mut s,
                    cmds: &mut vec![],
                    menu: &mut Default::default(),
                    current: true,
                },
                rect(0., 0., 440., 216.),
            );
            off.end(&gfx, ui.end()).unwrap();
            input.end_frame();
            frame += 1;
            st.settle();
        }
        assert_eq!(p.tab, tab, "step {step}");
        assert_eq!(s.work_recent_hidden, step < 4);
        assert_eq!(p.project.is_some(), step == 6);
    }
}


#[test]
fn resume_and_unread_filter_mark_only_the_opened_conversation() {
    pixo_ui::win::init_com();
    let gfx = pixo_ui::Gfx::new(true).unwrap();
    let off = gfx.offscreen(440, 218, 1.).unwrap();
    let th = Theme::for_key("neon", 12);
    let mut page = FlowPage::sample_mode("");
    let mut settings = Settings::default();
    let mut input = pixo_ui::Input::default();
    input.mouse_in = true;
    let mut state = pixo_ui::UiState::default();
    let mut frame = 0;
    let mut click = |page: &mut FlowPage, x, y| {
        input.mouse = pixo_ui::pt(x, y);
        for phase in 0..4 {
            input.pressed[0] = phase == 1;
            input.down[0] = phase == 1;
            input.released[0] = phase == 2;
            let mut ui = Ui::begin(off.begin(&gfx), &mut input, &mut state, frame as f64 / 30.);
            page.draw(&mut ui, &mut Cx {
                th: &th, settings: &mut settings, cmds: &mut vec![],
                menu: &mut Default::default(), current: true,
            }, rect(0., 0., 440., 218.));
            off.end(&gfx, ui.end()).unwrap();
            input.end_frame();
            frame += 1;
        }
    };
    click(&mut page, 348., 148.);
    assert_eq!((page.tab, page.filter, page.unread_heads.len()), (1, 1, 2));
    assert_eq!(page.results, vec![0, 1]);
    click(&mut page, 176., 64.);
    assert_eq!(page.detail.as_deref(), Some("demo-2"));
    assert_eq!(page.unread_heads.len(), 1);
    click(&mut page, 112., 26.);
    assert_eq!(page.results, vec![1]);
    click(&mut page, 411., 26.);
    assert!(matches!(page.manage, Some(Manage::Chats)));
    click(&mut page, 184., 92.);
    assert!(page.unread_heads.is_empty() && page.results.is_empty());
    click(&mut page, 127., 28.);
    assert_eq!(page.results, vec![0, 1, 2]);
    click(&mut page, 40., 38.);
    click(&mut page, 155., 147.);
    assert_eq!((page.tab, page.project), (2, Some(0)));

    // A direct click and the overflow menu both preserve the exact record.
    // Preview mode never launches an external process.
    click(&mut page, 40., 181.);
    assert_eq!(page.tab, 3);
    click(&mut page, 157., 112.);
    assert_eq!(page.detail.as_deref(), Some("demo-14"));
    click(&mut page, 112., 28.);
    click(&mut page, 408., 160.);
    assert_eq!(page.detail.as_deref(), Some("demo-45"));
    click(&mut page, 407., 28.);
    assert!(matches!(&page.manage, Some(Manage::Inbox(entries))
        if entries.len() == 1 && entries[0].id == "demo-45"));
    click(&mut page, 174., 178.);
    assert!(page.manage.is_none());
    assert_eq!(page.detail.as_deref(), Some("demo-45"));
    click(&mut page, 112., 28.);
    click(&mut page, 407., 28.);
    assert!(matches!(&page.manage, Some(Manage::Inbox(entries)) if entries.len() == 3));
}

#[test]
fn unread_is_per_thread_and_reappears_only_for_a_newer_message() {
    let dir = std::env::temp_dir().join(format!("pixo-flow-unread-{}-{}", std::process::id(), tick_ms()));
    let history = Arc::new(History::in_folder(&dir));
    let mut p = FlowPage::sample().with_history(history.clone());
    let now = now_unix() * 1000;
    p.session_start_ms = now - 9000;
    assert!(history.add(now - 10000, "Teams", "Drew", "From before startup"));
    assert!(history.add(now - 8000, "Discord", "Lee", "Draft"));
    assert!(history.add(now - 7000, "Teams", "Lee", "Hello"));
    show(&mut p);
    assert_eq!(p.unread_heads.len(), 2);
    let id = p.entries[0].id.clone();
    assert!(p.open_reply(&id));
    assert_eq!(p.unread_heads.len(), 1);
    p.hidden();
    show(&mut p);
    assert_eq!(p.unread_heads.len(), 1);
    p.switch(0);
    assert!(history.add(now - 6000, "Teams", "Lee", "Can you review it?"));
    p.refresh(&Settings::default());
    assert_eq!(p.unread_heads.len(), 2);
    assert_eq!(p.tab, 0);
    assert!(history.flush(2000));
    drop(p);
    drop(history);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn escape_releases_project_and_search_editors() {
    pixo_ui::win::init_com();
    let gfx = pixo_ui::Gfx::new(true).unwrap();
    let surface = gfx.offscreen(440, 216, 1.).unwrap();
    let theme = Theme::for_key("mono", 12);
    let mut settings = Settings::default();
    for tab in [1, 2, 3] {
        let mut page = FlowPage::sample();
        page.switch(tab);
        let key = if tab == 2 {
            page.pick(0);
            id("flow.fieldProject name")
        } else {
            page.query = "sample".into();
            id("flow.fieldSearch")
        };
        let mut state = pixo_ui::UiState::default();
        let mut input = pixo_ui::Input::default();
        input.focused = true;
        input.keys.push(pixo_ui::KeyPress {
            vk: vk::ESCAPE, ctrl: false, alt: false, shift: false, repeat: false,
        });
        let mut commands = Vec::new();
        let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, 0.);
        ui.set_focus(key);
        page.draw(&mut ui, &mut Cx {
            th: &theme, settings: &mut settings, current: true,
            menu: &mut Default::default(), cmds: &mut commands,
        }, rect(0., 0., 440., 216.));
        assert!(!ui.has_focus(key));
        assert!(page.project.is_none() && page.query.is_empty());
        assert!(commands.iter().any(|cmd| matches!(cmd, Cmd::WantKeyboard(false))));
        assert!(commands.iter().any(|cmd| matches!(cmd, Cmd::HoldOpen(false))));
        surface.end(&gfx, ui.end()).unwrap();
    }
}
