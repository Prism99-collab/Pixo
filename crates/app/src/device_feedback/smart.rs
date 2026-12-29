use super::*;
use pixo_core::time;
use pixo_power::privacy::PrivacyService;
use std::{
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver},
};

#[derive(Default)]
pub(super) struct Smart {
    since: Option<f64>,
    privacy: Option<PrivacyService>,
    next: f64,
    check_dir: f64,
    scan: Option<Receiver<u64>>,
    probe: Option<Receiver<Option<(String, u32)>>>,
    network: Network,
}

pub(crate) fn idle_ms() -> Option<u32> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    unsafe { GetLastInputInfo(&mut info) }
        .as_bool()
        .then(|| (time::tick_ms() as u32).wrapping_sub(info.dwTime))
}

fn downloads() -> Option<PathBuf> {
    let files = pixo_search::files::FilesService::new(pixo_core::no_wake());
    let path = PathBuf::from(files.downloads_dir()?);
    (path.is_absolute() && path.is_dir()).then_some(path)
}
pub fn open_downloads() {
    if let Some(path) = downloads() {
        pixo_tools::grab::open_result(&path, false);
    }
}
const GIB: u64 = 1 << 30;
fn size(dir: &Path) -> u64 {
    use std::os::windows::fs::MetadataExt;
    let mut paths = vec![dir.to_owned()];
    let mut bytes = 0u64;
    while let Some(path) = paths.pop() {
        let Ok(entries) = std::fs::read_dir(path) else {
            continue;
        };
        for item in entries.flatten() {
            let Ok(m) = item.metadata() else { continue };
            if m.file_attributes() & 0x400 != 0 {
                continue;
            }
            if m.is_dir() {
                paths.push(item.path())
            } else if m.is_file() {
                bytes = bytes.saturating_add(m.len())
            }
        }
    }
    bytes
}
#[derive(Default)]
struct Network {
    adapter: String,
    samples: std::collections::VecDeque<u32>,
    good: u8,
    bad: u8,
    alerted: bool,
    last: Option<f64>,
}
impl Network {
    fn sample(
        &mut self,
        reading: Option<(String, u32)>,
        now: f64,
        allowed: bool,
    ) -> Option<DeviceNotice> {
        let Some((name, ms)) = reading else {
            *self = Self {
                last: self.last,
                ..Default::default()
            };
            return None;
        };
        if self.adapter != name {
            *self = Self {
                adapter: name,
                last: self.last,
                ..Default::default()
            };
        }
        let previous = self.samples.back().copied();
        self.samples.push_back(ms);
        if self.samples.len() > 5 {
            self.samples.pop_front();
        }
        let mut ordered = self.samples.iter().copied().collect::<Vec<_>>();
        ordered.sort_unstable();
        let median = ordered[ordered.len() / 2];
        let jitter = self
            .samples
            .iter()
            .zip(self.samples.iter().skip(1))
            .map(|(a, b)| a.abs_diff(*b))
            .sum::<u32>()
            / (ordered.len() as u32 - 1).max(1);
        // One spike can contaminate five overlapping windows. Count only
        // readings with fresh evidence of latency or jitter.
        let bad = (median > 250 && ms > 250)
            || (jitter >= 80 && previous.is_some_and(|v| ms.abs_diff(v) >= 80));
        if bad {
            self.bad = self.bad.saturating_add(1);
            self.good = 0;
        } else {
            self.good = self.good.saturating_add(1);
            self.bad = 0;
        }
        if !allowed {
            self.samples.clear();
            self.bad = 0;
            self.good = 0;
            self.alerted = false;
            return None;
        }
        if self.bad >= 3 && !self.alerted && self.last.is_none_or(|at| now - at >= 900.) {
            self.alerted = true;
            self.last = Some(now);
            return Some(notice(
                Kind::Connection(false),
                "Connection unstable",
                format!("{} {median} ms · {} {jitter} ms", t("Typical"), t("Jitter")),
                "\u{e871}",
            ));
        }
        if self.good >= 3 && self.alerted {
            self.alerted = false;
            return Some(notice(
                Kind::Connection(true),
                "Connection stable again",
                format!("Ping {ms} ms"),
                "\u{e701}",
            ));
        }
        None
    }
}
impl DeviceFeedback {
    pub fn smart_tick(
        &mut self,
        s: &mut Settings,
        now: f64,
        allowed: bool,
        idle_ms: Option<u32>,
    ) -> Option<DeviceNotice> {
        if pixo_core::paths::is_test_copy() {
            return None;
        }
        let state = &mut self.smart;
        if !s.smart_breaks || idle_ms.is_none_or(|ms| ms >= 300_000) {
            state.since = None;
            state.privacy = None;
        } else {
            let minutes = (now - *state.since.get_or_insert(now)) / 60.;
            let interval = s.break_minutes.max(1) as f64;
            if minutes >= interval - 0.5 && state.privacy.is_none() {
                state.privacy = Some(PrivacyService::new(pixo_core::no_wake()));
            } else if allowed && minutes >= interval {
                let p = state.privacy.as_ref()?.snapshot();
                if !p.mic_in_use && !p.cam_in_use {
                    state.since = Some(now);
                    state.privacy = None;
                    return Some(notice(
                        Kind::Break,
                        "Time for a short break",
                        format!("{} {} {minutes:.0} min", t("Active"), "·"),
                        "\u{e7fc}",
                    ));
                }
            }
        }
        if !s.smart_connection {
            state.probe = None;
            state.network = Default::default();
        } else if let Some(rx) = &state.probe {
            match rx.try_recv() {
                Ok(v) => {
                    state.probe = None;
                    if let Some(alert) = state.network.sample(v, now, allowed) {
                        return Some(alert);
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => state.probe = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        } else if now >= state.next.max(30.) && allowed {
            state.next = now + 30.;
            let (tx, rx) = mpsc::channel();
            state.probe = Some(rx);
            let _ = std::thread::Builder::new().name("pixo-network-check".into()).spawn(move || {
                let _ = tx.send(pixo_hw::connection_sample());
            });
        }
        let unix = time::now_unix();
        if !s.smart_downloads
            || s.last_downloads_nag
                .as_deref()
                .and_then(time::parse_iso)
                .is_some_and(|at| unix.saturating_sub(at) < 604800)
        {
            state.scan = None;
        } else if let Some(rx) = &state.scan {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {}
                Ok(bytes) if bytes >= 5 * GIB => {
                    state.scan = None;
                    if !allowed {
                        state.check_dir = now + 600.;
                        return None;
                    }
                    s.last_downloads_nag = Some(time::iso_utc(unix));
                    s.save();
                    return Some(notice(
                        Kind::Tidy,
                        &format!("{} · {:.1} GB", t("Downloads"), bytes as f64 / GIB as f64),
                        t("Open folder to tidy up"),
                        "\u{e896}",
                    ));
                }
                _ => state.scan = None,
            }
        } else if now >= state.check_dir.max(45.) && allowed {
            state.check_dir = now + 21600.;
            let (tx, rx) = mpsc::channel();
            state.scan = Some(rx);
            let _ = std::thread::Builder::new().name("pixo-folder-size".into()).spawn(move || {
                // A large Downloads tree can compete with foreground disk I/O.
                // Apply background priority only to this short-lived worker.
                use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};
                unsafe { let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN); }
                if let Some(path) = downloads() {
                    let _ = tx.send(size(&path));
                }
            });
        }
        None
    }
}

#[test]
fn network_requires_fresh_evidence_and_confirmed_recovery() {
    let mut net = Network::default();
    let wifi = |ms| Some(("Wi-Fi".to_string(), ms));
    for ms in [18, 16, 870, 20, 22, 19, 19] {
        assert!(net.sample(wifi(ms), 100., true).is_none());
    }
    assert!(net.sample(None, 110., true).is_none());
    assert!(net.sample(wifi(310), 120., true).is_none());
    assert!(net.sample(wifi(311), 150., true).is_none());
    assert!(matches!(
        net.sample(wifi(315), 180., true).unwrap().kind,
        Kind::Connection(false)
    ));
    assert!(net.sample(wifi(320), 210., true).is_none());
    let n = (0..10)
        .filter_map(|i| net.sample(wifi(15), 240. + 30. * i as f64, true))
        .count();
    assert_eq!(n, 1);
    for i in 0..6 {
        assert!(net.sample(wifi(400), 550. + 30. * i as f64, true).is_none());
    }
    for _ in 0..5 {
        assert!(net.sample(wifi(420), 1600., false).is_none());
    }
    assert!(net.sample(wifi(420), 1630., true).is_none());
    assert!(net.sample(wifi(420), 1660., true).is_none());
    assert!(net
        .sample(Some(("Ethernet".into(), 420)), 1690., true)
        .is_none());
}
