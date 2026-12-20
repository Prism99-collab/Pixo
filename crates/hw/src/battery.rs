//! The battery's numbers for the Hardware page: charge, the real power going in or out, health, time left.
//! (Charging state for the rest of the notch lives in pixo-power; this is only what the page's tile adds.)

use std::time::Instant;
use windows::core::PCWSTR;
use windows::Win32::Devices::DeviceAndDriverInstallation::*;
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE};
use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows::Win32::System::Power::*;
use windows::Win32::System::IO::DeviceIoControl;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Battery {
    pub on_ac: bool,
    pub charging: bool,
    /// Plugged in, not charging, and (nearly) at its full capacity.
    pub full: bool,
    /// 0–100.
    pub percent: Option<u8>,
    /// Watts going into the battery (+, charging) or out of it (−, on battery). `None` when the battery doesn't say
    /// or nothing flows.
    pub rate_w: Option<f32>,
    pub remaining_wh: Option<f32>,
    /// What a full charge holds today.
    pub full_wh: Option<f32>,
    /// What a full charge held when the battery was new.
    pub design_wh: Option<f32>,
    /// full ÷ design, 0–100.
    pub health_pct: Option<f32>,
    pub cycles: Option<u32>,
    /// Windows' own estimate, on battery only; `None` while Windows doesn't know (plugged in, or just unplugged).
    pub time_left_s: Option<u32>,
    /// While charging: what's missing ÷ the power going in. An estimate (charging slows near the top).
    pub time_to_full_s: Option<u32>,
}

const UNKNOWN: u32 = u32::MAX;

pub(crate) struct BatteryReader {
    design: Option<(u32, Option<u32>)>, // (design capacity in mWh, cycles)
    design_at: Option<Instant>,
}

impl BatteryReader {
    pub fn new() -> Self {
        BatteryReader { design: None, design_at: None }
    }

    /// `None`: this PC has no battery.
    pub fn read(&mut self) -> Option<Battery> {
        let mut st = SYSTEM_BATTERY_STATE::default();
        unsafe { CallNtPowerInformation(SystemBatteryState, None, 0, Some(&mut st as *mut _ as _), size_of::<SYSTEM_BATTERY_STATE>() as u32) }.ok().ok()?;
        if !st.BatteryPresent {
            return None;
        }
        // the design capacity never changes (and asking for it opens the battery device): once, then every 10 minutes
        if self.design_at.is_none_or(|t| t.elapsed().as_secs() > 600) {
            self.design = design_capacity();
            self.design_at = Some(Instant::now());
        }
        let mut ps = SYSTEM_POWER_STATUS::default();
        let ps = unsafe { GetSystemPowerStatus(&mut ps) }.is_ok().then_some(ps);
        Some(describe(&st, ps.as_ref(), self.design))
    }
}

fn describe(st: &SYSTEM_BATTERY_STATE, ps: Option<&SYSTEM_POWER_STATUS>, design: Option<(u32, Option<u32>)>) -> Battery {
    let known = |v: u32| (v != UNKNOWN && v != 0).then_some(v);
    let (remaining, full) = ((st.RemainingCapacity != UNKNOWN).then_some(st.RemainingCapacity), known(st.MaxCapacity));
    // mW, signed: positive into the battery, negative out of it; 0x80000000 = the battery doesn't say
    let rate = Some(st.Rate as i32).filter(|&r| r != 0 && r != i32::MIN);
    let wh = |mwh: u32| mwh as f32 / 1000.0;
    let design_mwh = design.map(|d| d.0);
    Battery {
        on_ac: st.AcOnLine,
        charging: st.Charging,
        full: !st.Charging && !st.Discharging && matches!((remaining, full), (Some(r), Some(f)) if r as f64 >= f as f64 * 0.97),
        percent: ps.map(|p| p.BatteryLifePercent).filter(|&p| p <= 100).or_else(|| match (remaining, full) {
            (Some(r), Some(f)) => Some((r as f64 * 100.0 / f as f64).round().min(100.0) as u8),
            _ => None,
        }),
        rate_w: rate.map(|r| r as f32 / 1000.0),
        remaining_wh: remaining.map(wh),
        full_wh: full.map(wh),
        design_wh: design_mwh.map(wh),
        health_pct: match (full, design_mwh) {
            (Some(f), Some(d)) => Some((f as f32 * 100.0 / d as f32).min(100.0)),
            _ => None,
        },
        cycles: design.and_then(|d| d.1),
        time_left_s: if st.Discharging {
            ps.map(|p| p.BatteryLifeTime).filter(|&t| t != UNKNOWN).or(known(st.EstimatedTime))
        } else {
            None
        },
        time_to_full_s: match (st.Charging, rate, remaining, full) {
            (true, Some(r), Some(rem), Some(f)) if r > 300 => Some((f.saturating_sub(rem) as f64 * 3600.0 / r as f64) as u32),
            _ => None,
        },
    }
}

/// The batteries' design capacity (added up) and cycle count, asked from the battery devices themselves.
fn design_capacity() -> Option<(u32, Option<u32>)> {
    unsafe {
        let set = SetupDiGetClassDevsW(Some(&GUID_DEVICE_BATTERY), PCWSTR::null(), None, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE).ok()?;
        let (mut design, mut cycles) = (0u64, None);
        for index in 0..8 {
            let mut iface = SP_DEVICE_INTERFACE_DATA { cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32, ..Default::default() };
            if SetupDiEnumDeviceInterfaces(set, None, &GUID_DEVICE_BATTERY, index, &mut iface).is_err() {
                break;
            }
            let mut need = 0u32;
            let _ = SetupDiGetDeviceInterfaceDetailW(set, &iface, None, 0, Some(&mut need), None);
            if need == 0 {
                continue;
            }
            let mut buf = vec![0u64; need as usize / 8 + 1];
            let detail = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*detail).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(set, &iface, Some(detail), need, None, None).is_err() {
                continue;
            }
            let path = PCWSTR(std::ptr::addr_of!((*detail).DevicePath) as *const u16);
            let Ok(h) = CreateFileW(path, (GENERIC_READ | GENERIC_WRITE).0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) else {
                continue;
            };
            let (mut wait, mut tag, mut got) = (0u32, 0u32, 0u32);
            let tagged = DeviceIoControl(h, IOCTL_BATTERY_QUERY_TAG, Some(&mut wait as *mut _ as _), 4, Some(&mut tag as *mut _ as _), 4, Some(&mut got), None).is_ok() && tag != 0;
            if tagged {
                let ask = BATTERY_QUERY_INFORMATION { BatteryTag: tag, InformationLevel: BatteryInformation, AtRate: 0 };
                let mut info = BATTERY_INFORMATION::default();
                let (ask_len, info_len) = (size_of::<BATTERY_QUERY_INFORMATION>() as u32, size_of::<BATTERY_INFORMATION>() as u32);
                if DeviceIoControl(h, IOCTL_BATTERY_QUERY_INFORMATION, Some(&ask as *const _ as _), ask_len, Some(&mut info as *mut _ as _), info_len, Some(&mut got), None).is_ok()
                    && info.DesignedCapacity != UNKNOWN
                {
                    design += info.DesignedCapacity as u64;
                    if info.CycleCount != 0 {
                        cycles = Some(cycles.unwrap_or(0) + info.CycleCount);
                    }
                }
            }
            let _ = CloseHandle(h);
        }
        let _ = SetupDiDestroyDeviceInfoList(set);
        (design > 0).then_some((design.min(u32::MAX as u64 - 1) as u32, cycles))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(charging: bool, discharging: bool, max: u32, remaining: u32, rate: i32) -> SYSTEM_BATTERY_STATE {
        SYSTEM_BATTERY_STATE { AcOnLine: !discharging, BatteryPresent: true, Charging: charging, Discharging: discharging, MaxCapacity: max, RemainingCapacity: remaining, Rate: rate as u32, EstimatedTime: UNKNOWN, ..Default::default() }
    }

    #[test]
    fn on_battery_the_rate_is_negative() {
        let ps = SYSTEM_POWER_STATUS { BatteryLifePercent: 50, BatteryLifeTime: 7200, ..Default::default() };
        let b = describe(&state(false, true, 60_000, 30_000, -15_000), Some(&ps), Some((75_000, Some(212))));
        assert_eq!(b.rate_w, Some(-15.0));
        assert_eq!((b.percent, b.time_left_s, b.time_to_full_s), (Some(50), Some(7200), None));
        assert_eq!((b.health_pct, b.cycles, b.full), (Some(80.0), Some(212), false));
        assert_eq!((b.remaining_wh, b.full_wh, b.design_wh), (Some(30.0), Some(60.0), Some(75.0)));
    }

    #[test]
    fn time_left_only_when_windows_knows() {
        let ps = SYSTEM_POWER_STATUS { BatteryLifePercent: 50, BatteryLifeTime: UNKNOWN, ..Default::default() };
        let b = describe(&state(false, true, 60_000, 30_000, -15_000), Some(&ps), None);
        assert_eq!((b.time_left_s, b.health_pct), (None, None));
    }

    #[test]
    fn charging_and_full() {
        let b = describe(&state(true, false, 60_000, 30_000, 30_000), None, None);
        assert_eq!((b.rate_w, b.time_to_full_s, b.percent), (Some(30.0), Some(3600), Some(50)));
        let b = describe(&state(false, false, 60_000, 59_500, 0), None, Some((50_000, None)));
        assert!(b.full && b.rate_w.is_none() && b.health_pct == Some(100.0));
        // a battery that doesn't report its rate
        let b = describe(&state(false, true, 60_000, 30_000, i32::MIN), None, None);
        assert_eq!(b.rate_w, None);
    }
}
