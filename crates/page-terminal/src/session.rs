//! Lazily started, persistent PowerShell. Two stream barriers delimit each run.
//! Each session owns its own queue, so stopping cannot leak output into a new run.
use pixo_core::Wake;
use std::{
    collections::VecDeque,
    io::{self, BufRead, BufReader, Read, Write},
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{mpsc, Arc, Mutex},
    thread,
};
use windows::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::JobObjects::*,
};

pub const LIMIT: usize = 1500;
pub struct Done {
    pub code: i32,
    pub failed: bool,
    pub folder: String,
}
#[derive(Default)]
pub struct Batch {
    pub output: VecDeque<(String, bool)>,
    pub lost: usize,
    pub done: Option<Done>,
    pub shell: Option<&'static str>,
    pub dead: bool,
}
#[derive(Default)]
struct Queue {
    batch: Batch,
    bytes: usize,
    code: Option<(i32, String)>,
    error_end: bool,
    failed: bool,
    running: bool,
}
impl Queue {
    fn line(&mut self, s: String, err: bool) {
        self.failed |= err;
        self.bytes += s.len();
        self.batch.output.push_back((s, err));
        while self.batch.output.len() > LIMIT || self.bytes > 2 * 1024 * 1024 {
            self.bytes -= self.batch.output.pop_front().unwrap().0.len();
            self.batch.lost += 1;
        }
    }
    fn accept(&mut self, s: &str, err: bool, marker: &str) -> bool {
        if !self.running {
            return false;
        }
        let Some((prefix, rest)) = s.split_once(marker) else {
            self.line(clean(s), err);
            return false;
        };
        if !prefix.is_empty() {
            self.line(clean(prefix), err);
        }
        if err {
            self.error_end = true;
        } else {
            let (code, folder) = rest.split_once(' ').unwrap_or((rest, ""));
            self.code = Some((code.trim().parse().unwrap_or(-1), folder.into()));
        }
        if self.error_end && self.code.is_some() {
            let (code, folder) = self.code.take().unwrap();
            self.batch.done = Some(Done {
                code,
                folder,
                failed: self.failed || code != 0,
            });
            self.running = false;
            return true;
        }
        false
    }
}
type Shared = Arc<Mutex<Queue>>;
fn clean(s: &str) -> String {
    if !s.contains('\x1b') {
        return s.trim_end().into();
    }
    let mut out = String::new();
    let mut iter = s.chars();
    while let Some(c) = iter.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        match iter.next() {
            Some('[') => {
                iter.find(|c| ('@'..='~').contains(c));
            }
            Some(']') => {
                while let Some(x) = iter.next() {
                    if x == '\x07' || (x == '\x1b' && iter.next() == Some('\\')) {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out.trim_end().into()
}
fn read(pipe: impl Read + Send + 'static, err: bool, q: Shared, wake: Wake, marker: String) {
    thread::spawn(move || {
        let mut input = BufReader::new(pipe);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match input.by_ref().take(65536).read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                _ => {}
            }
            let text = String::from_utf8_lossy(&buf);
            if q.lock()
                .unwrap()
                .accept(text.trim_end_matches(['\r', '\n']), err, &marker)
            {
                wake();
            }
        }
        let mut q = q.lock().unwrap();
        q.batch.dead = true;
        drop(q);
        wake();
    });
}
struct Process {
    child: Child,
    job: HANDLE,
}
impl Drop for Process {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.job);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
fn start(folder: &str) -> io::Result<(Process, &'static str)> {
    let mut paths = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .filter(|p| p.is_absolute())
        .map(|p| p.join("pwsh.exe"))
        .collect::<Vec<_>>();
    paths.push(
        PathBuf::from(std::env::var_os("ProgramFiles").unwrap_or_default())
            .join(r"PowerShell\7\pwsh.exe"),
    );
    let (exe, name) = match paths.into_iter().find(|p| p.is_file()) {
        Some(p) => (p, "PowerShell 7"),
        None => (
            PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_default())
                .join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
            "Windows PowerShell",
        ),
    };
    let child = Command::new(exe)
        .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", "-"])
        .env("NO_COLOR", "1")
        .env("TERM", "dumb")
        .creation_flags(0x08000000)
        .current_dir(folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut p = Process {
        child,
        job: HANDLE::default(),
    };
    unsafe {
        p.job = CreateJobObjectW(None, windows::core::PCWSTR::null()).map_err(io::Error::other)?;
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(
            p.job,
            JobObjectExtendedLimitInformation,
            &info as *const _ as _,
            std::mem::size_of_val(&info) as u32,
        )
        .map_err(io::Error::other)?;
        AssignProcessToJobObject(p.job, HANDLE(p.child.as_raw_handle()))
            .map_err(io::Error::other)?;
    }
    Ok((p, name))
}
fn literal(s: &str) -> String {
    let mut out = String::from("'");
    // Legacy Windows PowerShell can bind stdin to its OEM codepage before
    // the UTF-8 initialization runs. Keep the wire format ASCII on both shells.
    for c in s.encode_utf16() {
        if !(32..=126).contains(&c) || c == 39 {
            out.push_str(&format!("' + [char]{c} + '"));
        } else {
            out.push(c as u8 as char);
        }
    }
    out.push('\'');
    out
}
pub struct Session {
    queue: Shared,
    tx: mpsc::Sender<String>,
}
impl Session {
    pub fn new(folder: String, wake: Wake) -> Self {
        let (tx, rx) = mpsc::channel::<String>();
        let queue = Shared::default();
        let q = queue.clone();
        thread::spawn(move || {
            let work = || -> io::Result<()> {
                let (mut p, name) = start(&folder)?;
                q.lock().unwrap().batch.shell = Some(name);
                let suffix = format!("PIXO{}_{} ", p.child.id(), pixo_core::time::tick_ms());
                let marker = format!("\x01{suffix}");
                read(
                    p.child.stdout.take().unwrap(),
                    false,
                    q.clone(),
                    wake.clone(),
                    marker.clone(),
                );
                read(
                    p.child.stderr.take().unwrap(),
                    true,
                    q.clone(),
                    wake.clone(),
                    marker,
                );
                let mut stdin = p.child.stdin.take().unwrap();
                let (send, commands) = mpsc::channel::<String>();
                let writer = q.clone();
                let signal = wake.clone();
                thread::spawn(move || {
                    let write = || -> io::Result<()> {
                        writeln!(stdin,"[Console]::InputEncoding=[Console]::OutputEncoding=$OutputEncoding=[Text.Encoding]::UTF8; $ProgressPreference='SilentlyContinue'; $PSDefaultParameterValues['Format-Table:AutoSize']=$true; if ($PSStyle) {{ $PSStyle.OutputRendering='PlainText' }}")?;
                        for command in commands {
                            writeln!(
                                stdin,
                                "$global:LASTEXITCODE=0\n. ([ScriptBlock]::Create({}))",
                                literal(&command)
                            )?;
                            writeln!(stdin,"[Console]::Out.WriteLine(\"$([char]1){suffix}$LASTEXITCODE $((Get-Location).ProviderPath)\")\n[Console]::Error.WriteLine(\"$([char]1){suffix}\")")?;
                            stdin.flush()?;
                        }
                        Ok(())
                    };
                    if write().is_err() {
                        writer.lock().unwrap().batch.dead = true;
                        signal();
                    }
                });
                // Closing the sender ends the job even when the writer is blocked on a large paste.
                for command in rx {
                    if send.send(command).is_err() {
                        break;
                    }
                }
                Ok(())
            };
            if let Err(e) = work() {
                let mut state = q.lock().unwrap();
                state.line(e.to_string(), true);
                state.batch.dead = true;
                drop(state);
                wake();
            }
        });
        Self { queue, tx }
    }
    pub fn run(&self, cmd: String) {
        let mut q = self.queue.lock().unwrap();
        q.error_end = false;
        q.code = None;
        q.failed = false;
        q.running = true;
        if self.tx.send(cmd).is_err() {
            q.batch.dead = true;
        }
    }
    // The UI drains output only while visible. Check the worker itself when
    // the updater needs to decide whether it can close a hidden Terminal.
    pub fn busy(&self) -> bool {
        let q = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        q.running && !q.batch.dead
    }
    pub fn take(&self) -> Batch {
        let mut q = self.queue.lock().unwrap();
        q.bytes = 0;
        std::mem::take(&mut q.batch)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn marks_wait_for_both_streams() {
        let mut q = Queue {
            running: true,
            ..Default::default()
        };
        assert!(!q.accept("hello@0 D:\\a b", false, "@"));
        assert!(q.accept("error@", true, "@"));
        let done = q.batch.done.unwrap();
        assert!(done.failed);
        assert_eq!(done.folder, r"D:\a b");
        assert_eq!(q.batch.output.len(), 2);
    }
    #[test]
    fn hidden_command_stops_blocking_restart_without_draining_output() {
        let (tx, _rx) = mpsc::channel();
        let session = Session { queue: Shared::default(), tx };
        session.run("example".to_owned());
        assert!(session.busy());
        session.queue.lock().unwrap().accept("output@0 D:\\", false, "@");
        assert!(session.busy());
        session.queue.lock().unwrap().accept("@", true, "@");
        assert!(!session.busy());
        assert!(session.take().done.is_some());
    }
    #[test]
    fn controls_and_quotes() {
        assert_eq!(clean("\x1b[31mred\x1b[0m  "), "red");
        assert_eq!(literal("'\n"), "'' + [char]39 + '' + [char]10 + ''");
    }
    #[test]
    fn bounded_queue() {
        let mut q = Queue::default();
        for i in 0..2000 {
            q.line(i.to_string(), false);
        }
        assert_eq!(q.batch.lost, 500);
        assert_eq!(q.batch.output.len(), LIMIT);
    }
}

#[test]
#[ignore = "Starts a real local PowerShell with a private scratch directory"]
fn shell_smoke() {
    let folder = std::env::var("PIXO_DATA").expect("set PIXO_DATA to a scratch directory");
    let subdir = std::path::Path::new(&folder).join("sub dir");
    std::fs::create_dir_all(&subdir).unwrap();
    let session = Session::new(folder, pixo_core::no_wake());
    let run = |script: &str| {
        session.run(script.into());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(12);
        let mut output = Vec::new();
        loop {
            let batch = session.take();
            output.extend(batch.output);
            assert!(!batch.dead, "shell died: {output:?}");
            if let Some(done) = batch.done {
                return (done, output);
            }
            assert!(std::time::Instant::now() < deadline, "timeout: {output:?}");
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
    };
    let (d, lines) = run("$pixoTest='héllo'\nSet-Location -LiteralPath 'sub dir'");
    assert!(!d.failed, "{lines:?}");
    assert!(
        std::path::Path::new(&d.folder).ends_with("sub dir"),
        "{}",
        d.folder
    );
    let (d, lines) = run("[Console]::Write($pixoTest)");
    assert!(!d.failed);
    assert!(lines.contains(&("héllo".to_string(), false)), "{lines:?}");
    let (d, lines) = run("[Console]::Error.Write('expected')");
    assert!(d.failed);
    assert!(lines.contains(&("expected".to_string(), true)), "{lines:?}");
    assert!(!run("Write-Output 'last run'").0.failed);
}
