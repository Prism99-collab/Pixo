use super::GameProcess;
use pixo_search::launcher::{Entry, Kind, LauncherIndex};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
};
use windows::{
    core::HSTRING,
    Win32::{
        System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED},
        UI::{
            Shell::{ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW},
            WindowsAndMessaging::{SW_SHOWNOACTIVATE, SW_SHOWNORMAL},
        },
    },
};

/// Only Start menu registrations. Documents, recent files, editable desktop
/// shortcuts, raw command lines and shell verbs never enter the picker.
fn eligible(entry: &Entry) -> bool {
    let Some(id) = entry.target.strip_prefix("shell:AppsFolder\\") else {
        return false;
    };
    entry.kind == Kind::App
        && !id.trim().is_empty()
        && !id.starts_with('\\')
        && !id.contains(['/', '"'])
        && !id.chars().any(char::is_control)
        && !id.split('\\').any(|part| part == "..")
        && (!id.contains(':')
            || (id.as_bytes()[0].is_ascii_alphabetic()
                && id.get(1..3) == Some(":\\")
                && !id[3..].contains(':')))
}

pub fn companions(launcher: &LauncherIndex) -> Vec<(String, String)> {
    launcher.refresh(false);
    let mut entries: Vec<_> = launcher
        .entries()
        .iter()
        .filter(|e| eligible(e))
        .map(|e| (e.name.clone(), e.target.clone()))
        .collect();
    entries.sort_by_cached_key(|(name, _)| name.to_lowercase());
    entries.dedup();
    entries
}

pub fn open_mixer() {
    let _ = thread::Builder::new()
        .name("game-mixer".into())
        .spawn(|| open("ms-settings:apps-volume", None));
}

fn open(target: &str, pending: Option<(&AtomicBool, &GameProcess)>) {
    if cfg!(test) {
        return;
    }
    let file = HSTRING::from(target);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpFile: windows::core::PCWSTR(file.as_ptr()),
        nShow: if pending.is_some() {
            SW_SHOWNOACTIVATE
        } else {
            SW_SHOWNORMAL
        }
        .0,
        ..Default::default()
    };
    // Both the string and the shell request live until the synchronous
    // handoff returns. This short-lived thread owns its COM apartment.
    unsafe {
        if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
            return;
        }
        if pending.is_none_or(|(p, game)| claim(p, game.alive())) {
            let _ = ShellExecuteExW(&mut info);
        }
        CoUninitialize();
    }
}

// Exactly one of the launch thread and the cancellation path can claim it.
fn claim(pending: &AtomicBool, alive: bool) -> bool {
    alive && pending.swap(false, Ordering::AcqRel)
}

#[test]
fn queued_launch_requires_a_live_game_and_can_only_be_claimed_once() {
    let pending = AtomicBool::new(true);
    assert!(!claim(&pending, false));
    assert!(claim(&pending, true));
    assert!(!claim(&pending, true));

    let cancelled = AtomicBool::new(false);
    assert!(!claim(&cancelled, true));
}

#[derive(Default)]
pub(super) struct Companion {
    active: Option<(u32, String, Arc<AtomicBool>)>,
    launched: HashMap<u32, Arc<GameProcess>>,
}

impl Companion {
    fn cancel(&mut self) {
        if let Some((pid, _, pending)) = self.active.take() {
            // Losing focus before the handoff leaves the next focus eligible.
            if pending.swap(false, Ordering::AcqRel) {
                self.launched.remove(&pid);
            }
        }
    }

    pub(super) fn set(&mut self, next: Option<(u32, &str)>, launcher: &LauncherIndex) {
        if self
            .active
            .as_ref()
            .map(|(pid, app, _)| (*pid, app.as_str()))
            == next
        {
            return;
        }
        self.cancel();
        // Keep a handle, rather than just a PID, to distinguish Alt+Tab from
        // a new game process that happens to have the same PID.
        self.launched.retain(|_, game| game.alive());
        let Some((pid, target)) = next else { return };
        let pending = Arc::new(AtomicBool::new(false));
        self.active = Some((pid, target.to_owned(), pending.clone()));
        if self.launched.contains_key(&pid) || cfg!(test) {
            return;
        }
        let Some(game) = GameProcess::open(pid).map(Arc::new) else {
            return;
        };
        let keep = game.clone();
        let launcher = launcher.clone();
        let target = target.to_owned();
        pending.store(true, Ordering::Release);
        let thread = thread::Builder::new()
            .name("game-companion".into())
            .spawn(move || {
                launcher.refresh(false);
                while launcher.loading_apps() && pending.load(Ordering::Acquire) && game.alive() {
                    thread::sleep(std::time::Duration::from_millis(100));
                }
                // Revalidate saved data against the current index before dispatch.
                let entries = launcher.entries();
                if let Some(e) = entries.iter().find(|e| e.target == target && eligible(e)) {
                    open(&e.target, Some((&pending, &game)));
                }
            });
        if thread.is_ok() {
            self.launched.insert(pid, keep);
        }
    }
}

impl Drop for Companion {
    fn drop(&mut self) {
        self.cancel();
    }
}

#[test]
fn only_registered_app_targets_are_eligible() {
    let app = |s: &str| Entry::new("Example", s, Kind::App, None);
    assert!(eligible(&app(r"shell:AppsFolder\Vendor.Example_123!App")));
    assert!(eligible(&app(
        r"shell:AppsFolder\C:\Program Files\Example.exe"
    )));
    for s in [
        "https://example.invalid",
        "ms-settings:apps-volume",
        r"C:\Folder\example.lnk",
        r"shell:AppsFolder\..\file.exe",
        r"shell:AppsFolder\\\server\share",
        r"shell:AppsFolder\file:bad",
        "shell:AppsFolder\\Example\0.exe",
    ] {
        assert!(!eligible(&app(s)));
    }
    assert!(!eligible(&Entry::new(
        "File",
        r"shell:AppsFolder\Example",
        Kind::File,
        None
    )));
}
