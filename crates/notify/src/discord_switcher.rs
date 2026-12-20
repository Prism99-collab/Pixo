//! User-confirmed assistant sends only. Resolve a person outside the visible
//! direct-message list using Discord's own Quick Switcher. No clipboard, mouse
//! coordinates or Enter here. Submission stays in verified_editor.
use super::*;
use std::{thread::sleep, time::Duration};

fn person(label: &str, who: &str) -> Option<String> {
    let mut parts = label.split(", ");
    let display = parts.next()?.trim();
    let kind = parts.next()?.to_lowercase();
    if !matches!(
        kind.as_str(),
        "user"
            | "utilisateur"
            | "usuario"
            | "usuário"
            | "benutzer"
            | "utente"
            | "gebruiker"
            | "użytkownik"
            | "kullanıcı"
            | "пользователь"
            | "uživatel"
            | "användare"
            | "bruger"
            | "bruker"
            | "käyttäjä"
    ) {
        return None;
    }
    let handle = parts.next().unwrap_or("").trim_start_matches('@');
    let query = recipient(who)?;
    if parts.next().is_some()
        || recipient(display).is_none()
        || (handle.to_lowercase() != query
            && (who.starts_with('@') || display.to_lowercase() != query))
    {
        return None;
    }
    Some(display.into())
}

// "Alex, Lina, Omar, Group Message": a group DM is named by its members or its title.
fn group(label: &str, who: &str) -> Option<String> {
    let name = [
        ", group message", ", group dm", ", message de groupe", ", mp de groupe", ", mensaje de grupo",
        ", mensagem de grupo", ", gruppennachricht", ", messaggio di gruppo", ", groepsbericht",
        ", wiadomość grupowa", ", grup mesajı", ", групповое сообщение",
    ]
    .iter()
    .find_map(|suffix| {
        let cut = label.len().checked_sub(suffix.len())?;
        let tail = label.get(cut..)?;
        (tail.to_lowercase() == *suffix).then(|| label[..cut].trim())
    })?;
    (recipient(name)? == recipient(who)?).then(|| name.to_owned())
}

fn pick(label: &str, who: &str, is_group: bool) -> Option<String> {
    if is_group { group(label, who) } else { person(label, who) }
}

fn current(w: &calls::Win, active: &dyn Fn() -> bool) -> bool {
    let h = HWND(w.hwnd as _);
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut pid));
        active() && pid == w.pid && GetForegroundWindow() == h
    }
}

unsafe fn switcher(
    a: &IUIAutomation,
    pid: u32,
) -> Option<(IUIAutomationElement, IUIAutomationElement)> {
    unsafe {
        let input = a.GetFocusedElement().ok()?;
        if input.CurrentProcessId().ok()? as u32 != pid
            || input.CurrentIsPassword().ok()?.as_bool()
            || !input.CurrentHasKeyboardFocus().ok()?.as_bool()
        {
            return None;
        }
        let walker = a.ControlViewWalker().ok()?;
        let mut parent = input.clone();
        for _ in 0..8 {
            parent = walker.GetParentElement(&parent).ok()?;
            if parent.CurrentProcessId().ok()? as u32 != pid {
                return None;
            }
            if parent
                .CurrentClassName()
                .ok()?
                .to_string()
                .split_whitespace()
                .any(|s| s.to_ascii_lowercase().starts_with("quickswitcher_"))
            {
                return Some((input, parent));
            }
        }
        None
    }
}

unsafe fn unique(
    a: &IUIAutomation,
    root: &IUIAutomationElement,
    who: &str,
    is_group: bool,
) -> Option<(String, IUIAutomationElement)> {
    unsafe {
        let mut result = None;
        for kind in [UIA_ListItemControlTypeId, UIA_DataItemControlTypeId] {
            let condition = a
                .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(kind.0))
                .ok()?;
            let rows = root.FindAll(TreeScope_Descendants, &condition).ok()?;
            let count = rows.Length().ok()?;
            if count > 100 {
                return None;
            }
            for i in 0..count {
                let row = rows.GetElement(i).ok()?;
                let label = row.CurrentName().ok()?.to_string();
                if pick(&label, who, is_group).is_none() {
                    continue;
                }
                if result.is_some()
                    || !row.CurrentIsEnabled().ok()?.as_bool()
                    || row.CurrentIsOffscreen().ok()?.as_bool()
                {
                    return None;
                }
                result = Some((label, row));
            }
        }
        result
    }
}

// A preexisting same-name editor cannot prove a successful transition to
// the handle selected in the switcher. Keep the draft for manual review.
fn new_destination(initial: &str, before_invoke: &str, name: &str) -> bool {
    !before_invoke.is_empty()
        && !title_matches("discord", initial, name)
        && !title_matches("discord", before_invoke, name)
}

pub(super) fn open(w: &calls::Win, who: &str, is_group: bool, active: &dyn Fn() -> bool) -> Option<String> {
    if !active() || !process("discord", &w.path) || who.chars().count() > 120 {
        return None;
    }
    let query = recipient(who)?;
    let h = HWND(w.hwnd as _);
    calls::uia::with(|a| unsafe {
        if IsIconic(h).as_bool() {
            let _ = ShowWindow(h, SW_RESTORE);
        }
        let _ = SetForegroundWindow(h);
        sleep(Duration::from_millis(100));
        if !current(w, active) {
            return None;
        }
        if switcher(a, w.pid).is_none()
            && !calls::press(
                w.hwnd,
                calls::Shortcut {
                    mods: &[0x11],
                    key: 0x4b,
                },
            )
        {
            return None;
        }
        let mut stable = None;
        let mut entered = false;
        for _ in 0..14 {
            sleep(Duration::from_millis(120));
            if !current(w, active) {
                return None;
            }
            let Some((input, root)) = switcher(a, w.pid) else {
                if entered {
                    return None;
                }
                continue;
            };
            let value = input
                .GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId)
                .ok()?;
            let text = value.CurrentValue().ok()?.to_string();
            if !entered {
                if !text.is_empty() || !current(w, active) {
                    return None;
                }
                value
                    .SetValue(&windows::core::BSTR::from(query.as_str()))
                    .ok()?;
                entered = true;
                continue;
            }
            if text != query {
                return None;
            }
            let Some((label, row)) = unique(a, &root, who, is_group) else {
                stable = None;
                continue;
            };
            if stable.as_ref() != Some(&label) {
                stable = Some(label);
                continue;
            }
            let name = pick(&label, who, is_group)?;
            let invoke = row
                .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                .ok()?;
            if row.CurrentName().ok()?.to_string() != label
                || !input.CurrentHasKeyboardFocus().ok()?.as_bool()
                || value.CurrentValue().ok()?.to_string() != query
                || !current(w, active)
            {
                return None;
            }
            let mut title = [0u16; 512];
            let len = GetWindowTextW(h, &mut title);
            if len <= 0
                || len as usize >= title.len() - 1
                || !new_destination(
                    &w.title,
                    &String::from_utf16_lossy(&title[..len as usize]),
                    &name,
                )
                || !current(w, active)
            {
                return None;
            }
            invoke.Invoke().ok()?;
            return Some(name);
        }
        None
    })
}

#[test]
fn same_display_name_never_authorizes_a_stale_editor() {
    assert!(!new_destination(
        "(2) @Sam - Discord",
        "Discord | Friends",
        "Sam"
    ));
    assert!(!new_destination(
        "Discord | Friends",
        "Discord | Sam",
        "Sam"
    ));
    assert!(new_destination("@Alex - Discord", "@Alex - Discord", "Sam"));
}

#[test]
fn switcher_recognizes_exact_groups() {
    assert_eq!(group("Lex, Casey, Jamie, Group Message", "lex, casey, jamie").as_deref(), Some("Lex, Casey, Jamie"));
    assert_eq!(group("Lex, Casey, MP de groupe", "Lex, Casey").as_deref(), Some("Lex, Casey"));
    assert_eq!(group("Lex, Casey, Jamie, Group Message", "Lex, Casey"), None);
    assert_eq!(group("Lex, User, lex_1", "Lex"), None);
    assert_eq!(pick("Lex, User, lex_1", "Lex", false).as_deref(), Some("Lex"));
}

#[test]
fn switcher_recognizes_only_exact_people() {
    assert_eq!(
        person("Lex, User, lex_123", "@lex_123").as_deref(),
        Some("Lex")
    );
    assert_eq!(
        person("Lex, Utilisateur, lex_123", "lex").as_deref(),
        Some("Lex")
    );
    assert_eq!(person("Lex, User, other", "@lex"), None);
    for label in [
        "Lex, Group DM",
        "Lex, Text Channel, Team",
        "Lexie, User, lex_123",
        "Lex, Server",
        "Lex, User, one, two",
    ] {
        assert_eq!(person(label, "Lex"), None);
    }
}
