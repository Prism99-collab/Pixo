//! One release check for both settings windows and cold startup. Network, disk
//! verification and the setup handshake stay off the rendering thread.
use crate::update_page::{Action, Sheet, VERSION};
use pixo_core::{http, paths};
use pixo_tools::hash;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU8, Ordering::Relaxed},
        mpsc::{self, Receiver, TryRecvError},
        Arc,
    },
};

pub const RELEASE: &str = "https://github.com/Prism99-collab/Pixo/releases/latest";
const API: &str = "https://api.github.com/repos/Prism99-collab/Pixo/releases/latest";
const ARCH: &str = if cfg!(target_arch = "aarch64") {
    "arm64"
} else {
    "x64"
};
const MARKER: &str = "update-ready.txt";
const INTERVAL: f64 = 12. * 3600.;

fn version(s: &str) -> Option<[u32; 3]> {
    let mut parts = s.split('.');
    let v = [
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
    ];
    (format!("{}.{}.{}", v[0], v[1], v[2]) == s).then_some(v)
}

#[derive(Clone, Debug)]
struct Package {
    tag: String,
    size: u64,
    digest: String,
}

fn package(bytes: &[u8], arch: &str, installed: &str) -> Result<Option<Package>, ()> {
    let data: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| ())?;
    if data["draft"] != false || data["prerelease"] != false {
        return Err(());
    }
    let tag = data["tag_name"]
        .as_str()
        .and_then(|s| s.strip_prefix('v'))
        .ok_or(())?;
    if version(tag).ok_or(())? <= version(installed).ok_or(())? {
        return Ok(None);
    }
    let name = format!("Pixo-Setup-{tag}-{arch}.exe");
    let asset = data["assets"]
        .as_array()
        .ok_or(())?
        .iter()
        .find(|a| a["name"] == name && a["state"] == "uploaded")
        .ok_or(())?;
    let size = asset["size"]
        .as_u64()
        .filter(|s| (1..=64 * 1024 * 1024).contains(s))
        .ok_or(())?;
    let digest = asset["digest"]
        .as_str()
        .and_then(|d| d.strip_prefix("sha256:"))
        .filter(|d| d.len() == 64 && d.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or(())?;
    Ok(Some(Package {
        tag: tag.to_owned(),
        size,
        digest: digest.to_ascii_lowercase(),
    }))
}

fn latest(installed: &str) -> Result<Option<Package>, ()> {
    let req = http::Request::get(API).timeout(15_000);
    let mut body = Vec::new();
    let mut overflow = false;
    let res = http::send_stream(&req, &mut |chunk| {
        if body.len() + chunk.len() > 1024 * 1024 {
            overflow = true;
            return false;
        }
        body.extend_from_slice(chunk);
        true
    })
    .map_err(|_| ())?;
    if overflow || res.status != 200 {
        return Err(());
    }
    package(&body, ARCH, installed)
}

fn cache() -> PathBuf {
    paths::data("updates").join(format!("setup-{ARCH}.exe"))
}

impl Package {
    fn url(&self) -> String {
        // Never follow a metadata-provided download URL or command line.
        let tag = &self.tag;
        format!("https://github.com/Prism99-collab/Pixo/releases/download/v{tag}/Pixo-Setup-{tag}-{ARCH}.exe")
    }

    // Keep a read-only sharing lock through CreateProcess so the verified file
    // cannot be overwritten or renamed between validation and launch.
    fn verified(&self, path: &Path, cancel: &AtomicBool) -> Option<fs::File> {
        use std::os::windows::fs::OpenOptionsExt;
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(path)
            .ok()?;
        if lock.metadata().ok()?.len() != self.size {
            return None;
        }
        let actual = hash::sha256_file(path, &|| cancel.load(Relaxed))?;
        (hash::hex(&actual) == self.digest).then_some(lock)
    }

    fn fetch(&self, path: &Path, job: &Progress) -> Result<fs::File, ()> {
        if let Some(file) = self.verified(path, &job.cancel) {
            return Ok(file);
        }
        http::download(&self.url(), path, &mut |done, total| {
            if job.cancel.load(Relaxed) || done > self.size || total.is_some_and(|n| n != self.size)
            {
                return false;
            }
            job.percent
                .store((done * 100 / self.size).min(99) as u8, Relaxed);
            true
        })
        .map_err(|_| ())?;
        self.verified(path, &job.cancel).ok_or_else(|| {
            let _ = fs::remove_file(path);
        })
    }
}

// Setup opens this event only when ready to replace files and waits on our
// process handle. If Windows blocks setup or the installer exits, stay open.
fn launch(file: fs::File) -> Result<(), ()> {
    use windows::{
        core::HSTRING,
        Win32::{
            Foundation::{CloseHandle, WAIT_OBJECT_0},
            System::Threading::{CreateEventW, WaitForSingleObject},
        },
    };
    if paths::is_test_copy() {
        return Err(());
    }
    let pid = std::process::id();
    let event = HSTRING::from(format!("Local\\Pixo.Setup.{pid}"));
    let ready = unsafe { CreateEventW(None, true, false, &event) }.map_err(|_| ())?;
    let result = (|| {
        let mut setup = std::process::Command::new(cache())
            .args([
                "/VERYSILENT",
                "/SUPPRESSMSGBOXES",
                "/NORESTART",
                "/NOCLOSEAPPLICATIONS",
                "/SP-",
            ])
            .arg(format!("/PIXOUPDATE={pid}"))
            .arg(format!("/DIR={}", paths::install_dir().display()))
            .spawn()
            .map_err(|_| ())?;
        drop(file);
        for _ in 0..300 {
            if unsafe { WaitForSingleObject(ready, 200) } == WAIT_OBJECT_0 {
                return Ok(());
            }
            if setup.try_wait().map_err(|_| ())?.is_some() {
                break;
            }
        }
        Err(())
    })();
    unsafe {
        let _ = CloseHandle(ready);
    }
    result
}

#[derive(Default)]
struct Progress {
    cancel: AtomicBool,
    percent: AtomicU8,
}

enum ResultEvent {
    Checked(Option<Package>),
    Verified(fs::File),
    Quit,
    Failed,
}

#[derive(Default)]
pub struct Updates {
    initialized: bool,
    next: f64,
    failures: u8,
    running: Option<Receiver<ResultEvent>>,
    progress: Arc<Progress>,
    ready: Option<Package>,
    deferred: Option<String>,
    welcome: bool,
    manual: bool,
}

pub enum Effect {
    Show(Sheet),
    Verified(fs::File),
    Close,
    Quit,
}

impl Updates {
    fn worker(&mut self, work: impl FnOnce() -> Result<ResultEvent, ()> + Send + 'static) {
        let (tx, rx) = mpsc::channel();
        self.running = Some(rx);
        let _ = std::thread::Builder::new()
            .name("pixo-update".into())
            .spawn(move || {
                let _ = tx.send(work().unwrap_or(ResultEvent::Failed));
            });
    }
    pub fn install(&mut self, file: fs::File) {
        self.worker(move || launch(file).map(|_| ResultEvent::Quit));
    }
    fn check(&mut self) {
        self.worker(|| latest(VERSION).map(ResultEvent::Checked));
    }

    pub fn action(&mut self, a: Action, sheet: &Sheet, now: f64) -> Effect {
        match a {
            Action::Install => {
                if let Some(pkg) = self
                    .ready
                    .clone()
                    .filter(|p| matches!(sheet,Sheet::Offer(v,_) if v==&p.tag))
                {
                    self.progress = Arc::default();
                    let job = self.progress.clone();
                    self.worker(move || pkg.fetch(&cache(), &job).map(ResultEvent::Verified));
                    Effect::Show(Sheet::Downloading(0))
                } else {
                    Effect::Show(Sheet::Failed)
                }
            }
            Action::Retry => {
                self.manual = true;
                self.ready = None;
                self.check();
                Effect::Show(Sheet::Checking)
            }
            Action::Cancel | Action::Dismiss => {
                if *sheet == Sheet::Welcome {
                    self.welcome = false;
                    let _ = fs::remove_file(paths::data(MARKER));
                } else {
                    self.progress.cancel.store(true, Relaxed);
                    self.running = None;
                    self.manual = false;
                    self.deferred = self.ready.take().map(|p| p.tag);
                    self.next = now + INTERVAL;
                }
                Effect::Close
            }
        }
    }

    pub fn poll(
        &mut self,
        enabled: bool,
        now: f64,
        quiet: bool,
        sheet: Option<&Sheet>,
    ) -> Option<Effect> {
        if !self.initialized {
            self.initialized = true;
            self.welcome =
                fs::read_to_string(paths::data(MARKER)).is_ok_and(|s| s.trim() == VERSION);
            if self.welcome {
                let _ = fs::remove_file(cache());
            }
        }
        if self.welcome {
            return (quiet && sheet.is_none()).then_some(Effect::Show(Sheet::Welcome));
        }
        if sheet.is_none() && pixo_page_settings::take_update_request() {
            self.manual = true;
            if self.running.is_none() {
                self.check()
            }
            return Some(Effect::Show(Sheet::Checking));
        }
        if !enabled && sheet.is_none() && !self.manual {
            self.ready = None;
            self.running = None;
            return None;
        }
        if let Some(rx) = &self.running {
            let event = match rx.try_recv() {
                Err(TryRecvError::Empty) => {
                    if let Some(Sheet::Downloading(old)) = sheet {
                        let p = self.progress.percent.load(Relaxed);
                        if p != *old {
                            return Some(Effect::Show(Sheet::Downloading(p)));
                        }
                    }
                    return None;
                }
                Err(TryRecvError::Disconnected) => ResultEvent::Failed,
                Ok(v) => v,
            };
            self.running = None;
            match event {
                ResultEvent::Checked(pkg) => {
                    self.next = now + INTERVAL;
                    self.failures = 0;
                    self.ready =
                        pkg.filter(|p| self.manual || self.deferred.as_ref() != Some(&p.tag));
                    if self.manual && self.ready.is_none() {
                        return Some(Effect::Show(Sheet::Current));
                    }
                }
                ResultEvent::Verified(file) => {
                    return Some(Effect::Verified(file));
                }
                ResultEvent::Quit => return Some(Effect::Quit),
                ResultEvent::Failed => {
                    self.next = now + (30. * 2f64.powi(self.failures.min(5) as i32)).min(900.);
                    self.failures = self.failures.saturating_add(1);
                    if self.manual || sheet.is_some() {
                        return Some(Effect::Show(Sheet::Failed));
                    }
                }
            }
        }
        if sheet.is_none() && enabled && now >= self.next.max(3.) && !paths::is_test_copy() {
            self.check();
            return None;
        }
        if (quiet && sheet.is_none()) || (self.manual && matches!(sheet, Some(Sheet::Checking))) {
            let p = self.ready.as_ref()?;
            return Some(Effect::Show(Sheet::Offer(p.tag.clone(), p.size)));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metadata() -> serde_json::Value {
        serde_json::json!({"tag_name":"v3.10.0","draft":false,"prerelease":false,
            "assets":[{"state":"uploaded","name":format!("Pixo-Setup-3.10.0-{ARCH}.exe"),
                "browser_download_url":"https://example.invalid/not-pixo",
                "digest":format!("sha256:{}","a".repeat(64)),"size":512}]})
    }
    fn candidate() -> Package {
        package(metadata().to_string().as_bytes(), ARCH, "3.9.1")
            .unwrap()
            .unwrap()
    }

    #[test]
    fn both_windows_builds_can_upgrade_from_three_to_four() {
        let doc = serde_json::json!({
            "tag_name":"v4.0.0", "draft":false, "prerelease":false,
            "assets":(["x64","arm64"].map(|arch| serde_json::json!({
                "name":format!("Pixo-Setup-4.0.0-{arch}.exe"),
                "state":"uploaded","size":7500000,"digest":format!("sha256:{}", "a".repeat(64))
            })))
        }).to_string();
        for arch in ["x64", "arm64"] {
            assert_eq!(package(doc.as_bytes(), arch, "3.9.0").unwrap().unwrap().tag, "4.0.0");
            assert!(package(doc.as_bytes(), arch, "4.0.0").unwrap().is_none());
        }
    }

    #[test]
    fn previous_release_receives_the_patch_once() {
        let release = serde_json::json!({"tag_name":"v3.6.1","draft":false,"prerelease":false,
            "assets":[{"state":"uploaded","name":format!("Pixo-Setup-3.6.1-{ARCH}.exe"),
                       "size":7000000,"digest":format!("sha256:{}", "a".repeat(64))}]});
        let data = release.to_string();
        assert_eq!(package(data.as_bytes(), ARCH, "3.6.0").unwrap().unwrap().tag, "3.6.1");
        assert!(package(data.as_bytes(), ARCH, "3.6.1").unwrap().is_none());
    }

    #[test]
    fn release_must_be_stable_newer_exact_arch_and_hashed() {
        let doc = metadata();
        let json = doc.to_string();
        let other = if ARCH == "arm64" { "x64" } else { "arm64" };
        assert!(package(json.as_bytes(), other, "3.0.0").is_err());
        assert!(package(json.as_bytes(), ARCH, "3.10.0").unwrap().is_none());
        assert!(package(json.as_bytes(), ARCH, "4.0.0").unwrap().is_none());
        assert_eq!(candidate().url(),format!("https://github.com/Prism99-collab/Pixo/releases/download/v3.10.0/Pixo-Setup-3.10.0-{ARCH}.exe"));
        for path in [
            "/draft",
            "/prerelease",
            "/tag_name",
            "/assets/0/digest",
            "/assets/0/size",
            "/assets/0/state",
        ] {
            let mut bad = doc.clone();
            *bad.pointer_mut(path).unwrap() = serde_json::Value::Bool(true);
            assert!(package(bad.to_string().as_bytes(), ARCH, "3.0.3").is_err());
        }
        for bad in [
            "03.0.4",
            "3.0",
            "+3.0.4",
            "3.0.4-beta",
            "3.0.4/../x",
            "3.0.4.1",
        ] {
            assert!(version(bad).is_none())
        }
    }

    #[test]
    fn verify_rejects_tampering_and_reuses_a_valid_cache() {
        let path = std::env::temp_dir().join(format!("pixo-check-{}.test", std::process::id()));
        let data = b"test installer";
        fs::write(&path, data).unwrap();
        let mut p = candidate();
        let job = Progress::default();
        assert!(p.verified(&path, &job.cancel).is_none());
        p.size = data.len() as u64;
        assert!(p.verified(&path, &job.cancel).is_none());
        p.digest = hash::hex(&hash::sha256(data));
        let lock = p.fetch(&path, &job).unwrap();
        assert!(fs::write(&path, b"changed").is_err());
        drop(lock);
        job.cancel.store(true, Relaxed);
        assert!(p.verified(&path, &job.cancel).is_none());
        fs::remove_file(path).unwrap();
    }

    fn deliver(u: &mut Updates, event: ResultEvent) {
        let (tx, rx) = mpsc::channel();
        tx.send(event).unwrap();
        u.running = Some(rx);
    }
    #[test]
    fn offline_retry_quiet_time_later_and_manual_check() {
        let mut u = Updates {
            initialized: true,
            ..Default::default()
        };
        deliver(&mut u, ResultEvent::Failed);
        assert!(u.poll(true, 4., true, None).is_none());
        assert_eq!(u.next, 34.);
        deliver(&mut u, ResultEvent::Checked(Some(candidate())));
        assert!(u.poll(true, 35., false, None).is_none());
        let Some(Effect::Show(offer @ Sheet::Offer(..))) = u.poll(true, 36., true, None) else {
            panic!()
        };
        assert!(matches!(
            u.action(Action::Dismiss, &offer, 37.),
            Effect::Close
        ));
        deliver(&mut u, ResultEvent::Checked(Some(candidate())));
        assert!(u.poll(true, 38., true, None).is_none());
        u.manual = true;
        deliver(&mut u, ResultEvent::Checked(Some(candidate())));
        assert!(matches!(
            u.poll(false, 39., false, Some(&Sheet::Checking)),
            Some(Effect::Show(Sheet::Offer(..)))
        ));
        u.action(Action::Cancel, &offer, 40.);
        assert!(u.progress.cancel.load(Relaxed));
        assert!(u.poll(false, 41., true, None).is_none());
        assert!(u.ready.is_none());
    }

    #[test]
    fn welcome_is_offline_and_waits_for_acknowledgement() {
        let mut u = Updates {
            initialized: true,
            welcome: true,
            ..Default::default()
        };
        assert!(u.poll(false, 1., false, None).is_none());
        assert!(matches!(
            u.poll(false, 2., true, None),
            Some(Effect::Show(Sheet::Welcome))
        ));
        assert!(u.poll(false, 3., true, Some(&Sheet::Welcome)).is_none());
        assert!(u.running.is_none());
    }

    #[test]
    #[ignore = "downloads and verifies the current official release in an isolated test profile, never runs it"]
    fn live_package_check() {
        assert!(paths::is_test_copy());
        let p = latest("0.0.0").unwrap().unwrap();
        let dest = paths::data("check-live.exe");
        let job = Progress::default();
        drop(p.fetch(&dest, &job).unwrap());
        println!("Verified {} {} ({} bytes)", p.tag, ARCH, p.size);
        fs::remove_file(dest).unwrap();
    }
}
