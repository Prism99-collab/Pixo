//! Only user input can build a plan. Resolve all destinations before showing
//! the first step, and require a fresh click for each handoff.
use super::*;
use dispatch::Action;
use std::time::Instant;

enum Target {
    Control(Cmd),
    Spotify(String),
    Browser(String),
    Application(String),
    Location(String),
    Window(pixo_notify::calls::Win, bool),
    Draft(String),
}
pub(super) struct Step {
    pub label: String,
    target: Target,
}
pub(super) struct Plan {
    pub items: Vec<Step>,
    pub index: usize,
    pub original: String,
    started: Instant,
    // Only explicit local commands can advance without another click.
    typed: bool,
}
impl Plan {
    pub fn current(&self) -> &Step {
        &self.items[self.index]
    }
    pub(super) fn visual(&self) -> (&'static str, Option<&str>) {
        match &self.current().target {
            Target::Application(path) => ("\u{ECAA}", Some(path)),
            Target::Window(win, _) => ("\u{E737}", Some(&win.path)),
            Target::Browser(_) => ("\u{E774}", None),
            Target::Location(_) => ("\u{E8B7}", None),
            Target::Spotify(_) => ("\u{E8D6}", None),
            Target::Draft(_) => ("\u{E8BD}", None),
            Target::Control(cmd) => (match cmd {
                Cmd::SetMute(_) | Cmd::ChangeVolume { .. } => "\u{E767}",
                Cmd::AdjustBrightness { .. } => "\u{E706}",
                Cmd::SetRadio { kind: "wifi", .. } => "\u{E701}",
                Cmd::SetRadio { kind: "bluetooth", .. } => "\u{E702}",
                Cmd::SetRadio { .. } => "\u{E709}",
                Cmd::ShowPixoPage(_) | Cmd::SetDesktopIcons(_) => "\u{E7F4}",
                _ => "\u{E713}",
            }, None),
        }
    }
    fn card(&self) -> cards::Card {
        let (glyph, path) = self.visual();
        cards::Card {
            glyph, path: path.map(str::to_owned),
            name: self.current().label.lines().next().unwrap_or_default().to_owned(),
            index: self.index, count: self.items.len(),
        }
    }
    fn can_advance(&self) -> bool {
        self.typed && !matches!(self.current().target, Target::Draft(_) | Target::Window(_, true))
    }
    pub fn button(&self) -> &'static str {
        if matches!(self.current().target, Target::Draft(_)) {
            "Review draft"
        } else {
            "Run step"
        }
    }
    fn advance(mut self) -> Local {
        if self.index + 1 < self.items.len() {
            self.index += 1;
            return self.local();
        }
        Local {
            receipt: Some(self.card()),
            text: format!("{}\n{}", t("Requested on this PC"),
                self.items.iter().map(|step| step.label.as_str()).collect::<Vec<_>>().join("\n")),
            ..Default::default()
        }
    }
    fn local(self) -> Local {
        let mut text = t("Review each step before running it.");
        for (i, step) in self.items.iter().enumerate() {
            if i == self.index {
                continue;
            }
            let status = if i < self.index {
                t("Requested")
            } else {
                t("Next")
            };
            text.push_str(&format!("\n{status}  ·  {}", step.label));
        }
        Local {
            text,
            action: Some(Action::Steps(self)),
            ..Default::default()
        }
    }
}

pub(super) fn window_request(text: &str) -> Option<(&str, bool)> {
    let (verb, app) = text.split_once(char::is_whitespace)?;
    let close = match verb.to_ascii_lowercase().as_str() {
        "close" | "quit" | "ferme" | "/close" => true,
        "switch" if app.to_ascii_lowercase().starts_with("to ") => return Some((app[3..].trim(), false)),
        _ => return None,
    };
    let app = app.trim_matches([' ', '"', '?']);
    let app = if app.to_ascii_lowercase().ends_with(" window") {
        let name = app[..app.len()-7].trim();
        name.get(..4).filter(|s| s.eq_ignore_ascii_case("the ")).map_or(name, |_| name[4..].trim())
    } else { app };
    (!app.is_empty()).then_some((app, close))
}

pub(super) fn unique_window(app: &str, windows: Vec<pixo_notify::calls::Win>) -> Option<pixo_notify::calls::Win> {
    let lower = app.to_lowercase();
    let stem = lower.strip_suffix(".exe").unwrap_or(&lower);
    let stem = match stem {
        "google chrome" => "chrome",
        "microsoft edge" | "edge" => "msedge",
        "microsoft teams" | "teams" => "ms-teams",
        "word" | "microsoft word" => "winword",
        "visual studio code" | "vs code" => "code",
        "bloc-notes" => "notepad",
        _ => stem,
    };
    if matches!(stem, "" | "pixo" | "explorer" | "shellexperiencehost" | "applicationframehost") {
        return None;
    }
    let mut matches = windows.into_iter().filter(|w| {
        !w.title.trim().is_empty() && w.area > 0 && std::path::Path::new(&w.path).file_stem()
            .is_some_and(|exe| exe.to_string_lossy().to_lowercase() == stem)
    });
    let win = matches.next()?;
    matches.next().is_none().then_some(win)
}

pub(super) fn request_window(win: &pixo_notify::calls::Win, close: bool) -> bool {
    use windows::Win32::{Foundation::{HWND, LPARAM, WPARAM}, UI::WindowsAndMessaging::*};
    // Recheck the exact reviewed window. A different document or recycled handle requires a new review.
    if !pixo_notify::calls::visible_windows().iter().any(|w|
        w.hwnd == win.hwnd && w.pid == win.pid && w.path == win.path && w.title == win.title) {
        return false;
    }
    unsafe {
        let hwnd = HWND(win.hwnd as _);
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid != win.pid || pid == 0 || !IsWindowVisible(hwnd).as_bool() { return false; }
        if close { return PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)).is_ok(); }
        if IsIconic(hwnd).as_bool() { let _ = ShowWindowAsync(hwnd, SW_RESTORE); }
        SetForegroundWindow(hwnd).as_bool() && GetForegroundWindow() == hwnd
    }
}

fn control(text: &str) -> Option<Step> {
    let intents = pixo_search::intent::parse(text, &pixo_core::time::local_now());
    let [i] = intents.as_slice() else { return None };
    use pixo_search::intent::Do;
    let (label, cmd) = match i.kind {
        Do::Wifi | Do::Bluetooth | Do::Airplane => {
            let (kind, name) = match i.kind {
                Do::Wifi => ("wifi", "Wi-Fi"),
                Do::Bluetooth => ("bluetooth", "Bluetooth"),
                _ => ("airplane", "Airplane mode"),
            };
            let verb = match i.on { Some(true) => "Enable", Some(false) => "Disable", None => "Toggle" };
            (format!("{} {}", t(verb), t(name)), Cmd::SetRadio { kind, on: i.on })
        }
        Do::DesktopIcons => {
            let show = i.on?;
            (t(if show { "Show desktop icons" } else { "Hide desktop icons" }), Cmd::SetDesktopIcons(show))
        }
        Do::Brightness if matches!(i.op, "set" | "up" | "down") => {
            let percent = i.num?.round().clamp(0., 100.) as i32 * if i.op == "down" { -1 } else { 1 };
            let relative = i.op != "set";
            let sign = if i.op == "up" { "+" } else { "" };
            (format!("{} {sign}{percent}%", t("Brightness")), Cmd::AdjustBrightness { relative, percent })
        }
        _ => crate::search_page::assistant_control(i)?,
    };
    Some(Step {
        label,
        target: Target::Control(cmd),
    })
}

fn pixo_page(text: &str) -> Option<Step> {
    use pixo_kit::pages;
    let lower = text.trim_end_matches(['?', '.', '!']).to_ascii_lowercase();
    let name = ["ouvre pixo ", "affiche pixo ", "open pixo ", "show pixo ", "go to pixo ", "open the pixo "].iter()
        .find_map(|p| lower.strip_prefix(p))?.trim_end_matches(" page").trim();
    let page = match name {
        "home" => pages::HOME,
        "salat" | "prayer times" => pages::SALAT,
        "desk" | "layouts" => pages::DESKS,
        "download" => pages::DOWNLOADS,
        "system monitor" | "performance" => pages::HARDWARE,
        "ai costs" | "usage" => pages::AI_USAGE,
        "clipboard" => pages::CLIPBOARD,
        "" => return None,
        _ => pages::NAMES.iter().position(|v| v.eq_ignore_ascii_case(name))?,
    };
    Some(Step { label: format!("{} Pixo · {}", t("Open"), t(if page == pages::HOME { "Home" } else { pages::NAMES[page] })),
        target: Target::Control(Cmd::ShowPixoPage(page)) })
}

/// The command that shows a Pixo page by its name (the AI's notch_page).
pub(super) fn page_cmd(name: &str) -> Option<Cmd> {
    match pixo_page(&format!("open pixo {}", name.trim()))?.target {
        Target::Control(cmd) => Some(cmd),
        _ => None,
    }
}

/// do_on_pc: the commands the user could type, resolved the same way, run for the AI's tool loop. A message
/// stays with Pixo's own review; closing a window waits for `approve`; Spotify plays only when `may_play`.
#[allow(clippy::too_many_arguments)]
pub(super) fn run_for_ai(
    command: &str,
    engine: Option<&pixo_search::engine::SearchEngine>,
    web: bool,
    search: &str,
    may_play: bool,
    approve: &dyn Fn(&str, &str, bool) -> bool,
    send: &dyn Fn(Cmd),
    cancel: &AtomicBool,
) -> String {
    let plan = match build(command, engine, web, search) {
        Ok(plan) => plan,
        Err(e) => return format!("Error: {e} Ask which target to use. Do not bypass a refused or ambiguous action with another tool."),
    };
    let mut said = Vec::new();
    for step in plan.items {
        if cancel.load(Ordering::Acquire) {
            said.push("Error: Stopped".to_owned());
            break;
        }
        let label = step.label.lines().next().unwrap_or("").to_owned();
        let done = match step.target {
            Target::Draft(_) => Err("messages go through Pixo's own review. Ask the user to type /dm Name on App: text.".to_owned()),
            Target::Spotify(_) if !may_play => Err("playback was not requested. Do not try another tool.".to_owned()),
            Target::Spotify(q) => spotify::play(&q, cancel),
            Target::Control(cmd) => {
                send(cmd);
                Ok(format!("Requested: {label}"))
            }
            Target::Browser(url) if crate::search_page::launch(&url) => Ok(format!("Asked Windows to open {url} in the default browser")),
            Target::Browser(url) => Err(format!("Windows couldn't open {url}")),
            Target::Application(path) => launch::app(&path, cancel).map(|status| format!("{status}: {label}")).map_err(str::to_owned),
            Target::Location(_) => Err(t("Choose a result in Pixo first.")),
            Target::Window(win, true) if !approve(&format!("{} {}", t("Close"), win.title), &win.path, true) => {
                Err("the user declined this action. Stop here.".to_owned())
            }
            Target::Window(win, close) if request_window(&win, close) => Ok(format!("Requested: {label}")),
            Target::Window(..) => Err("the window changed or is gone.".to_owned()),
        };
        match done {
            Ok(s) => said.push(s),
            Err(e) => {
                said.push(format!("Error: {e}"));
                break;
            }
        }
    }
    said.join("\n")
}

// Keep duplicate app names ambiguous. Aliases are used only after checking
// the original name, and must also resolve to one exact launch entry.
fn app_alias(query: &str) -> Option<&'static str> {
    Some(match query.to_ascii_lowercase().as_str() {
        "chrome" => "Google Chrome",
        "edge" => "Microsoft Edge",
        "vs code" | "vscode" => "Visual Studio Code",
        "teams" => "Microsoft Teams",
        "cmd" => "Command Prompt",
        "powershell" => "Windows PowerShell",
        "word" => "Microsoft Word",
        "excel" => "Microsoft Excel",
        "ppt" => "PowerPoint",
        "spotify" => "Spotify Music",
        "explorer" => "File Explorer",
        "notepad" => "Bloc-notes",
        "bloc-notes" => "Notepad",
        _ => return None,
    })
}

fn exact_app(query: &str, entries: &[(String, String)]) -> Option<Step> {
    let mut matches = entries.iter().filter(|(name, _)| name.eq_ignore_ascii_case(query));
    let (name, path) = matches.next()?;
    if matches.next().is_some() { return None; }
    Some(Step {
        label: format!("{} {name}\n{path}", t("Open")),
        target: Target::Application(path.clone()),
    })
}

fn app_results(engine: &pixo_search::engine::SearchEngine, query: &str) -> (Local, Option<Step>) {
    let found = assistant::find(engine, query, true);
    if found.entries.iter().any(|(name, _)| name.eq_ignore_ascii_case(query)) {
        let step = exact_app(query, &found.entries);
        return (found, step);
    }
    if let Some(alias) = app_alias(query) {
        let other = assistant::find(engine, alias, true);
        let step = exact_app(alias, &other.entries);
        if step.is_some() || found.entries.is_empty() {
            return (other, step);
        }
    }
    (found, None)
}

pub(super) fn lookup(engine: &pixo_search::engine::SearchEngine, q: &str, app: bool, fresh: bool) -> Local {
    if !app { return assistant::find(engine, q, false); }
    let (found, step) = app_results(engine, q);
    match step {
        Some(step) if fresh => Plan {
            items: vec![step], index: 0, started: Instant::now(), original: format!("open {q}"), typed: true,
        }.local(),
        _ => found,
    }
}

// Only refer to the visible, ordered result list. A chat transcript or
// provider message can never introduce a launch target.
fn ordinal(text: &str, count: usize) -> Option<usize> {
    let lower = text.trim_end_matches(['.', '!', '?']).to_ascii_lowercase();
    let q = ["open ", "launch ", "show "].iter().find_map(|v| lower.strip_prefix(v))?;
    let q = q.strip_prefix("the ").unwrap_or(q);
    let q = [" one", " result", " match"].iter().find_map(|s| q.strip_suffix(s)).unwrap_or(q);
    if q == "last" { return count.checked_sub(1); }
    if matches!(q, "it" | "that") && count == 1 { return Some(0); }
    let words = ["first","second","third","fourth","fifth","sixth","seventh","eighth","ninth","tenth","eleventh","twelfth"];
    words.iter().position(|s| *s == q).or_else(|| {
        let n = q.strip_prefix('#').unwrap_or(q).parse::<usize>().ok()?;
        n.checked_sub(1)
    })
}

fn is_message(text: &str) -> bool {
    text.starts_with("/dm ") || text.starts_with("/send ") || pixo_ai::dialogue::begins(text)
}
fn parts(text: &str) -> Option<Vec<&str>> {
    let lower = text.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut start = 0;
    let mut quoted = false;
    for (i, ch) in lower.char_indices() {
        if ch == '"' { quoted = !quoted; }
        if i < start || quoted || ch != ' ' {
            continue;
        }
        if let Some(delim) = [" and then ", " then ", " and "]
            .iter()
            .find(|s| lower[i..].starts_with(**s))
        {
            let tail = &lower[i + delim.len()..];
            // This is one YouTube search, not a second desktop action.
            if lower[start..i].trim().ends_with("spotify") && tail.starts_with("play ") {
                continue;
            }
            if lower[start..i].trim().trim_end_matches(',').ends_with("youtube")
                && ["search ", "play ", "look ", "find ", "watch ", "show "].iter().any(|v| tail.starts_with(v)) {
                continue;
            }
            if *delim == " and "
                && ![
                    "open ",
                    "launch ",
                    "close ",
                    "switch to ",
                    "quit ",
                    "start ",
                    "search ",
                    "translate ",
                    "wifi ", "wi-fi ", "bluetooth ", "airplane ", "brightness ", "hide ", "show ",
                    "volume ",
                    "pause",
                    "play ",
                    "mute",
                    "unmute",
                    "timer ",
                    "focus ",
                    "send ",
                    "dm ",
                    "set ",
                    "turn ",
                    "run ",
                    "/",
                ]
                .iter()
                .any(|v| tail.starts_with(v))
            {
                continue;
            }
            out.push(text[start..i].trim().trim_end_matches(','));
            // Stop parsing after the cap. build() rejects seven or more.
            if out.len() >= 6 { break; }
            start = i + delim.len();
            // Everything after a message verb belongs to the draft, including "then".
            if is_message(&text[start..]) {
                break;
            }
        }
    }
    out.push(text[start..].trim());
    (out.len() > 1).then_some(out)
}

fn build(
    text: &str,
    engine: Option<&pixo_search::engine::SearchEngine>,
    web: bool,
    provider: &str,
) -> Result<Plan, String> {
    let mut parts: Vec<String> = parts(text).unwrap_or_else(|| vec![text]).into_iter().map(str::to_owned).collect();
    // An explicit list can omit the repeated verb. Keep compound app names intact
    // when there is a single exact launcher match.
    if parts.len() == 1 {
        if let Request::Find(q, true) = assistant::request(text) {
            let lower = q.to_ascii_lowercase();
            if !text.contains('"') && lower.contains(" and ") && dispatch::browser(text, provider).is_none()
                && !engine.is_some_and(|e| assistant::find(e, q, true).entries.iter().any(|(name, _)| name.eq_ignore_ascii_case(q))) {
                let mut start = 0;
                parts.clear();
                for (i, _) in lower.match_indices(" and ") {
                    parts.push(format!("open {}", q[start..i].trim()));
                    start = i + 5;
                }
                parts.push(format!("open {}", q[start..].trim()));
            }
        }
    }
    if parts.len() > 6 {
        return Err(t("Use up to six steps."));
    }
    let mut items = Vec::new();
    for part in parts {
        let piece = dispatch::direct(&part);
        if let Some(query) = spotify::query(piece) {
            // "the latest song of X" names no track: the AI finds it first.
            if spotify::vague(query) {
                return Err(format!("{} “{query}”. {}", t("Cannot verify step"), t("Nothing was run.")));
            }
            items.push(Step { label: format!("Spotify · {} {query}", t("Play")),
                target: Target::Spotify(query.into()) });
        } else if is_message(piece) {
            let Some(Action::Message(draft, _)) =
                dispatch::message(piece, None).and_then(|r| r.action)
            else {
                return Err(t("Specify the recipient, app and message."));
            };
            if draft.app.is_empty() || draft.to.is_empty() || draft.body.is_empty() {
                return Err(t("Specify the recipient, app and message."));
            }
            items.push(Step {
                label: format!(
                    "{}  ·  {}  ·  {}\n{}",
                    t("Review draft"),
                    draft.app,
                    draft.to,
                    draft.body
                ),
                target: Target::Draft(piece.to_string()),
            });
        } else if let Some(page) = pixo_page(piece) {
            items.push(page);
        } else if let Some((app, close)) = window_request(piece) {
            let win = unique_window(app, pixo_notify::calls::visible_windows())
                .ok_or_else(|| format!("No unique visible window for “{app}”. Nothing was run."))?;
            items.push(Step {
                label: format!("{} {app}\n{}\n{}", t(if close { "Close" } else { "Switch to" }), win.title, win.path),
                target: Target::Window(win, close),
            });
        } else if let Some(result) = dispatch::browser(piece, provider) {
            if !web {
                return Err(t("Enable web search in AI preferences."));
            }
            let Some(Action::Browser(url, kind)) = result.map_err(t)?.action else {
                return Err(t("Invalid link"));
            };
            items.push(Step {
                label: format!("{}  ·  {url}", t(kind)),
                target: Target::Browser(url),
            });
        } else if let Request::Find(q, true) = assistant::request(piece) {
            let engine = engine.ok_or_else(|| t("Search is still starting."))?;
            items.push(app_results(engine, q).1.ok_or_else(|| format!(
                "{} “{q}”. {}", t("No unique app match for"), t("Try /app with the exact name.")
            ))?);
        } else if let Some(step) = control(piece) {
            items.push(step)
        } else {
            return Err(format!(
                "{} “{piece}”. {}",
                t("Cannot verify step"),
                t("Nothing was run.")
            ));
        }
    }
    if items.iter().rev().skip(1).any(|step| matches!(step.target, Target::Spotify(_))) {
        return Err(t("Put Spotify playback last so Pixo can check the result."));
    }
    Ok(Plan {
        items,
        index: 0,
        original: text.into(),
        started: Instant::now(),
        typed: true,
    })
}

/// Validate each proposal in isolation. A target cannot introduce another
/// action by embedding a separator or convert a launch into a message.
pub(super) fn review(
    text: &str,
    commands: Vec<String>,
    engine: Option<&pixo_search::engine::SearchEngine>,
    web: bool,
    search: &str,
) -> Result<Local, String> {
    let mut items = Vec::new();
    for command in commands {
        let mut part = build(&command, engine, web, search)?;
        if part.items.len() != 1 || matches!(part.items[0].target, Target::Draft(_) | Target::Spotify(_)) {
            return Err(t("Ambiguous action. Nothing was run."));
        }
        items.append(&mut part.items);
    }
    if !(1..=6).contains(&items.len()) {
        return Err(t("Ambiguous action. Nothing was run."));
    }
    Ok(Plan { items, index: 0, original: text.into(), started: Instant::now(), typed: false }.local())
}

/// "What waits for your OK" (`ai_ask`): only "changes" holds every step for a click.
/// The default ("risky") runs what the user asked for at once, like Pixo 2.
pub(super) fn acts_now(s: &pixo_core::settings::Settings) -> bool {
    // Tests never open real apps or browsers.
    !cfg!(test) && !(s.ai_confirm && s.ai_ask == "changes")
}

impl ChatPanel {
    /// Run reviewed steps the user typed without waiting for a click. Message drafts and
    /// closing a window always stop for review; Spotify runs last and goes async.
    pub(super) fn run_safe_steps(&mut self, cx: &mut Cx) {
        if !acts_now(cx.settings) {
            return;
        }
        for _ in 0..6 {
            let Some(Local { action: Some(Action::Steps(plan)), .. }) = &self.local else { return };
            if !plan.can_advance()
                || !self.prompt.is_empty()
                || !cx.current
            {
                return;
            }
            self.run_step(cx);
            if self.pending.is_some() || !self.error.is_empty() {
                return;
            }
        }
    }

    pub(super) fn plan_steps(&mut self, cx: &Cx, text: &str, retry: bool) -> bool {
        let text = dispatch::direct(text);
        if let Some(found) = self.local.as_ref().filter(|list| !list.entries.is_empty()) {
            if let Some(i) = ordinal(text, found.entries.len()) {
                if retry || !cx.current || !cx.settings.ai_tools || !cx.settings.ai_chat {
                    self.error = t("Enter a fresh command to review this action.");
                    return true;
                }
                let Some((name, path)) = found.entries.get(i) else {
                    self.error = t("Choose a result from the list.");
                    return true;
                };
                let (label, target) = if found.app {
                    (format!("{} {name}\n{path}", t("Open")), Target::Application(path.clone()))
                } else {
                    // Same action as the file row. Never execute an indexed file.
                    let Some(folder) = std::path::Path::new(path).parent().and_then(|p| p.to_str()).filter(|p| !p.is_empty()) else {
                        self.error = t("Unable to open this location.");
                        return true;
                    };
                    (format!("{} · {name}\n{folder}", t("Open folder")), Target::Location(folder.into()))
                };
                let plan = Plan { items: vec![Step { label, target }], original: text.into(), index: 0, started: Instant::now(), typed: true };
                self.pending = Some(Pending {
                    progress: None,
                    ready: Some(Ok(Reply::Local(plan.local()))),
                    submitted: Some(self.prompt.clone()),
                    cancel: Arc::new(AtomicBool::new(false)), rx: mpsc::channel().1, pieces: mpsc::channel().1,
                });
                self.local = None;
                self.error.clear();
                if let Some(wake) = &self.wake { wake(); }
                return true;
            }
        }
        if self.reviewing_message()
            || spotify::query(text).is_some()
            || pixo_ai::dialogue::begins(text)
        {
            return false;
        }
        let lower = text.to_ascii_lowercase();
        if ![
            "turn ", "enable ", "disable ", "toggle ", "wifi", "wi-fi", "bluetooth", "airplane", "flight mode",
            "hide ", "show ", "go to pixo ", "brightness", "screen brightness", "set brightness",
            "set the brightness", "increase ", "decrease ", "dim ", "brighter", "dimmer", "next song", "previous song",
            "close ",
            "/close ",
            "quit ",
            "ferme ",
            "switch to ",
            "run ",
            "affiche pixo ",
            "ouvre ",
            "lance ",
            "volume ",
            "set volume ",
            "set the volume ",
            "mute",
            "unmute",
            "pause",
            "next track",
            "previous track",
            "play music",
            "resume music",
            "timer ",
            "set a timer ",
            "focus ",
            "enable focus",
            "disable focus",
            "start ",
            "open ",
            "please open ",
            "launch ",
            "/app ",
            "/open ",
            "/launch ",
        ]
        .iter()
        .any(|p| lower.starts_with(p))
        {
            return false;
        }
        let app_list = !text.contains('"') && matches!(assistant::request(text), Request::Find(q, true) if q.to_ascii_lowercase().contains(" and "))
            && dispatch::browser(text, &cx.settings.ai_search_engine).is_none();
        if parts(text).is_none() && !app_list && window_request(text).is_none() && pixo_page(text).is_none()
            && (matches!(assistant::request(text), Request::Find(_, true))
                || control(text).is_none())
        {
            return false;
        }
        if retry
            || !cx.settings.ai_chat
            || !cx.settings.ai_tools
            || dispatch::contains_key(text)
            || pixo_ai::memory::is_secret(text)
        {
            self.error = t("Check AI tools and enter a fresh command without secrets.");
            return true;
        }
        let Some(wake) = self.wake.clone() else {
            return false;
        };
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.pending = Some(Pending {
            progress: None,
            ready: None,
            submitted: Some(self.prompt.clone()),
            cancel: cancel.clone(),
            rx,
            pieces: mpsc::channel().1,
        });
        let engine = self.engine.clone();
        let web = cx.settings.ai_web;
        let provider = cx.settings.ai_search_engine.clone();
        let input = text.to_owned();
        let agent = self.agent_ready(cx);
        self.local = None;
        self.error.clear();
        self.dock.sheet = Sheet::None;
        std::thread::spawn(move || {
            let result = match build(&input, engine.as_deref(), web, &provider) {
                // A step the local parser can't place ("open chrome and find me cheap flights"): the AI's tool
                // loop gets the whole request. Refusals (messages, ambiguous windows, order) stay refusals.
                Err(e) if agent && (e.starts_with(&t("Cannot verify step")) || e.starts_with(&t("No unique app match for"))) => Ok(Reply::Agent),
                result => result.map(|plan| Reply::Local(plan.local())),
            };
            if !cancel.load(Ordering::Acquire) {
                let _ = tx.send(result);
                wake();
            }
        });
        true
    }

    pub(super) fn run_step(&mut self, cx: &mut Cx) {
        let Some(Action::Steps(mut plan)) = self.local.take().and_then(|r| r.action) else {
            return;
        };
        if !cx.current
            || !cx.settings.ai_chat
            || !cx.settings.ai_tools
            || !self.prompt.is_empty()
            || plan.started.elapsed().as_secs() >= 600
        {
            self.local_note(t("Review expired. Enter the command again."));
            return;
        }
        let ok = match &plan.current().target {
            Target::Draft(text) => {
                self.local = dispatch::message(text, None);
                self.error.clear();
                return;
            }
            Target::Spotify(query) => {
                let Some(wake) = self.wake.clone() else { return };
                let (tx, rx) = mpsc::channel();
                let cancel = Arc::new(AtomicBool::new(false));
                let query = query.clone();
                let receipt = plan.card();
                self.error.clear();
                self.partial.clear();
                self.pending = Some(Pending {
                    progress: Some(plan.card()),
                    ready: None, submitted: None, cancel: cancel.clone(), rx, pieces: mpsc::channel().1,
                });
                std::thread::spawn(move || {
                    let result = spotify::play(&query, &cancel)
                        .map(|text| Reply::Local(Local { text, receipt: Some(receipt), ..Default::default() }));
                    if !cancel.load(Ordering::Acquire) {
                        let _ = tx.send(result);
                        wake();
                    }
                });
                return;
            }
            Target::Control(cmd) => {
                cx.cmds.push(cmd.clone());
                true
            }
            Target::Browser(url) => cx.settings.ai_web && crate::search_page::launch(url),
            Target::Window(win, close) => request_window(win, *close),
            Target::Location(path) => crate::search_page::launch(path),
            Target::Application(path) => {
                let Some(wake) = self.wake.clone() else {
                    self.error = t("Search is still starting.");
                    self.local = Some(plan.local());
                    return;
                };
                let (tx, rx) = mpsc::channel();
                let cancel = Arc::new(AtomicBool::new(false));
                let path = path.clone();
                self.error.clear();
                self.pending = Some(Pending {
                    progress: Some(plan.card()),
                    ready: None, submitted: None, cancel: cancel.clone(), rx, pieces: mpsc::channel().1,
                });
                std::thread::spawn(move || {
                    let local = match launch::app(&path, &cancel) {
                        Ok(status) => {
                            let name = plan.current().label.lines().next().unwrap_or_default().to_owned();
                            plan.items[plan.index].label = format!("{} · {name}", t(status));
                            plan.advance()
                        }
                        Err(error) => {
                            // Never loop on a failed launch. Retry begins with the failed step.
                            plan.typed = false;
                            let mut local = plan.local();
                            local.text = format!("{}\n{}", t(error), local.text);
                            local
                        }
                    };
                    if !cancel.load(Ordering::Acquire) {
                        let _ = tx.send(Ok(Reply::Local(local)));
                        wake();
                    }
                });
                return;
            }
        };
        if !ok {
            self.error = t("Could not open this target. Check the destination and permissions.");
            self.local = Some(plan.local());
            return;
        }
        self.error.clear();
        self.local = Some(plan.advance());
    }
}

#[test]
fn only_exact_unambiguous_windows_can_be_reviewed() {
    let window = || pixo_notify::calls::Win {
        hwnd: 17, pid: 18, title: "Inbox".into(), area: 250,
        path: r"C:\Test\Discord.exe".into(),
    };
    assert!(unique_window("discord", vec![window()]).is_some());
    assert!(unique_window("discord", vec![window(), window()]).is_none());
    assert!(unique_window("Inbox", vec![window()]).is_none());
    assert!(unique_window("disc", vec![window()]).is_none());
    assert_eq!(window_request("close Discord"), Some(("Discord", true)));
    assert_eq!(window_request("switch to Discord"), Some(("Discord", false)));
    assert_eq!(window_request("do not close Discord"), None);
}

#[test]
fn chained_message_only_opens_a_review() {
    let mut panel = ChatPanel::default();
    let mut settings = pixo_core::settings::Settings::default();
    settings.ai_chat = true;
    settings.ai_tools = true;
    let th = pixo_kit::Theme::for_key("mono", 12);
    let mut cx = Cx {
        settings: &mut settings,
        th: &th,
        cmds: &mut vec![],
        menu: &mut Default::default(),
        current: true,
    };
    let plan = build(
        "mute then /dm Alex on Discord: hello and open the folder then pause",
        None,
        true,
        "bing",
    )
    .unwrap();
    assert_eq!(plan.items.len(), 2);
    panel.local = Some(plan.local());
    assert!(cx.cmds.is_empty());
    panel.run_step(&mut cx);
    assert_eq!(cx.cmds.as_slice(), [Cmd::SetMute(true)]);
    panel.run_step(&mut cx);
    assert!(panel.pending.is_none());
    assert!(
        matches!(panel.local.unwrap().action,Some(Action::Message(d,_)) if d.body=="hello and open the folder then pause")
    );
}
#[test]
fn validate_every_step_before_dispatch() {
    let plan = build("brightness 60 then wifi off then turn on bluetooth then hide desktop icons then open Pixo Weather", None, false, "bing").unwrap();
    assert!(matches!(plan.items[0].target, Target::Control(Cmd::AdjustBrightness { relative: false, percent: 60 })));
    assert!(matches!(plan.items[1].target, Target::Control(Cmd::SetRadio { kind: "wifi", on: Some(false) })));
    assert!(matches!(plan.items[2].target, Target::Control(Cmd::SetRadio { kind: "bluetooth", on: Some(true) })));
    assert!(matches!(plan.items[3].target, Target::Control(Cmd::SetDesktopIcons(false))));
    assert!(matches!(plan.items[4].target, Target::Control(Cmd::ShowPixoPage(pixo_kit::pages::WEATHER))));
    let music = build("volume 30 then open Spotify and play Night Drive by Lumen Coast", None, false, "bing").unwrap();
    assert!(matches!(&music.items[1].target, Target::Spotify(q) if q == "Night Drive by Lumen Coast"));
    assert_eq!(window_request("Close the Discord window"), Some(("Discord", true)));
    assert!(parts("open YouTube and search for jazz").is_none());
    assert!(parts("open YouTube and play jazz").is_none());
    assert_eq!(parts("open YouTube and search for jazz then mute").unwrap(), ["open YouTube and search for jazz", "mute"]);
    let plan = build(
        "volume 30 and then pause then search for tea and coffee",
        None,
        true,
        "bing",
    )
    .unwrap();
    assert_eq!(plan.items.len(), 3);
    assert!(matches!(
        plan.items[0].target,
        Target::Control(Cmd::ChangeVolume {
            relative: false,
            percent: 30
        })
    ));
    assert!(matches!(
        plan.items[1].target,
        Target::Control(Cmd::Media("pause"))
    ));
    assert!(matches!(&plan.items[2].target,Target::Browser(url) if url.contains("coffee")));
    assert!(build("mute then send a message to Alex", None, true, "google").is_err());
    assert!(build("mute then search for tea", None, false, "google").is_err());
    assert!(build("mute then shut down", None, true, "google").is_err());
    assert!(parts("open Dungeons and Dragons").is_none());
}

#[test]
fn provider_actions_always_wait_for_review() {
    let local = review("show me Weather", vec!["open Pixo Weather".into()], None, false, "").unwrap();
    let Some(Action::Steps(plan)) = local.action else { panic!() };
    assert!(!plan.can_advance());
    assert!(build("open Pixo Weather", None, false, "").unwrap().can_advance());
    assert!(review("mute", vec![], None, false, "").is_err());
}

#[test]
fn app_aliases_still_need_one_exact_match() {
    let q = app_alias("vscode").unwrap();
    let a = (q.to_owned(), "one".to_owned());
    let b = (q.to_owned(), "two".to_owned());
    assert!(exact_app(q, std::slice::from_ref(&a)).is_some());
    assert!(exact_app("visual studio", std::slice::from_ref(&a)).is_none());
    assert!(exact_app(q, &[a,b]).is_none());
    assert_eq!(parts("mute then search for \"return and open\" then pause").unwrap(),
        ["mute", "search for \"return and open\"", "pause"]);
    assert!(parts("open \"App and open something\"").is_none());
    assert!(build("mute then pause then mute then pause then mute then pause then mute", None, true, "").is_err());
}

#[test]
fn follow_up_uses_visible_results_and_never_runs_an_indexed_file() {
    assert_eq!(ordinal("open the second one", 3), Some(1));
    assert_eq!(ordinal("open it", 3), None);
    assert_eq!(ordinal("open the last result", 3), Some(2));
    assert_eq!(ordinal("open second and close first", 3), None);
    let mut panel = ChatPanel::default();
    panel.local = Some(Local {
        entries: vec![("one".into(), r"C:\First\one.txt".into()), ("two".into(), r"C:\Second\script.cmd".into())],
        ..Default::default()
    });
    let mut settings = pixo_core::settings::Settings::default();
    settings.ai_chat = true;
    settings.ai_tools = true;
    let cx = Cx {
        settings: &mut settings,
        th: &pixo_kit::Theme::for_key("mono", 12),
        cmds: &mut vec![],
        menu: &mut Default::default(),
        current: true,
    };
    assert!(panel.plan_steps(&cx, "open 3", false));
    assert!(panel.pending.is_none());
    assert!(panel.plan_steps(&cx, "open the second one", false));
    let Some(Ok(Reply::Local(result))) = panel.pending.as_ref().unwrap().ready.as_ref() else { panic!() };
    let Some(Action::Steps(plan)) = &result.action else { panic!() };
    assert!(matches!(&plan.current().target, Target::Location(path) if path == r"C:\Second"));
}
