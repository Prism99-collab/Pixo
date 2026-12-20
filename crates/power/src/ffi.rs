//! The flat Windows calls this crate makes, declared here (raw-dylib: no import libraries, no extra features).
#![allow(non_snake_case, non_camel_case_types, clippy::upper_case_acronyms)]

use std::ffi::c_void;
use windows_core::GUID;

pub type Handle = *mut c_void;
pub const INVALID_HANDLE: Handle = -1isize as Handle;
pub const INFINITE: u32 = 0xFFFF_FFFF;
pub const WAIT_TIMEOUT: u32 = 258;
pub const ERROR_IO_PENDING: u32 = 997;

/// A NUL-ended UTF-16 copy of `s`.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The text in a fixed UTF-16 field, up to its first NUL.
pub fn from_wide(s: &[u16]) -> String {
    String::from_utf16_lossy(&s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())])
}

/// The text at a NUL-ended UTF-16 pointer.
///
/// # Safety
/// `p` is null or points at a NUL-ended UTF-16 string.
pub unsafe fn from_pwstr(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut n = 0;
    while *p.add(n) != 0 {
        n += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
}

/// Closes a handle when dropped.
pub struct Owned(pub Handle);
unsafe impl Send for Owned {}
unsafe impl Sync for Owned {}
impl Owned {
    pub fn ok(&self) -> bool {
        !self.0.is_null() && self.0 != INVALID_HANDLE
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        if self.ok() {
            unsafe { CloseHandle(self.0) };
        }
    }
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct SYSTEM_POWER_STATUS {
    pub ACLineStatus: u8,
    pub BatteryFlag: u8,
    pub BatteryLifePercent: u8,
    pub SystemStatusFlag: u8,
    pub BatteryLifeTime: u32,
    pub BatteryFullLifeTime: u32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct SYSTEM_BATTERY_STATE {
    pub AcOnLine: u8,
    pub BatteryPresent: u8,
    pub Charging: u8,
    pub Discharging: u8,
    pub Spare1: [u8; 3],
    pub Tag: u8,
    pub MaxCapacity: u32,
    pub RemainingCapacity: u32,
    pub Rate: i32,
    pub EstimatedTime: u32,
    pub DefaultAlert1: u32,
    pub DefaultAlert2: u32,
}

#[repr(C)]
pub struct OVERLAPPED {
    pub Internal: usize,
    pub InternalHigh: usize,
    pub Offset: u32,
    pub OffsetHigh: u32,
    pub hEvent: Handle,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct RECT {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct MONITORINFO {
    pub cbSize: u32,
    pub rcMonitor: RECT,
    pub rcWork: RECT,
    pub dwFlags: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PHYSICAL_MONITOR {
    pub hPhysicalMonitor: Handle,
    pub szPhysicalMonitorDescription: [u16; 128],
}

#[repr(C)]
pub struct SP_DEVICE_INTERFACE_DATA {
    pub cbSize: u32,
    pub InterfaceClassGuid: GUID,
    pub Flags: u32,
    pub Reserved: usize,
}

#[repr(C)]
pub struct REASON_CONTEXT {
    pub Version: u32,
    pub Flags: u32,
    pub SimpleReasonString: *const u16,
}

#[repr(C)]
pub struct JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
    pub PerProcessUserTimeLimit: i64,
    pub PerJobUserTimeLimit: i64,
    pub LimitFlags: u32,
    pub MinimumWorkingSetSize: usize,
    pub MaximumWorkingSetSize: usize,
    pub ActiveProcessLimit: u32,
    pub Affinity: usize,
    pub PriorityClass: u32,
    pub SchedulingClass: u32,
    pub IoInfo: [u64; 6],
    pub ProcessMemoryLimit: usize,
    pub JobMemoryLimit: usize,
    pub PeakProcessMemoryUsed: usize,
    pub PeakJobMemoryUsed: usize,
}

pub type MonitorEnumProc = unsafe extern "system" fn(Handle, Handle, *mut RECT, isize) -> i32;
pub type EffectivePowerModeCallback = unsafe extern "system" fn(mode: i32, context: *mut c_void);
pub type WlanNotificationCallback = unsafe extern "system" fn(data: *const WLAN_NOTIFICATION_DATA, context: *mut c_void);

#[repr(C)]
pub struct WLAN_NOTIFICATION_DATA {
    pub NotificationSource: u32,
    pub NotificationCode: u32,
    pub InterfaceGuid: GUID,
    pub dwDataSize: u32,
    pub pData: *mut c_void,
}

#[repr(C)]
pub struct WLAN_CONNECTION_PARAMETERS {
    pub wlanConnectionMode: u32,
    pub strProfile: *const u16,
    pub pDot11Ssid: *const c_void,
    pub pDesiredBssidList: *const c_void,
    pub dot11BssType: u32,
    pub dwFlags: u32,
}

#[link(name = "kernel32", kind = "raw-dylib")]
extern "system" {
    pub fn GetSystemPowerStatus(status: *mut SYSTEM_POWER_STATUS) -> i32;
    pub fn CreateFileW(name: *const u16, access: u32, share: u32, security: *const c_void, creation: u32, flags: u32, template: Handle) -> Handle;
    pub fn DeviceIoControl(device: Handle, code: u32, input: *const c_void, in_size: u32, output: *mut c_void, out_size: u32, returned: *mut u32, overlapped: *mut OVERLAPPED) -> i32;
    pub fn CloseHandle(handle: Handle) -> i32;
    pub fn ReadFile(file: Handle, buffer: *mut u8, len: u32, read: *mut u32, overlapped: *mut OVERLAPPED) -> i32;
    pub fn GetOverlappedResult(file: Handle, overlapped: *mut OVERLAPPED, transferred: *mut u32, wait: i32) -> i32;
    pub fn CancelIoEx(file: Handle, overlapped: *mut OVERLAPPED) -> i32;
    pub fn CreateEventW(security: *const c_void, manual_reset: i32, initial: i32, name: *const u16) -> Handle;
    pub fn SetEvent(event: Handle) -> i32;
    pub fn WaitForSingleObject(handle: Handle, ms: u32) -> u32;
    pub fn WaitForMultipleObjects(count: u32, handles: *const Handle, all: i32, ms: u32) -> u32;
    pub fn GetLastError() -> u32;
    pub fn GetTickCount64() -> u64;
    pub fn RegisterApplicationRestart(command_line: *const u16, flags: u32) -> i32;
    pub fn UnregisterApplicationRestart() -> i32;
    pub fn PowerCreateRequest(context: *const REASON_CONTEXT) -> Handle;
    pub fn PowerSetRequest(request: Handle, kind: i32) -> i32;
    pub fn CreateJobObjectW(security: *const c_void, name: *const u16) -> Handle;
    pub fn SetInformationJobObject(job: Handle, class: i32, info: *const c_void, len: u32) -> i32;
    pub fn AssignProcessToJobObject(job: Handle, process: Handle) -> i32;
}

#[link(name = "powrprof", kind = "raw-dylib")]
extern "system" {
    pub fn CallNtPowerInformation(level: i32, input: *const c_void, in_len: u32, output: *mut c_void, out_len: u32) -> i32;
    pub fn PowerGetEffectiveOverlayScheme(scheme: *mut GUID) -> u32;
    pub fn PowerSetActiveOverlayScheme(scheme: *const GUID) -> u32;
    pub fn PowerRegisterForEffectivePowerModeNotifications(version: u32, callback: EffectivePowerModeCallback, context: *mut c_void, registration: *mut *mut c_void) -> i32;
    pub fn PowerUnregisterFromEffectivePowerModeNotifications(registration: *mut c_void) -> i32;
}

#[link(name = "advapi32", kind = "raw-dylib")]
extern "system" {
    pub fn RegOpenKeyExW(key: Handle, sub: *const u16, options: u32, access: u32, result: *mut Handle) -> u32;
    pub fn RegCloseKey(key: Handle) -> u32;
    pub fn RegEnumKeyExW(key: Handle, index: u32, name: *mut u16, name_len: *mut u32, reserved: *mut u32, class: *mut u16, class_len: *mut u32, written: *mut u64) -> u32;
    pub fn RegQueryValueExW(key: Handle, name: *const u16, reserved: *mut u32, kind: *mut u32, data: *mut u8, len: *mut u32) -> u32;
    pub fn RegNotifyChangeKeyValue(key: Handle, subtree: i32, filter: u32, event: Handle, asynchronous: i32) -> u32;
}

#[link(name = "user32", kind = "raw-dylib")]
extern "system" {
    pub fn EnumDisplayMonitors(hdc: Handle, clip: *const RECT, proc: MonitorEnumProc, data: isize) -> i32;
    pub fn GetMonitorInfoW(monitor: Handle, info: *mut MONITORINFO) -> i32;
}

#[link(name = "dxva2", kind = "raw-dylib")]
extern "system" {
    pub fn GetNumberOfPhysicalMonitorsFromHMONITOR(monitor: Handle, count: *mut u32) -> i32;
    pub fn GetPhysicalMonitorsFromHMONITOR(monitor: Handle, count: u32, monitors: *mut PHYSICAL_MONITOR) -> i32;
    pub fn DestroyPhysicalMonitors(count: u32, monitors: *const PHYSICAL_MONITOR) -> i32;
    pub fn GetVCPFeatureAndVCPFeatureReply(monitor: Handle, code: u8, kind: *mut i32, current: *mut u32, maximum: *mut u32) -> i32;
    pub fn SetVCPFeature(monitor: Handle, code: u8, value: u32) -> i32;
}

#[link(name = "wlanapi", kind = "raw-dylib")]
extern "system" {
    pub fn WlanOpenHandle(version: u32, reserved: *const c_void, negotiated: *mut u32, client: *mut Handle) -> u32;
    pub fn WlanCloseHandle(client: Handle, reserved: *const c_void) -> u32;
    pub fn WlanEnumInterfaces(client: Handle, reserved: *const c_void, list: *mut *mut u8) -> u32;
    pub fn WlanQueryInterface(client: Handle, iface: *const GUID, opcode: i32, reserved: *const c_void, size: *mut u32, data: *mut *mut u8, kind: *mut i32) -> u32;
    pub fn WlanFreeMemory(memory: *mut u8);
    pub fn WlanScan(client: Handle, iface: *const GUID, ssid: *const c_void, ie: *const c_void, reserved: *const c_void) -> u32;
    pub fn WlanGetAvailableNetworkList(client: Handle, iface: *const GUID, flags: u32, reserved: *const c_void, list: *mut *mut u8) -> u32;
    pub fn WlanSetProfile(client: Handle, iface: *const GUID, flags: u32, xml: *const u16, security: *const u16, overwrite: i32, reserved: *const c_void, reason: *mut u32) -> u32;
    pub fn WlanDeleteProfile(client: Handle, iface: *const GUID, name: *const u16, reserved: *const c_void) -> u32;
    pub fn WlanConnect(client: Handle, iface: *const GUID, params: *const WLAN_CONNECTION_PARAMETERS, reserved: *const c_void) -> u32;
    pub fn WlanDisconnect(client: Handle, iface: *const GUID, reserved: *const c_void) -> u32;
    pub fn WlanGetProfileList(client: Handle, iface: *const GUID, reserved: *const c_void, list: *mut *mut u8) -> u32;
    pub fn WlanRegisterNotification(client: Handle, sources: u32, ignore_duplicate: i32, callback: Option<WlanNotificationCallback>, context: *mut c_void, reserved: *const c_void, previous: *mut u32) -> u32;
}

#[link(name = "hid", kind = "raw-dylib")]
extern "system" {
    pub fn HidD_GetHidGuid(guid: *mut GUID);
    pub fn HidD_GetPreparsedData(device: Handle, data: *mut *mut c_void) -> u8;
    pub fn HidD_FreePreparsedData(data: *mut c_void) -> u8;
    pub fn HidP_GetCaps(data: *mut c_void, caps: *mut u8) -> i32;
    pub fn HidD_SetOutputReport(device: Handle, report: *const u8, len: u32) -> u8;
}

#[link(name = "setupapi", kind = "raw-dylib")]
extern "system" {
    pub fn SetupDiGetClassDevsW(guid: *const GUID, enumerator: *const u16, parent: Handle, flags: u32) -> Handle;
    pub fn SetupDiEnumDeviceInterfaces(set: Handle, info: *const c_void, guid: *const GUID, index: u32, data: *mut SP_DEVICE_INTERFACE_DATA) -> i32;
    pub fn SetupDiGetDeviceInterfaceDetailW(set: Handle, data: *const SP_DEVICE_INTERFACE_DATA, detail: *mut u8, size: u32, required: *mut u32, info: *mut c_void) -> i32;
    pub fn SetupDiDestroyDeviceInfoList(set: Handle) -> i32;
}

#[link(name = "secur32", kind = "raw-dylib")]
extern "system" {
    pub fn GetUserNameExW(format: i32, name: *mut u16, size: *mut u32) -> u8;
}
