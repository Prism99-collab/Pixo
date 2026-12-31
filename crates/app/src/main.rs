//! Pixo 3: the notch at the top of the screen.
#![windows_subsystem = "windows"]

mod cleanup;
mod studio;
mod alerts;
mod device_feedback;
mod ambient;
mod health;
mod game;
mod budget;
mod updates;
mod update_page;
mod notch;
mod page_keys;
mod phone;
mod picker;
mod face;
mod outfit;
mod feedback;
mod search_page;
mod quick_bar;
mod preferences;
mod note_panel;
mod chat_models;
mod chat_panel;
mod tools_page;
mod services;
mod reminders;
mod shape;
mod speech;
mod island;
mod idle;
mod shot;
mod tray;
mod transfer;
mod view;

use pixo_core::settings::Settings;
use pixo_power::keepalive;
use pixo_core::{log, log_err};
use windows::core::w;
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};

fn main() {
    let started = std::time::Instant::now();
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    if args.first().is_some_and(|a|a.eq_ignore_ascii_case("--notify")) && !pixo_core::paths::is_test_copy(){
        std::process::exit(pixo_notify::script_notices::send(&args));
    }
    // Inno Setup invokes this before deleting the files. Never open a window
    // or import a profile on this path.
    if args.first().is_some_and(|arg| arg == keepalive::UNINSTALL_ARG) {
        if !pixo_core::paths::is_test_copy() {
            keepalive::remove_all();
        }
        return;
    }
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    pixo_ui::win::init_com();
    if args.first().map(String::as_str) == Some("--shot") {
        // a picture of the notch, drawn off screen: `Pixo --shot out.png [theme] [page] [closed]`
        if let Err(e) = shot::run(&args[1..]) {
            eprintln!("{e}");
            std::process::exit(1);
        }
        return;
    }
    // one Pixo at a time
    unsafe {
        let held = CreateMutexW(None, true, w!("Local\\Pixo3.Running"));
        if held.is_err() || GetLastError() == ERROR_ALREADY_EXISTS {
            return;
        }
    }
    let auto = args.iter().any(|arg| arg == keepalive::AUTO_ARG);
    if auto && keepalive::user_turned_off() { return; }
    if !auto { keepalive::clear_user_exit(); }
    pixo_core::log::install_panic_log();
    pixo_core::import::import_from_pixo2_once();
    let settings = Settings::load();
    // A scheduled launch can still arrive after the user opts out, for
    // example if Windows was shutting down before task removal completed.
    if auto {
        let recovery = args.iter().any(|arg| arg == keepalive::RESTART_ARG);
        let allowed = if recovery { settings.keep_running } else { settings.start_with_windows };
        if !allowed { return; }
    }
    pixo_core::loc::set_language(&settings.language);
    let startup = (settings.start_with_windows, settings.keep_running);
    match notch::Notch::new(settings, started) {
        Ok(n) => {
            keepalive::sync(startup.0, startup.1);
            log!("Pixo started");
            n.run_loop();
            log!("Pixo message loop ended normally");
        }
        Err(e) => log_err!("the notch could not start: {e}"),
    }
}
