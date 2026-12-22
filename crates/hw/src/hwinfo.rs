//! What doesn't change while Pixo runs (the processor's name, cores, memory size), read once, and the drives.

use crate::{from_wide, wide};
use std::sync::OnceLock;
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW};
use windows::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ};
use windows::Win32::System::SystemInformation::{GetLogicalProcessorInformationEx, RelationProcessorCore, SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX};
use windows::Win32::System::Threading::{GetActiveProcessorCount, ALL_PROCESSOR_GROUPS};

#[derive(Clone, Debug, Default)]
pub struct Chip {
    /// "AMD Ryzen 7 7735HS with Radeon Graphics"
    pub cpu: String,
    /// "Ryzen 7 7735HS"
    pub cpu_short: String,
    pub cores: u32,
    pub threads: u32,
    /// The nominal clock (Task Manager's "Base speed"), 0 if unknown.
    pub base_mhz: u32,
    pub ram_bytes: u64,
}

static CHIP: OnceLock<Chip> = OnceLock::new();

/// The Hardware page must never wait for processor enumeration at startup.
pub fn cached_chip() -> Option<&'static Chip> {
    CHIP.get()
}

/// Read on first use (a few registry values and one call), then kept.
pub fn chip() -> &'static Chip {
    CHIP.get_or_init(|| {
        const KEY: &str = r"HARDWARE\DESCRIPTION\System\CentralProcessor\0";
        let cpu = reg_string(KEY, "ProcessorNameString").unwrap_or_default().trim().to_string();
        let threads = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) }.max(1);
        Chip {
            cpu_short: short_cpu(&cpu),
            cpu,
            cores: physical_cores().unwrap_or(threads),
            threads,
            base_mhz: reg_u32(KEY, "~MHz").unwrap_or(0),
            ram_bytes: crate::cpu::memory(false).map(|m| m.total).unwrap_or(0),
        }
    })
}

fn reg_string(key: &str, value: &str) -> Option<String> {
    let (k, v) = (wide(key), wide(value));
    let mut buf = [0u16; 256];
    let mut len = size_of_val(&buf) as u32;
    let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, PCWSTR(k.as_ptr()), PCWSTR(v.as_ptr()), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut len)) };
    r.is_ok().then(|| from_wide(&buf))
}

fn reg_u32(key: &str, value: &str) -> Option<u32> {
    let (k, v) = (wide(key), wide(value));
    let mut out = 0u32;
    let mut len = 4u32;
    let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, PCWSTR(k.as_ptr()), PCWSTR(v.as_ptr()), RRF_RT_REG_DWORD, None, Some(&mut out as *mut u32 as _), Some(&mut len)) };
    r.is_ok().then_some(out)
}

fn physical_cores() -> Option<u32> {
    let mut len = 0u32;
    unsafe {
        let _ = GetLogicalProcessorInformationEx(RelationProcessorCore, None, &mut len);
        if len == 0 {
            return None;
        }
        let mut buf = vec![0u64; len as usize / 8 + 1];
        GetLogicalProcessorInformationEx(RelationProcessorCore, Some(buf.as_mut_ptr() as _), &mut len).ok()?;
        let (mut at, mut n) = (0usize, 0u32);
        while at + 8 <= len as usize {
            let e = &*((buf.as_ptr() as *const u8).add(at) as *const SYSTEM_LOGICAL_PROCESSOR_INFORMATION_EX);
            if e.Size == 0 {
                break;
            }
            n += (e.Relationship == RelationProcessorCore) as u32;
            at += e.Size as usize;
        }
        (n > 0).then_some(n)
    }
}

fn find_ci(s: &str, needle: &str) -> Option<usize> {
    s.to_ascii_lowercase().find(&needle.to_ascii_lowercase())
}

fn strip_prefix_ci<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    (s.len() >= prefix.len() && s.is_char_boundary(prefix.len()) && s[..prefix.len()].eq_ignore_ascii_case(prefix)).then(|| &s[prefix.len()..])
}

fn squeeze(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// "AMD Ryzen 7 7735HS with Radeon Graphics" → "Ryzen 7 7735HS"; "12th Gen Intel(R) Core(TM) i7-12700H" → "Core i7-12700H".
pub fn short_cpu(name: &str) -> String {
    let mut s = name.replace("(R)", "").replace("(TM)", "").replace("(tm)", "");
    for cut in [" with ", " CPU"] {
        if let Some(i) = find_ci(&s, cut).filter(|&i| i > 0) {
            s.truncate(i);
        }
    }
    if let Some(i) = s.find('@').filter(|&i| i > 0) {
        s.truncate(i);
    }
    let mut s = s.trim_start();
    // "12th Gen "
    let digits = s.bytes().take_while(u8::is_ascii_digit).count();
    if digits > 0 {
        if let Some(rest) = ["st", "nd", "rd", "th"].iter().find_map(|o| s[digits..].strip_prefix(o)).and_then(|r| r.strip_prefix(" Gen")) {
            if rest.starts_with(char::is_whitespace) {
                s = rest.trim_start();
            }
        }
    }
    for brand in ["AMD ", "Intel "] {
        s = strip_prefix_ci(s, brand).unwrap_or(s);
    }
    let mut s = squeeze(s);
    // "… 12-Core Processor", "… Processor"
    if let Some(i) = find_ci(&s, " processor").filter(|&i| i + " processor".len() == s.len()) {
        s.truncate(i);
        if let Some((head, last)) = s.rsplit_once(' ') {
            if strip_suffix_core(last) {
                s = head.to_string();
            }
        }
    }
    s
}

/// "12-Core"
fn strip_suffix_core(word: &str) -> bool {
    let digits = word.bytes().take_while(u8::is_ascii_digit).count();
    digits > 0 && word[digits..].eq_ignore_ascii_case("-core")
}

/// "NVIDIA GeForce RTX 4060 Laptop GPU" → "RTX 4060 Laptop"; "AMD Radeon(TM) Graphics" → "Radeon Graphics".
pub fn short_gpu(name: &str) -> String {
    let s = name.replace("(R)", "").replace("(TM)", "");
    let mut s = s.as_str();
    if let Some(rest) = ["NVIDIA GeForce ", "NVIDIA ", "AMD ", "Intel "].iter().find_map(|b| strip_prefix_ci(s, b)) {
        s = rest;
    }
    if s.len() >= 4 && s.is_char_boundary(s.len() - 4) && s[s.len() - 4..].eq_ignore_ascii_case(" GPU") {
        s = &s[..s.len() - 4];
    }
    squeeze(s)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DriveKind {
    #[default]
    Fixed,
    Removable,
    Network,
    Optical,
    RamDisk,
}

/// A drive letter. Sizes in bytes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drive {
    /// "C:"
    pub name: String,
    pub label: String,
    pub kind: DriveKind,
    /// 0 for a network drive: its size is never asked for (a server that's gone would stall every other reading).
    pub total: u64,
    pub free: u64,
}

impl Drive {
    pub fn used(&self) -> u64 {
        self.total.saturating_sub(self.free)
    }
}

/// Every drive with a letter that's ready (a card reader or a DVD drive with nothing in it is left out).
pub fn drives() -> Vec<Drive> {
    let mask = unsafe { GetLogicalDrives() };
    let mut list = Vec::new();
    for i in (0..26u8).filter(|i| mask >> i & 1 == 1) {
        let letter = (b'A' + i) as char;
        let root = wide(&format!("{letter}:\\"));
        let root = PCWSTR(root.as_ptr());
        let kind = match unsafe { GetDriveTypeW(root) } {
            2 => DriveKind::Removable,
            3 => DriveKind::Fixed,
            4 => DriveKind::Network,
            5 => DriveKind::Optical,
            6 => DriveKind::RamDisk,
            _ => continue,
        };
        let mut d = Drive { name: format!("{letter}:"), kind, ..Default::default() };
        if kind != DriveKind::Network {
            let (mut total, mut free) = (0u64, 0u64);
            if unsafe { GetDiskFreeSpaceExW(root, None, Some(&mut total), Some(&mut free)) }.is_err() || total == 0 {
                continue;
            }
            (d.total, d.free) = (total, free);
            let mut label = [0u16; 64];
            if unsafe { GetVolumeInformationW(root, Some(&mut label), None, None, None, None) }.is_ok() {
                d.label = from_wide(&label);
            }
        }
        list.push(d);
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_names() {
        assert_eq!(short_cpu("AMD Ryzen 7 7735HS with Radeon Graphics"), "Ryzen 7 7735HS");
        assert_eq!(short_cpu("12th Gen Intel(R) Core(TM) i7-12700H"), "Core i7-12700H");
        assert_eq!(short_cpu("Intel(R) Core(TM) i7-8750H CPU @ 2.20GHz"), "Core i7-8750H");
        assert_eq!(short_cpu("AMD Ryzen 9 5900X 12-Core Processor"), "Ryzen 9 5900X");
        assert_eq!(short_cpu("Snapdragon(R) X Elite - X1E80100 - Qualcomm(R) Oryon(TM) CPU"), "Snapdragon X Elite - X1E80100 - Qualcomm Oryon");
        assert_eq!(short_cpu(""), "");
        assert_eq!(short_gpu("NVIDIA GeForce RTX 4060 Laptop GPU"), "RTX 4060 Laptop");
        assert_eq!(short_gpu("AMD Radeon(TM) Graphics"), "Radeon Graphics");
        assert_eq!(short_gpu("Intel(R) Iris(R) Xe Graphics"), "Iris Xe Graphics");
    }

    #[test]
    fn this_pc() {
        let c = chip();
        assert!(c.threads >= 1 && c.cores >= 1 && c.cores <= c.threads && c.ram_bytes > 0);
        let d = drives();
        assert!(d.iter().any(|d| d.kind == DriveKind::Fixed && d.total > 0 && d.free <= d.total));
    }
}
