//! Small things asked of Windows: known folders, random numbers, and the facts "my ip", "storage" and "ram" tell.

use crate::date::wide;
use std::path::PathBuf;
use windows::core::{GUID, PCWSTR, PWSTR};
use windows::Win32::NetworkManagement::IpHelper::{GetAdaptersAddresses, GAA_FLAG_INCLUDE_GATEWAYS, GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, IP_ADAPTER_ADDRESSES_LH};
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
use windows::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives};
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::Registry::{RegGetValueW, HKEY, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY};
use windows::Win32::UI::Shell::{BHID_EnumItems, FOLDERID_AppsFolder, IEnumShellItems, IShellItem, SHGetKnownFolderItem, SHGetKnownFolderPath, KF_FLAG_DEFAULT, SIGDN_NORMALDISPLAY, SIGDN_PARENTRELATIVEPARSING};

/// Text Windows handed over, freed with `CoTaskMemFree`.
pub(crate) fn take_string(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: a null-terminated string Windows allocated for us; freed once, here.
    unsafe {
        let s = String::from_utf16_lossy(p.as_wide());
        CoTaskMemFree(Some(p.as_ptr() as _));
        s
    }
}

/// A folder Windows knows by id (Downloads, Desktop…), wherever the user moved it. Instant.
pub(crate) fn known_folder(id: &GUID) -> Option<PathBuf> {
    // SAFETY: the id outlives the call; the returned string is freed by `take_string`.
    let path = unsafe { SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None) }.ok().map(take_string)?;
    (!path.is_empty()).then(|| PathBuf::from(path))
}

/// COM on this thread, single-threaded (what the shell's objects want), for as long as this is kept.
pub(crate) struct Com(bool);

impl Com {
    pub(crate) fn sta() -> Com {
        // SAFETY: paired with CoUninitialize in Drop, on the same thread, only when this call succeeded.
        Com(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: see `sta`.
            unsafe { CoUninitialize() };
        }
    }
}

/// This thread's priority: -2 lowest (level with the user's apps: Pixo itself sits a step above), 1 above normal.
pub(crate) fn thread_priority(level: i32) {
    // SAFETY: the pseudo-handle of the calling thread.
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY(level)) };
}

/// Every app in the Start menu, desktop and Store alike: the name the Start menu shows, and what follows
/// "shell:AppsFolder\\" to start it (a Store app's id, or a desktop app's path). Needs COM on this thread.
/// Blocks for 50 to 500 ms.
pub(crate) fn apps() -> Vec<(String, String)> {
    let mut found = Vec::new();
    // SAFETY: plain COM calls on objects kept alive by their wrappers; strings are freed by `take_string`.
    let r: windows::core::Result<()> = (|| unsafe {
        let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
        let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
        loop {
            let mut one = [None];
            if items.Next(&mut one, None).is_err() {
                break;
            }
            let Some(item) = one[0].take() else { break };
            let name = item.GetDisplayName(SIGDN_NORMALDISPLAY).map(take_string).unwrap_or_default();
            let path = item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING).map(take_string).unwrap_or_default();
            found.push((name, path));
        }
        Ok(())
    })();
    if let Err(e) = r {
        pixo_core::log_err!("launcher apps: {:#x}", e.code().0);
    }
    found
}

pub(crate) fn app_shortcut(path: &std::path::Path) -> bool {
    use windows::core::{HSTRING, Interface};
    use windows::Win32::System::Com::{CoCreateInstance, IPersistFile, CLSCTX_INPROC_SERVER, STGM_READ};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink, SLGP_RAWPATH};
    let mut target = [0u16; 1024];
    // SAFETY: the link and its file interface live in this thread's COM apartment.
    // RAWPATH reads stored metadata without prompting or following the shortcut.
    unsafe {
        let Ok(link) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) else { return false };
        let Ok(file) = link.cast::<IPersistFile>() else { return false };
        if file.Load(&HSTRING::from(path.as_os_str()), STGM_READ).is_err()
            || link.GetPath(&mut target, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32).is_err() {
            return false;
        }
    }
    let Some(len) = target.iter().position(|&c| c == 0) else { return false };
    let exe = String::from_utf16_lossy(&target[..len]);
    let bytes = exe.as_bytes();
    bytes.len() > 7 && bytes[0].is_ascii_alphabetic() && &bytes[1..3] == b":\\"
        && bytes[bytes.len()-4..].eq_ignore_ascii_case(b".exe")
}

/// Bytes nobody can guess. All zero only if Windows' generator fails, which it doesn't.
pub(crate) fn random_bytes(buf: &mut [u8]) {
    // SAFETY: a plain buffer of our own.
    if unsafe { BCryptGenRandom(None, buf, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.is_err() {
        pixo_core::log_err!("search: no random numbers from Windows");
    }
}

/// A number from 0 up to (not including) `n`, every one as likely as the next. 0 when `n` is 0.
pub(crate) fn random_below(n: u32) -> u32 {
    if n < 2 {
        return 0;
    }
    // (what's over the last whole multiple of n is thrown again, so no number comes up more often)
    let limit = u32::MAX - u32::MAX % n;
    for _ in 0..64 {
        let mut b = [0u8; 4];
        random_bytes(&mut b);
        let v = u32::from_le_bytes(b);
        if v < limit {
            return v % n;
        }
    }
    0
}

/// A new random id, written the way Windows writes one: "3f2b8c1e-…".
pub(crate) fn new_guid() -> String {
    let mut b = [0u8; 16];
    random_bytes(&mut b);
    b[6] = b[6] & 0x0f | 0x40;
    b[8] = b[8] & 0x3f | 0x80;
    let hex = |r: std::ops::Range<usize>| b[r].iter().map(|x| format!("{x:02x}")).collect::<String>();
    format!("{}-{}-{}-{}-{}", hex(0..4), hex(4..6), hex(6..8), hex(8..10), hex(10..16))
}

/// This PC's address on the network it reaches the world through, and that connection's name.
pub(crate) fn local_ip() -> Option<(String, String)> {
    const LOOPBACK: u32 = 24;
    const TUNNEL: u32 = 131;
    let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size = 16 * 1024u32;
    // (u64s, so the list is aligned for the structures Windows writes into it)
    let mut buf: Vec<u64> = Vec::new();
    for _ in 0..3 {
        buf.resize(size as usize / 8 + 1, 0);
        // SAFETY: the buffer is at least `size` bytes; Windows says how many it needs when that's too few.
        let r = unsafe { GetAdaptersAddresses(AF_INET.0 as u32, flags, None, Some(buf.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH), &mut size) };
        match r {
            0 => {
                // SAFETY: on success the buffer holds a linked list whose pointers stay inside it; it outlives the walk.
                unsafe {
                    let mut a = buf.as_ptr() as *const IP_ADAPTER_ADDRESSES_LH;
                    while !a.is_null() {
                        let ad = &*a;
                        a = ad.Next;
                        if ad.OperStatus != IfOperStatusUp || ad.IfType == LOOPBACK || ad.IfType == TUNNEL || ad.FirstGatewayAddress.is_null() {
                            continue;
                        }
                        let mut u = ad.FirstUnicastAddress;
                        while !u.is_null() {
                            let sa = (*u).Address.lpSockaddr;
                            if !sa.is_null() && (*sa).sa_family == AF_INET {
                                let ip = (*(sa as *const SOCKADDR_IN)).sin_addr.S_un.S_un_b;
                                let name = if ad.FriendlyName.is_null() { String::new() } else { String::from_utf16_lossy(ad.FriendlyName.as_wide()) };
                                return Some((format!("{}.{}.{}.{}", ip.s_b1, ip.s_b2, ip.s_b3, ip.s_b4), name));
                            }
                            u = (*u).Next;
                        }
                    }
                }
                return None;
            }
            111 => continue, // ERROR_BUFFER_OVERFLOW: `size` now says how much
            _ => return None,
        }
    }
    None
}

/// The disks built into this PC: "C:", bytes free for the user, bytes in all.
pub(crate) fn fixed_drives() -> Vec<(String, u64, u64)> {
    const DRIVE_FIXED: u32 = 3;
    let mut found = Vec::new();
    // SAFETY: no arguments.
    let mask = unsafe { GetLogicalDrives() };
    for i in 0..26u8 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let name = format!("{}:", (b'A' + i) as char);
        let root = wide(&format!("{name}\\"));
        let (mut free, mut total) = (0u64, 0u64);
        // SAFETY: `root` is null-terminated and outlives both calls; the two numbers are ours.
        let ready = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) == DRIVE_FIXED && GetDiskFreeSpaceExW(PCWSTR(root.as_ptr()), Some(&mut free), Some(&mut total), None).is_ok() };
        if ready {
            found.push((name, free, total));
        }
    }
    found
}

/// Memory: percent in use, bytes fitted, bytes free.
pub(crate) fn memory() -> Option<(u32, u64, u64)> {
    let mut ms = MEMORYSTATUSEX { dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: the structure is ours and says its own size.
    unsafe { GlobalMemoryStatusEx(&mut ms) }.ok()?;
    Some((ms.dwMemoryLoad, ms.ullTotalPhys, ms.ullAvailPhys))
}

/// A text value from the registry (`None`: not there).
pub(crate) fn reg_string(root: HKEY, key: &str, value: &str) -> Option<String> {
    let (key, value) = (wide(key), wide(value));
    let mut buf = [0u16; 128];
    let mut size = std::mem::size_of_val(&buf) as u32;
    // SAFETY: both names are null-terminated; the buffer is `size` bytes.
    let r = unsafe { RegGetValueW(root, PCWSTR(key.as_ptr()), PCWSTR(value.as_ptr()), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut size)) };
    r.is_ok().then(|| String::from_utf16_lossy(&buf).trim_end_matches('\0').to_string())
}

/// Windows' build number ("26100"), or "" when the registry won't say.
pub(crate) fn windows_build() -> String {
    reg_string(HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "CurrentBuildNumber").unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_stays_in_range() {
        let mut seen = [false; 6];
        for _ in 0..400 {
            seen[random_below(6) as usize] = true;
        }
        assert!(seen.iter().all(|s| *s));
        assert_eq!((random_below(0), random_below(1)), (0, 0));
        assert_ne!(new_guid(), new_guid());
    }

    #[test]
    fn asks_windows() {
        assert!(known_folder(&windows::Win32::UI::Shell::FOLDERID_Downloads).is_some_and(|p| p.is_dir()));
        assert!(!fixed_drives().is_empty());
        assert!(windows_build().parse::<u32>().is_ok_and(|b| b > 10000));
        assert!(memory().is_some_and(|m| m.0 <= 100 && m.2 <= m.1));
    }
}
