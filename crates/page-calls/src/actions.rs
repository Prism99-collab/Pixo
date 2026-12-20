//! Window discovery and UI Automation can block in another process. Never run them on the render thread.
use super::*;
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::HWND,
        UI::{
            Shell::ShellExecuteW,
            WindowsAndMessaging::{
                GetForegroundWindow, IsIconic, SetForegroundWindow, ShowWindowAsync, SW_RESTORE,
                SW_SHOWNORMAL,
            },
        },
    },
};
pub fn launch(target: String) {
    std::thread::spawn(move || unsafe {
        let w: Vec<u16> = target.encode_utf16().chain([0]).collect();
        ShellExecuteW(
            None,
            PCWSTR::null(),
            PCWSTR(w.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    });
}
pub fn system(key: u16) {
    let window = unsafe { GetForegroundWindow() }.0 as isize;
    calls::press(
        window,
        calls::Shortcut {
            mods: &[0x5b, 0x10],
            key,
        },
    );
}
impl CallsPage {
    pub(super) fn action(&mut self, act: Act, shortcuts: bool) {
        self.dispatch(act, shortcuts, None)
    }
    pub(super) fn dispatch(&mut self, act: Act, shortcuts: bool, line: Option<String>) {
        self.run_action(Some(act), shortcuts, line)
    }
    // Returning to a call uses the same guarded lookup, without a keystroke.
    pub(super) fn run_action(
        &mut self,
        action: Option<Act>,
        shortcuts: bool,
        line: Option<String>,
    ) {
        if self.job.is_some() {
            return;
        }
        let Some(v) = &self.svc else { return };
        let Some(n) = v.notify.clone() else { return };
        let ringing = matches!(action, Some(Act::Answer | Act::Decline));
        let (key, name, start) = if ringing {
            let Some((app, who)) = self.ring.clone() else {
                return;
            };
            (app, who, 0)
        } else {
            let Some(a) = self.active.clone() else { return };
            a
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let wake = v.wake.clone();
        self.job = Some(rx);
        std::thread::spawn(move || {
            let current = || {
                n.calls(|c, _| {
                    if ringing {
                        c.ring() == Some((key.as_str(), name.as_str()))
                    } else {
                        c.call()
                            .is_some_and(|a| a.key == key && a.started_ms == start)
                    }
                })
            };
            let all = calls::visible_windows();
            let windows = if ringing {
                let path = n.calls(|c, _| c.ring_path().map(str::to_owned));
                calls::ring_windows(&all, path.as_deref(), &key)
            } else {
                calls::call_windows(
                    &all,
                    &key,
                    key.contains('\\').then_some(key.as_str()),
                    calls::is_browser(&key),
                )
            };
            let app = calls::app_of(&key, "");
            let perform = || {
                if !current() {
                    return "Call changed";
                }
                if line.is_some() && windows.len() != 1 {
                    return "Select a single window first";
                }
                let Some(&w) = windows.first() else {
                    return "Open the call window first";
                };
                let Some(act) = action else {
                    let window = HWND(w as _);
                    unsafe {
                        if IsIconic(window).as_bool() {
                            let _ = ShowWindowAsync(window, SW_RESTORE);
                        }
                        return if SetForegroundWindow(window).as_bool() {
                            "Back to call"
                        } else {
                            "Open the call window first"
                        };
                    }
                };
                let done = match act {
                    Act::Answer => calls::answer(&windows, 2, true).is_some(),
                    Act::Decline => calls::decline(&windows, 2).is_some(),
                    Act::HangUp if !shortcuts || calls::shortcut(app, act).is_none() => {
                        calls::leave(&windows, &current).is_some()
                    }
                    _ => false,
                };
                if !done {
                    if act == Act::HangUp && !shortcuts {
                        return "Check the call window";
                    }
                    if !current() {
                        return "Call changed";
                    }
                    unsafe {
                        let _ = SetForegroundWindow(HWND(w as _));
                    }
                    if !shortcuts {
                        return "Use the call window";
                    }
                    if app == Some("meet")
                        && !all
                            .iter()
                            .any(|a| a.hwnd == w && a.title.to_lowercase().contains("meet"))
                    {
                        return "Open the Meet tab first";
                    }
                    let Some(k) = calls::shortcut(app, act) else {
                        return "Use the call window";
                    };
                    if !current() || !calls::press(w, k) {
                        return "Open the call window first";
                    }
                }
                if ringing && current() {
                    n.calls(|c, at| {
                        if act == Act::Answer {
                            c.answered(at)
                        } else {
                            c.declined(at)
                        }
                    });
                }
                "Action sent"
            };
            let outcome = perform();
            let outcome = match line {
                Some(text) if current() && outcome == "Action sent" && windows.len() == 1 => {
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    windows
                        .first()
                        .and_then(|w| all.iter().find(|a| a.hwnd == *w))
                        .and_then(|win| compose(win, &text, &current))
                        .unwrap_or("Chat not verified · use Copy")
                }
                Some(_) => "Chat not verified · use Copy",
                None => outcome,
            };
            let _ = tx.send(outcome);
            wake();
        });
    }
}

// A new foreground window, stale call, pre-existing draft, or ambiguous editor must
// never receive a message. Unsupported chat controls keep the draft in Pixo.
fn compose(win: &calls::Win, text: &str, current: &dyn Fn() -> bool) -> Option<&'static str> {
    use windows::Win32::{System::Com::*, UI::Accessibility::*};
    let ready = || {
        current()
            && unsafe { GetForegroundWindow() }.0 as isize == win.hwnd
            && calls::visible_windows()
                .iter()
                .any(|w| w.hwnd == win.hwnd && w.title == win.title && w.pid == win.pid)
    };
    if !ready() {
        return None;
    }
    unsafe {
        let init = CoInitializeEx(None, COINIT_MULTITHREADED);
        let run = || {
            let a =
                CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
                    .ok()?;
            let e = a.GetFocusedElement().ok()?;
            let label = e.CurrentName().ok()?.to_string().to_lowercase();
            if !chat_label(&label)
                || e.CurrentIsPassword().ok()?.as_bool()
                || e.CurrentIsOffscreen().ok()?.as_bool()
                || e.CurrentControlType().ok()? != UIA_EditControlTypeId
            {
                return None;
            }
            let editor = e
                .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                .ok()?;
            if editor.CurrentIsReadOnly().ok()?.as_bool()
                || !editor.CurrentValue().ok()?.is_empty()
                || !ready()
                || !e.CurrentHasKeyboardFocus().ok()?.as_bool()
            {
                return None;
            }
            editor.SetValue(&text.into()).ok()?;
            std::thread::sleep(std::time::Duration::from_millis(150));
            let same = a
                .GetFocusedElement()
                .ok()
                .and_then(|el| a.CompareElements(&e, &el).ok())
                .is_some_and(|b| b.as_bool());
            if !same
                || e.CurrentName()
                    .ok()
                    .is_none_or(|s| !chat_label(&s.to_string().to_lowercase()))
                || editor
                    .CurrentValue()
                    .ok()
                    .is_none_or(|s| s.to_string() != text)
                || !ready()
            {
                return Some("Check the draft in chat");
            }
            if calls::press(win.hwnd, calls::Shortcut { mods: &[], key: 13 }) {
                for _ in 0..8 {
                    std::thread::sleep(std::time::Duration::from_millis(75));
                    if ready() && editor.CurrentValue().is_ok_and(|s| s.is_empty()) {
                        return Some("Submitted · check the chat");
                    }
                }
                Some("Check the draft in chat")
            } else {
                Some("Check the draft in chat")
            }
        };
        let out = run();
        if init.is_ok() {
            CoUninitialize()
        }
        out
    }
}
fn chat_label(name: &str) -> bool {
    [
        "send a message to everyone",
        "message everyone",
        "chat with everyone",
        "type a message to everyone",
        "send a message to all",
    ]
    .iter()
    .any(|s| name.trim() == *s)
}
#[test]
fn ambiguous_editors_are_rejected() {
    assert!(!chat_label("Search chat"));
    assert!(!chat_label("Message Alex"));
    assert!(chat_label("message everyone"));
}
