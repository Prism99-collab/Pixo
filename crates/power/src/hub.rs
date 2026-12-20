//! Batteries of wireless mice, keyboards, headsets and controllers of many brands (Logitech, Razer, SteelSeries,
//! Corsair, HyperX, Glorious, Keychron, PlayStation, Xbox and many more), read by BatteryHub (GPL-3.0, by krisgfx9:
//! github.com/krisgfx9/Wireless-Device-Battery-Monitor). It runs as a separate program. When installed, Pixo starts "BatteryHub.exe --json" now and then, at low priority
//! and with no window, and reads the list it prints. Bluetooth devices are left out (Pixo reads those itself).

use crate::devices::{BatteryState, DeviceBattery, DeviceKind};
use crate::ffi::*;
use crate::worker;
use std::io::Read;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::SystemTime;

/// Prefer the portable helper installed alongside Pixo. Keep isolated profiles independent.
pub fn hub_path() -> PathBuf {
    if !pixo_core::paths::is_test_copy() {
        let bundled = pixo_core::paths::install_dir().join("Tools/BatteryHub/BatteryHub.exe");
        if bundled.is_file() {
            return bundled;
        }
    }
    pixo_core::paths::tools_dir().join("BatteryHub").join("BatteryHub.exe")
}

/// True when the tool has been fetched. Instant (one file check).
pub fn hub_available() -> bool {
    hub_path().is_file()
}

/// The job the running tool (and anything it starts) lives in: closing it ends them all.
static RUNNING: Mutex<Option<(u64, Owned)>> = Mutex::new(None);
static RUN: Mutex<u64> = Mutex::new(0);

fn end(run: Option<u64>) -> bool {
    let mut r = RUNNING.lock().unwrap_or_else(|p| p.into_inner());
    if r.as_ref().is_some_and(|(id, _)| run.is_none_or(|want| want == *id)) {
        *r = None; // (the handle closes: kill-on-close)
        return true;
    }
    false
}

/// Pixo is closing (or updating the tool): a run still going is ended, so its files are never held. Instant.
pub fn stop_running() {
    end(None);
}

/// One run of the tool (about 5 s, 25 s at most): the devices it found, or `None` when it couldn't run. **Blocks**:
/// the service calls it on a thread of its own.
pub(crate) fn read() -> Option<Vec<(String, DeviceBattery)>> {
    let path = hub_path();
    if !path.is_file() {
        return None;
    }
    let mut cmd = Command::new(&path);
    cmd.arg("--json").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    cmd.creation_flags(0x0800_0000 | 0x0000_4000); // CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS
    if let Some(dir) = path.parent() {
        cmd.current_dir(dir);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            pixo_core::log!("batteryhub: {e}");
            return None;
        }
    };
    let run = {
        let mut r = RUN.lock().unwrap_or_else(|p| p.into_inner());
        *r += 1;
        *r
    };
    let mut in_job = false;
    unsafe {
        let job = Owned(CreateJobObjectW(std::ptr::null(), std::ptr::null()));
        if job.ok() {
            in_job = true;
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.LimitFlags = 0x2000; // KILL_ON_JOB_CLOSE
            SetInformationJobObject(job.0, 9, &info as *const _ as *const _, std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32);
            AssignProcessToJobObject(job.0, child.as_raw_handle() as Handle);
            *RUNNING.lock().unwrap_or_else(|p| p.into_inner()) = Some((run, job));
        }
    }
    // a tool that hangs is ended after 25 s (its output then ends, and the read below returns)
    worker::after(25_000, move || {
        if end(Some(run)) {
            pixo_core::log!("batteryhub: no answer in 25 s, ended");
        }
    });
    let mut out = String::new();
    let read = child.stdout.take().map(|mut s| s.read_to_string(&mut out));
    let status = child.wait();
    let ended_by_us = in_job && !end(Some(run));
    if ended_by_us || !matches!(read, Some(Ok(_))) || status.is_err() {
        return None;
    }
    let parsed = parse(&out);
    if parsed.is_none() {
        pixo_core::log!("batteryhub: its answer made no sense");
    }
    parsed
}

/// The tool's printed list, as devices: `(key, battery)`. `None` when it isn't the JSON it should be. Pure.
pub fn parse(json: &str) -> Option<Vec<(String, DeviceBattery)>> {
    let mut list = Vec::new();
    let Some(start) = json.find('[') else { return Some(list) };
    let doc: serde_json::Value = serde_json::from_str(json[start..].trim_end()).ok()?;
    for d in doc.as_array()? {
        let s = |n: &str| d.get(n).and_then(|v| v.as_str()).unwrap_or("");
        let b = |n: &str| d.get(n).and_then(|v| v.as_bool()) == Some(true);
        if s("via").to_lowercase().contains("bluetooth") {
            continue; // Bluetooth: Pixo's own list has it
        }
        let level = d.get("percent").and_then(|v| v.as_i64()).filter(|p| (0..=100).contains(p)).map(|p| p as u8);
        let connected = d.get("connected").and_then(|v| v.as_bool()) != Some(false);
        let state = if !connected {
            BatteryState::Off
        } else if b("asleep") {
            BatteryState::Stale
        } else {
            BatteryState::Live
        };
        let kind = match s("kind").to_lowercase().as_str() {
            "mouse" => DeviceKind::Mouse,
            "headset" | "headphones" => DeviceKind::Headset,
            "keyboard" => DeviceKind::Keyboard,
            "controller" | "gamepad" => DeviceKind::Controller,
            "earbuds" => DeviceKind::Earbuds,
            "speaker" => DeviceKind::Speaker,
            _ => DeviceKind::Other,
        };
        if s("name").is_empty() {
            continue;
        }
        list.push((s("key").to_string(), DeviceBattery { kind, name: s("name").to_string(), level, charging: b("charging"), state, at: Some(SystemTime::now()) }));
    }
    Some(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_the_tool_prints() {
        // (the first entry is a real line from BatteryHub 1.1.0)
        let json = r#"some banner
[{"key":"hyperx:0995","name":"HyperX Cloud II Core Wireless","via":"2.4 GHz receiver","kind":"headset","percent":74,"level":"","detail":"","charging":false,"asleep":false,"connected":true,"millivolts":3929,"graceSec":0},
 {"key":"logi:c547","name":"G502 X","via":"Lightspeed","kind":"Mouse","percent":31,"charging":true,"asleep":true},
 {"key":"bt:1","name":"Buds","via":"Bluetooth LE","kind":"earbuds","percent":50},
 {"key":"x","name":"","kind":"mouse","percent":50},
 {"key":"rz:1","name":"Off pad","kind":"gamepad","percent":250,"connected":false},
 {"key":"k","name":"Board","kind":"keyboard","percent":null}]
"#;
        let l = parse(json).unwrap();
        assert_eq!(l.len(), 4);
        assert_eq!((l[0].0.as_str(), l[0].1.kind, l[0].1.name.as_str(), l[0].1.level, l[0].1.charging, l[0].1.state), ("hyperx:0995", DeviceKind::Headset, "HyperX Cloud II Core Wireless", Some(74), false, BatteryState::Live));
        assert_eq!((l[1].1.kind, l[1].1.level, l[1].1.charging, l[1].1.state), (DeviceKind::Mouse, Some(31), true, BatteryState::Stale));
        assert_eq!((l[2].1.kind, l[2].1.level, l[2].1.state), (DeviceKind::Controller, None, BatteryState::Off));
        assert_eq!((l[3].1.kind, l[3].1.level, l[3].1.state), (DeviceKind::Keyboard, None, BatteryState::Live));
    }

    #[test]
    fn odd_answers() {
        assert_eq!(parse("nothing here"), Some(Vec::new()));
        assert_eq!(parse("[]"), Some(Vec::new()));
        assert_eq!(parse("[{\"key\":"), None);
        assert_eq!(parse("[1, 2]"), Some(Vec::new()));
    }
}
