//! Bounded cache scan. Every candidate needs a known folder, a strict
//! filename, a matching signature or temporary flag, and the same file identity at confirmation.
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
    Nvidia,
    Amd,
    AmdDxc,
    Icons,
    Temporary,
}

pub const CATEGORIES: [&str; 7] = [
    "Windows temp",
    "Windows thumbnails",
    "Icon cache",
    "DirectX shaders",
    "Pixo previews",
    "NVIDIA shaders",
    "AMD shaders",
];
pub const SHADERS: usize = 3;
pub type Selection = [bool; CATEGORIES.len()];

impl Kind {
    fn slot(self) -> usize {
        match self {
            Self::Temporary => 0,
            Self::Explorer => 1,
            Self::Icons => 2,
            Self::Shaders => SHADERS,
            Self::Nvidia => 5,
            Self::Amd | Self::AmdDxc => 6,
            Self::Preview | Self::Staging => 4,
        }
    }

    fn dir(self) -> Option<PathBuf> {
        let local = || std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        match self {
            Self::Preview => Some(pixo_core::paths::data("download-thumbs")),
            Self::Staging => Some(std::env::temp_dir()),
            // A redirected TEMP can point to a project. Restrict general
            // temporary-file cleanup to the current profile's Temp root.
            Self::Temporary => Some(local()?.join("Temp")),
            Self::Explorer | Self::Icons => Some(local()?.join(r"Microsoft\Windows\Explorer")),
            Self::Nvidia => Some(local()?.join(r"NVIDIA\DXCache")),
            Self::Amd => Some(local()?.join(r"AMD\DxCache")),
            Self::AmdDxc => Some(local()?.join(r"AMD\DxcCache")),
            Self::Shaders => Some(local()?.join("D3DSCache")),
        }
    }
    fn matches(self, s: &str) -> bool {
        match self {
            Self::Preview => s.strip_suffix(".jpg").is_some_and(|name| {
                name.len() == 16 && name.bytes().all(|c| c.is_ascii_hexdigit())
            }),
            Self::Temporary => {
                let Some(stem) = s.strip_suffix(".tmp").or_else(|| s.strip_suffix(".TMP")) else {
                    return false;
                };
                // GetTempFileName produces a three-letter prefix followed by
                // up to four hexadecimal digits. Require the tmp prefix too.
                let Some(token) = stem.get(3..) else {
                    return false;
                };
                stem[..3].eq_ignore_ascii_case("tmp")
                    && (1..=4).contains(&token.len())
                    && token.bytes().all(|c| c.is_ascii_hexdigit())
            }
            Self::Explorer | Self::Icons => s
                .strip_prefix(if self == Self::Explorer {
                    "thumbcache_"
                } else {
                    "iconcache_"
                })
                .and_then(|s| s.strip_suffix(".db"))
                .is_some_and(|size| {
                    matches!(
                        size,
                        "16" | "32" | "48" | "64" | "96" | "256" | "768" | "1280" | "1920" | "2560"
                    )
                }),
            Self::Nvidia => s
                .strip_suffix(".nvph")
                .is_some_and(|id| id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit())),
            Self::Amd | Self::AmdDxc => {
                let Some(stem) = s.strip_suffix(".parc") else {
                    return false;
                };
                let mut parts = stem.split('.');
                [16, 16, 8, 8, 1].into_iter().all(|n| {
                    parts.next().is_some_and(|part| {
                        !part.is_empty()
                            && part.len() <= n
                            && part.bytes().all(|b| b.is_ascii_hexdigit())
                    })
                }) && parts.next().is_none()
            }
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
    drive: Option<u8>,
    pub name: String,
    identity: Identity,
    pub included: bool,
}
impl Entry {
    pub fn slot(&self) -> usize {
        self.kind.slot()
    }
    pub fn size(&self) -> u64 {
        self.identity.length
    }
    pub fn path(&self) -> String {
        self.dir.join(&self.name).display().to_string()
    }
    pub fn on_drive(&self, letter: Option<u8>) -> bool {
        letter.is_none_or(|l| self.drive == Some(l))
    }
}
fn drive_letter(path: &Path) -> Option<u8> {
    match path.components().next()? {
        Component::Prefix(p) => match p.kind() {
            Prefix::Disk(letter) => Some(letter.to_ascii_uppercase()),
            _ => None,
        },
        _ => None,
    }
}
#[derive(Default)]
pub struct Plan {
    pub files: Vec<Entry>,
    pub drives: Vec<super::drives::Volume>,
    pub partial: bool,
}
impl Plan {
    pub fn sample() -> Self {
        let files = [
            Kind::Temporary,
            Kind::Explorer,
            Kind::Icons,
            Kind::Shaders,
            Kind::Preview,
        ]
        .into_iter()
        .enumerate()
        .map(|(i, kind)| Entry {
            kind,
            included: true,
            drive: Some(b'C'),
            dir: PathBuf::from(r"C:\Temp"),
            name: format!("Sample {i}"),
            identity: Identity {
                volume: 1,
                index: i as u64,
                length: [2, 12, 4, 17, 9][i] << 20,
                modified: SystemTime::UNIX_EPOCH,
            },
        })
        .collect();
        Self {
            files,
            drives: super::drives::sample(),
            partial: false,
        }
    }

    pub fn amounts(&self, drive: Option<u8>) -> [u64; CATEGORIES.len()] {
        let mut bytes = [0; CATEGORIES.len()];
        for f in self.files.iter().filter(|f| f.on_drive(drive)) {
            bytes[f.slot()] += f.size();
        }
        bytes
    }

    pub fn totals(&self, enabled: Selection, drive: Option<u8>) -> (usize, u64) {
        self.files
            .iter()
            .filter(|f| f.included && enabled[f.slot()] && f.on_drive(drive))
            .fold((0, 0), |(n, b), f| (n + 1, b + f.size()))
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
    if days == 0 || !kind.matches(name) {
        return None;
    }
    // Keep a one-week floor on unspecialized temp files. Only recognizable
    // regenerable caches can use the shorter age filters.
    let days = if kind == Kind::Temporary {
        days.max(7)
    } else {
        days
    };
    let mut file = OpenOptions::new()
        .access_mode(FILE_GENERIC_READ.0 | if delete { DELETE.0 } else { 0 })
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .share_mode(0)
        .open(dir.join(name))
        .ok()?;
    let i = info(&file)?;
    if i.nNumberOfLinks != 1
        || (kind == Kind::Temporary && i.dwFileAttributes & FILE_ATTRIBUTE_TEMPORARY.0 == 0)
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
    let max_mb = if matches!(kind, Kind::Temporary | Kind::Preview | Kind::Staging) {
        20
    } else {
        512
    };
    if !(12..=max_mb * 1024 * 1024).contains(&meta.len())
        || modified.elapsed().ok()?.as_secs() < 86400u64.checked_mul(days)?
        || meta.created().ok()?.elapsed().ok()?.as_secs() < 86400u64.checked_mul(days)?
    {
        return None;
    }
    let mut signature = [0; 12];
    if kind != Kind::Temporary {
        file.read_exact(&mut signature).ok()?;
    }
    let jpeg = signature.starts_with(&[255, 216, 255]);
    let known = match kind {
        Kind::Temporary => true, // temp attribute, strict basename and both ages verified above
        Kind::Explorer | Kind::Icons => signature.starts_with(b"CMMM"),
        Kind::Nvidia => signature.starts_with(b"nvph\0\0\0\0"),
        Kind::Amd | Kind::AmdDxc => {
            signature
                == [
                    0x23, 0xd8, 0xfa, 0xe7, 0x0f, 0x5f, 0x47, 0xbe, 0x8b, 0xd1, 0x48, 0xf5,
                ]
        }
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
    let mut p = Plan {
        drives: super::drives::discover(),
        ..Plan::default()
    };
    let mut dirs = vec![];
    for kind in [
        Kind::Temporary,
        Kind::Explorer,
        Kind::Icons,
        Kind::Preview,
        Kind::Staging,
        Kind::Shaders,
        Kind::Nvidia,
        Kind::Amd,
        Kind::AmdDxc,
    ] {
        let Some(root) = kind.dir() else { continue };
        let Some(letter) = drive_letter(&root) else {
            p.partial = true;
            continue;
        };
        if !p.drives.iter().any(|d| d.letter == letter) {
            p.partial = true;
            continue;
        }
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
        let drive = drive_letter(&dir);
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
                p.files.push(Entry {
                    kind,
                    included: true,
                    dir: dir.clone(),
                    drive,
                    name,
                    identity,
                });
            }
        }
    }
    p.files
        .sort_unstable_by_key(|f| std::cmp::Reverse(f.size()));
    p
}

pub fn clear(p: &Plan, enabled: Selection, drive: Option<u8>, days: u64) -> (usize, u64) {
    let mut result = (0, 0);
    for item in &p.files {
        let kind = item.kind;
        if !item.included || !item.on_drive(drive) || !enabled[kind.slot()] {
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
        assert!(Kind::Nvidia.matches("1234567890abcdef.nvph"));
        assert!(!Kind::Nvidia.matches("user.nvph"));
        assert!(Kind::Amd.matches("abcd.9876.1234.1.0.parc"));
        assert!(!Kind::Amd.matches("../abcd.1234.1.0.parc"));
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
            for kind in [
                Kind::Temporary,
                Kind::Explorer,
                Kind::Icons,
                Kind::Shaders,
                Kind::Preview,
                Kind::Staging,
            ] {
                assert!(!kind.matches(name));
            }
        }
        assert!(Kind::Temporary.matches("tmp1A3B.tmp"));
        assert!(Kind::Icons.matches("iconcache_32.db"));
        assert!(!Kind::Temporary.matches("tmp12345.tmp"));
        assert!(!Kind::Temporary.matches("tmpE12A.tmp.docx"));
        let mut plan = Plan::sample();
        assert_eq!(plan.totals([true; CATEGORIES.len()], None), (5, 44 << 20));
        plan.files[0].included = false;
        assert_eq!(
            plan.totals([true; CATEGORIES.len()], Some(b'C')),
            (4, 42 << 20)
        );
        assert_eq!(plan.totals([true; CATEGORIES.len()], Some(b'D')), (0, 0));
    }
}

#[cfg(test)]
#[test]
#[ignore = "read-only local inventory"]
fn local_inventory() {
    let p = scan(1);
    eprintln!(
        "volumes {} files {} amounts {:?} partial {}",
        p.drives.len(),
        p.files.len(),
        p.amounts(None),
        p.partial
    );
    assert!(!p.drives.is_empty());
}

#[cfg(test)]
#[test]
fn reviewed_file_only_and_skip_replaced_files() {
    use std::{fs::FileTimes, os::windows::fs::FileTimesExt, time::Duration};
    let dir = std::env::temp_dir().join(format!(
        "pixo-cache-test-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    let mut p = Plan::default();
    let old = SystemTime::now() - Duration::from_secs(86400 * 10);
    for name in ["0123456789abcdef.nvph", "aaaaaaaaaaaaaaaa.nvph"] {
        let file = dir.join(name);
        fs::write(&file, b"nvph\0\0\0\0demo").unwrap();
        OpenOptions::new()
            .write(true)
            .open(&file)
            .unwrap()
            .set_times(FileTimes::new().set_created(old).set_modified(old))
            .unwrap();
        let (_, identity) = inspect(&dir, Kind::Nvidia, name, 1, false).unwrap();
        p.files.push(Entry {
            kind: Kind::Nvidia,
            dir: dir.clone(),
            name: name.into(),
            included: true,
            drive: drive_letter(&dir),
            identity,
        });
    }
    let changed = dir.join("aaaaaaaaaaaaaaaa.nvph");
    fs::write(&changed, b"nvph\0\0\0\0changed").unwrap();
    assert_eq!(clear(&p, [true; CATEGORIES.len()], None, 1), (1, 12));
    assert!(changed.exists());
    fs::remove_file(changed).unwrap();
    fs::remove_dir(dir).unwrap();
}
