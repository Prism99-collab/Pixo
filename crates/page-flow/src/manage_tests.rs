use super::*;

#[test]
fn clear_preserves_note_and_work_and_delete_respects_the_selection() {
    let mut p = FlowPage::sample();
    let s = Settings::default();
    let id = p.log.projects[0].id.clone();
    p.log.projects[0].note = "Important".into();
    let n = p.log.items.len();
    assert!(n > 0);
    p.apply_management(Manage::Clear(id.clone()), &s);
    assert!(p.log.projects[0].keys.is_empty());
    assert_eq!(p.log.projects[0].note, "Important");
    let remove = Manage::Delete(vec![id]);
    let new = p.log.create("Other".into());
    p.log.projects[new].hidden = true;
    p.apply_management(remove, &s);
    assert_eq!(p.log.items.len(), n);
    assert_eq!(p.log.projects.len(), 1);
    assert_eq!(p.log.projects[0].name, "Other");
    assert!(p.log.projects[0].hidden);
}

#[test]
fn filtered_clear_preserves_unselected_entries_and_later_arrivals() {
    let root = std::env::temp_dir().join(format!(
        "pixo-inbox-selection-{}-{}",
        std::process::id(),
        tick_ms()
    ));
    std::fs::create_dir(&root).unwrap();
    let h = Arc::new(History::in_folder(&root));
    let mut p = FlowPage::sample().with_history(h.clone());
    let now = now_unix() * 1000;
    assert!(h.add(now - 6000, "Discord", "Sam", "First"));
    assert!(h.add(now - 4000, "Teams", "Lee", "Keep"));
    let selection = Manage::Inbox(
        h.recent()
            .into_iter()
            .filter(|e| e.app == "Discord")
            .collect(),
    );
    assert!(h.add(now - 1000, "Discord", "Sam", "New arrival"));
    p.apply_management(selection, &Settings::default());
    assert_eq!(
        p.entries
            .iter()
            .map(|e| e.body.as_str())
            .collect::<Vec<_>>(),
        ["New arrival", "Keep"]
    );
    assert!(h.flush(3000));
    drop(p);
    drop(h);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn compact_management_panels_do_not_change_data_on_display() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let off = g.offscreen(440, 218, 1.).unwrap();
    let th = Theme::for_key("g6", 12);
    let mut p = FlowPage::sample();
    let mut s = Settings::default();
    let mut input = pixo_ui::Input::default();
    let mut state = pixo_ui::UiState::default();
    for (frame, name) in ["projects", "manage", "project", "delete", "empty", "inbox"]
        .into_iter()
        .enumerate()
    {
        match frame {
            0 => p.switch(2),
            1 => p.manage = Some(Manage::Projects),
            2 => {
                p.project = Some(0);
                p.manage = Some(Manage::Project);
            }
            3 => p.manage = Some(Manage::Delete(vec![p.log.projects[0].id.clone()])),
            4 => p.switch(1),
            _ => {
                p.switch(3);
                p.entries = ["Design review", "Budget approved", "Tomorrow’s agenda"]
                    .iter()
                    .zip(["Teams", "Discord", "Outlook"])
                    .map(|(title, app)| Entry {
                        app: app.into(),
                        title: title.to_string(),
                        id: title.to_string(),
                        body: "Open the conversation to see details.".into(),
                        at_ms: now_unix() * 1000,
                    })
                    .collect();
            }
        }
        let mut cv = off.begin(&g);
        cv.fill_rect(rect(0., 0., 440., 218.), &th.body);
        let mut ui = Ui::begin(cv, &mut input, &mut state, frame as f64);
        ui.spring_snap(id("flow.marker"), p.tab as f32);
        p.draw(
            &mut ui,
            &mut Cx {
                settings: &mut s,
                th: &th,
                menu: &mut Default::default(),
                cmds: &mut vec![],
                current: true,
            },
            rect(0., 0., 440., 218.),
        );
        off.end(&g, ui.end()).unwrap();
        if let Some(dir) = std::env::var_os("PIXO_FLOW_TEST_RENDER") {
            off.save_png(&g, &PathBuf::from(dir).join(format!("{name}.png")))
                .unwrap();
        }
        input.end_frame();
        assert_eq!(p.log.projects.len(), 1);
        assert_eq!(p.log.projects[0].keys.len(), 3);
    }
}
