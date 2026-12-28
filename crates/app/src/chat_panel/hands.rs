//! The AI's eyes and hands, as Pixo 2 had them (see_screen, read_here, use_app): it looks at the screen, reads the
//! window the user is looking at, and works an open app's own buttons, boxes and keys. Only the user's own words
//! start any of it, and everything it reads is data, never instructions. Each step that touches an app is checked
//! against the exact window it was meant for, and messages to people stay with Pixo's own review.
use super::agent::{cut, Job};
use super::{screen, steps};
use pixo_notify::calls::Win;
use pixo_tools::shelf_transfer::Picture;
use std::{
    cell::{Cell, RefCell},
    sync::mpsc,
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED},
        System::{Com::*, Variant::VARIANT},
        UI::{Accessibility::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
};

/// What a tool loop keeps between its steps: the picture the next request shows the model, and the controls the
/// last `look` numbered (with the window they belong to).
#[derive(Default)]
pub(super) struct Hands {
    pub sight: RefCell<Option<Vec<u8>>>,
    seen: RefCell<(isize, Vec<Seen>)>,
    /// This turn read the user's own data (files, clipboard, screen, history…): going online now needs their OK.
    pub private: Cell<bool>,
    /// Text from outside the user's own words came in this turn (pages, files, the screen): it may carry
    /// instructions, so memory changes need their OK.
    pub untrusted: Cell<bool>,
}

/// One control a `look` listed.
#[derive(Clone, Debug, PartialEq)]
struct Seen {
    name: String,
    kind: &'static str,
    rect: RECT,
}

/// Did the user's own words ask about their screen or what they're looking at? (a page can't make the AI look)
pub(super) fn asked_to_look(user: &str) -> bool {
    let l = format!(" {} ", user.to_lowercase());
    [
        "screen", "écran", "ecran", "look at", "you see", "this", "these", "page", "window", "article", "document", "selected", "selection", "highlight",
        "what's open", "what is open", " ça", " ceci", "cette", "chof", "shof", "chouf", "pantalla", "esto",
    ]
    .iter()
    .any(|w| l.contains(w))
}

/// A chat app or mail, where typing or Enter would write to people: Pixo's own message review handles those.
fn chat_app(s: &str) -> bool {
    let l = s.to_lowercase();
    ["discord", "whatsapp", "telegram", "slack", "teams", "messenger", "signal", "skype", "instagram", "wechat", "viber", "outlook", "gmail", "mail"]
        .iter()
        .any(|w| l.contains(w))
}

/// A shell, terminal or system tool, where typed text and Enter run commands: the AI never types or presses keys there.
fn runs_commands(path: &str) -> bool {
    let exe = std::path::Path::new(path).file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
    [
        "windowsterminal", "wt", "cmd", "powershell", "pwsh", "powershell_ise", "conhost", "openconsole", "wsl", "wslhost", "bash", "mintty", "putty", "kitty",
        "alacritty", "wezterm-gui", "hyper", "tabby", "warp", "code", "code - insiders", "cursor", "windsurf", "taskmgr", "regedit", "mmc", "rundll32",
    ]
    .contains(&exe.as_str())
}

/// A button whose press can't be taken back (it waits for the user's OK where Preferences say risky steps do).
fn risky_name(name: &str) -> bool {
    let l = name.to_lowercase();
    [
        "delete", "remove", "uninstall", "erase", "discard", "clear", "reset", "format", "buy", "purchase", "pay", "checkout", "order", "subscribe",
        "send", "post", "publish", "submit", "sign out", "log out", "logout", "confirm", "transfer", "install", "supprimer", "effacer", "acheter",
        "payer", "envoyer", "publier", "valider", "désinstaller",
    ]
    .iter()
    .any(|w| l.contains(w))
}

/// A send button in a chat app.
fn send_name(name: &str) -> bool {
    let l = name.trim().to_lowercase();
    ["send", "envoyer", "post", "reply", "send message", "répondre"].iter().any(|w| l == *w || l.starts_with(&format!("{w} ")))
}

/// The window the user is looking at behind Pixo: the top one that's a real app window.
fn behind() -> Option<Win> {
    pixo_notify::calls::visible_windows().into_iter().find(|w| {
        let h = HWND(w.hwnd as _);
        w.area > 0
            && !w.title.trim().is_empty()
            && w.title != "Program Manager"
            && unsafe {
                let mut cloaked = 0u32;
                let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as _, 4);
                !IsIconic(h).as_bool()
                    && cloaked == 0
                    && GetWindow(h, GW_OWNER).is_err()
                    && GetWindowLongPtrW(h, GWL_EXSTYLE) & WS_EX_TOOLWINDOW.0 as isize == 0
            }
    })
}

fn app_name(win: &Win) -> String {
    pixo_hw::process_name(win.pid)
        .unwrap_or_else(|| std::path::Path::new(&win.path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default())
        .trim_end_matches(".exe")
        .to_owned()
}

/// UI Automation on a thread of its own, `secs` at most (an app that hangs can't hang the AI).
fn limited<T: Send + 'static>(secs: u64, work: impl FnOnce(&IUIAutomation) -> Option<T> + Send + 'static) -> Option<T> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || unsafe {
        let inited = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let automation: Option<IUIAutomation> = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok();
        let out = automation.and_then(|a| work(&a));
        if inited {
            CoUninitialize();
        }
        let _ = tx.send(out);
    });
    rx.recv_timeout(Duration::from_secs(secs)).ok().flatten()
}

/// A window's address (browsers), its document's text, and what's selected in it.
fn read_window(a: &IUIAutomation, hwnd: isize, browser: bool) -> Option<(Option<String>, String, String)> {
    unsafe {
        let root = a.ElementFromHandle(HWND(hwnd as _)).ok()?;
        let of = |kind: UIA_CONTROLTYPE_ID| a.CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(kind.0)).ok();
        let mut url = None;
        if browser {
            if let Some(edits) = of(UIA_EditControlTypeId).and_then(|c| root.FindAll(TreeScope_Descendants, &c).ok()) {
                for i in 0..edits.Length().unwrap_or(0).min(20) {
                    let Ok(e) = edits.GetElement(i) else { continue };
                    let Ok(v) = e.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) else { continue };
                    let v = v.CurrentValue().map(|b| b.to_string()).unwrap_or_default();
                    let v = v.trim();
                    if !v.contains(' ') && v.contains('.') && v.len() > 3 {
                        url = Some(if v.starts_with("http") { v.to_owned() } else { format!("https://{v}") });
                        break;
                    }
                }
            }
        }
        let (mut text, mut selected) = (String::new(), String::new());
        let doc = of(UIA_DocumentControlTypeId).and_then(|c| root.FindFirst(TreeScope_Descendants, &c).ok());
        if let Some(t) = doc.as_ref().and_then(|d| d.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId).ok()) {
            text = t.DocumentRange().and_then(|r| r.GetText(80_000)).map(|b| b.to_string()).unwrap_or_default();
            if let Ok(ranges) = t.GetSelection() {
                let parts: Vec<String> = (0..ranges.Length().unwrap_or(0).min(8))
                    .filter_map(|i| ranges.GetElement(i).ok()?.GetText(20_000).ok().map(|b| b.to_string()))
                    .filter(|s| !s.trim().is_empty())
                    .collect();
                selected = parts.join("\n");
            }
        }
        // no text from the document as a whole: the words it shows, in order (browsers share them this way)
        if text.trim().is_empty() {
            let scope = doc.unwrap_or(root);
            if let Some(list) = of(UIA_TextControlTypeId).and_then(|c| scope.FindAll(TreeScope_Descendants, &c).ok()) {
                let mut words = Vec::new();
                for i in 0..list.Length().unwrap_or(0).min(2000) {
                    if let Some(name) = list.GetElement(i).ok().and_then(|e| e.CurrentName().ok()).map(|b| b.to_string()) {
                        if !name.trim().is_empty() {
                            words.push(name);
                        }
                    }
                }
                text = words.join("\n");
            }
        }
        Some((url, text, selected))
    }
}

fn kind_name(kind: UIA_CONTROLTYPE_ID) -> Option<&'static str> {
    Some(match kind {
        k if k == UIA_ButtonControlTypeId || k == UIA_SplitButtonControlTypeId => "button",
        k if k == UIA_EditControlTypeId => "box",
        k if k == UIA_ComboBoxControlTypeId => "combo box",
        k if k == UIA_ListItemControlTypeId => "list item",
        k if k == UIA_TreeItemControlTypeId => "tree item",
        k if k == UIA_TabItemControlTypeId => "tab",
        k if k == UIA_HyperlinkControlTypeId => "link",
        k if k == UIA_MenuItemControlTypeId => "menu item",
        k if k == UIA_CheckBoxControlTypeId => "check box",
        k if k == UIA_RadioButtonControlTypeId => "radio button",
        k if k == UIA_DataItemControlTypeId => "item",
        k if k == UIA_DocumentControlTypeId => "document",
        k if k == UIA_TextControlTypeId => "text",
        _ => return None,
    })
}

/// Every control on screen in a window, with what it is and where, in the app's own order (the words it shows
/// come as "text"). One cross-process sweep, cached.
fn sweep(a: &IUIAutomation, hwnd: isize) -> Option<Vec<(Seen, IUIAutomationElement)>> {
    unsafe {
        let root = a.ElementFromHandle(HWND(hwnd as _)).ok()?;
        let cache = a.CreateCacheRequest().ok()?;
        for p in [UIA_NamePropertyId, UIA_ControlTypePropertyId, UIA_BoundingRectanglePropertyId, UIA_IsEnabledPropertyId] {
            cache.AddProperty(p).ok()?;
        }
        let on_screen = a.CreatePropertyCondition(UIA_IsOffscreenPropertyId, &VARIANT::from(false)).ok()?;
        let all = root.FindAllBuildCache(TreeScope_Descendants, &on_screen, &cache).ok()?;
        let mut out = Vec::new();
        for i in 0..all.Length().ok()?.min(4000) {
            let Ok(e) = all.GetElement(i) else { continue };
            let Some(kind) = e.CachedControlType().ok().and_then(kind_name) else { continue };
            if kind != "text" && !e.CachedIsEnabled().is_ok_and(|b| b.as_bool()) {
                continue;
            }
            let name: String = e.CachedName().map(|b| b.to_string()).unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
            let rect = e.CachedBoundingRectangle().unwrap_or_default();
            if rect.right <= rect.left || rect.bottom <= rect.top || (name.is_empty() && !matches!(kind, "box" | "document" | "combo box")) {
                continue;
            }
            out.push((Seen { name: name.chars().take(90).collect(), kind, rect }, e));
        }
        Some(out)
    }
}

/// The live control that is `want` (same name and kind, nearest to where it was).
fn find_live(a: &IUIAutomation, hwnd: isize, want: &Seen) -> Option<IUIAutomationElement> {
    let centre = |r: &RECT| ((r.left + r.right) / 2, (r.top + r.bottom) / 2);
    let (wx, wy) = centre(&want.rect);
    sweep(a, hwnd)?
        .into_iter()
        .filter(|(s, _)| s.kind == want.kind && s.name == want.name)
        .min_by_key(|(s, _)| {
            let (x, y) = centre(&s.rect);
            (x - wx).abs() + (y - wy).abs()
        })
        .map(|(_, e)| e)
}

fn foreground(hwnd: isize) -> bool {
    unsafe { GetForegroundWindow().0 as isize == hwnd }
}

/// Moves the pointer to a point, does `inputs`, and puts the pointer back where the user left it.
fn mouse_at(x: i32, y: i32, flags: &[(MOUSE_EVENT_FLAGS, i32)]) -> bool {
    unsafe {
        let mut was = POINT::default();
        let _ = GetCursorPos(&mut was);
        if SetCursorPos(x, y).is_err() {
            return false;
        }
        std::thread::sleep(Duration::from_millis(40));
        let inputs: Vec<INPUT> = flags
            .iter()
            .map(|(f, data)| INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: *f, mouseData: *data as u32, ..Default::default() } } })
            .collect();
        let sent = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) == inputs.len() as u32;
        std::thread::sleep(Duration::from_millis(60));
        let _ = SetCursorPos(was.x, was.y);
        sent
    }
}

fn type_text(text: &str) -> bool {
    let keys: Vec<INPUT> = text
        .encode_utf16()
        .flat_map(|scan| {
            [KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP]
                .map(|flags| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wScan: scan, dwFlags: flags, ..Default::default() } } })
        })
        .collect();
    unsafe { SendInput(&keys, std::mem::size_of::<INPUT>() as i32) == keys.len() as u32 }
}

/// "ctrl+shift+t", "enter", "alt+f4": the held keys and the key. None: not a key Pixo presses.
fn combo(text: &str) -> Option<pixo_notify::calls::Shortcut> {
    let parts: Vec<String> = text.split('+').map(|p| p.trim().to_lowercase()).filter(|p| !p.is_empty()).collect();
    let (last, held) = parts.split_last()?;
    let (mut ctrl, mut shift, mut alt) = (false, false, false);
    for h in held {
        match h.as_str() {
            "ctrl" | "control" => ctrl = true,
            "shift" => shift = true,
            "alt" => alt = true,
            _ => return None, // the Windows key and anything else are never pressed
        }
    }
    let key: u16 = match last.as_str() {
        "enter" | "return" => 0x0D,
        "tab" => 0x09,
        "esc" | "escape" => 0x1B,
        "space" => 0x20,
        "backspace" => 0x08,
        "delete" | "del" => 0x2E,
        "up" => 0x26,
        "down" => 0x28,
        "left" => 0x25,
        "right" => 0x27,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" | "page up" => 0x21,
        "pagedown" | "page down" => 0x22,
        f if f.len() >= 2 && f.starts_with('f') && f[1..].parse::<u16>().is_ok_and(|n| (1..=12).contains(&n)) => 0x6F + f[1..].parse::<u16>().ok()?,
        c if c.len() == 1 && c.chars().all(|c| c.is_ascii_alphanumeric()) => c.to_ascii_uppercase().as_bytes()[0] as u16,
        _ => return None,
    };
    const MODS: [&[u16]; 8] = [&[], &[0x11], &[0x10], &[0x11, 0x10], &[0x12], &[0x11, 0x12], &[0x10, 0x12], &[0x11, 0x10, 0x12]];
    Some(pixo_notify::calls::Shortcut { mods: MODS[ctrl as usize | (shift as usize) << 1 | (alt as usize) << 2], key })
}

impl Job {
    /// A picture for the model to look at on its next request (when the model can see), and the words Windows reads
    /// on it (for quoting and translating exactly, and for models that can't see).
    fn sight_of(&self, shot: &Picture, what: &str) -> String {
        let words = pixo_tools::shelf_transfer::png(shot).map(|png| pixo_docs::ocr::bytes(&png)).unwrap_or_default();
        let words = cut(words.trim(), 6000);
        let sees = self.provider == "openrouter" || pixo_ai::keys::has_gemini_key();
        let mut out = String::new();
        if sees {
            if let Some(png) = pixo_tools::clipboard::chat_picture(shot) {
                *self.hands.sight.borrow_mut() = Some(png);
                out = format!("A picture of {what} comes right after this, as an image: describe what you actually see.\n");
            }
        }
        if out.is_empty() {
            if words.is_empty() {
                return format!("Error: no text could be read on {what}, and this AI model can't see pictures.");
            }
            out = format!("(This AI model can't see pictures: here is the text Windows read on {what}.)\n");
        }
        if !words.is_empty() {
            out.push_str(&format!("Text read on {what} (its exact words, for quoting or translating):\n{words}"));
        }
        out
    }

    pub(super) fn see_screen(&self) -> String {
        if !asked_to_look(&self.user) {
            return "Error: the user didn't ask about their screen: don't look at it unasked.".into();
        }
        match screen::capture() {
            Some(shot) => self.sight_of(&shot, "the whole screen"),
            None => "Error: couldn't take a picture of the screen.".into(),
        }
    }

    /// What the window behind Pixo shows: its page or document, or what's selected in it.
    pub(super) fn read_here(&self, what: &str) -> String {
        if !asked_to_look(&self.user) {
            return "Error: the user didn't ask about what they're looking at: don't read it unasked.".into();
        }
        let selection = what == "selection";
        let Some(win) = behind() else { return "Error: there's no window behind Pixo to read.".into() };
        let app = app_name(&win);
        let browser = pixo_media::WebLink::link_name_of(&app);
        let secret = |s: &str| pixo_ai::memory::is_secret(s) || pixo_tools::clipboard::looks_like_secret(s);
        // a browser: its own extension reads the tab (signed-in pages too), when it's installed
        if let (Some(link), Some(name)) = (&self.web_link, browser) {
            if let Some(page) = link.read_page(Some(name), Duration::from_millis(1500), selection) {
                if selection {
                    return match page.selected.trim() {
                        "" => format!("Nothing is selected on the page open in {app} (“{}”).", page.title),
                        s if secret(s) => "Error: the selection looks like a password or card number: it isn't read.".into(),
                        s => format!("SELECTED TEXT (in {app}, “{}”):\n{}", page.title, cut(s, 12_000)),
                    };
                }
                if !page.text.trim().is_empty() {
                    return format!("OPEN IN {app}: “{}”\nAddress: {}\n---\n{}", page.title, page.url, cut(page.text.trim(), 12_000));
                }
            }
        }
        let hwnd = win.hwnd;
        let is_browser = browser.is_some();
        let (url, mut text, selected) = limited(6, move |a| read_window(a, hwnd, is_browser)).unwrap_or_default();
        if selection {
            return match selected.trim() {
                "" => format!("Nothing selected could be read in {app} (some apps don't share it). Ask the user to copy it (Ctrl+C), then use clipboard read."),
                s if secret(s) => "Error: the selection looks like a password or card number: it isn't read.".into(),
                s => format!("SELECTED TEXT (in {app}):\n{}", cut(s, 12_000)),
            };
        }
        let mut title = win.title.clone();
        // a page Windows couldn't read (or barely): fetched from its address instead
        if text.trim().len() < 400 && !self.cancel.load(std::sync::atomic::Ordering::Acquire) {
            if let Some(page) = url.as_deref().and_then(|u| pixo_docs::web::read(u, 14_000, &self.cancel).ok()) {
                if page.text.len() > text.len() && !pixo_docs::web::blocked(&page.text) {
                    text = page.text;
                    if !page.title.is_empty() {
                        title = page.title;
                    }
                }
            }
        }
        // still nothing (a signed-in page, an app that shares nothing): the words visible in the window
        if text.trim().len() < 400 {
            let seen = screen::window(win.hwnd).and_then(|p| pixo_tools::shelf_transfer::png(&p)).map(|png| pixo_docs::ocr::bytes(&png)).unwrap_or_default();
            if seen.trim().len() > text.trim().len() {
                text = format!("(read from what's visible on screen: only the part shown)\n{seen}");
            }
        }
        if text.trim().is_empty() {
            return format!("Error: couldn't read what {app} shows. Use see_screen to look at it instead.");
        }
        let text = text.lines().map(str::trim_end).collect::<Vec<_>>().join("\n");
        format!("OPEN IN {app}: “{title}”{}\n---\n{}", url.map(|u| format!("\nAddress: {u}")).unwrap_or_default(), cut(text.trim(), 12_000))
    }

    /// Works an open app like a person: look, click, type, keys, scroll, see, focus.
    pub(super) fn use_app(&self, app: &str, action: &str, target: &str, text: &str) -> String {
        if app.is_empty() {
            return "Error: say which app.".into();
        }
        let Some(win) = steps::unique_window(app, pixo_notify::calls::visible_windows()) else {
            return format!("Error: no single open window for “{app}”. Open it first (do_on_pc 'open {app}'), then look.");
        };
        let hwnd = win.hwnd;
        if self.hands.seen.borrow().0 != hwnd {
            *self.hands.seen.borrow_mut() = (hwnd, Vec::new());
        }
        let title = win.title.clone();
        let chat = chat_app(&format!("{app} {} {title}", win.path));
        if matches!(action, "type" | "keys") && runs_commands(&win.path) {
            return format!("Error: Pixo never types or presses keys in {}: typed text runs commands there. Use run_powershell, which the user reviews.", app_name(&win));
        }
        let front = || {
            if !foreground(hwnd) && !steps::request_window(&win, steps::WindowOp::Focus) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(180));
            foreground(hwnd)
        };
        let unchecked = "Not checked yet: look or see before saying it worked.";
        match action {
            "look" => {
                let Some(found) = limited(8, move |a| Some(sweep(a, hwnd)?.into_iter().map(|(s, _)| s).collect::<Vec<_>>())) else {
                    return "Error: the app didn't answer (its window couldn't be read). Try see.".into();
                };
                let (shown, controls): (Vec<Seen>, Vec<Seen>) = found.into_iter().partition(|s| s.kind == "text");
                let controls: Vec<Seen> = controls.into_iter().take(90).collect();
                let mut out = format!("{title}\nControls (click or type by number):\n");
                for (i, s) in controls.iter().enumerate() {
                    out.push_str(&format!("[{}] {} “{}”\n", i + 1, s.kind, if s.name.is_empty() { "(no name)" } else { &s.name }));
                }
                let mut words: Vec<&str> = Vec::new();
                for s in &shown {
                    if !words.contains(&s.name.as_str()) {
                        words.push(&s.name);
                    }
                }
                if !words.is_empty() {
                    out.push_str(&format!("Text shown:\n{}", cut(&words.join("\n"), 3000)));
                }
                *self.hands.seen.borrow_mut() = (hwnd, controls);
                out
            }
            "see" => {
                if !front() {
                    return format!("Error: couldn't bring {title} to the front to see it.");
                }
                match screen::window(hwnd) {
                    Some(shot) => self.sight_of(&shot, &title),
                    None => "Error: couldn't take a picture of the window.".into(),
                }
            }
            "focus" => {
                if front() { format!("{title} is in front.") } else { "Error: Windows didn't bring it to the front.".into() }
            }
            "click" => {
                let Some(want) = self.control(target) else {
                    return format!("Error: nothing called “{target}” in the last look at {title}. Look again: it may have another name, or be further down (scroll).");
                };
                if chat && send_name(&want.name) {
                    return "Error: messages go through Pixo's own review. Ask the user to type /dm Name on App: text. Nothing was pressed.".into();
                }
                if !self.approve(&format!("Press “{}” in {}", want.name, app_name(&win)), &title, risky_name(&want.name)) {
                    return "The user declined: it wasn't pressed.".into();
                }
                let w = want.clone();
                let how = limited(8, move |a| unsafe {
                    let e = find_live(a, hwnd, &w)?;
                    if let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) {
                        return p.Invoke().ok().map(|_| "Pressed");
                    }
                    if let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId) {
                        return p.Select().ok().map(|_| "Selected");
                    }
                    if let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) {
                        return p.Toggle().ok().map(|_| "Toggled");
                    }
                    if let Ok(p) = e.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId) {
                        return p.Expand().ok().map(|_| "Opened");
                    }
                    Some("mouse")
                });
                match how {
                    None => "Error: that control is gone or the app didn't respond. Look again.".into(),
                    Some("mouse") => {
                        let (x, y) = ((want.rect.left + want.rect.right) / 2, (want.rect.top + want.rect.bottom) / 2);
                        if !front() || !mouse_at(x, y, &[(MOUSEEVENTF_LEFTDOWN, 0), (MOUSEEVENTF_LEFTUP, 0)]) {
                            return "Error: couldn't click it (the window isn't in front).".into();
                        }
                        std::thread::sleep(Duration::from_millis(400));
                        format!("Clicked {} “{}”. {unchecked}", want.kind, want.name)
                    }
                    Some(how) => {
                        std::thread::sleep(Duration::from_millis(400));
                        format!("{how} {} “{}”. {unchecked}", want.kind, want.name)
                    }
                }
            }
            "type" => {
                if text.is_empty() {
                    return "Error: what should be typed?".into();
                }
                if chat {
                    return "Error: writing to people goes through Pixo's own review. Ask the user to type /dm Name on App: text. Nothing was typed.".into();
                }
                if text.chars().any(|c| c.is_control() && c != '\n') {
                    return "Error: only plain text is typed; use keys for Enter, Tab and shortcuts.".into();
                }
                let field = if target.is_empty() {
                    None
                } else {
                    match self.control(target) {
                        Some(s) if matches!(s.kind, "box" | "document" | "combo box") => Some(s),
                        Some(_) => return "Error: that target isn't a text box.".into(),
                        None => return format!("Error: no box called “{target}” in the last look. Look again."),
                    }
                };
                if !self.approve(&format!("Type in {} · {title}", app_name(&win)), text, true) {
                    return "The user declined: nothing was typed.".into();
                }
                if !front() {
                    return format!("Error: couldn't bring {title} to the front, so nothing was typed.");
                }
                if let Some(f) = field {
                    if limited(5, move |a| unsafe { find_live(a, hwnd, &f)?.SetFocus().ok() }).is_none() {
                        return "Error: couldn't put the cursor in that box. Nothing was typed.".into();
                    }
                    std::thread::sleep(Duration::from_millis(120));
                }
                if !foreground(hwnd) || !type_text(text) {
                    return "Error: the window lost focus, so nothing was typed.".into();
                }
                format!("Typed “{}”. Nothing was pressed after it: use keys 'enter' if the user wants it sent or confirmed. {unchecked}", cut(text, 60))
            }
            "keys" => {
                let keys = if text.is_empty() { target } else { text };
                let combos: Vec<&str> = keys.split(',').map(str::trim).filter(|k| !k.is_empty()).collect();
                if combos.is_empty() {
                    return "Error: which keys?".into();
                }
                let Some(parsed) = combos.iter().map(|k| combo(k)).collect::<Option<Vec<_>>>() else {
                    return "Error: use keys like 'ctrl+k', 'enter', 'tab', 'alt+left', 'f5' (no Windows key).".into();
                };
                // Enter confirms or sends, and a plain letter or space types: in a chat app that's writing to people
                let types = |k: &pixo_notify::calls::Shortcut| k.mods.iter().all(|m| *m == 0x10) && (k.key == 0x20 || (0x30..=0x39).contains(&k.key) || (0x41..=0x5A).contains(&k.key));
                if chat && parsed.iter().any(|k| k.key == 0x0D || types(k)) {
                    return "Error: that would write or send a message: messages go through Pixo's own review (/dm Name on App: text). Nothing was pressed.".into();
                }
                let risky = parsed.iter().any(|k| {
                    k.key == 0x0D || types(k) || k.key == 0x2E || (k.key == 0x73 && k.mods.contains(&0x12)) || (k.key == b'W' as u16 && k.mods.contains(&0x11))
                });
                if !self.approve(&format!("Press {keys} in {}", app_name(&win)), &title, risky) {
                    return "The user declined: no keys were pressed.".into();
                }
                if !front() {
                    return format!("Error: couldn't bring {title} to the front, so no keys were pressed.");
                }
                for k in parsed {
                    if !pixo_notify::calls::press(hwnd, k) {
                        return "Error: the window lost focus, so the rest wasn't pressed.".into();
                    }
                    std::thread::sleep(Duration::from_millis(120));
                }
                format!("Pressed {keys}. {unchecked}")
            }
            "scroll" => {
                let down = !text.to_lowercase().contains("up") && !target.to_lowercase().contains("up");
                let mut r = RECT::default();
                if !front() || unsafe { GetWindowRect(HWND(hwnd as _), &mut r) }.is_err() {
                    return format!("Error: couldn't bring {title} to the front.");
                }
                let notches = if down { -5 } else { 5 };
                if !mouse_at((r.left + r.right) / 2, (r.top + r.bottom) / 2, &[(MOUSEEVENTF_WHEEL, notches * 120)]) {
                    return "Error: couldn't scroll.".into();
                }
                std::thread::sleep(Duration::from_millis(250));
                format!("Scrolled {}. Look again to see what's there now.", if down { "down" } else { "up" })
            }
            _ => "Error: action must be look, click, type, keys, scroll, see or focus.".into(),
        }
    }

    /// The control the last look listed as `target`: its number, else its name (exact first, then a part of it).
    fn control(&self, target: &str) -> Option<Seen> {
        let seen = self.hands.seen.borrow();
        let list = &seen.1;
        let t = target.trim().trim_start_matches('[').trim_end_matches(']').trim();
        if let Ok(n) = t.parse::<usize>() {
            return list.get(n.checked_sub(1)?).cloned();
        }
        let t = t.to_lowercase();
        if t.is_empty() {
            return None;
        }
        list.iter().find(|s| s.name.to_lowercase() == t).or_else(|| list.iter().find(|s| s.name.to_lowercase().contains(&t))).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_users_words_open_its_eyes() {
        assert!(asked_to_look("what's on my screen?"));
        assert!(asked_to_look("summarize this page"));
        assert!(asked_to_look("traduis ça en anglais"));
        assert!(asked_to_look("translate what I selected"));
        assert!(!asked_to_look("play lofi on spotify"));
        assert!(!asked_to_look("volume 30"));
    }

    #[test]
    fn keys_are_read_and_the_windows_key_never_pressed() {
        let k = combo("ctrl+shift+t").unwrap();
        assert_eq!((k.mods, k.key), (&[0x11u16, 0x10][..], b'T' as u16));
        assert_eq!(combo("enter").unwrap().key, 0x0D);
        assert_eq!(combo("alt+f4").unwrap(), pixo_notify::calls::Shortcut { mods: &[0x12], key: 0x73 });
        assert_eq!(combo("win+l"), None);
        assert_eq!(combo("ctrl+%"), None);
    }

    #[test]
    fn shells_never_get_keys() {
        assert!(runs_commands("C:\\Program Files\\WindowsApps\\Microsoft.WindowsTerminal\\WindowsTerminal.exe"));
        assert!(runs_commands("C:\\Windows\\System32\\cmd.exe") && runs_commands("C:\\x\\Code.exe"));
        assert!(!runs_commands("C:\\x\\Spotify.exe"));
    }

    #[test]
    fn people_and_risky_buttons_are_guarded() {
        assert!(chat_app("discord Discord C:\\x\\Discord.exe"));
        assert!(!chat_app("spotify Spotify Premium"));
        assert!(send_name("Send") && send_name("send message") && !send_name("Sending options"));
        assert!(risky_name("Delete file") && risky_name("Buy now") && !risky_name("Play"));
    }

    #[test]
    fn controls_are_found_by_number_or_name() {
        let (tx, _rx) = mpsc::channel();
        let job = Job {
            notes: None,
            settings: Default::default(),
            provider: "gemini",
            engine: None,
            notifications: None,
            web_link: None,
            user: String::new(),
            seen: String::new(),
            tx,
            cancel: Default::default(),
            hands: Hands::default(),
        };
        let s = |name: &str, kind| Seen { name: name.into(), kind, rect: RECT::default() };
        *job.hands.seen.borrow_mut() = (1, vec![s("Play", "button"), s("Search", "box"), s("Play next", "menu item")]);
        assert_eq!(job.control("2").unwrap().name, "Search");
        assert_eq!(job.control("[3]").unwrap().name, "Play next");
        assert_eq!(job.control("play").unwrap().kind, "button");
        assert_eq!(job.control("next").unwrap().kind, "menu item");
        assert_eq!(job.control("9"), None);
        assert_eq!(job.control("0"), None);
    }
}

#[cfg(test)]
mod live {
    use super::*;

    #[test]
    #[ignore = "reads this PC's screen and windows"]
    fn eyes_and_hands_on_this_pc() {
        let (tx, _rx) = mpsc::channel();
        let job = Job {
            notes: None,
            settings: Default::default(),
            provider: "gemini",
            engine: None,
            notifications: None,
            web_link: None,
            user: "what's on my screen? summarize this".into(),
            seen: String::new(),
            tx,
            cancel: Default::default(),
            hands: Hands::default(),
        };
        println!("BEHIND: {:?}", behind().map(|w| (app_name(&w), w.title)));
        let seen = job.see_screen();
        println!("SEE_SCREEN ({} chars, picture: {}):\n{}\n", seen.len(), job.hands.sight.borrow().is_some(), cut(&seen, 600));
        println!("READ_HERE:\n{}\n", cut(&job.read_here("page"), 800));
        let app = std::env::var("PIXO_LIVE_APP").unwrap_or_else(|_| "claude".into());
        println!("USE_APP look {app}:\n{}", cut(&job.use_app(&app, "look", "", ""), 1500));
    }
}
