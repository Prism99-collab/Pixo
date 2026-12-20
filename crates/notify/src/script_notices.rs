//! Notices from your own scripts and builds: `Pixo.exe --notify "Build done" [--title CI] [--icon ok|fail|warn|info]
//! [--seconds 4]` hands one line to the running notch and exits (0 shown, 1 Pixo isn't running or has them off,
//! 2 nothing to say). The two copies talk over a named pipe only this Windows user can open; the running one reads at
//! most 4 KB per notice, waits 2 s at most for it, and shows plain text only (nothing in a notice is ever run or
//! opened). The same command line and the same pipe as Pixo 2.

use crate::center::ScriptNotice;
use std::ffi::c_void;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::{HSTRING, PWSTR};
use windows::Win32::Foundation::{CloseHandle, LocalFree, HANDLE, HLOCAL};
use windows::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1, SE_KERNEL_OBJECT};
use windows::Win32::Security::{EqualSid, GetTokenInformation, TokenUser, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER};
use windows::Win32::Storage::FileSystem::{ReadFile, FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND};
use windows::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PeekNamedPipe, WaitNamedPipeW, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

const MAX_BYTES: usize = 4096;
const ICONS: [&str; 4] = ["info", "ok", "fail", "warn"];

/// This Windows user: the token's user record (the SID points into it) and the SID as text.
struct Me {
    record: Vec<u64>,
    text: String,
}

impl Me {
    fn sid(&self) -> PSID {
        unsafe { (*(self.record.as_ptr() as *const TOKEN_USER)).User.Sid }
    }
}

fn me() -> Option<Me> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
        let mut record = vec![0u64; 32]; // (u64s: aligned as the record needs)
        let mut len = 0u32;
        let got = GetTokenInformation(token, TokenUser, Some(record.as_mut_ptr() as *mut c_void), 256, &mut len);
        let _ = CloseHandle(token);
        got.ok()?;
        let me = Me { record, text: String::new() };
        let mut text = PWSTR::null();
        ConvertSidToStringSidW(me.sid(), &mut text).ok()?;
        let sid = text.to_string().ok();
        LocalFree(Some(HLOCAL(text.0 as *mut c_void)));
        Some(Me { text: sid?, ..me })
    }
}

fn pipe_path(me: Option<&Me>) -> String {
    let user = me.map(|m| m.text.clone()).unwrap_or_else(|| std::env::var("USERNAME").unwrap_or_default());
    format!(r"\\.\pipe\Pixo.Notify.{user}")
}

/// What a notice may hold: one short line of text, a short title, a known icon, 1.5 to 12 seconds. `None`: nothing
/// to say. Instant.
pub fn clean(n: ScriptNotice) -> Option<ScriptNotice> {
    fn line(s: &str, max: usize) -> String {
        // (new lines, tabs: one space)
        let plain: String = s.chars().filter(|c| c.is_whitespace() || !c.is_control()).collect();
        let one: Vec<char> = plain.split_whitespace().collect::<Vec<_>>().join(" ").chars().collect();
        if one.len() <= max {
            one.into_iter().collect()
        } else {
            one[..max - 1].iter().collect::<String>() + "…"
        }
    }
    if n.text.trim().is_empty() {
        return None;
    }
    Some(ScriptNotice {
        text: line(&n.text, 120),
        title: n.title.as_deref().filter(|t| !t.trim().is_empty()).map(|t| line(t, 40)),
        icon: if ICONS.contains(&n.icon.as_str()) { n.icon } else { "info".into() },
        seconds: if n.seconds.is_nan() || n.seconds <= 0.0 { 4.0 } else { n.seconds.clamp(1.5, 12.0) },
    })
}

/// The notice a command line asks for (`--notify`, `--title`, `--icon`, `--seconds`), or `None` when it says nothing.
fn from_args(args: &[String]) -> Option<ScriptNotice> {
    let arg = |name: &str| args.iter().position(|a| a.eq_ignore_ascii_case(name)).and_then(|i| args.get(i + 1));
    let text = arg("--notify")?.trim();
    if text.is_empty() {
        return None;
    }
    Some(ScriptNotice {
        text: text.to_string(),
        title: arg("--title").map(|t| t.trim().to_string()),
        icon: arg("--icon").map_or("info".into(), |i| i.to_lowercase()),
        seconds: arg("--seconds").and_then(|s| s.trim().parse().ok()).unwrap_or(0.0),
    })
}

/// The second copy (`Pixo.exe --notify …`): sends what the command line says to the running Pixo and returns the
/// exit code: 0 handed over, 1 Pixo isn't running (or has script notices off), 2 nothing to say (or more than 4 KB).
/// **Blocks** up to a second and a half while the pipe is busy.
pub fn send(args: &[String]) -> i32 {
    let me = me();
    send_to(&pipe_path(me.as_ref()), me.as_ref(), args)
}

fn send_to(path: &str, me: Option<&Me>, args: &[String]) -> i32 {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    let Some(notice) = from_args(args) else { return 2 };
    let Ok(bytes) = serde_json::to_vec(&notice) else { return 2 };
    if bytes.len() > MAX_BYTES {
        return 2;
    }
    let start = Instant::now();
    let mut pipe = loop {
        // (identification only: whoever holds the pipe can't act as this user)
        match std::fs::OpenOptions::new().write(true).security_qos_flags(0x0001_0000).open(path) {
            Ok(pipe) => break pipe,
            // busy with another notice: wait for its turn
            Err(e) if e.raw_os_error() == Some(231) && start.elapsed() < Duration::from_millis(1500) => {
                let _ = unsafe { WaitNamedPipeW(&HSTRING::from(path), 300) };
            }
            Err(_) => return 1,
        }
    };
    // only a pipe this same user made: another account's program can't pose as Pixo and read the notice
    let mine = me.is_some_and(|me| unsafe {
        let (mut owner, mut descriptor) = (PSID::default(), PSECURITY_DESCRIPTOR::default());
        let ok = GetSecurityInfo(HANDLE(pipe.as_raw_handle()), SE_KERNEL_OBJECT, OWNER_SECURITY_INFORMATION, Some(&mut owner), None, None, None, Some(&mut descriptor)).is_ok() && EqualSid(owner, me.sid()).is_ok();
        LocalFree(Some(HLOCAL(descriptor.0)));
        ok
    });
    if mine && pipe.write_all(&bytes).and_then(|_| pipe.flush()).is_ok() {
        0
    } else {
        1
    }
}

/// The running copy's ear for script notices. Dropping it stops listening.
pub struct Listener {
    stop: Arc<AtomicBool>,
    path: String,
    thread: Option<std::thread::JoinHandle<()>>,
}

/// Starts listening: each notice that arrives is cleaned and handed to `show`, on the listener's own thread (which
/// sleeps until a script connects). Instant. With the pipe taken (another Pixo of this user runs), it tries again
/// later, quietly.
pub fn listen(show: impl Fn(ScriptNotice) + Send + 'static) -> Listener {
    let me = me();
    listen_on(pipe_path(me.as_ref()), me, show)
}

fn listen_on(path: String, me: Option<Me>, show: impl Fn(ScriptNotice) + Send + 'static) -> Listener {
    let stop = Arc::new(AtomicBool::new(false));
    let (flag, name) = (stop.clone(), path.clone());
    let sid = me.map(|m| m.text);
    let thread = std::thread::Builder::new().name("Script notices".into()).spawn(move || serve(&name, sid.as_deref(), &flag, &show)).ok();
    Listener { stop, path, thread }
}

impl Listener {
    /// Stops listening. **Blocks** a moment (until the listener's thread has let go of the pipe).
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Release);
        // (the thread sleeps waiting for a script: knocking wakes it)
        drop(std::fs::OpenOptions::new().write(true).open(&self.path));
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The pipe: one at a time, inbound, local only, and open to this Windows user alone (who also owns it).
fn create(path: &str, sid: Option<&str>) -> Option<HANDLE> {
    unsafe {
        let mut descriptor = PSECURITY_DESCRIPTOR::default();
        let sid = sid?;
        ConvertStringSecurityDescriptorToSecurityDescriptorW(&HSTRING::from(format!("O:{sid}D:P(A;;GA;;;{sid})")), SDDL_REVISION_1, &mut descriptor, None).ok()?;
        let sa = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: descriptor.0, bInheritHandle: false.into() };
        let pipe = CreateNamedPipeW(&HSTRING::from(path), PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS, 1, 0, MAX_BYTES as u32 + 1, 0, Some(&sa));
        LocalFree(Some(HLOCAL(descriptor.0)));
        (!pipe.is_invalid()).then_some(pipe)
    }
}

/// What one script sent: at most 4 KB, within 2 s (a script that connects and says nothing doesn't hold the pipe).
fn read(pipe: HANDLE) -> Option<Vec<u8>> {
    let (start, mut bytes) = (Instant::now(), Vec::new());
    loop {
        let mut waiting = 0u32;
        if unsafe { PeekNamedPipe(pipe, None, 0, None, Some(&mut waiting), None) }.is_err() {
            return Some(bytes); // the script closed its end: that was all
        }
        if waiting > 0 {
            let mut chunk = [0u8; MAX_BYTES + 1];
            let (want, mut got) = ((waiting as usize).min(MAX_BYTES + 1 - bytes.len()), 0u32);
            unsafe { ReadFile(pipe, Some(&mut chunk[..want]), Some(&mut got), None) }.ok()?;
            bytes.extend_from_slice(&chunk[..got as usize]);
            if bytes.len() > MAX_BYTES {
                return None;
            }
        } else if start.elapsed() > Duration::from_secs(2) {
            return None;
        } else {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn serve(path: &str, sid: Option<&str>, stop: &AtomicBool, show: &dyn Fn(ScriptNotice)) {
    let mut fails = 0u32;
    while !stop.load(Ordering::Acquire) {
        let Some(pipe) = create(path, sid) else {
            // a pipe that won't open (another Pixo has it): never a busy loop, never a log line a second
            if fails == 0 {
                pixo_core::log!("script notices: the pipe can't be opened (tried again later)");
            }
            fails = (fails + 1).min(6);
            let until = Instant::now() + Duration::from_millis(1000 << fails);
            while Instant::now() < until && !stop.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(250));
            }
            continue;
        };
        fails = 0;
        while !stop.load(Ordering::Acquire) {
            // (535: the script connected before we waited for it)
            let connected = unsafe { ConnectNamedPipe(pipe, None) }.map_or_else(|e| e.code().0 as u32 & 0xFFFF == 535, |_| true);
            if connected && !stop.load(Ordering::Acquire) {
                let notice = read(pipe).filter(|b| !b.is_empty()).and_then(|b| serde_json::from_slice::<ScriptNotice>(&b).ok()).and_then(clean);
                if let Some(n) = notice {
                    show(n);
                }
            }
            let _ = unsafe { DisconnectNamedPipe(pipe) };
            if !connected {
                break; // the pipe broke: made again
            }
        }
        let _ = unsafe { CloseHandle(pipe) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_notice_is_one_short_plain_line() {
        let n = clean(ScriptNotice { text: " Build\r\n\tdone \u{7} ".into(), title: Some("  ".into()), icon: "rocket".into(), seconds: 0.0 }).unwrap();
        assert_eq!(n, ScriptNotice { text: "Build done".into(), title: None, icon: "info".into(), seconds: 4.0 });
        let long = clean(ScriptNotice { text: "é".repeat(500), title: Some("t".repeat(90)), icon: "fail".into(), seconds: 99.0 }).unwrap();
        assert_eq!((long.text.chars().count(), long.text.ends_with('…'), long.title.unwrap().chars().count(), long.icon.as_str(), long.seconds), (120, true, 40, "fail", 12.0));
        assert_eq!(clean(ScriptNotice { text: "x".into(), seconds: 0.2, ..ScriptNotice::default() }).unwrap().seconds, 1.5);
        assert_eq!(clean(ScriptNotice { text: "x".into(), seconds: f64::NAN, ..ScriptNotice::default() }).unwrap().seconds, 4.0);
        assert_eq!(clean(ScriptNotice { text: " \n ".into(), ..ScriptNotice::default() }), None);
    }

    #[test]
    fn the_command_line_is_pixo_2_s() {
        let n = from_args(&args(&["--NOTIFY", " Build done ", "--title", "CI", "--icon", "OK", "--seconds", "2.5"])).unwrap();
        assert_eq!(n, ScriptNotice { text: "Build done".into(), title: Some("CI".into()), icon: "ok".into(), seconds: 2.5 });
        assert_eq!(from_args(&args(&["--notify", "x"])).unwrap(), ScriptNotice { text: "x".into(), title: None, icon: "info".into(), seconds: 0.0 });
        assert_eq!(from_args(&args(&["--notify"])), None);
        assert_eq!(from_args(&args(&["--title", "CI"])), None);
        // the JSON on the pipe is Pixo 2's
        assert_eq!(serde_json::to_string(&n).unwrap(), r#"{"Text":"Build done","Title":"CI","Icon":"ok","Seconds":2.5}"#);
        assert_eq!(serde_json::from_str::<ScriptNotice>(r#"{"Text":"x","Title":null,"Icon":"info","Seconds":0}"#).unwrap().title, None);
    }

    #[test]
    fn a_notice_goes_from_one_copy_to_the_other() {
        crate::sandbox();
        // (a pipe of the test's own: a Pixo running on this PC never hears it)
        let me = me().expect("this user's SID");
        assert!(me.text.starts_with("S-1-"));
        let path = format!(r"\\.\pipe\Pixo.Notify.test-{}", std::process::id());
        assert_eq!(send_to(&path, Some(&me), &args(&["--notify", "nobody listens"])), 1);
        assert_eq!(send_to(&path, Some(&me), &args(&["--notify", "  "])), 2);

        let (tx, rx) = mpsc::channel();
        let mut listener = listen_on(path.clone(), self::me(), move |n| drop(tx.send(n)));
        let sent = (0..100).find_map(|_| {
            std::thread::sleep(Duration::from_millis(20));
            Some(send_to(&path, Some(&me), &args(&["--notify", "Build\ndone", "--icon", "ok", "--seconds", "30"]))).filter(|code| *code == 0)
        });
        assert_eq!(sent, Some(0));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), ScriptNotice { text: "Build done".into(), title: None, icon: "ok".into(), seconds: 12.0 });
        // too much to say: refused by the sender; the next one still gets through
        assert_eq!(send_to(&path, Some(&me), &args(&["--notify", &"x".repeat(5000)])), 2);
        assert_eq!(send_to(&path, Some(&me), &args(&["--notify", "second", "--title", "CI"])), 0);
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap().title.as_deref(), Some("CI"));
        listener.stop();
        assert_eq!(send_to(&path, Some(&me), &args(&["--notify", "after it stopped"])), 1);
    }
}
