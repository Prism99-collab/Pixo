use super::*;
use pixo_kit::{Menu, Theme};
use pixo_ui::{Input, KeyPress, UiState};

#[test]
fn choosing_discord_by_mouse_keeps_the_draft_for_review() {
    pixo_ui::win::init_com();
    let gfx = pixo_ui::Gfx::new(true).unwrap();
    let surface = gfx.offscreen(440, 268, 1.).unwrap();
    let mut settings = pixo_core::settings::Settings::default();
    settings.ai_chat = true;
    settings.ai_tools = true;
    let th = Theme::for_key("mono", 16);
    let mut cx = Cx {
        settings: &mut settings,
        th: &th,
        menu: &mut Menu::default(),
        cmds: &mut Vec::new(),
        current: true,
    };
    // No notification service or worker wake. This test cannot send anything.
    let mut panel = ChatPanel::default();
    let prompt = "send a message to SampleRecipient: testing app selection";
    assert!(panel.dispatch_request(&cx, prompt, false));
    let mut st = UiState::default();
    let mut input = Input::default();
    input.focused = true;
    input.mouse_in = true;
    input.mouse = pixo_ui::pt(65., 241.);
    for frame in 0..4 {
        input.pressed[0] = frame == 1;
        input.down[0] = frame == 1;
        input.released[0] = frame == 2;
        let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut st, frame as f64 * 0.04);
        assert!(panel.action_view(&mut ui, &mut cx, rect(18., 12., 404., 244.)));
        surface.end(&gfx, ui.end()).unwrap();
        input.end_frame();
        assert!(panel.pending.is_none());
        let Some(dispatch::Action::Message(d, _)) = panel.local.as_ref().and_then(|v| v.action.as_ref()) else {
            panic!("lost the draft");
        };
        assert_eq!(d.to, "SampleRecipient");
        assert_eq!(d.body, "testing app selection");
        assert_eq!(d.app, if frame < 2 { "" } else { "discord" });
    }
}

#[test]
fn ask_ai_overview_keyboard_and_pointer_open_full_chat_without_sending() {
    use crate::search_page::SearchPage;
    use pixo_kit::Page;
    pixo_ui::win::init_com();
    let gfx = pixo_ui::Gfx::new(true).unwrap();
    let surface = gfx.offscreen(440, 268, 1.).unwrap();
    let mut s = pixo_core::settings::Settings::default();
    s.ai_chat = true;
    s.ai_history = false;
    s.search_page_ai = true;
    s.search_page_notes = false;
    let th = Theme::for_key("mono", 16);
    let mut cx = Cx {
        settings: &mut s,
        th: &th,
        menu: &mut Menu::default(),
        cmds: &mut Vec::new(),
        current: true,
    };
    // Keyboard Tab, the Open chat label and arrow, and the clickable Tab key.
    for (draft, x) in [
        ("", None),
        ("don't send this draft", None),
        ("", Some(336.)),
        ("", Some(402.)),
        ("keep this draft", Some(287.)),
    ] {
        let mut page = SearchPage::default();
        page.shown(&mut cx);
        let mut st = UiState::default();
        let mut input = Input::default();
        input.focused = true;
        if let Some(x) = x {
            input.mouse_in = true;
            input.mouse = pixo_ui::pt(x, 58.);
        }
        for frame in 0..5 {
            if frame == 1 {
                input.text.push_str(draft);
            }
            if x.is_some() {
                input.down[0] = frame == 2;
                input.pressed[0] = frame == 2;
                input.released[0] = frame == 3;
            } else if frame == 3 {
                input.keys.push(KeyPress {
                    vk: pixo_ui::vk::TAB,
                    ctrl: false,
                    shift: false,
                    alt: false,
                    repeat: false,
                });
            }
            let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut st, frame as f64);
            page.draw(&mut ui, &mut cx, rect(0., 0., 440., 268.));
            surface.end(&gfx, ui.end()).unwrap();
            assert_eq!(page.full_chat(), frame >= 3, "frame {frame}, x {x:?}");
            if x.is_none() || frame == 4 {
                assert_eq!(st.focus, id("chat.prompt"));
            }
            assert!(page.chat.borrow().pending.is_none());
            if frame > 0 {
                assert_eq!(page.chat.borrow().prompt, draft);
            }
            input.end_frame();
        }
    }
}

#[test]
fn chat_views_preserve_the_current_draft_and_dont_submit_on_navigation() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let off = g.offscreen(440, 268, 1.).unwrap();
    for name in ["g6", "neon", "mono"] {
        let mut s = pixo_core::settings::Settings::default();
        s.ai_history = false;
        s.ai_chat = true;
        s.ai_tools = true;
        let th = Theme::for_key(name, 16);
        let mut commands = Vec::new();
        let mut menu = Menu::default();
        let mut cx = Cx {
            settings: &mut s,
            th: &th,
            menu: &mut menu,
            cmds: &mut commands,
            current: true,
        };
        let mut panel = ChatPanel::default();
        let mut state = UiState::default();
        let mut input = Input::default();
        input.focused = true;
        for i in 0..12 {
            match i {
                2 => {
                    panel.chat = Some(ChatSession {
                        messages: vec![
                            json!({"role":"user","content":"Hey Pixo"}),
                            json!({"role":"assistant","content":"Hi! What would you like to work on today?"}),
                        ],
                        ..ChatSession::new()
                    });
                }
                3 => panel.prompt = "Keep this draft".into(),
                4 => input.keys.push(KeyPress {
                    vk: 72,
                    ctrl: true,
                    shift: false,
                    repeat: false,
                    alt: false,
                }),
                5 => assert!(panel.back()),
                11 => {
                    panel.attachment = attachment::Attachment::sample();
                    panel.prompt = "Summarize this document".into();
                }
                6 => panel.dock.sheet = Sheet::Tools,
                7 => panel.dock.sheet = Sheet::Ideas,
                8 => {
                    panel.dock.sheet = Sheet::None;
                    panel.prompt="A long prompt that should wrap cleanly without hiding the conversation or pushing the dock outside the notch. ".repeat(3);
                }
                _ => {}
            }
            let mut cv = off.begin(&g);
            cv.fill_rect(rect(0., 0., 440., 268.), &th.body);
            let mut ui = Ui::begin(cv, &mut input, &mut state, i as f64);
            if i == 10 {
                panel.open_setup(&cx);
            }
            if i == 9 {
                panel.overview(&mut ui, &mut cx, rect(22., 46., 396., 168.));
            } else {
                panel.draw(&mut ui, &mut cx, rect(22., 14., 396., 240.));
            }
            off.end(&g, ui.end()).unwrap();
            if i == 10 {
                assert!(panel.setup.is_some());
                let draft = panel.prompt.clone();
                assert!(panel.back());
                assert!(panel.setup.is_none());
                assert_eq!(panel.prompt, draft);
            }
            if i == 11 {
                assert!(panel.attachment.active());
                assert!(panel.back());
                assert!(!panel.attachment.active());
                assert_eq!(panel.prompt, "Summarize this document");
            }
            if i == 4 {
                assert!(panel.dock.sheet == Sheet::History);
            }
            if i == 5 {
                assert!(panel.dock.sheet == Sheet::None);
            }
            if (3..=7).contains(&i) {
                assert_eq!(panel.prompt, "Keep this draft");
            }
            assert!(panel.pending.is_none());
            if let Some(dir) = std::env::var_os("PIXO_CHAT_TEST_RENDER") {
                off.save_png(
                    &g,
                    &std::path::PathBuf::from(dir).join(format!("review-{name}-{i}.png")),
                )
                .unwrap();
            }
            input.end_frame();
        }
    }
}

#[test]
fn expanded_chat_welcome_keeps_the_command_draft_local() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let off = g.offscreen(880, 960, 2.).unwrap();
    for name in ["neon", "g6"] {
        let mut settings = pixo_core::settings::Settings::default();
        settings.ai_history = false;
        settings.ai_chat = true;
        settings.ai_tools = true;
        settings.notch_face = true;
        settings.face_sounds = false;
        let th = Theme::for_key(name, 16);
        let mut cx = Cx {
            settings: &mut settings,
            th: &th,
            menu: &mut Menu::default(),
            cmds: &mut Vec::new(),
            current: true,
        };
        let mut panel = ChatPanel::default();
        let mut state = UiState::default();
        let mut input = Input::default();
        input.focused = true;
        for i in 0..4 {
            if i == 2 {
                panel.prompt = "Why is my PC slow?".into();
            }
            let mut cv = off.begin(&g);
            cv.fill_rect(rect(0., 0., 440., 480.), &th.body);
            let mut ui = Ui::begin(cv, &mut input, &mut state, i as f64);
            panel.draw(&mut ui, &mut cx, rect(22., 14., 396., 452.));
            off.end(&g, ui.end()).unwrap();
            state.settle();
            input.end_frame();
            if i == 1 {
                if let Some(dir) = std::env::var_os("PIXO_CHAT_TEST_RENDER") {
                    off.save_png(&g, &std::path::PathBuf::from(dir).join(format!("ai2-{name}.png"))).unwrap();
                }
            }
        }
        assert_eq!(panel.prompt, "Why is my PC slow?");
        assert!(panel.pending.is_none());
    }
}

#[test]
fn pending_stop_and_context_draft_do_not_replace_unsent_work() {
    let mut panel = ChatPanel::default();
    assert!(panel.prepare_draft("review this".into()));
    assert!(!panel.prepare_draft("overwrite".into()));
    let cancel = Arc::new(AtomicBool::new(false));
    panel.pending = Some(Pending {
        progress: None,
        ready: None,
        submitted: Some(panel.prompt.clone()),
        cancel: cancel.clone(),
        rx: mpsc::channel().1,
        pieces: mpsc::channel().1,
    });
    panel.partial = "unfinished".into();
    assert!(panel.back());
    assert!(cancel.load(Ordering::Acquire));
    assert!(panel.partial.is_empty());
    assert_eq!(panel.prompt, "review this");
    assert!(panel.back());
    assert!(panel.prompt.is_empty());
    assert!(!panel.back());
}
#[test]
fn chat_keyboard_recalls_without_dispatch_and_navigates_history() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let off = g.offscreen(440, 268, 1.).unwrap();
    let mut s = pixo_core::settings::Settings::default();
    s.ai_history = true;
    s.ai_chat = true;
    let th = Theme::for_key("mono", 10);
    let mut menu = Menu::default();
    let mut commands = vec![];
    let mut cx = Cx {
        settings: &mut s,
        th: &th,
        menu: &mut menu,
        cmds: &mut commands,
        current: true,
    };
    let mut panel = ChatPanel::default();
    panel.chat = Some(ChatSession {
        messages: vec![
            json!({"role":"user","content":"hello","dispatch":"unknown"}),
            json!({"role":"assistant","content":"## Hi\n\n```rust\nfn main() {}\n```\n\n| A | B |\n|---|---|\n| 1 | 2 |\n\n- One\n- Two\n- Three\n- Four\n- Five"}),
            json!({"role":"user","content":"hidden","auto":true}),
        ],
        ..ChatSession::new()
    });
    let mut state = UiState::default();
    let mut input = Input::default();
    input.focused = true;
    for (i, (vk, ctrl, shift)) in [
        (0, false, false),
        (38, false, false),
        (13, false, true),
        (36, true, false),
        (35, true, false),
        (40, false, false),
        (38, false, false),
        (72, true, false),
        (0, false, false),
    ]
    .into_iter()
    .enumerate()
    {
        if i == 8 {
            // Export a prior response while a new prompt is still being written.
            let (tx, rx) = mpsc::channel();
            panel.pending = Some(Pending {
                progress: None,
                ready: None,
                submitted: None,
                cancel: Arc::new(AtomicBool::new(false)),
                rx,
                pieces: mpsc::channel().1,
            });
            assert!(panel.working());
            assert!(tx.send(Ok(Reply::Local(Local::default()))).is_ok());
            assert!(!panel.working());
            assert!(!panel.working());
            assert!(panel.pending.as_ref().unwrap().ready.is_some());
        }
        if i == 5 {
            panel.dock.sheet = Sheet::History;
            panel.recent = (0..3)
                .map(|j| chat_store::Info {
                    id: j.to_string(),
                    title: format!("Demo {j}"),
                    updated: 0,
                    turns: 1,
                    model: String::new(),
                })
                .collect();
        }
        input.keys.push(KeyPress {
            vk,
            ctrl,
            shift,
            alt: false,
            repeat: false,
        });
        let mut ui = Ui::begin(off.begin(&g), &mut input, &mut state, i as f64);
        if i == 0 {
            ui.set_focus(id("chat.prompt"));
        }
        if i == 5 {
            ui.set_focus(id("chat.history.find"));
        }
        panel.draw(&mut ui, &mut cx, rect(20., 10., 396., 240.));
        off.end(&g, ui.end()).unwrap();
        match i {
            1 => assert_eq!(panel.prompt, "hello"),
            2 => assert_eq!(panel.prompt, "hello\n"),
            3 => assert_eq!(state.scroll(id("chat.transcript")).target, 0.),
            4 => assert!(state.scroll(id("chat.transcript")).target > 0.),
            5 => assert_eq!(panel.dock.selected, 1),
            6 => assert_eq!(panel.dock.selected, 0),
            7 => assert_eq!(state.focus, id("chat.prompt")),
            8 => assert_eq!(panel.prompt, "hello\n"),
            _ => {}
        }
        assert!(panel.pending.is_none());
        input.end_frame();
    }
}

#[test]
fn late_history_cannot_replace_a_draft_or_a_selected_chat() {
    for case in 0..4 {
        let mut panel = ChatPanel::default();
        let (tx, rx) = std::sync::mpsc::channel();
        panel.resume_rx = Some(rx);
        let mut chat = ChatSession::new();
        chat.title = "stale".into();
        tx.send(Some(chat)).unwrap();
        match case {
            0 => panel.prompt = "draft".into(),
            1 => panel.chat = Some(ChatSession::new()),
            2 => panel.request_recent(false),
            _ => {}
        }
        panel.poll_recent(true);
        assert_eq!(panel.chat.as_ref().is_some_and(|c| c.title == "stale"), case == 3);
        assert!(panel.resume_rx.is_none());
        if case == 0 { assert_eq!(panel.prompt, "draft"); }
    }
}

#[test]
fn search_context_expiry_and_opt_out_preserve_the_new_prompt() {
    for (enabled, age, retain) in [
        (true, 1800, true),
        (true, 1801, false),
        (false, 0, false),
        (true, -1, false),
    ] {
        let mut chat = ChatSession::new();
        chat.messages.push(json!({"role":"user","content":"Hello"}));
        chat.updated = 10_000 - age;
        let mut panel = ChatPanel::default();
        panel.chat = Some(chat);
        panel.prompt = "new question".into();
        panel.continue_search(enabled, 10_000);
        assert_eq!(panel.chat.is_some(), retain);
        assert_eq!(panel.prompt, "new question");
    }
}

#[test]
fn transcript_reuses_heights_and_reflows_after_resize() {
    pixo_ui::win::init_com();
    let gfx = pixo_ui::Gfx::new(true).unwrap();
    let off = gfx.offscreen(500, 250, 1.).unwrap();
    let mut settings = pixo_core::settings::Settings::default();
    let th = Theme::for_key("mono", 12);
    let mut menu = Menu::default();
    let mut cmds = vec![];
    let mut panel = ChatPanel::default();
    let mut chat = ChatSession::new();
    for n in 0..24 {
        chat.messages.push(json!({"role":"user","content":format!("Explain example {n}")}));
        chat.messages.push(json!({"role":"assistant","content":"Here is a short table.\n\n| First column | Second column |\n|---|---|\n| This is a longer phrase that wraps | 12 |\n| Text | 42 |"}));
    }
    panel.chat = Some(chat);
    let mut state = UiState::default();
    let mut input = Input::default();
    let mut times = Vec::new();
    let mut heights = Vec::new();
    let key = id("chat.transcript");
    for (frame, width) in [480.,480.,480.,480.,480.,310.,310.].into_iter().enumerate() {
        let mut ui = Ui::begin(off.begin(&gfx), &mut input, &mut state, frame as f64 / 60.);
        let cx = Cx { th: &th, settings: &mut settings, cmds: &mut cmds, menu: &mut menu, current: true };
        let start = std::time::Instant::now();
        panel.transcript(&mut ui, &cx, rect(0., 0., width, 240.));
        times.push(start.elapsed().as_micros());
        off.end(&gfx, ui.end()).unwrap();
        heights.push(state.scroll(key).content);
        state.scroll(key).jump(frame as f32 * 110.);
        input.end_frame();
    }
    assert!(heights[..5].iter().all(|h| *h == heights[0]));
    assert!(heights[5] > heights[0] && heights[5] == heights[6]);
    eprintln!("48 messages, layout in microseconds (resize on frame 6): {times:?}");
}

#[test]
fn conversation_layout_survives_compact_and_detached_views() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    for (theme, w, h) in [("mono", 396, 258), ("g6", 396, 258), ("neon", 496, 372)] {
        let off = g.offscreen(w, h, 1.).unwrap();
        let mut settings = pixo_core::settings::Settings::default();
        settings.ai_chat = true;
        settings.ai_voice = true;
        settings.ai_provider = "gemini".into();
        let th = Theme::for_key(theme, 12);
        let mut menu = Menu::default();
        let mut cmds = vec![];
        let mut panel = ChatPanel::default();
        panel.chat = Some(ChatSession {
            messages: vec![
                json!({"role":"user","content":"What should I play while I work?"}),
                json!({"role":"assistant","content":"Try **instrumental lo-fi** for a quiet start.\n\n- Soft piano for reading\n- A steady beat for coding"}),
            ],
            ..ChatSession::new()
        });
        let mut state = UiState::default();
        let mut input = Input::default();
        for frame in 0..4 {
            let b = rect(0., 0., w as f32, h as f32);
            let mut cv = off.begin(&g);
            cv.fill_rect(b, &th.body);
            let mut ui = Ui::begin(cv, &mut input, &mut state, frame as f64 * 0.2);
            panel.draw(
                &mut ui,
                &mut Cx {
                    th: &th,
                    settings: &mut settings,
                    cmds: &mut cmds,
                    menu: &mut menu,
                    current: true,
                },
                b,
            );
            off.end(&g, ui.end()).unwrap();
            state.settle();
            input.end_frame();
        }
        assert!(panel.pending.is_none() && panel.prompt.is_empty());
        if let Some(dir) = std::env::var_os("PIXO_CHAT_PREVIEW") {
            off.save_png(
                &g,
                &std::path::PathBuf::from(dir).join(format!("chat-{theme}.png")),
            )
            .unwrap();
        }
    }
}

#[test]
fn streaming_does_not_undo_the_readers_scroll() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let off = g.offscreen(396, 160, 1.).unwrap();
    let mut s = pixo_core::settings::Settings::default();
    let th = Theme::for_key("mono", 12);
    let mut menu = Menu::default();
    let mut cmds = vec![];
    let mut cx = Cx {
        settings: &mut s,
        th: &th,
        cmds: &mut cmds,
        menu: &mut menu,
        current: true,
    };
    let mut panel = ChatPanel::default();
    let (_tx, rx) = mpsc::channel();
    panel.pending = Some(Pending {
        progress: None,
        ready: None,
        submitted: Some("hello".into()),
        cancel: Arc::new(AtomicBool::new(false)),
        rx,
        pieces: mpsc::channel().1,
    });
    panel.partial = "Reply text. ".repeat(160);
    let mut state = UiState::default();
    let mut input = Input::default();
    input.mouse_in = true;
    input.mouse = pixo_ui::pt(80., 72.);
    for i in 0..3 {
        input.wheel = if i == 1 { 2. } else { 0. };
        panel.partial.push_str("more");
        let mut ui = Ui::begin(off.begin(&g), &mut input, &mut state, i as f64 * 0.1);
        panel.transcript(&mut ui, &mut cx, rect(0., 0., 396., 160.));
        off.end(&g, ui.end()).unwrap();
        assert_eq!(state.scroll(id("chat.transcript")).at_bottom(), i == 0);
        input.end_frame();
    }
}

#[test]
fn reviewed_cards_only_dispatch_the_step_clicked() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let off = g.offscreen(880, 536, 2.).unwrap();
    let mut s = pixo_core::settings::Settings::default();
    s.ai_chat = true;
    s.ai_tools = true;
    let th = Theme::for_key("neon", 16);
    let mut cx = Cx {
        settings: &mut s,
        th: &th,
        menu: &mut Menu::default(),
        cmds: &mut Vec::new(),
        current: true,
    };
    let mut panel = ChatPanel::default();
    panel.local = Some(steps::review(
        "Set volume to 30 and show weather",
        vec!["volume 30".into(), "open Pixo Weather".into()],
        None, false, "bing",
    ).unwrap());
    let mut state = UiState::default();
    let mut input = Input::default();
    input.mouse_in = true;
    input.focused = true;
    input.mouse = pixo_ui::pt(66., 204.);
    for i in 0..8 {
        input.down[0] = matches!(i, 2 | 5);
        input.pressed[0] = input.down[0];
        input.released[0] = matches!(i, 3 | 6);
        let mut cv = off.begin(&g);
        cv.fill_rect(rect(0., 0., 440., 268.), &th.body);
        let mut ui = Ui::begin(cv, &mut input, &mut state, i as f64 * 0.07);
        panel.draw(&mut ui, &mut cx, rect(22., 14., 396., 240.));
        off.end(&g, ui.end()).unwrap();
        input.end_frame();
        if i == 1 {
            if let Some(dir) = std::env::var_os("PIXO_CHAT_TEST_RENDER") {
                off.save_png(&g, &std::path::PathBuf::from(dir).join("action-card.png")).unwrap();
            }
        }
        let requests = cx.cmds.iter().filter(|v| matches!(v, Cmd::ChangeVolume { .. } | Cmd::ShowPixoPage(_))).count();
        assert_eq!(requests, usize::from(i>=3) + usize::from(i>=6), "frame {i}");
    }
    let receipt = panel.local.as_ref().unwrap().receipt.as_ref().unwrap();
    assert_eq!((receipt.index, receipt.count), (1, 2));
}

#[test]
fn model_card_undo_click_restores_only_this_change() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let off = g.offscreen(440, 268, 1.).unwrap();
    let mut settings = pixo_core::settings::Settings::default();
    settings.ai_chat = true;
    settings.ai_provider = "openrouter".into();
    settings.ai_model = "original".into();
    let mut cx = Cx {
        settings: &mut settings,
        th: &Theme::for_key("mono", 12),
        menu: &mut Menu::default(),
        cmds: &mut Vec::new(),
        current: true,
    };
    let mut state = UiState::default();
    let mut input = Input::default();
    input.mouse_in = true;
    input.focused = true;
    input.mouse = pixo_ui::pt(300., 69.);
    let mut panel = ChatPanel::default();
    for i in 0..4 {
        input.down[0] = i == 1;
        input.pressed[0] = i == 1;
        input.released[0] = i == 2;
        let mut ui = Ui::begin(off.begin(&g), &mut input, &mut state, i as f64 * 0.05);
        if i == 0 {
            panel.prompt = "/model new".into();
            panel.submit_prompt(&mut ui, &mut cx);
        }
        panel.draw(&mut ui, &mut cx, rect(22., 14., 396., 240.));
        off.end(&g, ui.end()).unwrap();
        input.end_frame();
        assert_eq!(cx.settings.ai_model, if i < 2 { "new" } else { "original" });
    }
    assert!(!panel.local.as_ref().unwrap().reversible);
}
