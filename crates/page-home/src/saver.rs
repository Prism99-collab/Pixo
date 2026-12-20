//! Request the same switch as Windows Quick Settings, leaving plans and thresholds intact.
use super::{shell, PowerService};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::Duration,
};
use windows::Win32::{
    Foundation::HWND,
    System::Com::*,
    UI::{Accessibility::*, WindowsAndMessaging::*},
};

static BUSY: AtomicBool = AtomicBool::new(false);

pub fn toggle(power: Arc<PowerService>) {
    if BUSY.swap(true, Ordering::AcqRel) {
        return;
    }
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            BUSY.store(false, Ordering::Release);
        }
    }
    let reset = Reset;
    let _ = thread::Builder::new()
        .name("pixo-saver".into())
        .spawn(move || {
            let _reset = reset;
            power.refresh();
            let want = !power.snapshot().saver;
            if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok() {
                let requested = request(want);
                unsafe { CoUninitialize() };
                if requested {
                    for _ in 0..12 {
                        thread::sleep(Duration::from_millis(150));
                        power.refresh();
                        if power.snapshot().saver == want {
                            pixo_sound::play(if want { "On" } else { "Off" });
                            return;
                        }
                    }
                }
            }
            pixo_core::log!("home: Windows did not confirm energy saver, opening Power settings");
            shell::launch("ms-settings:powersleep");
        });
}

fn is_saver(id: &str, name: &str) -> bool {
    matches!(
        id.strip_prefix("Microsoft.QuickAction.").unwrap_or(id),
        "BatterySaver" | "EnergySaver" | "EnergySaverAcOnly"
    ) || matches!(
        name.trim().to_lowercase().replace('’', "'").as_str(),
        "energy saver"
            | "battery saver"
            | "économiseur d'énergie"
            | "économiseur de batterie"
            | "توفير الطاقة"
            | "موفر الطاقة"
            | "موفر البطارية"
    )
}

fn shell_window(h: HWND) -> bool {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    let Some(path) = shell::path_of(pid) else {
        return false;
    };
    let Ok(root) = std::env::var("SystemRoot") else {
        return false;
    };
    path.to_lowercase()
        .starts_with(&format!("{}\\", root.to_lowercase()))
        && matches!(
            shell::exe_stem(&path).as_str(),
            "shellexperiencehost" | "shellhost" | "controlcenter"
        )
}

fn find_switch(uia: &IUIAutomation, h: HWND) -> Option<IUIAutomationTogglePattern> {
    unsafe {
        let root = uia.ElementFromHandle(h).ok()?;
        let filter = uia
            .CreatePropertyCondition(UIA_IsTogglePatternAvailablePropertyId, &true.into())
            .ok()?;
        let controls = root.FindAll(TreeScope_Descendants, &filter).ok()?;
        let mut target = None;
        for i in 0..controls.Length().ok()? {
            let el = controls.GetElement(i).ok()?;
            if !el.CurrentIsEnabled().ok()?.as_bool() {
                continue;
            }
            if is_saver(
                &el.CurrentAutomationId().unwrap_or_default().to_string(),
                &el.CurrentName().unwrap_or_default().to_string(),
            ) {
                if target.is_some() {
                    return None;
                }
                target = Some(
                    el.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
                        .ok()?,
                );
            }
        }
        target
    }
}

fn request(want: bool) -> bool {
    unsafe {
        let Ok(uia) =
            CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
        else {
            return false;
        };
        let previous = GetForegroundWindow();
        shell::launch("ms-actioncenter:controlcenter/");
        for _ in 0..16 {
            thread::sleep(Duration::from_millis(125));
            let h = GetForegroundWindow();
            if h == previous || !shell_window(h) {
                continue;
            }
            let Some(switch) = find_switch(&uia, h) else {
                continue;
            };
            let on = match switch.CurrentToggleState() {
                Ok(state) if state == ToggleState_On => true,
                Ok(state) if state == ToggleState_Off => false,
                _ => return false,
            };
            if GetForegroundWindow() != h || (on != want && switch.Toggle().is_err()) {
                return false;
            }
            if GetForegroundWindow() == h && !previous.0.is_null() {
                let _ = SetForegroundWindow(previous);
            }
            return true;
        }
        false
    }
}

#[cfg(test)]
#[test]
fn matches_only_energy_saver() {
    assert!(is_saver("Microsoft.QuickAction.BatterySaver", ""));
    assert!(is_saver("", "Économiseur d’énergie"));
    assert!(!is_saver("Battery", "Battery"));
    assert!(!is_saver("", "Energy saver settings"));
}
