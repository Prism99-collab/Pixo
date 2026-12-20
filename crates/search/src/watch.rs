//! Windows telling when a file is made, renamed or deleted in the folders asked about: one parked thread for all of
//! them (it sleeps inside Windows until something happens, or until the moment its handler asked to be woken).

use crate::date::wide;
use pixo_core::log_err;
use std::thread::JoinHandle;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{CreateFileW, ReadDirectoryChangesW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_NOTIFY_CHANGE, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows::Win32::System::IO::{CancelIoEx, CreateIoCompletionPort, GetQueuedCompletionStatus, PostQueuedCompletionStatus, OVERLAPPED};

/// What happened, with full paths.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Change {
    Added(String),
    Removed(String),
    Renamed(String, String),
    /// Too much at once (or the folder itself went): some changes were not told.
    Overflow,
    /// The moment the handler asked for has come.
    Tick,
}

/// One folder to watch, with everything under it or only what's directly in it.
pub(crate) struct Root {
    pub path: String,
    pub subtree: bool,
}

/// Names only (a file made, renamed, deleted), or folders' names too.
pub(crate) const FILE_NAMES: u32 = 0x1;
pub(crate) const DIR_NAMES: u32 = 0x2;

/// Never wake me for the clock.
pub(crate) const NEVER: u32 = u32::MAX;

const STOP: usize = usize::MAX;
const BUF_BYTES: usize = 64 * 1024;

struct Dir {
    handle: HANDLE,
    root: String,
    subtree: bool,
    /// (u64s: the records Windows writes want their numbers aligned)
    buf: Box<[u64]>,
    ov: Box<OVERLAPPED>,
    pending: bool,
}

pub(crate) struct Watcher {
    port: usize,
    thread: Option<JoinHandle<()>>,
}

impl Watcher {
    /// Starts watching. `handler` runs on the watcher's own thread with the root's number and what happened, and
    /// answers in how many milliseconds it wants a `Tick` (`NEVER`: only when something happens). Instant.
    pub(crate) fn start(name: &str, roots: Vec<Root>, filter: u32, mut handler: impl FnMut(usize, Change) -> u32 + Send + 'static) -> Option<Watcher> {
        // SAFETY: a new completion port of our own, closed in Drop.
        let port = unsafe { CreateIoCompletionPort(INVALID_HANDLE_VALUE, None, 0, 1) }.ok()?;
        let port_n = port.0 as usize;
        let thread = std::thread::Builder::new().name(name.into()).spawn(move || {
            let port = HANDLE(port_n as _);
            let mut dirs: Vec<Dir> = Vec::with_capacity(roots.len());
            for root in roots {
                let path = wide(&root.path);
                // SAFETY: `path` is null-terminated and outlives the call.
                let opened = unsafe { CreateFileW(PCWSTR(path.as_ptr()), 0x1, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, None, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED, None) };
                // (a folder that can't be opened keeps its number, so the handler's numbers stay the roots')
                let handle = opened.unwrap_or(INVALID_HANDLE_VALUE);
                let mut dir = Dir { handle, root: root.path.trim_end_matches('\\').to_string(), subtree: root.subtree, buf: vec![0u64; BUF_BYTES / 8].into_boxed_slice(), ov: Box::default(), pending: false };
                // SAFETY: the handle is ours; the key is the folder's number.
                if handle != INVALID_HANDLE_VALUE && unsafe { CreateIoCompletionPort(handle, Some(port), dirs.len(), 0) }.is_ok() {
                    arm(&mut dir, filter);
                }
                dirs.push(dir);
            }
            let mut tick_at: Option<u64> = None;
            let mut asked = |dirs_key: usize, change: Change, tick_at: &mut Option<u64>| {
                let ms = handler(dirs_key, change);
                *tick_at = (ms != NEVER).then(|| pixo_core::time::tick_ms() + ms as u64);
            };
            loop {
                let wait = tick_at.map_or(NEVER, |at| at.saturating_sub(pixo_core::time::tick_ms()).min(NEVER as u64 - 1) as u32);
                let (mut bytes, mut key, mut ov) = (0u32, 0usize, std::ptr::null_mut());
                // SAFETY: the three out-values are ours; the port lives until Drop, after this thread has ended.
                let r = unsafe { GetQueuedCompletionStatus(port, &mut bytes, &mut key, &mut ov, wait) };
                if ov.is_null() {
                    match r {
                        Ok(()) if key == STOP => break,
                        Ok(()) => continue,
                        // WAIT_TIMEOUT (0x80070102): the moment asked for
                        Err(e) if e.code().0 as u32 == 0x8007_0102 => asked(usize::MAX, Change::Tick, &mut tick_at),
                        Err(_) => break,
                    }
                    continue;
                }
                let Some(dir) = dirs.get_mut(key) else { continue };
                dir.pending = false;
                if r.is_err() || bytes == 0 {
                    // the folder went, or more happened than the buffer holds
                    asked(key, Change::Overflow, &mut tick_at);
                    if r.is_ok() {
                        arm(dir, filter);
                    }
                    continue;
                }
                for change in read(dir, bytes as usize) {
                    asked(key, change, &mut tick_at);
                }
                arm(dir, filter);
            }
            // The buffers must outlive every read still under way: each is cancelled, then waited for.
            for d in dirs.iter().filter(|d| d.handle != INVALID_HANDLE_VALUE) {
                // SAFETY: our own handle; cancelling makes its pending read complete with an error.
                unsafe {
                    let _ = CancelIoEx(d.handle, None);
                    let _ = CloseHandle(d.handle);
                }
            }
            while dirs.iter().any(|d| d.pending) {
                let (mut bytes, mut key, mut ov) = (0u32, 0usize, std::ptr::null_mut());
                // SAFETY: as above.
                let r = unsafe { GetQueuedCompletionStatus(port, &mut bytes, &mut key, &mut ov, 2000) };
                if ov.is_null() && r.is_err() {
                    log_err!("watch: a read never ended");
                    std::mem::forget(dirs); // (Windows may still write to the buffers: they stay)
                    return;
                }
                if let Some(d) = dirs.get_mut(key).filter(|_| !ov.is_null()) {
                    d.pending = false;
                }
            }
        });
        match thread {
            Ok(thread) => Some(Watcher { port: port_n, thread: Some(thread) }),
            Err(_) => {
                // SAFETY: the port made above, used by nobody.
                let _ = unsafe { CloseHandle(port) };
                None
            }
        }
    }
}

impl Drop for Watcher {
    /// Blocks until the thread has ended (a few milliseconds).
    fn drop(&mut self) {
        let port = HANDLE(self.port as _);
        // SAFETY: the port is ours and still open; the thread ends on this message, and only then is the port closed.
        unsafe {
            let _ = PostQueuedCompletionStatus(port, 0, STOP, None);
            match self.thread.take() {
                // (dropped by its own handler: the thread ends by itself after this call, and the port stays open
                // for it rather than be closed under its feet)
                Some(t) if t.thread().id() == std::thread::current().id() => return,
                Some(t) => {
                    let _ = t.join();
                }
                None => {}
            }
            let _ = CloseHandle(port);
        }
    }
}

fn arm(dir: &mut Dir, filter: u32) {
    *dir.ov = OVERLAPPED::default();
    // SAFETY: the buffer and the OVERLAPPED are boxed (they don't move) and outlive the read: see the end of the thread.
    let r = unsafe { ReadDirectoryChangesW(dir.handle, dir.buf.as_mut_ptr() as _, BUF_BYTES as u32, dir.subtree, FILE_NOTIFY_CHANGE(filter), None, Some(&mut *dir.ov), None) };
    dir.pending = r.is_ok();
}

/// The records Windows wrote: action, name length in bytes, name (UTF-16), each saying where the next one starts.
fn read(dir: &Dir, bytes: usize) -> Vec<Change> {
    let mut out = Vec::new();
    // SAFETY: Windows filled the first `bytes` bytes of our buffer; every read below is checked against that.
    let buf = unsafe { std::slice::from_raw_parts(dir.buf.as_ptr() as *const u8, bytes.min(BUF_BYTES)) };
    let u32_at = |at: usize| buf.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let (mut at, mut old_name) = (0usize, None);
    loop {
        let (Some(next), Some(action), Some(len)) = (u32_at(at), u32_at(at + 4), u32_at(at + 8)) else { break };
        let Some(name) = buf.get(at + 12..at + 12 + len as usize) else { break };
        let name: Vec<u16> = name.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        let path = format!("{}\\{}", dir.root, String::from_utf16_lossy(&name));
        match action {
            1 => out.push(Change::Added(path)),
            2 => out.push(Change::Removed(path)),
            4 => old_name = Some(path),
            5 => out.push(match old_name.take() {
                Some(old) => Change::Renamed(old, path),
                None => Change::Added(path),
            }),
            _ => {}
        }
        if next == 0 {
            break;
        }
        at += next as usize;
    }
    // (the new name went missing: the old one is gone all the same)
    out.extend(old_name.map(Change::Removed));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn tells_what_happens() {
        let dir = std::env::temp_dir().join(format!("pixo-search-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).expect("folder");
        let root = dir.to_string_lossy().into_owned();
        let (tx, rx) = mpsc::channel();
        let roots = vec![Root { path: root.clone(), subtree: true }, Root { path: "Z:\\no\\such\\folder".into(), subtree: false }];
        let watcher = Watcher::start("test watch", roots, FILE_NAMES | DIR_NAMES, move |key, change| {
            let tick = matches!(change, Change::Added(_));
            let _ = tx.send((key, change));
            if tick {
                30
            } else {
                NEVER
            }
        })
        .expect("watcher");
        std::thread::sleep(Duration::from_millis(150)); // (the thread opens the folder first)
        let next = || rx.recv_timeout(Duration::from_secs(5)).expect("a change");
        std::fs::write(dir.join("sub").join("été.txt"), b"x").expect("file");
        assert_eq!(next(), (0, Change::Added(format!("{root}\\sub\\été.txt"))));
        assert_eq!(next(), (usize::MAX, Change::Tick));
        std::fs::rename(dir.join("sub").join("été.txt"), dir.join("sub").join("hiver.txt")).expect("rename");
        assert_eq!(next(), (0, Change::Renamed(format!("{root}\\sub\\été.txt"), format!("{root}\\sub\\hiver.txt"))));
        std::fs::remove_file(dir.join("sub").join("hiver.txt")).expect("delete");
        assert_eq!(next(), (0, Change::Removed(format!("{root}\\sub\\hiver.txt"))));
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err()); // no tick asked for: silence
        let t = std::time::Instant::now();
        drop(watcher);
        assert!(t.elapsed() < Duration::from_secs(1));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
