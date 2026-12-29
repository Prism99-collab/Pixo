//! Two disposable, invisible windows in separate processes. No user applications
//! are selected and the test never starts an app from a saved layout.
use crate::{
    desktop,
    layout::{Layout, Slot},
};
use std::{
    process::Command,
    thread::sleep,
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{COLORREF, HWND, RECT},
    UI::{HiDpi::*, WindowsAndMessaging::*},
};

const CHILD: &str = "PIXO_DESKS_TEST_CHILD";
const CLASS: &str = "PixoDesksPlacementTest";

fn run_child() {
    if std::env::var(CHILD).as_deref() == Ok("delayed") {
        sleep(Duration::from_millis(280));
    }
    let window = pixo_ui::win::create_window(
        "STATIC",
        CLASS,
        WS_EX_LAYERED | WS_EX_TRANSPARENT,
        if std::env::var(CHILD).as_deref() == Ok("borderless") {
            WS_POPUP | WS_MINIMIZEBOX
        } else {
            WS_OVERLAPPEDWINDOW
        },
        RECT {
            left: 46,
            top: 50,
            right: 446,
            bottom: 330,
        },
        None,
    )
    .unwrap();
    unsafe {
        SetLayeredWindowAttributes(window, COLORREF(0), 0, LWA_ALPHA).unwrap();
        let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
        let start = Instant::now();
        let mut msg = MSG::default();
        while start.elapsed() < Duration::from_secs(6) && IsWindow(Some(window)).as_bool() {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
            sleep(Duration::from_millis(5));
        }
        let _ = DestroyWindow(window);
    }
}

#[test]
#[ignore = "requires the Windows compositor and a disposable child window"]
fn previews_respect_window_identity() {
    if std::env::var_os(CHILD).is_some() {
        return run_child();
    }
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "native_test::previews_respect_window_identity",
            "--ignored",
        ])
        .env(CHILD, "preview")
        .spawn()
        .unwrap();
    let mut slot = wait_for(child.id(), |_| true);
    sleep(Duration::from_millis(200));
    let frame = crate::thumbnails::thumbnail(&slot);
    slot.live.as_mut().unwrap().pid = 0;
    let wrong = crate::thumbnails::thumbnail(&slot);
    let _ = child.kill();
    let _ = child.wait();
    assert!(wrong.is_none());
    assert_eq!(frame.map(|v| v.len()), Some(156 * 96 * 4));
}

fn wait_for(pid: u32, accept: impl Fn(&Slot) -> bool) -> Slot {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(1500) {
        if let Some(slot) = desktop::capture()
            .unwrap_or_default()
            .into_iter()
            .find(|s| s.live.is_some_and(|id| id.pid == pid) && accept(s))
        {
            return slot;
        }
        sleep(Duration::from_millis(30));
    }
    panic!("Timed out waiting for the disposable test window");
}

#[test]
#[ignore = "requires an interactive Windows desktop"]
fn placement_round_trip() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    if std::env::var_os(CHILD).is_some() {
        return run_child();
    }
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "native_test::placement_round_trip", "--ignored"])
        .env(CHILD, "1")
        .spawn()
        .unwrap();
    let pid = child.id();
    let mut slot = wait_for(pid, |_| true);
    let before = slot.bounds;
    let handle = HWND(slot.live.unwrap().handle as _);
    slot.multiple = true; // Require the original handle, PID and process start time.
    slot.bounds.x = if before.x < 0.2 { 0.4 } else { 0.02 };
    slot.bounds.w = 0.5;
    let x = slot.bounds.x;
    let mut other = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "native_test::placement_round_trip", "--ignored"])
        .env(CHILD, "borderless")
        .spawn()
        .unwrap();
    let other_pid = other.id();
    wait_for(other_pid, |s| !s.minimized);
    let children = [pid, other_pid];
    let mut absent = slot.clone();
    absent.class = "AbsentTestClass".into();
    let missing = desktop::test_apply(
        Some(&Layout {
            profile: Default::default(),
            name: "Missing".into(),
            slots: vec![absent],
        }),
        &children,
    );
    assert_eq!(missing.minimized, 0);
    assert!(missing.undo.is_empty());
    let result = desktop::test_apply(
        Some(&Layout {
            profile: Default::default(),
            name: "Test".into(),
            slots: vec![slot],
        }),
        &children,
    );
    assert_eq!((result.placed, result.minimized), (1, 1));
    assert_eq!(result.undo.len(), 2);
    wait_for(pid, |s| !s.minimized && (s.bounds.x - x).abs() < 0.01);
    let minimized = wait_for(other_pid, |s| s.minimized);
    assert_eq!(desktop::undo(&result.undo).unwrap(), 2);
    wait_for(other_pid, |s| !s.minimized);
    wait_for(pid, |s| {
        (s.bounds.x - before.x).abs() < 0.01 && (s.bounds.w - before.w).abs() < 0.01
    });
    // Switch from one layout to another, including an app that is minimized.
    let first = desktop::test_apply(
        Some(&Layout {
            profile: Default::default(),
            name: "First".into(),
            slots: vec![wait_for(pid, |s| !s.minimized)],
        }),
        &children,
    );
    assert_eq!(first.minimized, 1);
    wait_for(other_pid, |s| s.minimized);
    let second = desktop::test_apply(
        Some(&Layout {
            profile: Default::default(),
            name: "Second".into(),
            slots: vec![minimized],
        }),
        &children,
    );
    assert_eq!((second.placed, second.minimized), (1, 1));
    wait_for(pid, |s| s.minimized);
    wait_for(other_pid, |s| !s.minimized);
    assert_eq!(desktop::undo(&second.undo).unwrap(), 2);
    wait_for(pid, |s| !s.minimized);
    wait_for(other_pid, |s| s.minimized);
    assert_eq!(desktop::undo(&first.undo).unwrap(), 2);
    wait_for(other_pid, |s| !s.minimized);
    let clear = desktop::test_apply(None, &children);
    assert_eq!(clear.minimized, 2);
    wait_for(pid, |s| s.minimized);
    wait_for(other_pid, |s| s.minimized);
    assert_eq!(desktop::undo(&clear.undo).unwrap(), 2);
    wait_for(pid, |s| !s.minimized);
    let other_window = wait_for(other_pid, |s| !s.minimized);
    unsafe {
        let other_handle = HWND(other_window.live.unwrap().handle as _);
        let mut other_current = 0;
        GetWindowThreadProcessId(other_handle, Some(&mut other_current));
        if other_current == other_pid {
            let _ = PostMessageW(
                Some(other_handle),
                WM_CLOSE,
                Default::default(),
                Default::default(),
            );
        }
        let mut current = 0;
        GetWindowThreadProcessId(handle, Some(&mut current));
        if current == pid {
            let _ = PostMessageW(
                Some(handle),
                WM_CLOSE,
                Default::default(),
                Default::default(),
            );
        }
    }
    assert!(child.wait().unwrap().success());
    assert!(other.wait().unwrap().success());
}
