//! Windows updates LastNotificationAddedTime for native toasts. Subscribe to
//! changes only, read no registry values, and always confirm via the listener.
use super::{Msg, Sender};
use std::thread::JoinHandle;
use windows::core::w;
use windows::Win32::{
    Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0},
    System::{Registry::*, Threading::*},
};

pub(super) struct Watch {
    stop: isize,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        let stop = HANDLE(self.stop as _);
        unsafe {
            let _ = SetEvent(stop);
        }
        if let Some(job) = self.thread.take() {
            let _ = job.join();
        }
        unsafe {
            let _ = CloseHandle(stop);
        }
    }
}

pub(super) fn watch(tx: Sender<Msg>) -> Option<Watch> {
    let stop = unsafe { CreateEventW(None, true, false, None) }.ok()?.0 as isize;
    let mut watch = Watch { stop, thread: None };
    watch.thread = Some(
        std::thread::Builder::new()
            .name("toast-wake".into())
            .spawn(move || unsafe {
                let mut key = HKEY::default();
                if RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Notifications\\Settings"),
                    None,
                    KEY_NOTIFY,
                    &mut key,
                )
                .is_err()
                {
                    return;
                }
                if let Ok(changed) = CreateEventW(None, false, false, None) {
                    let events = [HANDLE(stop as _), changed];
                    while RegNotifyChangeKeyValue(
                        key,
                        true,
                        REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_CHANGE_NAME,
                        Some(changed),
                        true,
                    )
                    .is_ok()
                    {
                        let signalled = WaitForMultipleObjects(&events, false, INFINITE);
                        if signalled.0 != WAIT_OBJECT_0.0 + 1 || tx.send(Msg::Attention).is_err() {
                            break;
                        }
                    }
                    let _ = RegCloseKey(key);
                    let _ = CloseHandle(changed);
                } else {
                    let _ = RegCloseKey(key);
                }
            })
            .ok()?,
    );
    Some(watch)
}
