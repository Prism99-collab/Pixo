//! Plain Windows HID access (SetupAPI + hid.dll): find a device's interfaces by vendor / product / interface number
//! and HID usage, open them for overlapped reads, and send output reports. No driver, nothing written that the
//! device's own software doesn't already send.

use crate::ffi::*;
use std::ffi::c_void;
use windows_core::GUID;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Interface {
    pub path: String,
    pub pid: u16,
    /// USB interface number (-1 when the path has none).
    pub mi: i32,
    pub usage_page: u16,
    pub usage: u16,
    pub input_len: usize,
    pub output_len: usize,
}

/// Vendor / product / interface number from a HID device path
/// (`\\?\hid#vid_1d57&pid_fa60&mi_02#...`). Pure.
pub(crate) fn parse_path(path: &str) -> Option<(u16, u16, i32)> {
    let lower = path.to_lowercase();
    let hex = |tag: &str, len: usize| lower.find(tag).and_then(|at| lower.get(at + tag.len()..at + tag.len() + len)).and_then(|h| u16::from_str_radix(h, 16).ok());
    Some((hex("vid_", 4)?, hex("&pid_", 4)?, hex("&mi_", 2).map(i32::from).unwrap_or(-1)))
}

/// The device's HID interfaces (only the ones matching VID / PID are opened to read their usage).
pub(crate) fn find(vid: u16, pids: &[u16]) -> Vec<Interface> {
    let mut list = Vec::new();
    let mut guid = GUID::zeroed();
    unsafe {
        HidD_GetHidGuid(&mut guid);
        let set = SetupDiGetClassDevsW(&guid, std::ptr::null(), std::ptr::null_mut(), 0x02 | 0x10 /* PRESENT | DEVICEINTERFACE */);
        if set == INVALID_HANDLE {
            return list;
        }
        let mut data = SP_DEVICE_INTERFACE_DATA { cbSize: std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, InterfaceClassGuid: GUID::zeroed(), Flags: 0, Reserved: 0 };
        let mut i = 0;
        while SetupDiEnumDeviceInterfaces(set, std::ptr::null(), &guid, i, &mut data) != 0 {
            i += 1;
            let mut size = 0u32;
            SetupDiGetDeviceInterfaceDetailW(set, &data, std::ptr::null_mut(), 0, &mut size, std::ptr::null_mut());
            if !(8..=4096).contains(&size) {
                continue;
            }
            // SP_DEVICE_INTERFACE_DETAIL_DATA_W: cbSize (8 on 64-bit), then the path
            let mut detail = vec![0u32; (size as usize).div_ceil(4) + 1];
            detail[0] = 8;
            if SetupDiGetDeviceInterfaceDetailW(set, &data, detail.as_mut_ptr() as *mut u8, size, std::ptr::null_mut(), std::ptr::null_mut()) == 0 {
                continue;
            }
            let path = from_pwstr((detail.as_ptr() as *const u8).add(4) as *const u16);
            let Some((v, pid, mi)) = parse_path(&path) else { continue };
            if v != vid || !pids.contains(&pid) {
                continue;
            }
            if let Some((usage_page, usage, input_len, output_len)) = caps(&path) {
                list.push(Interface { path, pid, mi, usage_page, usage, input_len, output_len });
            }
        }
        SetupDiDestroyDeviceInfoList(set);
    }
    list
}

fn caps(path: &str) -> Option<(u16, u16, usize, usize)> {
    unsafe {
        let h = Owned(CreateFileW(wide(path).as_ptr(), 0, 3, std::ptr::null(), 3, 0, std::ptr::null_mut())); // no access needed for capabilities
        if !h.ok() {
            return None;
        }
        let mut pre: *mut c_void = std::ptr::null_mut();
        if HidD_GetPreparsedData(h.0, &mut pre) == 0 {
            return None;
        }
        let mut c = [0u8; 64]; // HIDP_CAPS: usage, usage page, input / output report byte lengths...
        let ok = HidP_GetCaps(pre, c.as_mut_ptr()) == 0x0011_0000; // HIDP_STATUS_SUCCESS
        HidD_FreePreparsedData(pre);
        let w = |i: usize| u16::from_le_bytes([c[i], c[i + 1]]);
        ok.then(|| (w(2), w(0), w(4) as usize, w(6) as usize))
    }
}

/// Opens an interface for overlapped reads (and writes when possible). `None` if Windows refuses.
pub(crate) fn open(path: &str) -> Option<Owned> {
    let p = wide(path);
    for access in [0xC000_0000u32, 0x8000_0000] {
        let h = Owned(unsafe { CreateFileW(p.as_ptr(), access, 3, std::ptr::null(), 3, 0x4000_0000 /* OVERLAPPED */, std::ptr::null_mut()) });
        if h.ok() {
            return Some(h);
        }
    }
    None
}

/// Sends an output report through the HID class driver (works whatever the endpoint layout).
pub(crate) fn set_output_report(h: &Owned, report: &[u8]) -> bool {
    unsafe { HidD_SetOutputReport(h.0, report.as_ptr(), report.len() as u32) != 0 }
}

pub(crate) enum Read {
    /// An input report of this many bytes is in [`Reader::buf`].
    Data(usize),
    Timeout,
    /// The extra event was signalled (the read is still waiting).
    Woken,
    /// The device is gone.
    Gone,
}

/// One interface being listened to: a single overlapped read kept waiting across calls.
pub(crate) struct Reader {
    file: Owned,
    event: Owned,
    ov: Box<OVERLAPPED>,
    pub buf: Box<[u8]>,
    pending: bool,
}

impl Reader {
    pub(crate) fn new(file: Owned, len: usize) -> Option<Reader> {
        let event = Owned(unsafe { CreateEventW(std::ptr::null(), 1, 0, std::ptr::null()) });
        if !event.ok() {
            return None;
        }
        let ov = Box::new(OVERLAPPED { Internal: 0, InternalHigh: 0, Offset: 0, OffsetHigh: 0, hEvent: event.0 });
        Some(Reader { file, event, ov, buf: vec![0u8; len.max(8)].into_boxed_slice(), pending: false })
    }

    pub(crate) fn file(&self) -> &Owned {
        &self.file
    }

    /// Waits for the next input report, for `wake` (when given) or for `timeout_ms`, whichever comes first.
    pub(crate) fn read(&mut self, wake: Option<Handle>, timeout_ms: u32) -> Read {
        unsafe {
            if !self.pending {
                let mut n = 0u32;
                if ReadFile(self.file.0, self.buf.as_mut_ptr(), self.buf.len() as u32, &mut n, &mut *self.ov) != 0 {
                    return Read::Data(n as usize);
                }
                if GetLastError() != ERROR_IO_PENDING {
                    return Read::Gone;
                }
                self.pending = true;
            }
            let handles = [self.event.0, wake.unwrap_or(std::ptr::null_mut())];
            match WaitForMultipleObjects(if wake.is_some() { 2 } else { 1 }, handles.as_ptr(), 0, timeout_ms) {
                0 => {
                    self.pending = false;
                    let mut n = 0u32;
                    if GetOverlappedResult(self.file.0, &mut *self.ov, &mut n, 0) != 0 { Read::Data(n as usize) } else { Read::Gone }
                }
                1 => Read::Woken,
                WAIT_TIMEOUT => Read::Timeout,
                _ => Read::Gone,
            }
        }
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        if self.pending {
            // the driver still holds the buffer: take the read back and wait until it has let go
            unsafe {
                CancelIoEx(self.file.0, &mut *self.ov);
                let mut n = 0u32;
                GetOverlappedResult(self.file.0, &mut *self.ov, &mut n, 1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        assert_eq!(parse_path("\\\\?\\hid#vid_1d57&pid_fa60&mi_02#8&1a2b3c&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}"), Some((0x1D57, 0xFA60, 2)));
        assert_eq!(parse_path("\\\\?\\HID#VID_03F0&PID_0995&Col02#7&x&0&0001#{4d1e55b2-f16f-11cf-88cb-001111000030}"), Some((0x03F0, 0x0995, -1)));
        assert_eq!(parse_path("\\\\?\\hid#{00001812-0000-1000-8000-00805f9b34fb}_dev_vid&02045e_pid&0b13#9&0#{4d1e55b2}"), None);
    }
}
