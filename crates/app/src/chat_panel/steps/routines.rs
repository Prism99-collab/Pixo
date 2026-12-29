//! Routines store the user's words locally. Resolve destinations afresh on
//! every invocation. Never use model output, scripts or arbitrary executable paths.
use super::*;
use pixo_core::store;
use std::collections::BTreeMap;

const FILE: &str = "routines.json";
const HELP: &str =
    "/routine Work = volume 30 then open Pixo Hardware\n/run Work   ·   /forget Work";
type Book = BTreeMap<String, String>;

fn name(s: &str) -> Result<String, String> {
    let s = s.trim();
    if dispatch::contains_key(s) || pixo_ai::memory::is_secret(s) {
        return Err(t("Choose a name without keys or passwords."));
    }
    if s.is_empty()
        || s.chars().count() > 36
        || !s.chars().all(|c| c.is_alphanumeric() || " _-".contains(c))
    {
        return Err(t("Use a short name with letters, numbers or spaces."));
    }
    Ok(s.to_lowercase())
}

fn validate(
    input: &str,
    engine: Option<&pixo_search::engine::SearchEngine>,
    web: bool,
    provider: &str,
) -> Result<Plan, String> {
    if input.is_empty()
        || input.len() > 1024
        || input.chars().any(char::is_control)
        || dispatch::contains_key(input)
        || pixo_ai::memory::is_secret(input)
    {
        return Err(t("Use a short command without passwords or keys."));
    }
    let mut plan = build(input, engine, web, provider)?;
    if plan.items.is_empty()
        || plan.items.iter().any(|s| {
            matches!(
                s.target,
                Target::Draft(_) | Target::Window(_, WindowOp::Close)
            )
        })
    {
        return Err(t("Messages and closing apps need separate commands."));
    }
    plan.typed = false;
    Ok(plan)
}

fn routine(
    file: &str,
    query: &str,
    engine: Option<&pixo_search::engine::SearchEngine>,
    web: bool,
    provider: &str,
    cancel: &AtomicBool,
) -> Result<Local, String> {
    static WRITE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = WRITE.lock().unwrap_or_else(|e| e.into_inner());
    let mut book = store::load::<Book>(file).unwrap_or_default();
    let (verb, arg) = query.split_once(' ').unwrap_or((query, ""));
    let arg = arg.trim();
    let text = match verb {
        "/routine" if arg.is_empty() => {
            return Ok(Local {
                text: if book.is_empty() {
                    format!("{}\n\n{HELP}", t("Save a set of actions on this PC."))
                } else {
                    t("Select a name to edit its steps.")
                },
                routines: Some(book.into_iter().take(32).collect()),
                ..Default::default()
            });
        }
        "/routine" if arg.contains('=') => {
            let (key, steps) = arg.split_once('=').unwrap();
            let key = name(key)?;
            let steps = steps.trim();
            if !book.contains_key(&key) && book.len() >= 32 {
                return Err(t("Remove a routine before adding another."));
            }
            validate(steps, engine, web, provider)?;
            book.insert(key.clone(), steps.to_string());
            if cancel.load(Ordering::Acquire) || !store::save(file, &book) {
                return Err(t("Routine was not saved."));
            }
            format!("Saved on this PC · {key}\n{steps}\n\n/run {key}")
        }
        "/forget" => {
            let key = name(arg)?;
            if book.remove(&key).is_none() {
                return Err(t("No routine with that name."));
            }
            if cancel.load(Ordering::Acquire) || !store::save(file, &book) {
                return Err(t("Could not remove the routine."));
            }
            format!("Removed routine · {key}")
        }
        _ => {
            let key = name(arg)?;
            let steps = book
                .get(&key)
                .ok_or_else(|| format!("No routine named {key}.\n{HELP}"))?;
            return validate(steps, engine, web, provider).map(Plan::local);
        }
    };
    Ok(Local {
        text,
        ..Default::default()
    })
}

fn apps() -> Local {
    let mut names = BTreeMap::<String, usize>::new();
    for w in pixo_notify::calls::visible_windows() {
        if w.title.trim().is_empty() || w.area == 0 {
            continue;
        }
        if let Some(exe) = std::path::Path::new(&w.path)
            .file_stem()
            .and_then(|s| s.to_str())
        {
            *names.entry(exe.to_lowercase()).or_default() += 1;
        }
    }
    let mut text = format!("{} apps with visible windows", names.len());
    for (app, n) in names {
        text.push_str(&format!("\n{app}  ·  {n}"));
    }
    text.push_str("\n\nTry “switch to” followed by an app name.");
    Local {
        text,
        ..Default::default()
    }
}

fn follow_up(op: WindowOp, path: &str) -> Result<Local, String> {
    let mut found = pixo_notify::calls::visible_windows()
        .into_iter()
        .filter(|w| w.area > 0 && !w.title.trim().is_empty() && w.path.eq_ignore_ascii_case(path));
    let Some(w) = found.next().filter(|_| found.next().is_none()) else {
        return Err(t("I need one matching window. Name the app to try again."));
    };
    let step = Step {
        label: format!("{}\n{}\n{}", t(op.label()), w.title, w.path),
        target: Target::Window(w, op),
    };
    Ok(Plan {
        items: vec![step],
        original: String::new(),
        index: 0,
        started: Instant::now(),
        typed: false,
    }
    .local())
}

fn normalize(text: &str) -> Option<String> {
    let q = dispatch::direct(text);
    let q = if q.contains('=') {
        q
    } else {
        q.trim_end_matches(['?', '!'])
    };
    if let Some((cmd, arg)) = q.split_once(char::is_whitespace) {
        if matches!(
            cmd.to_ascii_lowercase().as_str(),
            "/routine" | "/forget" | "/run"
        ) {
            return Some(format!("{} {}", cmd.to_ascii_lowercase(), arg.trim()));
        }
    }
    let lower = q.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "/apps"
            | "what apps are open"
            | "which apps are open"
            | "show open apps"
            | "list open apps"
    ) {
        return Some("/apps".into());
    }
    if matches!(
        lower.as_str(),
        "my routines" | "list routines" | "/routines"
    ) {
        return Some("/routine".into());
    }
    for (prefix, verb) in [
        ("run my routine ", "/run"),
        ("run routine ", "/run"),
        ("start routine ", "/run"),
        ("save routine ", "/routine"),
        ("delete routine ", "/forget"),
    ] {
        if lower.starts_with(prefix) {
            return Some(format!("{verb} {}", &q[prefix.len()..]));
        }
    }
    matches!(lower.as_str(), "/routine" | "/forget" | "/run").then_some(lower)
}

impl ChatPanel {
    pub(crate) fn preview_routines(&mut self) {
        self.local = Some(Local {
            text: t("Select a name to edit its steps."),
            routines: Some(vec![
                ("Writing".into(), "volume 25 then open Pixo Search".into()),
                ("Studio".into(), "open Spotify then volume 45".into()),
            ]),
            ..Default::default()
        });
    }
    pub(in crate::chat_panel) fn personal(&mut self, cx: &Cx, text: &str, retry: bool) -> bool {
        let command = normalize(text);
        let follow = window_request(dispatch::direct(text)).filter(|(app, _)| {
            matches!(
                app.to_ascii_lowercase().as_str(),
                "it" | "that app" | "that" | "that window" | "the same app"
            )
        });
        if command.is_none() && follow.is_none() {
            return false;
        }
        if retry
            || !cx.current
            || !cx.settings.ai_tools
            || !cx.settings.ai_chat
            || self.reviewing_message()
        {
            self.error = t("Finish the current review and enable AI tools to use local commands.");
            return true;
        }
        let Some(wake) = self.wake.clone() else {
            return true;
        };
        let path = self
            .local
            .as_ref()
            .and_then(|l| l.last_app.as_ref())
            .filter(|(_, when)| when.elapsed().as_secs() < 300)
            .map(|(path, _)| path.clone());
        let op = follow.map(|v| v.1);
        let engine = self.engine.clone();
        let web = cx.settings.ai_web;
        let provider = cx.settings.ai_search_engine.clone();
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
        self.local = None;
        self.error.clear();
        self.dock.sheet = Sheet::None;
        std::thread::spawn(move || {
            let result = match (command.as_deref(), op, path) {
                (Some("/apps"), _, _) => Ok(apps()),
                (Some(q), _, _) => routine(FILE, q, engine.as_deref(), web, &provider, &cancel),
                (_, Some(op), Some(path)) => follow_up(op, &path),
                _ => Err(t("Which app? Try “minimize Spotify” or /apps.")),
            };
            if !cancel.load(Ordering::Acquire) {
                let _ = tx.send(result.map(Reply::Local));
                wake();
            }
        });
        true
    }
}

#[test]
fn routine_roundtrip_never_executes_during_review() {
    if !pixo_core::paths::is_test_copy() {
        return;
    }
    let file = format!("routine-test-{}.json", std::process::id());
    let call = |q| routine(&file, q, None, false, "", &AtomicBool::new(false));
    assert!(call("/routine Work = volume 30 then open Pixo Hardware").is_ok());
    let list = call("/routine").unwrap().routines.unwrap();
    assert_eq!(list.len(), 1);
    let Some(Action::Steps(plan)) = call("/run WORK").unwrap().action else {
        panic!("expected step review")
    };
    assert!(!plan.can_advance());
    assert_eq!(plan.items.len(), 2);
    assert!(call("/forget work").is_ok());
    assert!(call("/run work").is_err());
    let path = pixo_core::paths::data(&file);
    store::delete_backup(&path);
    std::fs::remove_file(path).unwrap();
}
#[test]
fn explicit_local_routines_only() {
    assert_eq!(
        normalize("please run my routine Editing").as_deref(),
        Some("/run Editing")
    );
    assert_eq!(
        normalize("/routine Work = volume 30 then open Pixo Hardware").as_deref(),
        Some("/routine Work = volume 30 then open Pixo Hardware")
    );
    assert_eq!(normalize("what apps are open?").as_deref(), Some("/apps"));
    assert_eq!(normalize("open spotify"), None);
    assert!(name("../private").is_err());
    assert!(validate("send a DM to Sam", None, false, "").is_err());
    let p = validate("volume 30 then open Pixo Hardware", None, false, "").unwrap();
    assert_eq!(p.items.len(), 2);
    assert!(!p.can_advance());
}
