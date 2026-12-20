//! Only Pixo's regenerable download previews and abandoned thumbnail staging
//! files qualify. No recursion, wildcards, personal folders or shell deletes.
use std::{
    fs::{self, File, OpenOptions},
    io::Read,
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
    path::{Component, Path, PathBuf, Prefix},
    time::SystemTime,
};
use windows::Win32::{Foundation::HANDLE, Storage::FileSystem::*};

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Preview,
    Staging,
}

impl Kind {
    fn dir(self) -> PathBuf {
        match self {
            Self::Preview => pixo_core::paths::data("download-thumbs"),
            Self::Staging => std::env::temp_dir(),
        }
    }
    fn matches(self, s: &str) -> bool {
        match self {
            Self::Preview => s.strip_suffix(".jpg").is_some_and(|name| {
                name.len() == 16 && name.bytes().all(|c| c.is_ascii_hexdigit())
            }),
            Self::Staging => {
                let Some(name) = s.strip_prefix("pixo-thumb-") else {
                    return false;
                };
                let mut parts = name.split('-');
                matches!((parts.next(),parts.next(),parts.next(),parts.next()),(Some(a),Some(b),Some(c),None)
                    if [a,b,c].iter().all(|v|!v.is_empty() && v.len()<=20 && v.bytes().all(|x| x.is_ascii_digit())))
            }
        }
    }
}
#[derive(Clone, PartialEq)]
struct Identity {
    volume: u32,
    index: u64,
    length: u64,
    modified: SystemTime,
}
pub struct Entry {
    kind: Kind,
    name: String,
    identity: Identity,
}
#[derive(Default)]
pub struct Plan {
    files: Vec<Entry>,
    pub bytes: [u64; 2],
    pub counts: [usize; 2],
    pub partial: bool,
}
impl Plan {
    pub fn sample() -> Self {
        Self {
            bytes: [9_382_117, 1_252_178],
            counts: [42, 2],
            ..Self::default()
        }
    }
    pub fn totals(&self, enabled: [bool; 2]) -> (usize, u64) {
        let mut result = (0, 0);
        for i in 0..2 {
            if enabled[i] {
                result.0 += self.counts[i];
                result.1 += self.bytes[i];
            }
        }
        result
    }
}
fn handle(f: &File) -> HANDLE {
    HANDLE(f.as_raw_handle())
}
fn info(f: &File) -> Option<BY_HANDLE_FILE_INFORMATION> {
    let mut i = BY_HANDLE_FILE_INFORMATION::default();
    unsafe {
        GetFileInformationByHandle(handle(f), &mut i).ok()?;
    }
    Some(i)
}

// Hold parent directories without delete sharing so no component can be
// replaced by a junction between enumerating and opening a file.
fn parents(dir: &Path) -> Option<Vec<File>> {
    if !dir.is_absolute()
        || !matches!(dir.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
    {
        return None;
    }
    let mut guards = Vec::new();
    let mut path = PathBuf::new();
    for comp in dir.components() {
        path.push(comp);
        match comp {
            Component::Normal(_) => {}
            Component::RootDir | Component::Prefix(_) => continue,
            _ => return None,
        }
        let f = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES.0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
            .share_mode(FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0)
            .open(&path)
            .ok()?;
        if info(&f)?.dwFileAttributes
            & (FILE_ATTRIBUTE_REPARSE_POINT.0 | FILE_ATTRIBUTE_DIRECTORY.0)
            != FILE_ATTRIBUTE_DIRECTORY.0
        {
            return None;
        }
        guards.push(f);
    }
    (!guards.is_empty()).then_some(guards)
}

fn inspect(
    dir: &Path,
    kind: Kind,
    name: &str,
    days: u64,
    delete: bool,
) -> Option<(File, Identity)> {
    if !kind.matches(name) {
        return None;
    }
    let mut file = OpenOptions::new()
        .access_mode(FILE_GENERIC_READ.0 | if delete { DELETE.0 } else { 0 })
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .share_mode(0)
        .open(dir.join(name))
        .ok()?;
    let i = info(&file)?;
    if i.nNumberOfLinks != 1
        || i.dwFileAttributes
            & (FILE_ATTRIBUTE_REPARSE_POINT.0
                | FILE_ATTRIBUTE_DIRECTORY.0
                | FILE_ATTRIBUTE_READONLY.0
                | FILE_ATTRIBUTE_OFFLINE.0
                | FILE_ATTRIBUTE_SYSTEM.0
                | FILE_ATTRIBUTE_ENCRYPTED.0)
            != 0
    {
        return None;
    }
    let meta = file.metadata().ok()?;
    let modified = meta.modified().ok()?;
    if !(12..=20 * 1024 * 1024).contains(&meta.len())
        || modified.elapsed().ok()?.as_secs() < 86400 * days
        || meta.created().ok()?.elapsed().ok()?.as_secs() < 86400 * days
    {
        return None;
    }
    let mut signature = [0; 12];
    file.read_exact(&mut signature).ok()?;
    let jpeg = signature.starts_with(&[255, 216, 255]);
    if !jpeg
        && (kind == Kind::Preview
            || !(signature.starts_with(b"\x89PNG\r\n\x1a\n")
                || (&signature[..4] == b"RIFF" && &signature[8..] == b"WEBP")))
    {
        return None;
    }
    let index = (i.nFileIndexHigh as u64) << 32 | i.nFileIndexLow as u64;
    if index == 0 {
        return None;
    }
    Some((
        file,
        Identity {
            volume: i.dwVolumeSerialNumber,
            index,
            length: meta.len(),
            modified,
        },
    ))
}

pub fn scan(days: u64) -> Plan {
    let mut p = Plan::default();
    for kind in [Kind::Preview, Kind::Staging] {
        let dir = kind.dir();
        if kind == Kind::Preview && matches!(dir.try_exists(), Ok(false)) {
            continue;
        }
        let Some(_parents) = parents(&dir) else {
            p.partial = true;
            continue;
        };
        let Ok(list) = fs::read_dir(&dir) else {
            p.partial = true;
            continue;
        };
        for (index, item) in list.enumerate() {
            if index >= 12000 || p.files.len() >= 2048 {
                p.partial = true;
                break;
            }
            let Ok(entry) = item else {
                p.partial = true;
                continue;
            };
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if let Some((_, identity)) = inspect(&dir, kind, &name, days, false) {
                p.bytes[kind as usize] += identity.length;
                p.counts[kind as usize] += 1;
                p.files.push(Entry {
                    kind,
                    name,
                    identity,
                });
            }
        }
    }
    p
}

pub fn clear(p: &Plan, enabled: [bool; 2], days: u64) -> (usize, u64) {
    let mut result = (0, 0);
    for kind in [Kind::Preview, Kind::Staging] {
        if !enabled[kind as usize] {
            continue;
        }
        let dir = kind.dir();
        let Some(_parents) = parents(&dir) else {
            continue;
        };
        for item in p.files.iter().filter(|entry| entry.kind == kind) {
            let Some((f, actual)) = inspect(&dir, kind, &item.name, days, true) else {
                continue;
            };
            if actual != item.identity {
                continue;
            }
            // Delete only the exact file handle reviewed above. Never fall back
            // to a path operation when the OS refuses the request.
            let flag = FILE_DISPOSITION_INFO { DeleteFile: true };
            if unsafe {
                SetFileInformationByHandle(
                    handle(&f),
                    FileDispositionInfo,
                    (&flag as *const FILE_DISPOSITION_INFO).cast(),
                    std::mem::size_of_val(&flag) as u32,
                )
            }
            .is_ok()
            {
                result.0 += 1;
                result.1 += actual.length;
            }
        }
    }
    result
}
