//! Optional Windows TailRemote host. Never start a listener on page entry.
//! CLI output can contain credentials, peer names and addresses. Never log it.
use super::*;
use std::{
    os::windows::process::CommandExt,
    process::{Command, Stdio},
};

// Direct Windows packages. Let the browser and Windows handle installer consent.
const HOST: &str = "https://github.com/LewisOrton/tailremote/releases/latest/download/TailRemote-windows-x64-setup.exe";
const VPN: &str = "https://pkgs.tailscale.com/stable/tailscale-setup-latest.exe";
const MOBILE: &str = "https://tailscale.com/download";
const GUIDE: &str = "https://tailremote.com/docs";

fn installed_binary(folder: &str, binary: &str) -> Option<PathBuf> {
    ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"]
        .iter()
        .filter_map(std::env::var_os)
        .map(|dir| PathBuf::from(dir).join(folder).join(binary))
        .find(|file| file.is_absolute() && file.is_file())
}

fn tailscale_ui() -> Option<PathBuf> {
    installed_binary("Tailscale", "tailscale-ipn.exe")
}

fn host_binary(binary: &str) -> Option<PathBuf> {
    installed_binary("TailRemote", binary).or_else(|| {
        // A custom installation registers this location machine-wide. Never
        // consult PATH, the current directory or a user-supplied command.
        use std::os::windows::ffi::OsStringExt;
        use windows::{
            core::w,
            Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ},
        };
        let mut buf = [0u16; 1024];
        let mut size = std::mem::size_of_val(&buf) as u32;
        // SAFETY: byte count describes the entire writable UTF-16 buffer.
        unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                w!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\TailRemote"),
                w!("InstallLocation"),
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut size),
            )
        }
        .ok()
        .ok()?;
        let end = buf.iter().position(|&c| c == 0)?;
        let path = PathBuf::from(std::ffi::OsString::from_wide(&buf[..end])).join(binary);
        (path.is_absolute()
            && !path.as_os_str().to_string_lossy().starts_with(r"\\")
            && path.is_file())
        .then_some(path)
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum App {
    Host,
    Tailscale,
}

impl App {
    fn path(self) -> Option<PathBuf> {
        match self {
            Self::Host => host_binary("TailRemote.exe"),
            Self::Tailscale => tailscale_ui(),
        }
    }
    fn installed(self, s: &Status) -> bool {
        match self {
            Self::Host => s.installed,
            Self::Tailscale => s.tailscale_installed,
        }
    }
    fn label(self, s: &Status) -> &'static str {
        match (self, self.installed(s)) {
            (Self::Host, true) => "Open TailRemote",
            (Self::Host, false) => "Get TailRemote",
            (Self::Tailscale, true) => "Open Tailscale",
            (Self::Tailscale, false) => "Get Tailscale",
        }
    }
    fn download(self) -> &'static str {
        match self {
            Self::Host => HOST,
            Self::Tailscale => VPN,
        }
    }
}

#[derive(Default)]
struct Status {
    installed: bool,
    running: bool,
    connected: bool,
    tail: Option<String>,
    tailscale_installed: bool,
    tail_hint: Option<&'static str>,
    direct: Vec<String>,
    lan_enabled: bool,
    error: Option<&'static str>,
}

fn tail_url(url: &str) -> bool {
    let Some(host) = url.strip_prefix("https://") else {
        return false;
    };
    let host = host.trim_end_matches('/');
    let host = host.strip_suffix(":7443").unwrap_or(host);
    host.to_ascii_lowercase().ends_with(".ts.net")
        && host
            .split('.')
            .all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
}

fn local_url(url: &str) -> bool {
    let Some((addr, token)) = url
        .strip_prefix("http://")
        .and_then(|s| s.split_once("/t/"))
    else {
        return false;
    };
    addr.parse::<std::net::SocketAddrV4>()
        .is_ok_and(|a| a.ip().is_private() && a.port() != 0)
        && (6..=128).contains(&token.len())
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn parse(text: &str) -> Status {
    let mut s = Status {
        installed: true,
        ..Default::default()
    };
    let mut direct = false;
    for line in text.lines() {
        if let Some((key, value)) = line
            .split_once(':')
            .filter(|_| !line.starts_with(char::is_whitespace))
        {
            let value = value.trim();
            direct = key == "Direct" && value.starts_with("enabled");
            if key == "Direct" {
                s.lan_enabled = direct;
            }
            match key {
                "Status" => s.running = matches!(value, "Ready" | "Action required"),
                "URL" if tail_url(value) => s.tail = Some(value.into()),
                "URL" if !matches!(value, "" | "(unavailable)") => {
                    s.tail_hint = Some("Check the host HTTPS link.")
                }
                "Sessions" => s.connected = !matches!(value, "none" | "0"),
                _ => {}
            }
        } else if direct {
            if let Some(url) = line.trim().strip_prefix("- ").filter(|url| local_url(url)) {
                if !s.direct.iter().any(|entry| entry == url) {
                    s.direct.push(url.into());
                }
            }
        }
    }
    if !s.running {
        s.tail = None;
        s.direct.clear();
        if !text.contains("Not running") {
            s.error = Some("Check TailRemote, then refresh.");
        }
    }
    s
}

fn prefer_adapter(urls: &mut [String], address: std::net::Ipv4Addr) {
    let prefix = format!("http://{address}:");
    if let Some(index) = urls.iter().position(|url| url.starts_with(&prefix)) {
        urls[..=index].rotate_right(1);
    }
}

fn tail_reason(bytes: &[u8]) -> &'static str {
    // Tailscale returns a nonzero code while starting. Read only the few
    // fields we need, never display raw messages, hostnames or identities.
    #[derive(serde::Deserialize)]
    struct Backend {
        #[serde(rename = "BackendState")]
        state: String,
        #[serde(rename = "Self")]
        device: Option<Device>,
    }
    #[derive(serde::Deserialize)]
    struct Device {
        #[serde(rename = "Online")]
        online: Option<bool>,
    }
    let Ok(backend) = serde_json::from_slice::<Backend>(bytes) else {
        return "Check Tailscale status.";
    };
    match backend.state.as_str() {
        "NoState" | "Starting" => "Tailscale is starting.",
        "NeedsLogin" => "Sign in to Tailscale.",
        "NeedsMachineAuth" => "Approve this PC in Tailscale.",
        "Stopped" => "Tailscale is off.",
        "Running" if backend.device.and_then(|d| d.online) == Some(false) => {
            "Tailscale is offline."
        }
        "Running" => "Waiting for the host HTTPS link.",
        _ => "Check Tailscale status.",
    }
}

#[derive(Clone, Copy)]
enum Task {
    Check,
    Stop,
    DisableLan,
    EnableLan,
    Rotate,
}

// Bound the whole status check, including fallback probes. Drain both pipes
// while the CLI runs and never send private host output to the log.
fn run_cli(
    path: &std::path::Path,
    args: &[&str],
    deadline: std::time::Instant,
) -> Option<std::process::Output> {
    use std::{io::Read, time::Duration};
    if std::time::Instant::now() >= deadline {
        return None;
    }
    let mut child = Command::new(path)
        .args(args)
        .creation_flags(0x08000000)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    let (tx, rx) = mpsc::channel();
    let pipes: [Box<dyn Read + Send>; 2] = [
        Box::new(child.stdout.take().unwrap()),
        Box::new(child.stderr.take().unwrap()),
    ];
    for (index, pipe) in pipes.into_iter().enumerate() {
        let tx = tx.clone();
        if std::thread::Builder::new()
            .name("remote-output".into())
            .spawn(move || {
                let mut bytes = Vec::new();
                if pipe.take(256 * 1024).read_to_end(&mut bytes).is_ok() {
                    let _ = tx.send((index, bytes));
                }
            })
            .is_err()
        {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
    }
    drop(tx);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if std::time::Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(25))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    let mut streams = [Vec::new(), Vec::new()];
    for _ in 0..2 {
        let (i, bytes) = rx
            .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
            .ok()?;
        if bytes.len() >= 256 * 1024 {
            return None;
        }
        streams[i] = bytes;
    }
    let [stdout, stderr] = streams;
    Some(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

fn query(task: Task) -> Status {
    let tailscale_installed = tailscale_ui().is_some();
    let installed = App::Host.path().is_some();
    let Some(path) = host_binary("tailremote.com") else {
        return Status {
            installed,
            error: installed.then_some("Missing host CLI. Repair the install."),
            tailscale_installed,
            ..Default::default()
        };
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
    let run = |args: &[&str]| run_cli(&path, args, deadline);
    let failed = match task {
        Task::Check => false,
        Task::Stop => !run(&["stop"]).is_some_and(|o| o.status.success()),
        Task::EnableLan => !run(&["direct", "on"]).is_some_and(|o| o.status.success()),
        Task::Rotate => !run(&["direct", "rotate-token"]).is_some_and(|o| o.status.success()),
        Task::DisableLan => !run(&["direct", "off"]).is_some_and(|o| o.status.success()),
    };
    let mut s = if let Some(out) = run(&["status"]) {
        if out.stdout.is_empty() {
            parse(&String::from_utf8_lossy(&out.stderr))
        } else {
            parse(&String::from_utf8_lossy(&out.stdout))
        }
    } else {
        parse("")
    };
    s.installed = installed;
    s.tailscale_installed = tailscale_installed;
    if s.direct.len() > 1 {
        if let Some(address) = pixo_tools::phone_link::lan_address() {
            prefer_adapter(&mut s.direct, address);
        }
    }
    if s.running && s.tail.is_none() {
        // Ready can mean just the Direct listener is up. Only accept a
        // validated URL from this host. Never infer one from a peer or IP.
        s.tail = run(&["url"])
            .filter(|out| out.status.success())
            .and_then(|out| {
                let url = std::str::from_utf8(&out.stdout).ok()?.trim();
                tail_url(url).then(|| url.to_owned())
            });
        if s.tail.is_none() && s.tail_hint.is_none() {
            s.tail_hint = Some(
                if let Some(exe) = installed_binary("Tailscale", "tailscale.exe") {
                    run_cli(&exe, &["status", "--json", "--peers=false"], deadline)
                        .map(|out| tail_reason(&out.stdout))
                        .unwrap_or("Check Tailscale status.")
                } else if tailscale_installed {
                    "Check Tailscale status."
                } else {
                    "Install Tailscale on this PC."
                },
            );
        }
    }
    if std::time::Instant::now() >= deadline {
        s.error = Some("Check timed out. Try Refresh.");
    } else if failed {
        s.error = Some("Open TailRemote to finish.");
    }
    s
}

#[derive(Default)]
pub(super) struct Remote {
    state: Status,
    pending: Option<Receiver<Status>>,
    help: bool,
    settings: bool,
    armed: Option<usize>,
    lan: bool,
    route_selected: bool,
    retry_at: f64,
    retries: usize,
    setup_until: [f64; 2],
    setup_check: f64,
    index: usize,
    until: f64,
    confirm: f64,
    image: Option<Image>,
    reveal_on_check: bool,
    install_qr: Option<Image>,
    notice: Option<&'static str>,
}

impl Remote {
    pub(super) fn open(wake: &Wake) -> Self {
        let mut r = Self::default();
        r.request(Task::Check, wake);
        r
    }

    // Choose a working route once. Never switch a user-selected tab or expose a
    // LAN passcode just because the tailnet went offline during a refresh.
    fn apply_status(&mut self, status: Status, now: f64) {
        self.state = status;
        // Stop polling as soon as the requested installer finishes. A LAN user
        // who installed only the host should never keep probing for Tailscale.
        for app in [App::Host, App::Tailscale] {
            if app.installed(&self.state) || now >= self.setup_until[app as usize] {
                self.setup_until[app as usize] = 0.;
            }
        }
        if self.setup_until == [0.; 2] {
            self.setup_check = 0.;
        }
        if !self.route_selected {
            self.lan = self.state.tail.is_none() && !self.state.direct.is_empty();
        }
        if self.index >= self.state.direct.len() {
            self.index = 0;
        }
        self.retry_at = 0.;
        if self.state.running
            && !self.lan
            && self.state.tail.is_none()
            && self.state.tailscale_installed
            && self.state.error.is_none()
        {
            if let Some(delay) = [2., 5., 10.].get(self.retries) {
                self.retry_at = now + delay;
                self.retries += 1;
            }
        } else {
            self.retries = 0;
        }
    }

    fn select_route(&mut self, lan: bool) {
        self.hide();
        self.route_selected = true;
        self.lan = lan;
        self.index = 0;
        self.retries = 0;
        self.retry_at = 0.;
    }

    fn hide(&mut self) {
        self.reveal_on_check = false;
        self.image = None;
        self.until = 0.;
        self.confirm = 0.;
        self.armed = None;
        self.notice = None;
    }

    fn request(&mut self, task: Task, wake: &Wake) {
        if self.pending.is_some() {
            return;
        }
        self.hide();
        let (tx, rx) = mpsc::channel();
        let wake = wake.clone();
        if std::thread::Builder::new()
            .name("pixo-remote".into())
            .spawn(move || {
                if tx.send(query(task)).is_ok() {
                    wake();
                }
            })
            .is_ok()
        {
            self.pending = Some(rx);
        } else {
            self.notice = Some("Could not check the host.");
        }
    }

    fn url(&self) -> Option<&str> {
        if self.lan {
            self.state.direct.get(self.index).map(String::as_str)
        } else {
            self.state.tail.as_deref()
        }
    }

    fn use_app(&mut self, app: App, ui: &mut Ui) {
        self.hide();
        self.retries = 0;
        self.retry_at = 0.;
        let installed = app.installed(&self.state);
        match app.path() {
            Some(path) => self.launch(&path.to_string_lossy()),
            None if !installed => self.launch(app.download()),
            // A stale Open button must never trigger an unexpected download.
            None => self.notice = Some("App not found. Refresh to check."),
        }
        if !installed && self.notice.is_none() {
            self.setup_until[app as usize] = ui.st.time + 120.;
        }
        self.setup_check = ui.st.time + 2.;
        ui.wake_in(2.);
    }

    fn launch(&mut self, target: &str) {
        if !crate::search_page::launch(target) {
            self.notice = Some("Could not open this link.");
        }
    }

    pub(super) fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, x: f32, y: f32, wake: &Wake) -> bool {
        let th = cx.th;
        let now = ui.st.time;
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(s) => {
                    self.pending = None;
                    self.apply_status(s, now);
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.pending = None;
                    self.reveal_on_check = false;
                    self.notice = Some("Refresh to try again.");
                }
                Err(_) => {}
            }
        }
        if !cx.current {
            self.hide();
        }
        if self.setup_check > 0.
            && cx.current
            && self.pending.is_none()
            && self.image.is_none()
            && !self.reveal_on_check
            && !self.settings
        {
            if now >= self.setup_check {
                self.setup_check = if self.setup_until.iter().any(|&until| now < until) {
                    now + 6.
                } else {
                    0.
                };
                self.request(Task::Check, wake);
            } else {
                ui.wake_in(self.setup_check - now);
            }
        }
        if self.retry_at > 0.
            && cx.current
            && !self.settings
            && !self.help
            && self.pending.is_none()
        {
            if now >= self.retry_at && now >= self.confirm {
                self.retry_at = 0.;
                self.request(Task::Check, wake);
            } else {
                ui.wake_in(self.retry_at.max(self.confirm) - now);
            }
        }
        if self.reveal_on_check && self.pending.is_none() {
            self.reveal_on_check = false;
            if let Some(code) = self
                .url()
                .and_then(|u| qr::encode(u.as_bytes(), qr::Ecc::Medium))
            {
                self.image = ui.cv.g.image_from_bytes(&code.to_png(8), 512);
                self.until = now + 30.;
            }
            if self.image.is_none() && self.url().is_some() {
                self.notice = Some("QR unavailable. Open TailRemote.");
            }
        }
        if self.until > 0. && now >= self.until {
            self.hide();
        }
        let busy = self.pending.is_some();
        let back = circle_button(
            ui,
            th,
            id("remote.back"),
            rect(x, y, 26., 26.),
            "\u{E72B}",
            14.,
        );
        if cx.current && (back.clicked || ui.take_key(27, false, false)) {
            if self.settings {
                self.settings = false;
                self.hide();
            } else if self.install_qr.is_some() {
                self.install_qr = None;
            } else if self.help {
                self.help = false;
                self.hide();
            } else {
                return true;
            }
        }
        ui.cv.text(
            if self.settings {
                "Remote settings"
            } else if self.help {
                "Connect your phone"
            } else {
                "Remote control"
            },
            rect(x + 33., y, 185., 26.),
            &th.title(14.).middle(),
        );
        if self.settings {
            let lan = self.state.lan_enabled;
            let rows = [
                (
                    "TailRemote on Windows",
                    "Display, sign-in and remote unlock options",
                    "Open",
                    None,
                ),
                (
                    "LAN / VPN",
                    if lan {
                        "Turn off access through the local network."
                    } else {
                        "Use trusted networks only. Links grant control."
                    },
                    if lan { "Disable" } else { "Enable" },
                    Some(if lan {
                        Task::DisableLan
                    } else {
                        Task::EnableLan
                    }),
                ),
                (
                    "New LAN passcode",
                    "Old LAN links will stop working.",
                    "Replace",
                    Some(Task::Rotate),
                ),
            ];
            for (i, (name, detail, action, task)) in rows.into_iter().enumerate() {
                if i == 2 && !lan {
                    break;
                }
                let top = y + 34. + i as f32 * 45.;
                ui.cv.text(
                    name,
                    rect(x, top, 281., 18.),
                    &th.title(12.).middle().trim(),
                );
                ui.cv.text(
                    detail,
                    rect(x, top + 18., 286., 17.),
                    &th.text_dim(10.).middle().trim(),
                );
                let armed = self.armed == Some(i) && self.confirm > now;
                if armed {
                    ui.wake_in(self.confirm - now);
                }
                if capsule(
                    ui,
                    th,
                    mix(id("remote.setting"), i as u64),
                    rect(x + 290., top + 2., 105., 29.),
                    if armed { "Confirm" } else { action },
                    if armed { Tone::Accent } else { Tone::Plain },
                )
                .clicked
                    && !busy
                {
                    if let Some(task) = task {
                        if armed {
                            self.request(task, wake);
                        } else {
                            self.armed = Some(i);
                            self.confirm = now + 4.;
                        }
                    } else {
                        self.use_app(App::Host, ui);
                    }
                }
            }
            let info = if busy {
                "Updating…"
            } else {
                self.state
                    .error
                    .or(self.notice)
                    .unwrap_or("Hiding a QR code does not revoke access.")
            };
            ui.cv.text(
                info,
                rect(x, y + 175., 396., 19.),
                &th.text_dim(11.).middle().trim(),
            );
            return false;
        }
        if self.help {
            if let Some(img) = &self.install_qr {
                let card = rect(x, y + 37., 150., 150.);
                ui.cv.fill_rrect(card, 12., Color::WHITE);
                ui.cv.image(img, card.inset(3.), 0., 1., Fit::Contain);
                let col = x + 165.;
                ui.cv.text(
                    "Tailscale for your phone",
                    rect(col, y + 46., 230., 24.),
                    &th.title(14.).middle().trim(),
                );
                for (i, line) in [
                    "Scan to open tailscale.com.",
                    "Choose Android or iOS, then join",
                    "the same network as this PC.",
                ]
                .iter()
                .enumerate()
                {
                    ui.cv.text(
                        line,
                        rect(col, y + 76. + i as f32 * 18., 230., 18.),
                        &th.text(11.).middle().trim(),
                    );
                }
                if capsule(
                    ui,
                    th,
                    id("remote.desktop"),
                    rect(col, y + 147., 227., 31.),
                    App::Tailscale.label(&self.state),
                    Tone::Accent,
                )
                .clicked
                {
                    self.use_app(App::Tailscale, ui);
                }
                return false;
            }
            if capsule(
                ui,
                th,
                id("remote.mobile"),
                rect(x + 242., y, 153., 26.),
                "Tailscale for phone",
                Tone::Plain,
            )
            .clicked
            {
                self.install_qr = qr::encode(MOBILE.as_bytes(), qr::Ecc::Medium)
                    .and_then(|q| ui.cv.g.image_from_bytes(&q.to_png(8), 512));
                if self.install_qr.is_none() {
                    self.launch(MOBILE);
                }
                ui.animate();
            }
            let steps = if self.lan {
                [
                    (
                        "Use a trusted private network",
                        "Connect both devices to the same Wi-Fi.",
                    ),
                    (
                        "Open TailRemote on this PC",
                        "In Pixo, open Host settings and enable LAN / VPN.",
                    ),
                    (
                        "Choose the Wi-Fi address and scan",
                        "Keep the code private. Disable LAN when done.",
                    ),
                ]
            } else {
                [
                    (
                        "Install TailRemote on this PC",
                        "Run the downloaded setup, then open the host.",
                    ),
                    (
                        "Get Tailscale on your phone and PC",
                        "Sign into the same network. Enable tailnet HTTPS.",
                    ),
                    (
                        "Refresh here and scan the code",
                        "Open in your phone browser. No extra viewer needed.",
                    ),
                ]
            };
            for (i, (title, body)) in steps.iter().enumerate() {
                let top = y + 32. + i as f32 * 43.;
                ui.cv
                    .fill_rrect(rect(x + 2., top + 4., 27., 27.), 10., th.accent.a(0.16));
                ui.cv.text(
                    ["1", "2", "3"][i],
                    rect(x + 2., top + 4., 27., 27.),
                    &th.title(12.).middle().center(),
                );
                ui.cv.text(
                    title,
                    rect(x + 39., top, 355., 18.),
                    &th.title(12.).middle().trim(),
                );
                ui.cv.text(
                    body,
                    rect(x + 39., top + 17., 355., 18.),
                    &th.text_dim(11.).middle().trim(),
                );
            }
            for (i, app) in [Some(App::Host), Some(App::Tailscale), None]
                .into_iter()
                .enumerate()
            {
                let label = app.map_or("User guide", |a| a.label(&self.state));
                if capsule(
                    ui,
                    th,
                    mix(id("remote.get"), i as u64),
                    rect(x + i as f32 * 133., y + 167., 129., 30.),
                    label,
                    if i == 0 { Tone::Accent } else { Tone::Plain },
                )
                .clicked
                {
                    if let Some(app) = app {
                        if !busy {
                            self.use_app(app, ui);
                        }
                    } else {
                        self.launch(GUIDE);
                    }
                }
            }
            return false;
        }
        if capsule(
            ui,
            th,
            id("remote.help"),
            rect(x + 260., y, 102., 26.),
            "How to use",
            Tone::Plain,
        )
        .clicked
        {
            self.hide();
            self.help = true;
        }
        if circle_button(
            ui,
            th,
            id("remote.refresh"),
            rect(x + 368., y, 26., 26.),
            "\u{E72C}",
            13.,
        )
        .clicked
        {
            self.request(Task::Check, wake);
        }
        let col = x + 166.;
        if let Some(route) = pixo_kit::segment(
            ui,
            th,
            id("remote.route"),
            rect(col, y + 34., 228., 26.),
            &["Tailscale", "LAN / VPN"],
            self.lan as usize,
        ) {
            if self.lan != (route == 1) {
                self.select_route(route == 1);
                self.request(Task::Check, wake);
            }
        }
        let busy = self.pending.is_some();
        let ready = self.url().is_some() && !busy;
        let card = rect(x, y + 33., 146., 146.);
        if let Some(img) = &self.image {
            ui.cv.fill_rrect(card, 12., Color::WHITE);
            ui.cv.image(img, card.inset(3.), 0., 1., Fit::Contain);
            ui.wake_in((self.until - now).max(0.01));
        } else {
            ui.cv.fill_rrect(card, 18., th.accent.a(0.065));
            ui.cv.stroke_rrect(card, 18., th.accent.a(0.22), 1.);
            ui.cv.text(
                "\u{E7F8}",
                rect(x, y + 54., 146., 56.),
                &th.icon(38.)
                    .middle()
                    .center()
                    .color(if ready { sys::GREEN } else { th.label }),
            );
            let label = if ready {
                if self.lan {
                    "Show LAN QR"
                } else {
                    "Show QR"
                }
            } else if busy {
                "Checking…"
            } else {
                "Setup guide"
            };
            let action = rect(x + 10., y + 110., 126., 28.);
            ui.cv.fill_rrect(
                action,
                th.radius(10.),
                th.accent.a(if ready { 0.28 } else { 0.09 }),
            );
            ui.cv.text(label, action, &th.title(12.).middle().center());
            ui.cv.text(
                if ready {
                    "Hides after 30s"
                } else {
                    "Phone → PC"
                },
                rect(x, y + 139., 146., 18.),
                &th.text_dim(10.).middle().center(),
            );
        }
        let hit = ui.interact(id("remote.reveal"), card);
        if hit.hovered && !busy {
            ui.cursor(pixo_ui::Cursor::Hand);
            ui.cv
                .stroke_rrect(card.inset(-1.), 13., th.accent.a(0.7), 1.);
        }
        if hit.clicked && !busy {
            if self.image.is_some() {
                self.hide();
            } else if !ready {
                self.help = true;
            } else {
                self.route_selected = true;
                // Recheck before revealing. The token may have rotated in the host.
                self.request(Task::Check, wake);
                self.reveal_on_check = self.pending.is_some();
            }
        }
        let (title, one, two) = if busy {
            ("Checking this PC", "Reading TailRemote status…", "")
        } else if !self.state.installed {
            (
                "Set up this PC",
                "Install the Windows host first.",
                "See How to use for phone setup.",
            )
        } else if !self.state.running {
            (
                "Host offline",
                self.state.error.unwrap_or("Open TailRemote, then refresh."),
                "Sharing stays off until you start.",
            )
        } else if !ready && self.lan {
            (
                "No private LAN link",
                "Check LAN in Host settings.",
                "Use trusted Wi-Fi only.",
            )
        } else if !ready {
            (
                "Tailscale unavailable",
                self.state
                    .tail_hint
                    .unwrap_or("Check Tailscale on this PC."),
                if !self.state.direct.is_empty() {
                    "LAN / VPN is ready on Wi-Fi."
                } else {
                    "Join the same network on both."
                },
            )
        } else if self.lan {
            (
                "LAN ready",
                if self.image.is_some() {
                    "Scan with your phone camera."
                } else {
                    "Use the same trusted Wi-Fi."
                },
                if self.state.tail.is_none() && self.image.is_none() {
                    self.state.tail_hint.unwrap_or("Tailscale unavailable.")
                } else {
                    "Keep this access link private."
                },
            )
        } else {
            (
                "Ready to connect",
                if self.image.is_some() {
                    "Scan with your phone camera."
                } else {
                    "Select Show QR to pair."
                },
                "Keep Tailscale on both devices.",
            )
        };
        ui.cv.text(
            title,
            rect(col, y + 67., 228., 22.),
            &th.title(14.).middle().trim(),
        );
        for (i, line) in [one, self.notice.unwrap_or(two)].iter().enumerate() {
            ui.cv.text(
                line,
                rect(col, y + 91. + 17. * i as f32, 228., 17.),
                &th.text(11.).middle().trim(),
            );
        }
        if !self.lan && !busy {
            // Both downloads are reachable even if neither app is installed.
            let running = self.state.running;
            for (i, app) in [App::Tailscale, App::Host].into_iter().enumerate() {
                if !running && app == App::Host {
                    continue;
                }
                let width = if running { 112. } else { 228. };
                let tone = if app == App::Tailscale && !ready && self.state.installed {
                    Tone::Accent
                } else {
                    Tone::Plain
                };
                if capsule(
                    ui,
                    th,
                    mix(id("remote.app"), i as u64),
                    rect(col + i as f32 * 116., y + 129., width, 27.),
                    app.label(&self.state),
                    tone,
                )
                .clicked
                {
                    self.use_app(app, ui);
                }
            }
        } else if self.lan
            && self.state.direct.len() > 1
            && self.state.error.is_none()
            && self.notice.is_none()
        {
            let label = format!(
                "Try next address   {} / {}",
                self.index + 1,
                self.state.direct.len()
            );
            if capsule(
                ui,
                th,
                id("remote.next"),
                rect(col, y + 129., 228., 25.),
                &label,
                Tone::Plain,
            )
            .clicked
            {
                self.hide();
                self.route_selected = true;
                self.index = (self.index + 1) % self.state.direct.len();
            }
        } else {
            let info = self
                .notice
                .or(self.state.error)
                .unwrap_or(if self.state.connected {
                    "Active session · refresh to check"
                } else if self.lan && self.state.lan_enabled {
                    "Disable LAN after use"
                } else if self.state.lan_enabled {
                    "LAN access also enabled"
                } else {
                    "Closing Pixo leaves the host on"
                });
            ui.cv.text(
                info,
                rect(col, y + 128., 228., 25.),
                &th.text_dim(10.5).middle().trim(),
            );
        }
        let running = self.state.running;
        let primary = if running {
            "Host settings"
        } else if busy {
            "Checking…"
        } else {
            App::Host.label(&self.state)
        };
        if capsule(
            ui,
            th,
            id("remote.host"),
            rect(col, y + 165., if running { 116. } else { 228. }, 31.),
            primary,
            Tone::Accent,
        )
        .clicked
            && !busy
        {
            if running {
                self.hide();
                self.settings = true;
            } else {
                self.use_app(App::Host, ui);
            }
        }
        if running {
            let lan = self.lan && self.state.lan_enabled;
            let armed = self.confirm > now;
            if armed {
                ui.wake_in(self.confirm - now);
            }
            if capsule(
                ui,
                th,
                id("remote.stop"),
                rect(col + 120., y + 165., 108., 31.),
                if armed {
                    "Confirm"
                } else if lan {
                    "Disable LAN"
                } else {
                    "Stop host"
                },
                Tone::Plain,
            )
            .clicked
                && !busy
            {
                if armed {
                    self.request(if lan { Task::DisableLan } else { Task::Stop }, wake);
                } else {
                    self.hide();
                    self.confirm = now + 3.;
                }
            }
        }
        ui.cv.text(
            if self.image.is_some() {
                "Hide QR · host stays on"
            } else {
                "TailRemote"
            },
            rect(x, y + 180., 146., 18.),
            &th.text_dim(10.).center().middle(),
        );
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stalled_helper_does_not_hold_remote_open() {
        use std::time::{Duration, Instant};
        let ping =
            PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"System32\ping.exe");
        let start = Instant::now();
        assert!(run_cli(
            &ping,
            &["-n", "10", "127.0.0.1"],
            start + Duration::from_millis(150)
        )
        .is_none());
        assert!(start.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn setup_polling_ends_when_requested_app_is_present() {
        let mut r = Remote::default();
        r.setup_until[App::Host as usize] = 120.;
        r.setup_check = 8.;
        r.apply_status(
            Status {
                installed: true,
                ..Default::default()
            },
            4.,
        );
        assert_eq!(r.setup_check, 0.);
        assert!(!r.state.tailscale_installed);
    }

    #[test]
    fn desktop_actions_follow_each_install_independently_of_host_readiness() {
        for installed in [false, true] {
            for tailscale_installed in [false, true] {
                let s = Status {
                    installed,
                    tailscale_installed,
                    ..Default::default()
                };
                assert_eq!(
                    App::Host.label(&s),
                    if installed {
                        "Open TailRemote"
                    } else {
                        "Get TailRemote"
                    }
                );
                assert_eq!(
                    App::Tailscale.label(&s),
                    if tailscale_installed {
                        "Open Tailscale"
                    } else {
                        "Get Tailscale"
                    }
                );
            }
        }
        assert_eq!(
            App::Tailscale.download(),
            "https://pkgs.tailscale.com/stable/tailscale-setup-latest.exe"
        );
        assert_eq!(App::Host.download(),"https://github.com/LewisOrton/tailremote/releases/latest/download/TailRemote-windows-x64-setup.exe");
        assert_ne!(MOBILE, VPN);
    }

    #[test]
    fn route_fallback_respects_explicit_selection_and_stops_retrying() {
        let mut r = Remote::default();
        let lan = || Status {
            running: true,
            installed: true,
            tailscale_installed: true,
            direct: vec!["http://192.168.1.8:8181/t/ABC123".into()],
            ..Default::default()
        };
        r.apply_status(lan(), 1.);
        assert!(r.lan && r.url().is_some());
        assert!(!r.reveal_on_check && r.image.is_none());
        r.select_route(false);
        for now in [2., 4., 9., 19.] {
            r.apply_status(lan(), now);
            assert!(!r.lan && r.url().is_none());
        }
        assert_eq!(r.retry_at, 0.);
        r.apply_status(
            Status {
                tail: Some("https://pc.demo.ts.net".into()),
                ..lan()
            },
            20.,
        );
        assert!(!r.lan && r.url().is_some());
        r.select_route(true);
        r.apply_status(
            Status {
                tail: Some("https://pc.demo.ts.net".into()),
                ..lan()
            },
            21.,
        );
        assert!(r.lan);
    }

    #[test]
    fn lan_only_host_draws_scannable_code_then_hides_it() {
        use pixo_ui::{win, Gfx, Input, UiState};
        win::init_com();
        let gfx = Gfx::new(true).unwrap();
        let surface = gfx.offscreen(440, 220, 1.).unwrap();
        let mut r = Remote::default();
        let fixture = || {
            parse("Status: Ready\nURL: (unavailable)\nDirect: enabled (port 8181)\n  - http://192.168.1.8:8181/t/ABC123")
        };
        r.apply_status(fixture(), 1.);
        assert!(r.lan);
        let (tx, rx) = mpsc::channel();
        r.pending = Some(rx);
        r.reveal_on_check = true;
        tx.send(fixture()).ok().unwrap();
        let mut settings = Settings::default();
        let th = Theme::for_key("neon", 12);
        let mut state = UiState::default();
        let mut input = Input::default();
        for now in [2., 33.] {
            let mut cx = Cx {
                th: &th,
                settings: &mut settings,
                cmds: &mut vec![],
                menu: &mut Default::default(),
                current: true,
            };
            let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut state, now);
            r.draw(&mut ui, &mut cx, 22., 8., &pixo_core::no_wake());
            surface.end(&gfx, ui.end()).unwrap();
            if now == 2. {
                assert!(r.image.is_some());
                let pixels = surface.pixels(&gfx).unwrap();
                let (mut dark, mut light) = (0, 0);
                for y in 49..179 {
                    for x in 30..160 {
                        let i = 4 * (y * 440 + x);
                        if pixels[i..i + 3].iter().all(|v| *v < 32) {
                            dark += 1;
                        }
                        if pixels[i..i + 3].iter().all(|v| *v > 223) {
                            light += 1;
                        }
                    }
                }
                assert!(dark > 2000 && light > 4000, "missing QR contrast");
            } else {
                assert!(r.image.is_none());
            }
        }
    }

    #[test]
    fn only_host_links_can_be_revealed() {
        let s = parse("Status: Ready\r\nURL: https://desktop.example.ts.net:7443\r\nDirect: enabled (port 8181)\n  - http://192.168.1.8:8181/t/ABC123\n  - http://203.0.113.1:8181/t/ABC123\nSessions:\nPeers:\n  - http://10.0.0.2:8181/t/ABC123");
        assert!(s.running && s.connected && s.tail.is_some());
        assert_eq!(s.direct.len(), 1);
        assert!(!tail_url("https://host.ts.net.example.org"));
        assert!(!tail_url("https://user@host.ts.net"));
        assert!(!local_url("http://192.168.0.1/t/ABC123"));
        assert!(!local_url("http://10.0.0.1:80/t/ABC123?x"));
        assert!(parse("Status: Not running\nURL: https://a.b.ts.net")
            .tail
            .is_none());
    }

    #[test]
    fn ready_can_mean_lan_only() {
        let mut s = parse("Status: Ready\nURL: (unavailable)\nDirect: enabled\n  - http://10.1.0.1:8080/t/ABC123\n  - http://192.168.0.2:8080/t/ABC123\nPeers:\n  - https://peer.example.ts.net:7443");
        assert!(s.running && s.tail.is_none());
        prefer_adapter(&mut s.direct, [192, 168, 0, 2].into());
        assert!(s.direct[0].starts_with("http://192.168.0.2:"));
        assert_eq!(
            tail_reason(br#"{"BackendState":"NoState","Self":{"Online":false}}"#),
            "Tailscale is starting."
        );
        assert_eq!(
            tail_reason(br#"{"BackendState":"NeedsLogin"}"#),
            "Sign in to Tailscale."
        );
        assert_eq!(
            tail_reason(br#"{"BackendState":"Running","Self":{"Online":false}}"#),
            "Tailscale is offline."
        );
        assert_eq!(
            tail_reason(br#"{"BackendState":"Running","Self":{"Online":true}}"#),
            "Waiting for the host HTTPS link."
        );
    }

    #[test]
    #[ignore = "requires a running local TailRemote host, status only"]
    fn installed_host_supplies_encodable_links() {
        let s = query(Task::Check);
        assert!(s.installed && s.running && s.error.is_none());
        assert!(s.tail.is_some() || !s.direct.is_empty());
        assert!(s.tail.is_some() || s.tail_hint.is_some());
        for url in s.tail.iter().chain(&s.direct) {
            assert!(qr::encode(url.as_bytes(), qr::Ecc::Medium).is_some());
        }
    }
}
