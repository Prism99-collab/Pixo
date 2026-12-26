//! Read-only capacity and storage hints for fixed volumes. The device query
//! requests no data access and never sends TRIM or writes to a drive.
use std::{
    fs::OpenOptions,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
};
use windows::{
    core::PCWSTR,
    Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives},
        System::{Ioctl::*, IO::DeviceIoControl},
    },
};

pub struct Volume {
    pub letter: u8,
    pub total: u64,
    pub free: u64,
    pub medium: &'static str,
}

fn medium(letter: u8) -> Option<&'static str> {
    let volume = OpenOptions::new()
        .access_mode(0)
        .open(format!(r"\\.\{}:", letter as char))
        .ok()?;
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceSeekPenaltyProperty,
        QueryType: PropertyStandardQuery,
        ..Default::default()
    };
    let mut descriptor = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
    let size = std::mem::size_of_val(&descriptor) as u32;
    let mut got = 0;
    unsafe {
        DeviceIoControl(
            HANDLE(volume.as_raw_handle()),
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some(std::ptr::addr_of!(query).cast()),
            std::mem::size_of_val(&query) as u32,
            Some(std::ptr::addr_of_mut!(descriptor).cast()),
            size,
            Some(&mut got),
            None,
        )
        .ok()?;
    }
    if got < size || descriptor.Size < size {
        return None;
    }
    Some(if descriptor.IncursSeekPenalty {
        "HDD-like"
    } else {
        "SSD-like"
    })
}

pub fn discover() -> Vec<Volume> {
    let mask = unsafe { GetLogicalDrives() };
    let mut list = Vec::new();
    for i in (0..26u8).filter(|i| mask >> i & 1 == 1) {
        let letter = b'A' + i;
        let path = [letter as u16, b':' as u16, b'\\' as u16, 0];
        let root = PCWSTR(path.as_ptr());
        if unsafe { GetDriveTypeW(root) } != 3 {
            continue;
        }
        let (mut total, mut free) = (0, 0);
        if unsafe { GetDiskFreeSpaceExW(root, Some(&mut free), Some(&mut total), None) }.is_err()
            || total == 0
        {
            continue;
        }
        list.push(Volume {
            letter,
            total,
            free: free.min(total),
            medium: medium(letter).unwrap_or("Disk"),
        });
    }
    list
}

pub fn sample() -> Vec<Volume> {
    vec![
        Volume {
            letter: b'C',
            total: 476 << 30,
            free: 82 << 30,
            medium: "SSD-like",
        },
        Volume {
            letter: b'D',
            total: 953 << 30,
            free: 624 << 30,
            medium: "SSD-like",
        },
    ]
}
