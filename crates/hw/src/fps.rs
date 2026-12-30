//! A game's real frame rate, live. Every frame any game shows goes through the graphics kernel (DirectX 9 to 12,
//! Vulkan and OpenGL alike), which reports it as an event in Windows' own tracing system: the kernel's "present"
//! event, filtered at the source so nothing else is delivered. Each frame's exact time is kept, and the rate is
//! worked out from the real frame times of the last half second, as often as it's asked for.
//! (Windows versions without source filtering fall back to the DirectX-only events.)
//!
//! The trace runs on its own thread, only between `start` and `stop`. Reading these events needs the
//! "Performance Log Users" group (or administrator rights), and Windows only applies a new group membership at the
//! next sign-in. So `FrameCounter` has a second way: one Windows prompt adds the account to the group for good and
//! starts a small helper (the same app, elevated, no window: `run_helper`) that reads the frames for the rest of
//! this session and hands them over through a few KB of shared memory.

use crate::{from_wide, wide};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicI64, AtomicU32, Ordering::{Acquire, Relaxed, Release}};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::Duration;
use windows::core::{w, BOOL, GUID, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::NetworkManagement::NetManagement::{NetLocalGroupAddMembers, LOCALGROUP_MEMBERS_INFO_0};
use windows::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSidToSidW};
use windows::Win32::Security::{CheckTokenMembership, GetTokenInformation, LookupAccountSidW, TokenUser, PSID, SID_NAME_USE, TOKEN_QUERY, TOKEN_USER};
use windows::Win32::System::Diagnostics::Etw::*;
use windows::Win32::System::Memory::{CreateFileMappingW, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, PAGE_READWRITE};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId, GetCurrentThread, OpenProcessToken, SetThreadPriority, WaitForSingleObject, THREAD_PRIORITY_ABOVE_NORMAL};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};

const SESSION: PCWSTR = w!("Pixo-Fps");
const DXGI: GUID = GUID::from_u128(0xCA11C036_0102_4A2D_A6AD_F03CFED5D3C9); // Microsoft-Windows-DXGI
const D3D9: GUID = GUID::from_u128(0x783ACA0A_790E_4D7F_8451_AA850511C6B9); // Microsoft-Windows-D3D9
const KERNEL: GUID = GUID::from_u128(0x802EC45A_1E99_4B83_9920_87C98277BA9D); // Microsoft-Windows-DxgKrnl
const KERNEL_PRESENT: u16 = 184; // DxgKrnl Present_Info: one per frame, whatever the graphics API
const KERNEL_PRESENT_KEYWORD: u64 = 0x800_0000;
const EVENT_TRACE_USE_MS_FLUSH_TIMER: u32 = 0x10;
const RING: u32 = 2048;

fn ticks() -> i64 {
    let mut t = 0i64;
    unsafe { _ = QueryPerformanceCounter(&mut t) };
    t
}

fn ticks_per_second() -> i64 {
    static FREQ: OnceLock<i64> = OnceLock::new();
    *FREQ.get_or_init(|| {
        let mut f = 0i64;
        unsafe { _ = QueryPerformanceFrequency(&mut f) };
        f.max(1)
    })
}

/// The frame rate from the times of the latest frames (`head` frames so far, `time_at(i)` the i-th one's time, the
/// ring holding the last 2048): the real frame times of the last half second, or of the last 2 s when frames are
/// rare. 0 when no frame came for 2 s.
fn rate(head: u32, time_at: impl Fn(u32) -> i64, now: i64, freq: i64) -> f64 {
    if head == 0 {
        return 0.0;
    }
    let last = time_at(head - 1);
    // frames arrive in small batches; a game that stopped showing frames reads as 0
    if now - last > freq * 2 {
        return 0.0;
    }
    let over = |window: i64| {
        let (mut n, mut first) = (1u32, last);
        for i in 1..head.min(RING) {
            let t = time_at(head - 1 - i);
            if last - t > window {
                break;
            }
            (first, n) = (t, n + 1);
        }
        if n >= 3 && last > first { (n - 1) as f64 * freq as f64 / (last - first) as f64 } else { 0.0 }
    };
    let fast = over(freq / 2);
    if fast > 0.0 { fast } else { over(freq * 2) }
}

/// What the trace thread writes and everyone else reads.
struct Frames {
    pid: AtomicU32,
    /// counting the graphics kernel's presents (else DXGI / D3D9)
    kernel: AtomicBool,
    head: AtomicU32,
    /// the times (performance-counter ticks) of the latest frames
    times: [AtomicI64; RING as usize],
    /// every frame's time as it's counted (the elevated helper passes them on)
    hook: Option<Box<dyn Fn(i64) + Send + Sync>>,
}

/// Called by Windows for every event: a "present" from the game's process is one frame.
unsafe extern "system" fn on_event(record: *mut EVENT_RECORD) {
    let Some(r) = (unsafe { record.as_ref() }) else { return };
    let Some(f) = (unsafe { (r.UserContext as *const Frames).as_ref() }) else { return };
    let (h, pid) = (&r.EventHeader, f.pid.load(Relaxed));
    if pid == 0 || h.ProcessId != pid {
        return;
    }
    let id = h.EventDescriptor.Id;
    let frame = if f.kernel.load(Relaxed) {
        h.ProviderId == KERNEL && id == KERNEL_PRESENT
    } else {
        // DXGI Present_Start (42) / PresentMultiplaneOverlay_Start (55); D3D9 Present_Start (1)
        (h.ProviderId == DXGI && (id == 42 || id == 55)) || (h.ProviderId == D3D9 && id == 1)
    };
    if !frame {
        return;
    }
    let head = f.head.load(Relaxed);
    f.times[(head % RING) as usize].store(h.TimeStamp, Relaxed);
    f.head.store(head.wrapping_add(1), Release);
    if let Some(hook) = &f.hook {
        hook(h.TimeStamp);
    }
}

#[repr(C)]
struct Props {
    head: EVENT_TRACE_PROPERTIES,
    names: [u16; 256],
}

fn props() -> Props {
    let mut p: Props = unsafe { std::mem::zeroed() };
    p.head.Wnode.BufferSize = size_of::<Props>() as u32;
    p.head.Wnode.ClientContext = 1; // the performance counter's clock
    p.head.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
    p.head.BufferSize = 4; // KB: small, so frames arrive within a fraction of a second
    p.head.LogFileMode = EVENT_TRACE_REAL_TIME_MODE | EVENT_TRACE_USE_MS_FLUSH_TIMER;
    p.head.FlushTimer = 50; // ms: frames arrive continuously, not in 1 s batches
    p.head.LoggerNameOffset = size_of::<EVENT_TRACE_PROPERTIES>() as u32;
    p
}

/// Counts the frames of one process, in this process.
pub struct FpsService {
    frames: Arc<Frames>,
    session: Option<CONTROLTRACE_HANDLE>,
    trace: Option<PROCESSTRACE_HANDLE>,
    thread: Option<JoinHandle<()>>,
    available: Option<bool>,
}

impl Default for FpsService {
    fn default() -> Self {
        Self::new()
    }
}

impl FpsService {
    pub fn new() -> Self {
        Self::with_hook(None)
    }

    fn with_hook(hook: Option<Box<dyn Fn(i64) + Send + Sync>>) -> Self {
        let frames = Frames { pid: AtomicU32::new(0), kernel: AtomicBool::new(false), head: AtomicU32::new(0), times: std::array::from_fn(|_| AtomicI64::new(0)), hook };
        FpsService { frames: Arc::new(frames), session: None, trace: None, thread: None, available: None }
    }

    /// Could the last `start` open a trace? `None` until tried. (False: this account may not, see `account_can_trace`.)
    pub fn available(&self) -> Option<bool> {
        self.available
    }

    /// Counting the graphics kernel's frames (every graphics API), not just DirectX's.
    pub fn every_api(&self) -> bool {
        self.frames.kernel.load(Relaxed)
    }

    /// Starts counting the frames of a process (and stops counting any other).
    pub fn start(&mut self, pid: u32) -> bool {
        if self.session.is_some() && self.frames.pid.load(Relaxed) == pid {
            return true; // already counting this game: keep its frames
        }
        self.frames.pid.store(pid, Relaxed);
        self.frames.head.store(0, Relaxed);
        if self.session.is_some() {
            return true;
        }
        let ok = self.open();
        if !ok {
            self.close();
        }
        self.available = Some(ok);
        ok
    }

    /// The frame rate right now. Cheap enough to ask many times a second. 0 when the game hasn't shown a frame
    /// for 2 s; `None` if not counting.
    pub fn read(&self) -> Option<f64> {
        self.session?;
        let f = &self.frames;
        Some(rate(f.head.load(Acquire), |i| f.times[(i % RING) as usize].load(Relaxed), ticks(), ticks_per_second()))
    }

    /// Stops the trace; its thread is gone when this returns.
    pub fn stop(&mut self) {
        self.close();
        self.frames.pid.store(0, Relaxed);
    }

    fn open(&mut self) -> bool {
        unsafe {
            // a session left over by a crash would block a new one: stop it first
            let _ = ControlTraceW(CONTROLTRACE_HANDLE::default(), SESSION, &mut props().head, EVENT_TRACE_CONTROL_STOP);
            let mut session = CONTROLTRACE_HANDLE::default();
            let r = StartTraceW(&mut session, SESSION, &mut props().head);
            if r != ERROR_SUCCESS {
                if r != ERROR_ACCESS_DENIED {
                    pixo_core::log!("fps: trace refused ({})", r.0);
                }
                return false;
            }
            self.session = Some(session);

            // the graphics kernel's present event alone (every API), filtered at the source (Windows 8.1 and later)
            let mut ids = EVENT_FILTER_EVENT_ID { FilterIn: true, Reserved: 0, Count: 1, Events: [KERNEL_PRESENT] };
            let mut filter = EVENT_FILTER_DESCRIPTOR { Ptr: &mut ids as *mut _ as u64, Size: size_of::<EVENT_FILTER_EVENT_ID>() as u32, Type: EVENT_FILTER_TYPE_EVENT_ID };
            let only = ENABLE_TRACE_PARAMETERS { Version: ENABLE_TRACE_PARAMETERS_VERSION_2, EnableFilterDesc: &mut filter, FilterDescCount: 1, ..Default::default() };
            let enable = EVENT_CONTROL_CODE_ENABLE_PROVIDER.0;
            let kernel = EnableTraceEx2(session, &KERNEL, enable, TRACE_LEVEL_INFORMATION as u8, KERNEL_PRESENT_KEYWORD, 0, 0, Some(&only)) == ERROR_SUCCESS;
            if !kernel {
                let dxgi = EnableTraceEx2(session, &DXGI, enable, TRACE_LEVEL_INFORMATION as u8, 0, 0, 0, None);
                let d3d9 = EnableTraceEx2(session, &D3D9, enable, TRACE_LEVEL_INFORMATION as u8, 0, 0, 0, None);
                if dxgi != ERROR_SUCCESS && d3d9 != ERROR_SUCCESS {
                    pixo_core::log!("fps: no frame events on this PC ({}, {})", dxgi.0, d3d9.0);
                    return false;
                }
            }
            self.frames.kernel.store(kernel, Relaxed);

            let mut name = wide("Pixo-Fps");
            let mut log = EVENT_TRACE_LOGFILEW { LoggerName: PWSTR(name.as_mut_ptr()), Context: Arc::as_ptr(&self.frames) as *mut c_void, ..Default::default() };
            // (raw timestamps: the performance counter's ticks, not Windows' clock, which can jump)
            log.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD | PROCESS_TRACE_MODE_RAW_TIMESTAMP;
            log.Anonymous2.EventRecordCallback = Some(on_event);
            let trace = OpenTraceW(&mut log);
            if trace.Value == u64::MAX || trace.Value == u32::MAX as u64 {
                pixo_core::log!("fps: the trace wouldn't open ({})", GetLastError().0);
                return false;
            }
            self.trace = Some(trace);
            // the thread keeps the frames alive for as long as Windows may call back with them
            let frames = self.frames.clone();
            let thread = std::thread::Builder::new().name("pixo-fps".into()).spawn(move || {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
                let _ = ProcessTrace(&[trace], None, None);
                drop(frames);
            });
            match thread {
                Ok(t) => self.thread = Some(t),
                Err(e) => {
                    pixo_core::log!("fps: no thread ({e})");
                    return false;
                }
            }
            pixo_core::log!("fps: counting frames ({})", if kernel { "graphics kernel, every API" } else { "DirectX only" });
            true
        }
    }

    fn close(&mut self) {
        unsafe {
            if let Some(trace) = self.trace.take() {
                let _ = CloseTrace(trace);
            }
            if let Some(session) = self.session.take() {
                let _ = ControlTraceW(session, PCWSTR::null(), &mut props().head, EVENT_TRACE_CONTROL_STOP);
            }
        }
        // (with the session stopped, the thread's ProcessTrace returns at once)
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for FpsService {
    fn drop(&mut self) {
        self.close();
    }
}

// ───────────── who may trace ─────────────

/// A built-in group's identifier: S-1-5-32-<rid>.
fn builtin_sid(rid: u32) -> [u32; 4] {
    [0x0000_0201, 0x0500_0000, 32, rid]
}

const PERFORMANCE_LOG_USERS: u32 = 559;
const ADMINISTRATORS: u32 = 544;

/// This account is in "Performance Log Users", or runs elevated: it can count frames itself.
pub fn account_can_trace() -> bool {
    [PERFORMANCE_LOG_USERS, ADMINISTRATORS].into_iter().any(|rid| {
        let (mut sid, mut member) = (builtin_sid(rid), BOOL(0));
        // (an administrator who isn't elevated holds that group "for deny only": not a member, rightly)
        unsafe { CheckTokenMembership(None, PSID(sid.as_mut_ptr() as _), &mut member).is_ok() && member.as_bool() }
    })
}

/// This account's identifier ("S-1-5-21-…").
fn my_sid() -> Option<String> {
    unsafe {
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).ok()?;
        let (mut buf, mut len) = ([0u64; 16], 0u32);
        let got = GetTokenInformation(token, TokenUser, Some(buf.as_mut_ptr() as _), size_of_val(&buf) as u32, &mut len);
        let _ = CloseHandle(token);
        got.ok()?;
        let mut text = PWSTR::null();
        ConvertSidToStringSidW((*(buf.as_ptr() as *const TOKEN_USER)).User.Sid, &mut text).ok()?;
        let sid = text.to_string().ok();
        LocalFree(Some(HLOCAL(text.0 as _)));
        sid
    }
}

/// "Performance Log Users" as this Windows calls it (the name is translated).
fn group_name() -> Option<String> {
    let (mut sid, mut name, mut domain) = (builtin_sid(PERFORMANCE_LOG_USERS), [0u16; 260], [0u16; 260]);
    let (mut n, mut d, mut kind) = (260u32, 260u32, SID_NAME_USE::default());
    unsafe { LookupAccountSidW(PCWSTR::null(), PSID(sid.as_mut_ptr() as _), Some(PWSTR(name.as_mut_ptr())), &mut n, Some(PWSTR(domain.as_mut_ptr())), &mut d, &mut kind).ok()? };
    Some(from_wide(&name)).filter(|n| !n.is_empty())
}

/// Adds an account to "Performance Log Users", so its next sign-in needs no helper. (Needs administrator rights.)
fn join_group(account_sid: &str) -> bool {
    let Some(group) = group_name() else { return false };
    let (group, account) = (wide(&group), wide(account_sid));
    unsafe {
        let mut sid = PSID::default();
        if ConvertStringSidToSidW(PCWSTR(account.as_ptr()), &mut sid).is_err() {
            return false;
        }
        let member = LOCALGROUP_MEMBERS_INFO_0 { lgrmi0_sid: sid };
        let r = NetLocalGroupAddMembers(PCWSTR::null(), PCWSTR(group.as_ptr()), 0, &member as *const _ as *const u8, 1);
        LocalFree(Some(HLOCAL(sid.0)));
        if r != 0 && r != ERROR_MEMBER_IN_ALIAS.0 {
            pixo_core::log!("fps helper: couldn't join the group ({r})");
        }
        r == 0 || r == ERROR_MEMBER_IN_ALIAS.0
    }
}

// ───────────── the block shared with the helper ─────────────

// magic, target pid (-1 = quit), heartbeat, head, acknowledged pid, then the frame times
const MAGIC: i32 = 0x4E46_504E;
const OFF_TARGET: usize = 4;
const OFF_BEAT: usize = 8;
const OFF_HEAD: usize = 16;
const OFF_COUNTING: usize = 20;
const OFF_TIMES: usize = 24;
const BLOCK_SIZE: usize = OFF_TIMES + RING as usize * 8;

struct Block {
    map: HANDLE,
    view: *mut u8,
}

// (every access goes through atomics)
unsafe impl Send for Block {}
unsafe impl Sync for Block {}

impl Block {
    fn open(name: &str, create: bool) -> Option<Block> {
        let name = wide(name);
        unsafe {
            let map = if create {
                CreateFileMappingW(INVALID_HANDLE_VALUE, None, PAGE_READWRITE, 0, BLOCK_SIZE as u32, PCWSTR(name.as_ptr()))
            } else {
                OpenFileMappingW(FILE_MAP_ALL_ACCESS.0, false, PCWSTR(name.as_ptr()))
            }
            .ok()?;
            let view = MapViewOfFile(map, FILE_MAP_ALL_ACCESS, 0, 0, BLOCK_SIZE).Value as *mut u8;
            if view.is_null() {
                let _ = CloseHandle(map);
                return None;
            }
            Some(Block { map, view })
        }
    }

    fn int(&self, offset: usize) -> &AtomicI32 {
        unsafe { &*(self.view.add(offset) as *const AtomicI32) }
    }

    fn long(&self, offset: usize) -> &AtomicI64 {
        unsafe { &*(self.view.add(offset) as *const AtomicI64) }
    }

    fn time(&self, i: u32) -> &AtomicI64 {
        self.long(OFF_TIMES + (i % RING) as usize * 8)
    }

    /// A helper is running and answered within the last 3 s.
    fn alive(&self) -> bool {
        let beat = self.long(OFF_BEAT).load(Relaxed);
        self.int(0).load(Relaxed) == MAGIC && beat != 0 && unsafe { GetTickCount64() } as i64 - beat < 3000
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        unsafe {
            let _ = UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS { Value: self.view as _ });
            let _ = CloseHandle(self.map);
        }
    }
}

/// The shared block's name: one per Windows session and account, the same across restarts of the app.
fn block_name(sid: &str) -> String {
    let mut session = 0u32;
    unsafe { _ = ProcessIdToSessionId(GetCurrentProcessId(), &mut session) };
    format!("Local\\PixoFps-{session}-{sid}")
}

/// A separate cursor over the same timestamps as the live overlay. Construct
/// one on each focus gain so queued, pre-focus and parked frames are ignored.
pub struct FrameCursor {
    next: u32,
    since: i64,
    previous: Option<i64>,
}

impl Default for FrameCursor {
    fn default() -> Self {
        Self { next: 0, since: ticks(), previous: None }
    }
}

impl FrameCursor {
    fn drain(&mut self, head: u32, stamp: impl Fn(u32) -> i64, freq: i64, mut visit: impl FnMut(f64)) {
        if head < self.next || head - self.next > RING {
            // Trace restart or ring overrun. Never count lost frames as a hitch.
            self.previous = None;
            self.next = head.saturating_sub(RING);
        }
        for i in self.next..head {
            let t = stamp(i);
            if t < self.since || self.previous.is_some_and(|prev| t <= prev) {
                continue;
            }
            if let Some(prev) = self.previous {
                let gap = t - prev;
                // Same silence threshold as the overlay. Don't include sleep or paused menus.
                if gap <= 2 * freq {
                    visit(gap as f64 / freq as f64);
                }
            }
            self.previous = Some(t);
        }
        self.next = head;
    }
}

/// A game's frame rate, from whichever reader this session has: this process when the account may trace, else
/// the elevated helper.
pub struct FrameCounter {
    local: FpsService,
    block: Option<Block>,
    remote: bool,
}

impl Default for FrameCounter {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameCounter {
    pub fn new() -> Self {
        FrameCounter { local: FpsService::new(), block: None, remote: false }
    }

    fn block(&mut self) -> Option<&Block> {
        if self.block.is_none() {
            self.block = Block::open(&block_name(&my_sid()?), false);
        }
        self.block.as_ref()
    }

    /// A helper is running for this session and answered within the last 3 s.
    pub fn helper_alive(&mut self) -> bool {
        self.block().is_some_and(Block::alive)
    }

    /// Can frames be read right now, one way or the other?
    pub fn ready(&mut self) -> bool {
        account_can_trace() || self.helper_alive()
    }

    /// Starts the helper behind Windows' prompt (and, with `join`, adds this account to the group so it's never
    /// needed again after the next sign-in). False if the prompt was declined or the helper didn't answer.
    /// Call it off the UI thread: the prompt stays up as long as it likes.
    pub fn launch_helper(join: bool) -> bool {
        let Some(sid) = my_sid() else { return false };
        let name = block_name(&sid);
        // (this copy of the block lives until the helper has opened its own)
        let Some(block) = Block::open(&name, true) else { return false };
        block.int(0).store(MAGIC, Relaxed);
        block.int(OFF_TARGET).store(0, Relaxed);
        block.long(OFF_BEAT).store(0, Relaxed);
        block.int(OFF_HEAD).store(0, Relaxed);
        let Ok(exe) = std::env::current_exe() else { return false };
        let exe = wide(&exe.to_string_lossy());
        let args = wide(&format!("--fps-helper \"{name}\"{}", if join { format!(" --join {sid}") } else { String::new() }));
        let mut run = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI,
            lpVerb: w!("runas"),
            lpFile: PCWSTR(exe.as_ptr()),
            lpParameters: PCWSTR(args.as_ptr()),
            nShow: 0, // hidden
            ..Default::default()
        };
        if let Err(e) = unsafe { ShellExecuteExW(&mut run) } {
            pixo_core::log!("fps helper: {e}"); // 1223: the prompt was declined
            return false;
        }
        // the helper answers within a second or two
        let mut answered = false;
        for _ in 0..60 {
            std::thread::sleep(Duration::from_millis(150));
            answered = block.alive();
            if answered || run.hProcess.is_invalid() || unsafe { WaitForSingleObject(run.hProcess, 0) } != WAIT_TIMEOUT {
                break;
            }
        }
        if !run.hProcess.is_invalid() {
            unsafe { _ = CloseHandle(run.hProcess) };
        }
        answered
    }

    /// FPS was turned off: the helper quits.
    pub fn stop_helper(&mut self) {
        if let Some(b) = self.block() {
            b.int(OFF_TARGET).store(-1, Relaxed);
        }
    }

    /// Starts counting a process's frames.
    pub fn start(&mut self, pid: u32) -> bool {
        if account_can_trace() {
            self.remote = false;
            return self.local.start(pid);
        }
        self.remote = self.helper_alive();
        if let (true, Some(b)) = (self.remote, &self.block) {
            b.int(OFF_TARGET).store(pid as i32, Relaxed);
        }
        self.remote
    }

    /// The frame rate right now (see `FpsService::read`), from whichever reader is counting.
    pub fn read(&mut self) -> Option<f64> {
        if !self.remote {
            return self.local.read();
        }
        let b = self.block.as_ref().filter(|b| b.alive())?;
        // (the helper's times are this PC's performance counter too)
        Some(rate(b.int(OFF_HEAD).load(Acquire).max(0) as u32, |i| b.time(i).load(Relaxed), ticks(), ticks_per_second()))
    }

    /// Visit elapsed seconds between successive presents, once per interval.
    /// Called on the existing reader thread, never in the ETW callback.
    pub fn intervals(&self, cursor: &mut FrameCursor, visit: impl FnMut(f64)) {
        let freq = ticks_per_second();
        if self.remote {
            // Wait for the helper to retire the previous PID and clear its
            // ring. A slow process switch must not mix two session summaries.
            if let Some(b) = self.block.as_ref().filter(|b| b.alive()
                && b.int(OFF_COUNTING).load(Acquire) == b.int(OFF_TARGET).load(Relaxed)) {
                cursor.drain(b.int(OFF_HEAD).load(Acquire).max(0) as u32, |i| b.time(i).load(Relaxed), freq, visit);
            }
        } else if self.local.session.is_some() {
            let f = &self.local.frames;
            cursor.drain(f.head.load(Acquire), |i| f.times[(i % RING) as usize].load(Relaxed), freq, visit);
        }
    }

    pub fn stop(&mut self) {
        if self.remote {
            if let Some(b) = &self.block {
                b.int(OFF_TARGET).store(0, Relaxed);
            }
            self.remote = false;
        } else {
            self.local.stop();
        }
    }
}

impl Drop for FrameCounter {
    fn drop(&mut self) {
        self.stop();
    }
}

/// The helper itself: "<app>.exe --fps-helper <block> [--join <account sid>]", started elevated by
/// `FrameCounter::launch_helper`. The app's `main` hands its arguments over and exits with the result when they
/// start with `--fps-helper`; no window, no tray icon. It counts the frames of whatever the app points it at,
/// writes them into the shared block, and quits when told to or when the app has been gone for 30 minutes.
pub fn run_helper(args: &[String]) -> i32 {
    let value = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1));
    let Some(name) = value("--fps-helper") else { return 2 };
    if let Some(account) = value("--join") {
        join_group(account);
    }
    let Some(block) = Block::open(name, false).map(Arc::new) else {
        pixo_core::log!("fps helper: no shared block");
        return 1;
    };
    if block.int(0).load(Relaxed) != MAGIC {
        return 3;
    }
    block.int(OFF_COUNTING).store(0, Release);
    let out = block.clone();
    let mut fps = FpsService::with_hook(Some(Box::new(move |stamp| {
        let head = out.int(OFF_HEAD).load(Relaxed).max(0);
        out.time(head as u32).store(stamp, Relaxed);
        out.int(OFF_HEAD).store(head.wrapping_add(1).max(0), Release);
    })));
    let now = || unsafe { GetTickCount64() } as i64;
    let (mut current, mut app_seen, mut app_checked) = (0i32, now(), 0i64);
    pixo_core::log!("fps helper: running");
    loop {
        block.long(OFF_BEAT).store(now(), Relaxed);
        let target = block.int(OFF_TARGET).load(Relaxed);
        if target == -1 {
            break;
        }
        if target != current {
            block.int(OFF_COUNTING).store(0, Release);
            fps.stop();
            if target > 0 {
                block.int(OFF_HEAD).store(0, Release);
                if fps.start(target as u32) {
                    block.int(OFF_COUNTING).store(target, Release);
                }
            }
            current = target;
        }
        // a list of every process costs a little: every 5 s is plenty for a 30-minute limit
        if now() - app_checked >= 5000 {
            app_checked = now();
            if crate::procs::has_twin() {
                app_seen = app_checked;
            } else if app_checked - app_seen > 30 * 60_000 {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    fps.stop();
    block.long(OFF_BEAT).store(0, Relaxed);
    pixo_core::log!("fps helper: done");
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intervals_are_unique_and_exclude_focus_gaps_and_missing_frames() {
        let times = [1, 10, 20, 20, 18, 45, 4000, 4010];
        let stamp = |i: u32| times[i as usize];
        let mut cursor = FrameCursor { since: 10, ..Default::default() };
        let mut got = vec![];
        for head in [4, 4, 8] {
            cursor.drain(head, stamp, 1000, |dt| got.push(dt));
        }
        assert_eq!(got, [0.010, 0.025, 0.010]);
        let mut count = 0;
        cursor.drain(RING + 15, |i| i64::from(i) * 10_000, 1_000_000, |dt| {
            assert_eq!(dt, 0.01);
            count += 1;
        });
        assert_eq!(count, RING - 1);
        cursor.drain(2, |_| 5000, 1000, |_| panic!("crossed traces"));
    }

    #[test]
    fn the_rate_is_the_real_frame_times() {
        let freq = 10_000_000i64;
        // 120 frames a second for 3 s
        let times: Vec<i64> = (0..360).map(|i| i * freq / 120).collect();
        let at = |i: u32| times[i as usize % times.len()];
        let now = times[359] + 1000;
        assert!((rate(360, at, now, freq) - 120.0).abs() < 0.01);
        // nothing yet, then too few frames to tell
        assert_eq!(rate(0, at, now, freq), 0.0);
        assert_eq!(rate(2, at, times[1], freq), 0.0);
        // the game stopped showing frames 2 s ago: 0, not the last rate for ever
        assert_eq!(rate(360, at, now + 2 * freq, freq), 0.0);
        // a slideshow (2 frames a second) is still measured, over the longer window
        let slow: Vec<i64> = (0..10).map(|i| i * freq / 2).collect();
        assert!((rate(10, |i| slow[i as usize], slow[9], freq) - 2.0).abs() < 0.01);
        // the rate just changed: only the last half second counts (60 a second for 2 s, then 30)
        let mut mixed: Vec<i64> = (0..120).map(|i| i * freq / 60).collect();
        mixed.extend((1..=30).map(|i| 2 * freq + i * freq / 30));
        assert!((rate(mixed.len() as u32, |i| mixed[i as usize], *mixed.last().unwrap(), freq) - 30.0).abs() < 0.01);
    }

    #[test]
    fn the_ring_wraps() {
        // 5000 frames at 240 a second: only the last 2048 are kept, the rate is still right
        let freq = 10_000_000i64;
        let ring: Vec<AtomicI64> = (0..RING).map(|_| AtomicI64::new(0)).collect();
        for i in 0..5000u32 {
            ring[(i % RING) as usize].store(i as i64 * freq / 240, Relaxed);
        }
        let got = rate(5000, |i| ring[(i % RING) as usize].load(Relaxed), 4999 * freq / 240, freq);
        assert!((got - 240.0).abs() < 0.01, "{got}");
    }

    #[test]
    fn the_shared_block() {
        let name = format!("Local\\PixoFpsTest-{}", std::process::id());
        assert!(Block::open(&name, false).is_none()); // no helper: nothing to open
        let mine = Block::open(&name, true).expect("a block");
        mine.int(0).store(MAGIC, Relaxed);
        let theirs = Block::open(&name, false).expect("the same block");
        assert!(!theirs.alive()); // no heartbeat yet
        mine.long(OFF_BEAT).store(unsafe { GetTickCount64() } as i64, Relaxed);
        assert!(theirs.alive());
        mine.long(OFF_BEAT).store(unsafe { GetTickCount64() } as i64 - 5000, Relaxed);
        assert!(!theirs.alive()); // the helper went quiet
        mine.time(RING + 3).store(77, Relaxed);
        assert_eq!(theirs.time(3).load(Relaxed), 77);
    }

    #[test]
    fn history_waits_for_the_helpers_target_acknowledgement() {
        let name = format!("Local\\PixoFpsHistoryTest-{}", std::process::id());
        let mut counter = FrameCounter::new();
        counter.block = Some(Block::open(&name, true).unwrap());
        counter.remote = true;
        let b = counter.block.as_ref().unwrap();
        b.int(0).store(MAGIC, Relaxed);
        b.long(OFF_BEAT).store(unsafe { GetTickCount64() } as i64, Relaxed);
        b.int(OFF_TARGET).store(42, Relaxed);
        b.int(OFF_COUNTING).store(17, Release);
        let mut cursor = FrameCursor::default();
        b.time(0).store(cursor.since, Relaxed);
        b.time(1).store(cursor.since + ticks_per_second(), Relaxed);
        b.int(OFF_HEAD).store(2, Release);
        counter.intervals(&mut cursor, |_| panic!("stale PID"));
        b.int(OFF_COUNTING).store(42, Release);
        let mut received = vec![];
        counter.intervals(&mut cursor, |dt| received.push(dt));
        assert_eq!(received, [1.]);
    }

    #[test]
    fn this_account() {
        assert!(my_sid().is_some_and(|s| s.starts_with("S-1-5-")));
        assert!(group_name().is_some());
        let _ = account_can_trace(); // (either answer is right; it must not fail)
        let mut fps = FpsService::new();
        assert!(fps.available().is_none() && fps.read().is_none());
        fps.stop(); // nothing to stop: nothing happens
        assert_eq!(run_helper(&["--join".into()]), 2);
    }
}
