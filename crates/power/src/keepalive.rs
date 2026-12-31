//! Starting with Windows and staying alive, all owned by the app itself (no admin rights needed), and keeping the PC
//! awake:
//!  • a per-user Task Scheduler task starts Pixo at sign-in ("Start with Windows") and brings it back after unlock or
//!    an unexpected exit ("Always keep running");
//!  • Windows' restart manager relaunches it after a crash or a hang;
//!  • choosing Exit leaves it off until it is opened again or the PC restarts;
//!  • [`set_keep_awake`]: the screen stays on and the PC doesn't sleep (like PowerToys Awake).
//!
//! Pixo 3 has its own task ("Pixo 3"): the Pixo 2 install beside it, its task and its old start-up entries are never
//! touched. A test copy (`PIXO_DATA`) sets nothing up in Windows.

use crate::ffi::*;
use crate::worker;
use pixo_core::paths;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::System::TaskScheduler::{ITaskFolder, ITaskService, TaskScheduler, TASK_CREATE_OR_UPDATE, TASK_LOGON_INTERACTIVE_TOKEN};
use windows::Win32::System::Variant::VARIANT;
use windows_core::BSTR;

pub const AUTO_ARG: &str = "--auto";
pub const RESTART_ARG: &str = "--restarted";
pub const UNINSTALL_ARG: &str = "--uninstall";
const TASK_NAME: &str = "Pixo 3";

fn stop_flag() -> std::path::PathBuf {
    paths::data("stopped.flag")
}

/// True if the user chose Exit during this Windows session. Instant (one file check).
pub fn user_turned_off() -> bool {
    // an Exit from before the last restart doesn't count: a fresh boot starts the notch again
    let boot = SystemTime::now().checked_sub(Duration::from_millis(unsafe { GetTickCount64() }));
    match (std::fs::metadata(stop_flag()).and_then(|m| m.modified()), boot) {
        (Ok(written), Some(boot)) => written > boot,
        _ => false,
    }
}

/// The user chose Exit: Pixo stays off until opened again (or the PC restarts). Instant.
pub fn mark_user_exit() {
    let _ = std::fs::write(stop_flag(), unix_now().to_string());
    unsafe { UnregisterApplicationRestart() };
}

/// Pixo was opened by hand: the Exit is forgotten. Instant.
pub fn clear_user_exit() {
    let _ = std::fs::remove_file(stop_flag());
}

/// Brings Windows in line with the two settings. Instant: the restart registration is one call, the task is checked
/// (and only rewritten when it differs) on the worker.
pub fn sync(start_with_windows: bool, keep_running: bool) {
    if paths::is_test_copy() {
        return;
    }
    unsafe {
        // restart after a crash or hang (Windows only does this once the app has run for 60 s)
        if keep_running {
            RegisterApplicationRestart(wide(&format!("{AUTO_ARG} {RESTART_ARG}")).as_ptr(), 0);
        } else {
            UnregisterApplicationRestart();
        }
    }
    worker::run(move || {
        let r = (|| -> windows_core::Result<()> {
            let folder = task_folder()?;
            let name = BSTR::from(TASK_NAME);
            let existing = match unsafe { folder.GetTask(&name) } {
                Ok(task) => {
                    let xml = unsafe { task.Xml() }?.to_string();
                    if !ours(&xml) {
                        pixo_core::log!("startup: a different task has the same name");
                        return Ok(());
                    }
                    Some(xml)
                }
                Err(e) if e.code().0 as u32 == 0x80070002 => None, // ERROR_FILE_NOT_FOUND
                Err(e) => return Err(e),
            };
            if !start_with_windows {
                // Crash recovery above only applies to a running instance.
                // An unlock or timer must never bypass a startup opt-out.
                if existing.is_some() {
                    unsafe { folder.DeleteTask(&name, 0) }?;
                }
                return Ok(());
            }
            let Some(exe) = std::env::current_exe().ok().and_then(|p| p.to_str().map(str::to_string)) else { return Ok(()) };
            let xml = task_xml(&exe, &user_name(), start_with_windows, keep_running);
            if let Some(previous) = existing {
                if leave_unchanged(&previous, &xml) {
                    return Ok(());
                }
            }
            unsafe { folder.RegisterTask(&name, &BSTR::from(xml.as_str()), TASK_CREATE_OR_UPDATE.0, &VARIANT::default(), &VARIANT::default(), TASK_LOGON_INTERACTIVE_TOKEN, &VARIANT::default()) }?;
            Ok(())
        })();
        if let Err(e) = r {
            pixo_core::log!("startup task setup failed: {e}");
        }
    });
}

/// Removes everything Pixo 3 set up in Windows (called by the uninstaller). **Blocks** briefly (Task Scheduler).
pub fn remove_all() {
    unsafe {
        UnregisterApplicationRestart();
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        if let Ok(folder) = task_folder() {
            let name = BSTR::from(TASK_NAME);
            if folder.GetTask(&name).and_then(|t| t.Xml()).is_ok_and(|xml| ours(&xml.to_string())) {
                let _ = folder.DeleteTask(&name, 0);
            }
        }
    }
}

/// A crash is written down (crashes.txt, the last few times); true when this is the third in five minutes, so a crash
/// that comes back every start can't make Pixo restart itself over and over. Instant (one small file).
pub fn crashed_too_often() -> bool {
    let path = paths::data("crashes.txt");
    let now = unix_now();
    let mut times: Vec<u64> = std::fs::read_to_string(&path).unwrap_or_default().lines().filter_map(|l| l.trim().parse().ok()).filter(|t| now.saturating_sub(*t) < 300).collect();
    times.push(now);
    let keep: Vec<String> = times.iter().rev().take(5).rev().map(u64::to_string).collect();
    let _ = std::fs::write(&path, keep.join("\n"));
    times.len() >= 3
}

/// Last resort from a fatal-error handler: launch a fresh copy, then let this one die. Instant.
pub fn restart_now(enabled: bool) {
    if !enabled || user_turned_off() {
        return;
    }
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).args([AUTO_ARG, RESTART_ARG]).spawn();
    }
}

static AWAKE: Mutex<Option<Owned>> = Mutex::new(None);

/// Screen stays on and the PC doesn't sleep until switched off or Pixo exits. A power request owned by the process
/// (shown by `powercfg /requests`), so any thread may call it. Instant.
pub fn set_keep_awake(on: bool) {
    let mut held = AWAKE.lock().unwrap_or_else(|p| p.into_inner());
    if on == held.is_some() {
        return;
    }
    if !on {
        *held = None; // (closing the request lets go of it)
        return;
    }
    let why = wide("Pixo: keep awake is on");
    let request = Owned(unsafe { PowerCreateRequest(&REASON_CONTEXT { Version: 0, Flags: 1 /* a plain sentence */, SimpleReasonString: why.as_ptr() }) });
    // display required + system required
    if request.ok() && unsafe { PowerSetRequest(request.0, 0) != 0 && PowerSetRequest(request.0, 1) != 0 } {
        *held = Some(request);
    } else {
        pixo_core::log!("keep awake: Windows refused ({})", unsafe { GetLastError() });
    }
}

/// Is keep-awake on? Instant.
pub fn keep_awake() -> bool {
    AWAKE.lock().unwrap_or_else(|p| p.into_inner()).is_some()
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn task_folder() -> windows_core::Result<ITaskFolder> {
    unsafe {
        let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        service.Connect(&VARIANT::default(), &VARIANT::default(), &VARIANT::default(), &VARIANT::default())?;
        service.GetFolder(&BSTR::from("\\"))
    }
}

/// "PC\user", as Task Scheduler wants it.
fn user_name() -> String {
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    if unsafe { GetUserNameExW(2 /* NameSamCompatible */, buf.as_mut_ptr(), &mut len) } != 0 {
        return String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]);
    }
    std::env::var("USERNAME").unwrap_or_default()
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

/// The text between `<tag>` and `</tag>`, first occurrence.
fn between<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let start = xml.find(&format!("<{tag}>"))? + tag.len() + 2;
    let end = xml[start..].find(&format!("</{tag}>"))? + start;
    Some(&xml[start..end])
}

/// Compares only what we control (Windows reformats the XML and adds its own fields).
fn normalize(xml: &str) -> String {
    let mut out = String::new();
    for tag in ["LogonTrigger", "SessionStateChangeTrigger", "TimeTrigger", "Command", "Arguments"] {
        let n = xml.matches(&format!("<{tag}>")).count() + xml.matches(&format!("<{tag} ")).count();
        out += &format!("{tag}={n};");
    }
    out += &between(xml, "Command").map(|c| c.trim_matches('"').to_lowercase()).unwrap_or_default();
    out += ";";
    out += between(xml, "Arguments").unwrap_or_default().trim();
    if let Some(every) = between(xml, "Interval") {
        out += &format!(";{every}"); // (a new pace re-registers the task once)
    }
    out
}

fn ours(xml: &str) -> bool {
    between(xml, "Author") == Some("Prism")
        && between(xml, "Command").is_some_and(|cmd| {
            std::path::Path::new(cmd.trim_matches('"')).file_name()
                .is_some_and(|name| name.eq_ignore_ascii_case("Pixo.exe"))
        })
}

fn leave_unchanged(existing: &str, wanted: &str) -> bool {
    // Respect a task or trigger disabled in Task Scheduler. Switching
    // startup off and back on in Pixo explicitly creates a fresh task.
    existing.contains("<Enabled>false</Enabled>") || normalize(existing) == normalize(wanted)
}

fn task_xml(exe: &str, user: &str, logon: bool, guard: bool) -> String {
    let user = escape(user);
    let dir = escape(std::path::Path::new(exe).parent().and_then(|p| p.to_str()).unwrap_or(""));
    let mut triggers = String::new();
    if logon {
        triggers += &format!("<LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId></LogonTrigger>");
    }
    if logon && guard {
        for change in ["SessionUnlock", "ConsoleConnect"] {
            triggers += &format!("<SessionStateChangeTrigger><Enabled>true</Enabled><StateChange>{change}</StateChange><UserId>{user}</UserId></SessionStateChangeTrigger>");
        }
        // every 15 minutes, a check that Pixo still runs (each one starts a copy that finds Pixo there and leaves:
        // unlock and the crash restart cover the quick cases)
        triggers += "<TimeTrigger><Repetition><Interval>PT15M</Interval><StopAtDurationEnd>false</StopAtDurationEnd></Repetition><StartBoundary>2024-01-01T00:00:00</StartBoundary><Enabled>true</Enabled></TimeTrigger>";
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.4" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Author>Prism</Author>
    <Description>Starts Pixo when you sign in and brings it back after lock, sleep or an unexpected exit. Choose Exit in its tray menu to keep it off; change this in the notch's Settings page.</Description>
  </RegistrationInfo>
  <Triggers>{triggers}</Triggers>
  <Principals>
    <Principal id="Author"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <StartWhenAvailable>true</StartWhenAvailable>
    <IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd><RestartOnIdle>false</RestartOnIdle></IdleSettings>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec><Command>{}</Command><Arguments>{AUTO_ARG}</Arguments><WorkingDirectory>{dir}</WorkingDirectory></Exec>
  </Actions>
</Task>
"#,
        escape(exe)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_task_is_compared_by_what_we_control() {
        let ours = task_xml("C:\\Apps\\Pixo & co\\Pixo.exe", "PC\\me", true, true);
        assert!(ours.contains("<Command>C:\\Apps\\Pixo &amp; co\\Pixo.exe</Command><Arguments>--auto</Arguments><WorkingDirectory>C:\\Apps\\Pixo &amp; co</WorkingDirectory>"));
        assert_eq!(normalize(&ours), "LogonTrigger=1;SessionStateChangeTrigger=2;TimeTrigger=1;Command=1;Arguments=1;c:\\apps\\pixo &amp; co\\pixo.exe;--auto;PT15M");
        // as Windows hands it back: reformatted, quoted, with fields of its own
        let theirs = ours.replace("<Command>", "<Command>\"").replace("</Command>", "\"</Command>").replace("<LogonTrigger>", "<LogonTrigger id=\"x\">\r\n  ").replace("<Priority>4</Priority>", "<Priority>4</Priority><UseUnifiedSchedulingEngine>true</UseUnifiedSchedulingEngine>");
        assert_eq!(normalize(&theirs), normalize(&ours));
        assert_ne!(normalize(&task_xml("C:\\Apps\\Pixo & co\\Pixo.exe", "PC\\me", true, false)), normalize(&ours));
        assert_ne!(normalize(&task_xml("D:\\Pixo.exe", "PC\\me", true, true)), normalize(&ours));
        assert_eq!(normalize(&task_xml("D:\\Pixo.exe", "PC\\me", false, false)), "LogonTrigger=0;SessionStateChangeTrigger=0;TimeTrigger=0;Command=1;Arguments=1;d:\\pixo.exe;--auto");
    }

    #[test]
    fn recovery_respects_startup_and_scheduler_opt_outs() {
        let make = |login, recover| task_xml("Pixo.exe", "me", login, recover);
        assert_eq!(make(false, true), make(false, false));
        let normal = make(true, false);
        assert!(ours(&normal));
        assert!(!ours(&normal.replace("Prism", "Other")));
        assert!(!ours(&normal.replace("Pixo.exe", "Other.exe")));
        let guard = make(true, true);
        assert!(!normal.contains("<TimeTrigger>"));
        assert!(!leave_unchanged(&normal, &guard));
        assert!(leave_unchanged(&normal.replace("<Enabled>true", "<Enabled>false"), &guard));
        assert!(!leave_unchanged(&normal.replace("--auto", "--other"), &normal));
    }
}
