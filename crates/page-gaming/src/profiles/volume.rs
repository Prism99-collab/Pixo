//! Windows can group unrelated processes and different levels under a single
//! mixer slider. Own only individual, single-process game playback sessions.
use super::GameProcess;
use std::{
    collections::{hash_map::Entry, HashMap},
    sync::{
        atomic::{AtomicU32, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
        Arc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};
use windows::{
    core::Interface,
    Win32::{
        Foundation::{S_FALSE, S_OK},
        Media::Audio::{
            eRender, AudioSessionStateActive, IAudioSessionControl2, IAudioSessionManager2,
            IMMDeviceEnumerator, ISimpleAudioVolume, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
        },
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
            COINIT_MULTITHREADED,
        },
    },
};

type Target = Option<(u32, u8)>;

#[derive(Default)]
pub(super) struct Controller {
    last: Target,
    focus: Arc<AtomicU32>,
    worker: Option<(Sender<Target>, JoinHandle<()>)>,
}

impl Controller {
    pub(super) fn set(&mut self, next: Target) {
        if next == self.last || cfg!(test) {
            return;
        }
        self.last = next;
        self.focus
            .store(next.map_or(0, |(pid, _)| pid), Ordering::Release);
        if self.worker.is_none() && next.is_some() {
            let (tx, rx) = mpsc::channel();
            let focus = self.focus.clone();
            if let Ok(handle) = thread::Builder::new()
                .name("game-volume".into())
                .spawn(move || run(rx, &focus))
            {
                self.worker = Some((tx, handle));
            }
        }
        if let Some((tx, _)) = &self.worker {
            let _ = tx.send(next);
        }
    }

    pub(super) fn shutdown(&mut self) {
        self.last = None;
        self.focus.store(0, Ordering::Release);
        if let Some((tx, handle)) = self.worker.take() {
            drop(tx);
            let _ = handle.join();
        }
    }
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

// A drag can queue many levels while the devices are being queried.
// Coalesce these, but always honor a focus loss between requests.
fn latest(
    previous: Target,
    mut next: Target,
    queue: impl Iterator<Item = Target>,
) -> (Target, bool) {
    let mut changed = previous.map(|t| t.0) != next.map(|t| t.0);
    for queued in queue {
        changed |= next.map(|t| t.0) != queued.map(|t| t.0);
        next = queued;
    }
    (next, changed)
}

#[test]
fn a_queued_focus_loss_still_restores_the_old_session() {
    let first = Some((10, 25));
    let last = Some((10, 80));
    assert_eq!(latest(first, first, [last].into_iter()), (last, false));
    assert_eq!(latest(first, None, [last].into_iter()), (last, true));
    assert_eq!(latest(first, last, [None].into_iter()), (None, true));
    assert_eq!(
        latest(first, Some((11, 55)), [first].into_iter()),
        (first, true)
    );
}

fn run(rx: Receiver<Target>, focus: &AtomicU32) {
    if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_err() {
        return;
    }
    let _com = Apartment;
    let mut sessions = HashMap::new();
    let mut target: Target = None;
    let mut process = None;
    loop {
        let next = if target.is_some() {
            // Games often open their first stream well after their window.
            match rx.recv_timeout(Duration::from_secs(2)) {
                Ok(next) => next,
                Err(RecvTimeoutError::Timeout) => target,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            let Ok(next) = rx.recv() else { return };
            next
        };
        let (next, changed) = latest(target, next, rx.try_iter());
        if changed {
            sessions.clear(); // restore the previous game before applying another
            process = next.and_then(|(pid, _)| GameProcess::open(pid));
        }
        target = next;
        if let Some((pid, level)) = next {
            if let Some(game) = process.as_ref().filter(|g| g.alive()) {
                if focus.load(Ordering::Acquire) == pid {
                    let _ = scan(&mut sessions, pid, level, focus, game);
                }
            } else {
                sessions.clear();
                process = None;
                target = None;
            }
        }
    }
}

fn scan(
    sessions: &mut HashMap<String, Session>,
    pid: u32,
    level: u8,
    focus: &AtomicU32,
    game: &GameProcess,
) -> windows::core::Result<()> {
    // Follow explicit app routing as well as the default playback endpoint.
    // Every interface stays on this worker for its entire lifetime.
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let outputs = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
        for i in 0..outputs.GetCount()? {
            let Ok(dev) = outputs.Item(i) else { continue };
            let Ok(manager) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
                continue;
            };
            let Ok(list) = manager.GetSessionEnumerator() else {
                continue;
            };
            for j in 0..list.GetCount().unwrap_or_default() {
                let Ok(control) = list
                    .GetSession(j)
                    .and_then(|s| s.cast::<IAudioSessionControl2>())
                else {
                    continue;
                };
                // GetProcessId also returns a PID for a shared session, with
                // a different success code. The projected method discards it.
                let mut owner = 0;
                let status = (control.vtable().GetProcessId)(control.as_raw(), &mut owner);
                if status != S_OK
                    || owner != pid
                    || control.IsSystemSoundsSession() != S_FALSE
                    || control.GetState().ok() != Some(AudioSessionStateActive)
                {
                    continue;
                }
                let Ok(id) = control.GetSessionInstanceIdentifier() else {
                    continue;
                };
                if id.is_null() {
                    continue;
                }
                let key = id.to_string();
                CoTaskMemFree(Some(id.0.cast()));
                let Ok(key) = key else { continue };
                if key.is_empty() {
                    continue;
                }
                let Ok(volume) = control.cast::<ISimpleAudioVolume>() else {
                    continue;
                };
                let Ok(current) = volume.GetMasterVolume() else {
                    continue;
                };
                if focus.load(Ordering::Acquire) != pid || !game.alive() {
                    return Ok(());
                }
                let session = match sessions.entry(key) {
                    Entry::Occupied(entry) => entry.into_mut(),
                    Entry::Vacant(entry) => entry.insert(Session {
                        volume,
                        baseline: Some(Baseline {
                            original: current,
                            applied: current,
                        }),
                    }),
                };
                session.update(current, Some(level));
            }
        }
    }
    Ok(())
}

#[derive(Copy, Clone)]
struct Baseline {
    original: f32,
    applied: f32,
}

impl Baseline {
    /// Stop owning a session when the user or another app moves its slider.
    fn desired(self, current: f32, level: Option<u8>) -> Option<f32> {
        ((current - self.applied).abs() < 0.0001)
            .then(|| level.map_or(self.original, |v| f32::from(v) / 100.))
    }
}

struct Session {
    volume: ISimpleAudioVolume,
    baseline: Option<Baseline>,
}

impl Session {
    fn update(&mut self, current: f32, level: Option<u8>) {
        let Some(baseline) = &mut self.baseline else {
            return;
        };
        let Some(value) = baseline.desired(current, level) else {
            self.baseline = None;
            return;
        };
        if current != value
            && unsafe { self.volume.SetMasterVolume(value, std::ptr::null()) }.is_ok()
        {
            baseline.applied = value;
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // Read the original interface again even when a session has gone
        // inactive, the default output changed or a notification is delayed.
        if let Ok(current) = unsafe { self.volume.GetMasterVolume() } {
            self.update(current, None);
        }
    }
}

#[test]
fn restore_each_original_level_only_if_still_owned() {
    let first = Baseline {
        original: 0.2,
        applied: 0.6,
    };
    let second = Baseline {
        original: 0.9,
        applied: 0.6,
    };
    assert_eq!(first.desired(0.6, None), Some(0.2));
    assert_eq!(second.desired(0.6, None), Some(0.9));
    assert_eq!(first.desired(0.6, Some(0)), Some(0.));
    assert_eq!(first.desired(0.6, Some(75)), Some(0.75));
    assert_eq!(first.desired(0.35, Some(75)), None);
    assert_eq!(first.desired(0.35, None), None);
}
