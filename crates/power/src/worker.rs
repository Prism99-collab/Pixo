//! The background thread every service here shares ("pixo-power"): queued jobs, one-shot timers and waits on kernel
//! events. It sleeps until something is due; a job that blocks (a WinRT call, DDC/CI) holds the others back, so jobs
//! stay short. Bluetooth has a second lane of its own ("pixo-bt", [`slow`]): asking a device that just walked out of
//! range can take Windows half a minute, and the brightness slider must not wait behind that.

use crate::ffi::*;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

type Job = Box<dyn FnOnce() + Send>;
type Watch = Arc<dyn Fn() + Send + Sync>;

struct State {
    jobs: Vec<(Instant, u64, Job)>,
    watches: Vec<(usize, u64, Watch)>,
    seq: u64,
    /// Auto-reset event that wakes the thread (0 until it starts).
    kick: usize,
}

struct Lane {
    name: &'static str,
    state: Mutex<State>,
}

static MAIN: Lane = Lane { name: "pixo-power", state: Mutex::new(State { jobs: Vec::new(), watches: Vec::new(), seq: 0, kick: 0 }) };
static SLOW: Lane = Lane { name: "pixo-bt", state: Mutex::new(State { jobs: Vec::new(), watches: Vec::new(), seq: 0, kick: 0 }) };

fn state() -> MutexGuard<'static, State> {
    MAIN.lock()
}

impl Lane {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn after(&'static self, ms: u64, job: Job) {
        let mut s = self.lock();
        s.seq += 1;
        let seq = s.seq;
        s.jobs.push((Instant::now() + Duration::from_millis(ms), seq, job));
        kick(self, &mut s);
    }
}

/// Starts the lane's thread on first use and wakes it.
fn kick(lane: &'static Lane, s: &mut State) {
    if s.kick == 0 {
        let ev = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
        if ev.is_null() {
            pixo_core::log!("power worker: no event ({})", unsafe { GetLastError() });
            return;
        }
        s.kick = ev as usize;
        if std::thread::Builder::new().name(lane.name.into()).spawn(move || run_loop(lane)).is_err() {
            pixo_core::log!("power worker: thread did not start");
        }
    }
    unsafe { SetEvent(s.kick as Handle) };
}

/// Runs `job` on the worker as soon as it is free. Instant.
pub(crate) fn run(job: impl FnOnce() + Send + 'static) {
    after(0, job);
}

/// Runs `job` on the worker no sooner than `ms` from now. Instant.
pub(crate) fn after(ms: u64, job: impl FnOnce() + Send + 'static) {
    MAIN.after(ms, Box::new(job));
}

/// Runs `job` on the Bluetooth lane no sooner than `ms` from now: for calls that may wait on a device. Instant.
pub(crate) fn slow(ms: u64, job: impl FnOnce() + Send + 'static) {
    SLOW.after(ms, Box::new(job));
}

/// Calls `f` on the worker each time `handle` is signalled (an auto-reset event). Returns an id for [`unwatch`].
pub(crate) fn watch(handle: Handle, f: impl Fn() + Send + Sync + 'static) -> u64 {
    let mut s = state();
    s.seq += 1;
    let id = s.seq;
    s.watches.push((handle as usize, id, Arc::new(f)));
    kick(&MAIN, &mut s);
    id
}

/// Stops watching. The handle may be closed once this returns and the worker has gone round once (close it from a
/// worker job to be exact).
pub(crate) fn unwatch(id: u64) {
    let mut s = state();
    s.watches.retain(|w| w.1 != id);
    kick(&MAIN, &mut s);
}

fn run_loop(lane: &'static Lane) {
    unsafe {
        // WinRT and COM calls made by jobs: multithreaded, for the life of the thread
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
    loop {
        let mut handles: Vec<Handle> = Vec::new();
        let mut calls: Vec<Watch> = Vec::new();
        let wait_ms;
        {
            let mut s = lane.lock();
            let now = Instant::now();
            // the job due first (ties: the one queued first)
            if let Some(i) = (0..s.jobs.len()).min_by_key(|&i| (s.jobs[i].0, s.jobs[i].1)) {
                if s.jobs[i].0 <= now {
                    let job = s.jobs.swap_remove(i).2;
                    drop(s);
                    job();
                    continue;
                }
                wait_ms = (s.jobs[i].0 - now).as_millis().min(0x7FFF_FFFF) as u32 + 1;
            } else {
                wait_ms = INFINITE;
            }
            handles.push(s.kick as Handle);
            for w in s.watches.iter().take(60) {
                handles.push(w.0 as Handle);
                calls.push(w.2.clone());
            }
        }
        let r = unsafe { WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, wait_ms) };
        if r >= 1 && (r as usize) < handles.len() {
            calls[r as usize - 1]();
        } else if r == 0xFFFF_FFFF {
            // a watched handle was closed under us: drop the watches rather than spin
            pixo_core::log!("power worker: wait failed ({}), watches dropped", unsafe { GetLastError() });
            lane.lock().watches.clear();
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}
