//! Bounded cache scan. Every candidate needs a known folder, a strict
//! filename, a matching signature, and stable identity at confirmation.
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
    Explorer,
    Shaders,
}

impl Kind {
    fn slot(self) -> usize {
        match self {
            Self::Preview | Self::Staging => 0,
            Self::Explorer => 1,
            Self::Shaders => 2,
        }
    }

    fn dir(self) -> Option<PathBuf> {
        let local = || std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        match self {
            Self::Preview => Some(pixo_core::paths::data("download-thumbs")),
            Self::Staging => Some(std::env::temp_dir()),
            Self::Explorer => Some(local()?.join(r"Microsoft\Windows\Explorer")),
            Self::Shaders => Some(local()?.join("D3DSCache")),
        }
    }
    fn matches(self, s: &str) -> bool {
        match self {
            Self::Preview => s.strip_suffix(".jpg").is_some_and(|name| {
                name.len() == 16 && name.bytes().all(|c| c.is_ascii_hexdigit())
            }),
            Self::Explorer => s
                .strip_prefix("thumbcache_")
                .and_then(|s| s.strip_suffix(".db"))
                .is_some_and(|size| {
                    matches!(
                        size,
                        "16" | "32" | "48" | "96" | "256" | "768" | "1280" | "1920" | "2560"
                    )
                }),
            Self::Shaders => {
                let Some(stem) = s.strip_suffix(".dxcache") else {
                    return false;
                };
                let Some(guid) = stem.get(..36) else {
                    return false;
                };
                let suffix = &stem[36..];
                guid.bytes().enumerate().all(|(i, c)| {
                    if matches!(i, 8 | 13 | 18 | 23) {
                        c == b'-'
                    } else {
                        c.is_ascii_hexdigit()
                    }
                }) && (suffix.is_empty()
                    || (suffix.starts_with("_VEN_")
                        && suffix.len() <= 80
                        && suffix
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'&' || c == b'_')))
            }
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
    dir: PathBuf,
    pub name: String,
    identity: Identity,
}
#[derive(Default)]
pub struct Plan {
    files: Vec<Entry>,
    pub bytes: [u64; 3],
    pub counts: [usize; 3],
    pub partial: bool,
}
impl Plan {
    pub fn sample() -> Self {
        Self {
            bytes: [9_382_117, 15_252_178, 400_000],
            counts: [42, 2, 8],
            ..Self::default()
        }
    }
    pub fn preview(&self, selected: [bool; 3], index: usize) -> Option<(&str, u64)> {
        self.files
            .iter()
            .filter(|f| selected[f.kind.slot()])
            .nth(index)
            .map(|f| (f.name.as_str(), f.identity.length))
    }
    pub fn totals(&self, enabled: [bool; 3]) -> (usize, u64) {
        let mut result = (0, 0);
        for i in 0..3 {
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
    if days < 7 || !kind.matches(name) {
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
        || modified.elapsed().ok()?.as_secs() < 86400u64.checked_mul(days)?
        || meta.created().ok()?.elapsed().ok()?.as_secs() < 86400u64.checked_mul(days)?
    {
        return None;
    }
    let mut signature = [0; 12];
    file.read_exact(&mut signature).ok()?;
    let jpeg = signature.starts_with(&[255, 216, 255]);
    let known = match kind {
        Kind::Explorer => signature.starts_with(b"CMMM"),
        Kind::Shaders => signature.starts_with(b"SQLite forma"),
        Kind::Preview => jpeg,
        Kind::Staging => {
            jpeg || signature.starts_with(b"\x89PNG\r\n\x1a\n")
                || (&signature[..4] == b"RIFF" && &signature[8..] == b"WEBP")
        }
    };
    if !known {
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
    let mut dirs = vec![];
    for kind in [Kind::Explorer, Kind::Preview, Kind::Staging, Kind::Shaders] {
        let Some(root) = kind.dir() else { continue };
        if matches!(root.try_exists(), Ok(false)) {
            continue;
        }
        if kind != Kind::Shaders {
            dirs.push((kind, root));
            continue;
        }
        let Some(_root) = parents(&root) else {
            p.partial = true;
            continue;
        };
        let Ok(children) = fs::read_dir(&root) else {
            p.partial = true;
            continue;
        };
        for (index, child) in children.flatten().enumerate() {
            if index >= 64 {
                p.partial = true;
                break;
            }
            let Ok(name) = child.file_name().into_string() else {
                continue;
            };
            if name.len() == 16 && name.bytes().all(|b| b.is_ascii_hexdigit()) {
                dirs.push((kind, child.path()));
            }
        }
    }
    for (kind, dir) in dirs {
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
                p.bytes[kind.slot()] += identity.length;
                p.counts[kind.slot()] += 1;
                p.files.push(Entry {
                    kind,
                    dir: dir.clone(),
                    name,
                    identity,
                });
            }
        }
    }
    p
}

pub fn clear(p: &Plan, enabled: [bool; 3], days: u64) -> (usize, u64) {
    let mut result = (0, 0);
    for item in &p.files {
        let kind = item.kind;
        if !enabled[kind.slot()] {
            continue;
        }
        let dir = &item.dir;
        let Some(_parents) = parents(dir) else {
            continue;
        };
        let Some((f, actual)) = inspect(dir, kind, &item.name, days, true) else {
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
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cache_allowlist_is_specific() {
        assert!(Kind::Explorer.matches("thumbcache_256.db"));
        assert!(
            Kind::Shaders.matches("12345678-90AB-CDEF-ABCD-123456789012_VEN_10DE&DEV_A.dxcache")
        );
        for name in [
            "notes.tmp",
            "cache.db",
            "../thumbcache_256.db",
            "thumbcache_idx.db",
            "personal.dxcache",
            "12345678-90AB-CDEF-ABCD-123456789012_VEN_../test.dxcache",
        ] {
            for kind in [Kind::Explorer, Kind::Shaders, Kind::Preview, Kind::Staging] {
                assert!(!kind.matches(name));
            }
        }
        assert_eq!(Plan::sample().totals([true, false, false]), (42, 9_382_117));
    }
}
