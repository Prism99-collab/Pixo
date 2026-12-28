//! Local command previews. Only explicit, user-authored requests enter this module.
//! Never act on a provider response, automatically retry a message or infer delivery.
use super::*;
use pixo_ai::dialogue::{self, Draft};
use std::time::Instant;

pub(super) enum Action {
    Steps(steps::Plan),
    Message(Draft, Instant),
    Browser(String, &'static str),
}

fn strip<'a>(s: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    prefixes.iter().find_map(|prefix| {
        s.get(..prefix.len())
            .filter(|p| p.eq_ignore_ascii_case(prefix))
            .map(|_| s[prefix.len()..].trim())
    })
}

pub(super) fn contains_key(s: &str) -> bool {
    s.split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_' | '.'))
        .any(|part| {
            part.len() >= 15
                && (part.starts_with("gsk_")
                    || part.starts_with("sk-or-")
                    || part.starts_with("AIza")
                    || keys::kind_of(part).is_some())
        })
}

fn link(value: &str) -> Option<String> {
    if value.is_empty()
        || value
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '\\' | '"' | '<' | '>'))
    {
        return None;
    }
    let https = strip(value, &["https://"]);
    let http = strip(value, &["http://"]);
    let domain = https
        .or(http)
        .unwrap_or(value)
        .split(['/', '?', '#'])
        .next()?;
    if !domain.contains('.')
        || domain.split('.').any(|s| {
            s.is_empty()
                || s.starts_with('-')
                || s.ends_with('-')
                || !s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
    {
        return None;
    }
    Some(if https.is_some() || http.is_some() {
        value.to_string()
    } else {
        format!("https://{value}")
    })
}

pub(super) fn direct(text: &str) -> &str {
    let mut s = text.trim();
    for _ in 0..4 {
        let Some(rest) = strip(s, &["please ", "can you ", "could you ", "would you ", "can u ", "could u ", "would u ", "pls ", "plz ", "hey pixo! ", "pixo ", "bro ", "bro, ", "hey pixo, ", "pixo, ", "peux-tu ", "tu peux ", "pourrais-tu ", "please, ", "hey pixo ", "hey, ", "hey ", "yo "]) else { break };
        s = rest;
    }
    s
}

fn youtube(s: &str) -> Option<String> {
    const SEARCH: &[&str] = &[
        "search me for ", "search me ", "search for ", "search ", "look up ", "look for ", "lookup ", "find me ",
        "find ", "play me ", "play ", "watch ", "show me ", "put on ", "cherche ", "recherche ", "mets ",
    ];
    let s = direct(s).trim_end_matches(['?', '.', '!']).trim();
    let q = strip(s, &["open ", "launch ", "go to ", "go on ", "visit ", "start ", "ouvre ", "va sur ", "/open "]).unwrap_or(s);
    let q = strip(q, &["the "]).unwrap_or(q);
    if q.eq_ignore_ascii_case("youtube") {
        return Some("https://www.youtube.com/".into());
    }
    let query = if let Some(v) = strip(q, &[
        "search youtube for ", "search on youtube for ", "search youtube ", "search on youtube ",
        "look up on youtube ", "cherche sur youtube ",
    ]) {
        v
    } else if let Some(rest) = strip(q, &["/youtube ", "youtube.com ", "youtube, ", "youtube "]) {
        // "youtube and search X", "youtube, then look up X", "youtube for X"
        let rest = strip(rest, &["and then ", "then ", "and ", "& ", ", and ", ", then ", ", ", "et ", "puis "]).unwrap_or(rest);
        let rest = strip(rest, &["for ", "to "]).unwrap_or(rest);
        strip(rest, SEARCH).unwrap_or(rest)
    } else {
        // "search X on youtube", "play X in youtube"
        let lower = q.to_ascii_lowercase();
        let cut = [" on youtube", " in youtube", " from youtube", " sur youtube", " via youtube"]
            .iter()
            .find_map(|suffix| lower.ends_with(suffix).then(|| q.len() - suffix.len()))?;
        let head = q[..cut].trim();
        strip(head, SEARCH)?
    };
    let query = query.trim_matches([' ', '"', '“', '”', ',']);
    (!query.is_empty()).then(|| format!("https://www.youtube.com/results?search_query={}", pixo_core::http::url_encode(query)))
}

fn url_request(s: &str) -> Option<&str> {
    let target = strip(
        s,
        &[
            "open this link ",
            "open the link ",
            "open this url ",
            "open website ",
            "open link ",
            "open url ",
            "visit ",
            "go to ",
            "browse ",
            "/link ",
        ],
    );
    if target.is_some() {
        return target;
    }
    let value = strip(s, &["open ", "/open ", "launch "]).unwrap_or(s);
    let lower = value.to_ascii_lowercase();
    let host = lower.split(['/', '?', '#']).next()?;
    if lower.contains("://")
        || lower.starts_with("www.")
        || lower.starts_with("javascript:")
        || (link(value).is_some()
            && ![".exe", ".lnk", ".bat", ".cmd", ".msc", ".com.exe"]
                .iter()
                .any(|ext| host.ends_with(ext)))
    {
        Some(value)
    } else {
        None
    }
}

pub(super) fn private_request(text: &str) -> bool {
    let text = direct(text);
    contains_key(text)
        || youtube(text).is_some()
        || super::steps::window_request(text).is_some()
        || dialogue::begins(text)
        || url_request(text).is_some()
        || strip(text, &["/dm ", "/send ", "/translate ", "/search "]).is_some()
}

fn language(s: &str) -> Option<&'static str> {
    pixo_search::intent::LANGUAGES
        .iter()
        .find(|(name, code)| name.eq_ignore_ascii_case(s) || code.eq_ignore_ascii_case(s))
        .map(|l| l.1)
}

fn translate(s: &str) -> Option<String> {
    let lower = s.to_ascii_lowercase();
    let mut body = s;
    let mut code = "en";
    if let Some((a, b)) = s
        .split_once(':')
        .filter(|(a, _)| language(a.trim()).is_some())
    {
        body = b.trim();
        code = language(a.trim())?;
    } else if let Some(tail) = strip(s, &["to ", "into "]) {
        let (target, words) = tail.split_once([' ', ':'])?;
        body = words.trim_start_matches([' ', ':']);
        code = language(target)?;
    } else if let Some((i, sep)) = [" to ", " into ", " in "]
        .iter()
        .filter_map(|sep| lower.rfind(sep).map(|i| (i, *sep)))
        .max_by_key(|x| x.0)
    {
        code = language(s[i + sep.len()..].trim())?;
        body = s[..i].trim();
    }
    if body.is_empty() {
        return None;
    }
    Some(format!(
        "https://translate.google.com/?sl=auto&tl={code}&text={}&op=translate",
        pixo_core::http::url_encode(body)
    ))
}

fn preview(d: Draft, note: String) -> Local {
    Local {
        text: note,
        action: Some(Action::Message(d, Instant::now())),
        ..Default::default()
    }
}

pub(super) fn message(s: &str, existing: Option<&Draft>) -> Option<Local> {
    let alias = strip(s, &["/dm ", "/send "]).map(|body| format!("dm {body}"));
    let input = alias.as_deref().unwrap_or(s);
    let turn = dialogue::read(input, existing)?;
    let note = turn.reply.unwrap_or_default();
    let Some(d) = turn.pending.or_else(|| {
        turn.send.map(|m| Draft {
            app: m.app,
            to: m.to,
            body: m.body,
            web: false,
        })
    }) else {
        return Some(Local {
            text: note,
            ..Default::default()
        });
    };
    let note = if !d.app.is_empty() && !d.to.is_empty() && !d.body.is_empty() && !d.web {
        if d.to.starts_with('#')
            || d.to == "myself"
            || d.body.chars().any(char::is_control)
            || d.body.encode_utf16().count() > 2000
        {
            t("Copy this draft and confirm the destination in the app.")
        } else if d.app == "discord" {
            t("Check the recipient. Send requires a matching Discord DM and an empty editor.")
        } else {
            t("Open this conversation in the desktop app, then check the recipient and click Send.")
        }
    } else {
        note
    };
    Some(preview(d, note))
}

pub(super) fn browser(s: &str, engine: &str) -> Option<Result<Local, &'static str>> {
    let (target, kind, description) =
        if let Some(url) = youtube(s) {
            (Some(url), "YouTube", s)
        } else if let Some(q) = strip(s, &["/translate ", "translate ", "traduis ", "traduire "]) {
            (translate(q), "Google Translate", q)
        } else if let Some(q) = strip(
            s,
            &[
                "/search ",
                "search online for ",
                "search the web for ",
                "search online ",
                "search for ",
                "search ",
                "google ",
                "look up ",
                "lookup ",
            ],
        ) {
            (
                Some(crate::search_page::web_url(
                    if s.to_ascii_lowercase().starts_with("google ") {
                        "google"
                    } else {
                        engine
                    },
                    q,
                )),
                "Web search",
                q,
            )
        } else {
            let q = url_request(s)?;
            (link(q), "Open link", q)
        };
    if pixo_ai::memory::is_secret(description) {
        return Some(Err("Remove sensitive information first."));
    }
    Some(
        target
            .filter(|u| u.len() <= 4096 && !description.is_empty())
            .map(|url| Local {
                text: description.to_owned(),
                action: Some(Action::Browser(url, kind)),
                ..Default::default()
            })
            .ok_or(if kind == "Google Translate" {
                "Try /translate French: Good morning"
            } else {
                "Use a complete HTTP or HTTPS website address."
            }),
    )
}

impl ChatPanel {
    fn draft(&self) -> Option<&Draft> {
        match self.local.as_ref()?.action.as_ref()? {
            Action::Message(d, at) if at.elapsed().as_secs() < 600 => Some(d),
            _ => None,
        }
    }
    pub(super) fn reviewing_message(&self) -> bool {
        self.draft().is_some()
    }

    pub(super) fn dispatch_request(&mut self, cx: &Cx, s: &str, retry: bool) -> bool {
        if contains_key(s) {
            self.error = t("Remove the API key. Use /key to connect a provider.");
            return true;
        }
        let s = direct(s);
        if [
            "/dm",
            "/send",
            "/open",
            "/link",
            "/search",
            "/launch",
            "/translate",
        ]
        .iter()
        .any(|cmd| s.eq_ignore_ascii_case(cmd))
        {
            self.error = t("Add details after the command.");
            return true;
        }
        let result = if let Some(d) = message(s, self.draft()) {
            Ok(d)
        } else if let Some(web) = browser(s, &cx.settings.ai_search_engine) {
            if !cx.settings.ai_web {
                self.error = t("Enable web search in AI preferences.");
                return true;
            }
            web
        } else {
            return false;
        };
        if retry || !cx.settings.ai_chat || !cx.settings.ai_tools {
            self.error = t(if retry {
                "Enter a fresh command to review this action."
            } else {
                "Enable AI chat and tools in Preferences."
            });
            return true;
        }
        self.error.clear();
        self.dock.sheet = Sheet::None;
        match result {
            Err(e) => self.error = t(e),
            Ok(result) => {
                let suggested = match &result.action {
                    Some(Action::Message(d, _)) if d.app.is_empty() && !d.web && !d.to.is_empty()
                        && !cx.settings.locked && cx.settings.notification_alerts => {
                        self.suggest_app(d, cx.settings)
                            .and_then(|app| message(app, Some(d)))
                    }
                    _ => None,
                };
                self.local = Some(suggested.unwrap_or(result));
                self.prompt.clear();
                self.dock.restore_focus = true;
                self.open_browser_now(cx);
            }
        }
        true
    }

    /// A user-typed link, search or YouTube request opens in the default browser at once
    /// unless every change waits for a click. The card stays if the shell can't open it.
    pub(super) fn open_browser_now(&mut self, cx: &Cx) {
        let Some(Local { action: Some(Action::Browser(url, kind)), text, .. }) = &self.local else { return };
        if !steps::acts_now(cx.settings) || !cx.settings.ai_chat || !cx.settings.ai_tools {
            return;
        }
        if crate::search_page::launch(url) {
            let note = format!("{} · {}\n{url}", t(kind), text);
            self.local_note(note);
        }
    }

    fn submit_message(&mut self, d: Draft) {
        let Some(wake) = self.wake.clone() else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.pending = Some(Pending {
            progress: Some(cards::Card::message(&d.app, &d.to)),
            ready: None,
            submitted: None,
            cancel: cancel.clone(),
            rx,
            pieces: mpsc::channel().1,
        });
        self.local_note(t("Check the conversation before repeating a send."));
        std::thread::spawn(move || {
            if cancel.load(Ordering::Acquire) {
                return;
            }
            let status = pixo_notify::reply::send_assistant(&d.app, &d.to, &d.body, &|| {
                !cancel.load(Ordering::Acquire)
            });
            let result = if status.starts_with("Submitted") || status == "Check draft in app" {
                // An uncertain result must not offer a one-click second send.
                Local {
                    text: format!("{} · {}\n{}", dialogue::display(&d.app), d.to, t(status)),
                    ..Default::default()
                }
            } else {
                preview(d, t(status))
            };
            let _ = tx.send(Ok(Reply::Local(result)));
            wake();
        });
    }

    pub(super) fn action_view(&mut self, ui: &mut Ui, cx: &mut Cx, b: Rect) -> bool {
        let Some(result) = self.local.as_ref() else {
            return false;
        };
        let Some(action) = result.action.as_ref() else {
            return false;
        };
        let th = cx.th;
        let active = cx.settings.ai_chat && cx.settings.ai_tools;
        let (title, description, detail) = match action {
            Action::Steps(plan) => (
                format!("{}  {} / {}", t("Step"), plan.index + 1, plan.items.len()),
                plan.current().label.as_str(),
                result.text.as_str(),
            ),
            Action::Browser(url, kind) => (t(kind), result.text.as_str(), url.as_str()),
            Action::Message(d, _) => (
                if d.app.is_empty() {
                    if d.to.is_empty() { t("Message draft") } else { format!("{} · {}", t("Message draft"), d.to) }
                } else {
                    format!("{}  ·  {}", dialogue::display(&d.app), d.to)
                },
                d.body.as_str(),
                result.text.as_str(),
            ),
        };
        let (glyph, path, index, count) = match action {
            Action::Steps(plan) => {
                let (glyph, path) = plan.visual();
                (glyph, path, plan.index, plan.items.len())
            }
            Action::Browser(..) => ("\u{E774}", None, 0, 1),
            Action::Message(..) => ("\u{E8BD}", None, 0, 1),
        };
        let card = rect(b.x, b.y, b.w, (b.h - 35.).max(0.));
        ui.cv.fill_rrect(card, 12., th.ink.a(0.055));
        cards::icon(ui, th, card, &mut self.card_icons, self.wake.as_ref(), path, glyph);
        let close = capsule(ui, th, id("chat.dispatch.cancel"),
            rect(b.right()-80., b.y+7., 72., 24.), &t("Cancel"), Tone::Plain);
        ui.cv.text(&title, rect(b.x+43., b.y+6., b.w-128., 27.), &th.title(14.).middle().trim());
        cards::meter(ui, th, rect(b.x+12.,b.y+37.,b.w-24.,2.),index,count,false);
        let viewport = rect(b.x+12., b.y+45., b.w-20., (card.h-50.).max(1.));
        let key = id("chat.dispatch.preview") + index as u64;
        ui.scroll_begin(key, viewport);
        let mut height = 0.;
        for (line, style) in [
            (description, th.text(13.).semibold().wrap()),
            (detail, th.text_dim(12.).wrap()),
        ] {
            if line.is_empty() { continue; }
            let h = ui.cv.measure(line, &style, viewport.w-9.).h;
            ui.cv.text(line, rect(viewport.x, viewport.y+height, viewport.w-9., h), &style);
            height += h + 7.;
        }
        ui.scroll_end(key, viewport, height, &Paint::from(th.dim));
        let mut button = |i: u64, label: &str, on: bool| {
            let w = (b.w - 12.) / 3.;
            capsule(
                ui,
                th,
                id("chat.dispatch") + i,
                rect(b.x + (w + 6.) * i as f32, b.bottom() - 28., w, 27.),
                &t(label),
                if on { Tone::Accent } else { Tone::Plain },
            )
            .clicked
        };
        if close.clicked {
            self.local = None;
            return true;
        }
        match action {
            Action::Steps(plan) => {
                if button(0, plan.button(), true) && cx.current {
                    self.run_step(cx);
                } else if button(1, "Edit", false) {
                    self.prompt = plan.original.clone();
                    self.local = None;
                    self.dock.restore_focus = true;
                }
            }
            Action::Browser(url, _) => {
                if button(0, "Open in browser", true) {
                    if active && cx.settings.ai_web && crate::search_page::launch(url) {
                        self.local = None;
                    } else {
                        self.error = t("Check AI tools, web search and your default browser.");
                    }
                } else if button(1, "Copy link", false) {
                    pixo_ui::win::set_clipboard_text(url);
                }
            }
            Action::Message(d, at) => {
                if d.app.is_empty() && active && cx.current && self.prompt.is_empty()
                    && at.elapsed().as_secs() < 600
                {
                    for (index, app) in ["Discord", "WhatsApp", "Teams"].iter().enumerate() {
                        if button(index as u64, app, index == 0) {
                            self.local = message(app, Some(d));
                            self.dock.restore_focus = true;
                            break;
                        }
                    }
                    return true;
                }
                let enabled = active && cx.current
                    && !d.web
                    && !d.app.is_empty()
                    && !d.to.is_empty()
                    && !d.body.is_empty()
                    && !d.to.starts_with('#')
                    && d.to != "myself"
                    && !d.body.chars().any(char::is_control)
                    && d.body.encode_utf16().count() <= 2000
                    && self.prompt.is_empty()
                    && at.elapsed().as_secs() < 600;
                if enabled && button(0, "Send", true) {
                    self.submit_message(d.clone());
                } else if !d.body.is_empty() && button(1, "Copy", false) {
                    pixo_ui::win::set_clipboard_text(&d.body);
                } else if !d.app.is_empty() && button(2, "Open chat app", false) {
                    let app = d.app.clone();
                    let web = d.web;
                    let service = dialogue::display(&app);
                    if !active {
                        self.error = t("Enable AI tools in Preferences.");
                        return true;
                    }
                    let protocol = match app.as_str() {
                        "discord" => Some("discord://-/channels/@me"),
                        "teams" => Some("msteams:"),
                        "telegram" => Some("tg://"),
                        "whatsapp" => Some("whatsapp://"),
                        "slack" => Some("slack://open"),
                        "signal" => Some("sgnl://"),
                        _ => None,
                    };
                    if web || !protocol.is_some_and(crate::search_page::launch) {
                        if !pixo_notify::text::web_chat_url(&format!("{service} · Web · browser"))
                            .is_some_and(crate::search_page::launch)
                        {
                            self.error = t("Open this conversation in your browser.");
                        }
                    }
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn draft(s: &str, prev: Option<&Draft>) -> Draft {
        match message(s, prev).unwrap().action.unwrap() {
            Action::Message(d, _) => d,
            _ => panic!("not a preview"),
        }
    }
    #[test]
    fn dm_preview_preserves_text_and_never_sends_on_enter() {
        let d = draft(
            "send a message to lex in discord saying this : hello there",
            None,
        );
        assert_eq!((&*d.to, &*d.app, &*d.body), ("lex", "discord", "hello there"));
        assert_eq!(draft("send it", Some(&d)), d);
        assert_eq!(draft("/dm lex on Discord: hello there", None), d);
        let hey = draft(direct("hey send lex in discord this : hello there"), None);
        assert_eq!(hey, d);
        assert_eq!(
            draft("say Search online for Rust", Some(&d)).body,
            "Search online for Rust"
        );
        assert!(message("cancel", Some(&d)).unwrap().action.is_none());
    }
    #[test]
    fn choosing_discord_never_submits_or_replaces_the_message() {
        let initial = draft("send a message to Lex: hey there", None);
        let selected = draft("Discord", Some(&initial));
        assert_eq!((&*selected.app, &*selected.to, &*selected.body), ("discord", "Lex", "hey there"));
        assert_eq!(draft("send it", Some(&selected)), selected);
    }
    #[test]
    fn enter_renders_a_draft_without_starting_a_send() {
        use pixo_ui::{Input, KeyPress, UiState};
        pixo_ui::win::init_com();
        let g = pixo_ui::Gfx::new(true).unwrap();
        let off = g.offscreen(440, 268, 1.).unwrap();
        let mut settings = pixo_core::settings::Settings::default();
        settings.ai_chat = true;
        settings.ai_tools = true;
        let th = pixo_kit::Theme::for_key("neon", 12);
        let mut cx = Cx {
            settings: &mut settings,
            th: &th,
            cmds: &mut vec![],
            menu: &mut Default::default(),
            current: true,
        };
        let mut panel = ChatPanel::default();
        panel.wake = Some(pixo_core::no_wake());
        panel.prompt = "send a message to lex in discord saying this : hello there".into();
        let mut state = UiState::default();
        for frame in 0..3 {
            let mut input = Input::default();
            input.focused = true;
            if frame != 1 {
                input.keys.push(KeyPress {
                    vk: 13,
                    ctrl: false,
                    shift: false,
                    alt: false,
                    repeat: false,
                });
            }
            let mut ui = Ui::begin(off.begin(&g), &mut input, &mut state, frame as f64);
            ui.cv.fill_rect(rect(0., 0., 440., 268.), &th.body);
            ui.set_focus(id("chat.prompt"));
            ui.edit_state(id("chat.prompt")).to_end(&panel.prompt);
            panel.draw(&mut ui, &mut cx, rect(18., 12., 404., 244.));
            off.end(&g, ui.end()).unwrap();
            assert!(panel.pending.is_none() && panel.prompt.is_empty());
            assert_eq!(panel.draft().unwrap().body, "hello there");
        }
        if let Some(path) = std::env::var_os("PIXO_DRAFT_RENDER") {
            off.save_png(&g, std::path::Path::new(&path)).unwrap();
        }
    }
    #[test]
    fn everyday_commands_stay_local() {
        assert_eq!(assistant::request("Can you please open spotify and play a chill lofi"), Request::Spotify("a chill lofi"));
        assert_eq!(assistant::request("Could you launch Discord?"), Request::Find("Discord", true));
        assert_eq!(youtube("open YouTube"), Some("https://www.youtube.com/".into()));
        assert_eq!(youtube("play Noël & Tea on YouTube"), Some("https://www.youtube.com/results?search_query=No%C3%ABl%20%26%20Tea".into()));
        assert_eq!(youtube("do not open YouTube"), None);
        let results = |q: &str| Some(format!("https://www.youtube.com/results?search_query={q}"));
        for text in [
            "go to YouTube and search lofi beats",
            "Go to youtube and look up lofi beats",
            "please open youtube then search for lofi beats",
            "open YouTube, and search lofi beats",
            "search lofi beats on YouTube",
            "can you search me lofi beats on youtube?",
            "search youtube for lofi beats",
            "youtube lofi beats",
            "watch lofi beats on youtube",
        ] {
            assert_eq!(youtube(text), results("lofi%20beats"), "{text}");
        }
        assert_eq!(youtube("go to youtube"), Some("https://www.youtube.com/".into()));
        assert_eq!(youtube("tell me about youtube"), None);
        assert_eq!(url_request("open this link https://example.org"), Some("https://example.org"));
    }

    #[test]
    fn desktop_targets_are_explicit_and_web_inputs_are_encoded() {
        assert_eq!(
            link("example.org/abc?q=123").unwrap(),
            "https://example.org/abc?q=123"
        );
        for s in [
            "javascript:alert(1)",
            "file:///C:/path",
            "https://foo@site.test",
            "example.org\nx",
        ] {
            assert!(link(s).is_none());
        }
        assert!(contains_key(
            "open https://example.org?key=gsk_abcdefghijklmnopqrstuvwxyz"
        ));
        let Some(Ok(result)) = browser("search online for Noël & Tea", "bing") else {
            panic!()
        };
        let Some(Action::Browser(url, _)) = result.action else {
            panic!()
        };
        assert_eq!(url, "https://www.bing.com/search?q=No%C3%ABl%20%26%20Tea");
        assert!(translate("Bonjour to Arabic")
            .unwrap()
            .contains("tl=ar&text=Bonjour&"));
        assert!(translate("French: Cats & Dogs")
            .unwrap()
            .contains("tl=fr&text=Cats%20%26%20Dogs&"));
        assert!(translate("hi into unknown").is_none());
        assert!(matches!(
            assistant::request("/launch Spotify"),
            Request::Find("Spotify", true)
        ));
    }
}
