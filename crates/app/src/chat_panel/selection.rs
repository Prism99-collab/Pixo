//! Selected text from the window that invoked the launcher. No clipboard or injected keys.
//! Only an explicit action attaches it. The offer expires and never auto-submits.
use super::*;
use std::time::{Duration, Instant};
use windows::Win32::{
    Foundation::HWND,
    System::Com::*,
    UI::{Accessibility::*, WindowsAndMessaging::*},
};

const ACTIONS: [(&str, &str); 6] = [
    ("Explain", "Explain this simply."),
    ("Summarize", "Summarize this in a few short points."),
    (
        "Fix",
        "Correct the spelling and grammar. Return only the corrected text.",
    ),
    (
        "Rewrite",
        "Rewrite this clearly, preserving the meaning and language.",
    ),
    (
        "Translate",
        "Translate this into English, or French if it is already in English.",
    ),
    (
        "Reply",
        "Write a short, natural reply in the language of this message.",
    ),
];

#[derive(Default)]
pub(super) struct Selection {
    source: Option<(isize, u32, Instant)>,
    pending: Option<Receiver<Option<(String, String)>>>,
    offer: Option<(String, String)>,
}

fn suitable(s: &str) -> bool {
    let s = s.trim();
    (2..=20_000).contains(&s.chars().count())
        && !pixo_ai::memory::is_secret(s)
        && !pixo_tools::clipboard::looks_like_secret(s)
}

fn selected(
    handle: isize,
    pid: u32,
    link: Option<pixo_media::WebLink>,
) -> Option<(String, String)> {
    static BUSY: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _single = BUSY.try_lock().ok()?;
    unsafe {
        let hwnd = HWND(handle as *mut _);
        let mut owner = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut owner));
        if owner != pid || owner == std::process::id() {
            return None;
        }
        let app = pixo_hw::process_name(pid).unwrap_or_else(|| t("Active app"));
        if let (Some(link), Some(browser)) = (link, pixo_media::WebLink::link_name_of(&app)) {
            if let Some(page) = link.read_page(Some(browser), Duration::from_millis(1200), true) {
                return suitable(&page.selected).then_some((app, page.selected));
            }
        }
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
        let result = (|| {
            let automation: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
            let mut element = automation.ElementFromHandle(hwnd).ok()?;
            let walker = automation.ControlViewWalker().ok()?;
            for _ in 0..5 {
                if element.CurrentProcessId().ok()? as u32 != pid
                    || element.CurrentIsPassword().ok()?.as_bool()
                {
                    return None;
                }
                if let Ok(pattern) =
                    element.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
                {
                    let ranges = pattern.GetSelection().ok()?;
                    let mut parts = Vec::new();
                    for i in 0..ranges.Length().ok()?.min(8) {
                        let text = ranges.GetElement(i).ok()?.GetText(20001).ok()?.to_string();
                        if !text.trim().is_empty() {
                            parts.push(text);
                        }
                    }
                    let text = parts.join("\n");
                    if !text.trim().is_empty() {
                        return suitable(&text).then(|| (app, text));
                    }
                }
                element = walker.GetParentElement(&element).ok()?;
            }
            None
        })();
        CoUninitialize();
        result
    }
}

impl ChatPanel {
    pub(crate) fn selection_source(&mut self, previous: Option<HWND>) {
        self.selection = Selection::default();
        let Some(previous) = previous else { return };
        unsafe {
            let mut pid = 0;
            let thread = GetWindowThreadProcessId(previous, Some(&mut pid));
            if thread == 0 || pid == 0 || pid == std::process::id() {
                return;
            }
            let mut gui = GUITHREADINFO {
                cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            if GetGUIThreadInfo(thread, &mut gui).is_ok() && !gui.hwndFocus.is_invalid() {
                self.selection.source = Some((gui.hwndFocus.0 as isize, pid, Instant::now()));
            }
        }
    }

    pub(super) fn selection_view(&mut self, ui: &mut Ui, cx: &Cx, b: Rect) -> bool {
        let Some((handle, pid, started)) = self.selection.source else {
            return false;
        };
        if !cx.settings.ai_tools
            || started.elapsed() >= Duration::from_secs(180)
            || self.attachment.active()
        {
            self.selection = Selection::default();
            return false;
        }
        if self.selection.offer.is_none() && self.selection.pending.is_none() {
            let Some(wake) = self.wake.clone() else {
                return false;
            };
            let (tx, rx) = mpsc::channel();
            self.selection.pending = Some(rx);
            let web_link = self.web_link.clone();
            std::thread::spawn(move || {
                if tx.send(selected(handle, pid, web_link)).is_ok() {
                    wake();
                }
            });
        }
        if let Some(rx) = &self.selection.pending {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return false,
                Ok(Some(offer)) => {
                    self.selection.offer = Some(offer);
                    self.selection.pending = None;
                }
                _ => {
                    self.selection = Selection::default();
                    return false;
                }
            }
        }
        let Some((app, text)) = &self.selection.offer else {
            return false;
        };
        ui.wake_in((180. - started.elapsed().as_secs_f64()).max(0.));
        let preview = text
            .chars()
            .take(86)
            .collect::<String>()
            .replace(['\r', '\n'], " ");
        ui.cv.text(
            &format!("Selected in {app}"),
            rect(b.x + 4., b.y, b.w - 44., 25.),
            &cx.th.title(12.).middle().trim(),
        );
        if pixo_kit::circle_button(
            ui,
            cx.th,
            id("chat.selection.dismiss"),
            rect(b.right() - 26., b.y, 26., 25.),
            "\u{E711}",
            11.,
        )
        .clicked
        {
            self.selection = Selection::default();
            return true;
        }
        ui.cv.text(
            &preview,
            rect(b.x + 4., b.y + 26., b.w - 8., 26.),
            &cx.th.text_dim(11.5).middle().trim(),
        );
        let editing = !self.prompt.trim().is_empty();
        let n = if editing { 1 } else { 3 };
        let w = (b.w + 5.) / n as f32;
        for (i, (label, prompt)) in ACTIONS.iter().take(if editing { 1 } else { 6 }).enumerate() {
            let row = rect(
                b.x + (i % n) as f32 * w,
                b.y + 55. + (i / n) as f32 * 31.,
                w - 5.,
                27.,
            );
            if capsule(
                ui,
                cx.th,
                id("chat.selection.action") + i as u64,
                row,
                &t(if editing {
                    "Attach to this draft"
                } else {
                    label
                }),
                Tone::Plain,
            )
            .clicked
            {
                if self.attachment.attach_selection(app, text) {
                    if !editing {
                        self.prompt = (*prompt).into();
                    }
                    ui.edit_state(id("chat.prompt")).to_end(&self.prompt);
                    ui.set_focus(id("chat.prompt"));
                    self.selection = Selection::default();
                }
                break;
            }
        }
        true
    }
}

#[test]
fn selection_is_short_lived_and_requires_an_explicit_choice() {
    assert!(!suitable("password: sensitive"));
    assert!(!suitable(&"x".repeat(20001)));
    assert!(suitable("Please review this paragraph."));
    let mut panel = ChatPanel::default();
    panel.selection.offer = Some(("Editor".into(), "Selected text".into()));
    assert!(!panel.attachment.active());
    panel.selection_source(None);
    assert!(panel.selection.offer.is_none());
    assert!(panel.pending.is_none());
}
