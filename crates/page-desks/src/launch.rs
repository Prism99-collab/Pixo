//! Resolve a saved app on the Desks worker. An editable layout is never a
//! command line. Only live captures, approved paths and Windows registrations
//! may be started, without arguments or elevation.
use crate::{
    desktop::fixed_exe,
    layout::{Book, Slot},
};
use pixo_core::secret;
use std::{collections::BTreeSet, path::Path};
use windows::{
    core::{Interface, GUID, HSTRING, PCWSTR, PWSTR},
    Win32::{
        Foundation::PROPERTYKEY,
        System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_LOCAL_SERVER},
        UI::Shell::*,
    },
};

const TRUST: &str = "desks.launch";
const PREFIX: &str = "Pixo.Desks.1\n";

fn authorized() -> BTreeSet<String> {
    secret::load_key(TRUST)
        .and_then(|s| Some(s.strip_prefix(PREFIX)?.lines().map(str::to_owned).collect()))
        .unwrap_or_default()
}

// Keep launch permission separate from the JSON, protected by this Windows
// account. Drop permissions when the last corresponding desk is deleted.
pub fn remember(book: &Book, approved: Option<&str>) {
    let old = authorized();
    let next: BTreeSet<_> = book
        .iter()
        .flatten()
        .flat_map(|d| &d.slots)
        .filter(|s| s.live.is_some() || approved == Some(s.path.as_str()) || old.contains(&s.path))
        .map(|s| s.path.clone())
        .collect();
    if next == old {
        return;
    }
    if next.is_empty() {
        secret::delete_key(TRUST);
    } else {
        let text = next.into_iter().collect::<Vec<_>>().join("\n");
        let _ = secret::save_key(TRUST, &format!("{PREFIX}{text}"));
    }
}

// Windows Store install directories contain a changing version and CPU
// architecture. The package name and publisher ID survive a Store update.
fn package(path: &str) -> Option<(&str, &str, &str)> {
    let mut parts = path.split('\\');
    parts.find(|p| p.eq_ignore_ascii_case("WindowsApps"))?;
    let folder = parts.next()?;
    let (name, rest) = folder.split_once('_')?;
    let (_, publisher) = rest.rsplit_once('_')?;
    if name.is_empty() || publisher.is_empty() {
        return None;
    }
    let (_, relative) = path.split_once(folder)?;
    Some((name, publisher, relative.strip_prefix('\\')?))
}

pub fn same_package_app(a: &str, b: &str) -> bool {
    match (package(a), package(b)) {
        (Some((name, publisher, relative)), Some((n, p, r))) => {
            name.eq_ignore_ascii_case(n)
                && publisher.eq_ignore_ascii_case(p)
                && relative.eq_ignore_ascii_case(r)
        }
        _ => false,
    }
}

// Some desktop apps register a stable launcher and put the actual
// window in an app-<version> subdirectory. Match the install root and
// filename together, never the filename alone.
fn versioned(path: &str) -> Option<(&str, &str)> {
    let (parent, file) = path.rsplit_once('\\')?;
    let (root, folder) = parent.rsplit_once('\\')?;
    let version = folder.strip_prefix("app-")?;
    (version.contains('.')
        && version
            .split('.')
            .all(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit())))
    .then_some((root, file))
}

pub fn same_install(a: &str, b: &str) -> bool {
    if let (Some((ra, fa)), Some((rb, fb))) = (versioned(a), versioned(b)) {
        return ra.eq_ignore_ascii_case(rb) && fa.eq_ignore_ascii_case(fb);
    }
    same_package_app(a, b)
}

#[derive(Default)]
struct Catalog {
    desktop: Vec<String>,
    store: Vec<String>,
}

fn take_string(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    unsafe {
        let s = String::from_utf16_lossy(p.as_wide());
        CoTaskMemFree(Some(p.as_ptr() as _));
        s
    }
}

impl Catalog {
    fn read() -> windows::core::Result<Self> {
        // System.Link.TargetParsingPath
        const TARGET: PROPERTYKEY = PROPERTYKEY {
            fmtid: GUID::from_u128(0xb9b4b3fc_2b51_4a42_b5d8_324146afcf25),
            pid: 2,
        };
        let mut apps = Self::default();
        unsafe {
            let folder: IShellItem =
                SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
            let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
            loop {
                let mut one = [None];
                if items.Next(&mut one, None).is_err() {
                    break;
                }
                let Some(item) = one[0].take() else {
                    break;
                };
                let id = item
                    .GetDisplayName(SIGDN_PARENTRELATIVEPARSING)
                    .map(take_string)
                    .unwrap_or_default();
                if id.contains('!') && !id.contains(['\\', '/']) {
                    apps.store.push(id);
                } else if crate::layout::local_exe(&id) {
                    apps.desktop.push(id);
                } else if let Ok(p) = item
                    .cast::<IShellItem2>()
                    .and_then(|i| i.GetString(&TARGET))
                {
                    apps.desktop.push(take_string(p));
                }
            }
        }
        Ok(apps)
    }

    fn desktop_target(&self, path: &str) -> Option<&str> {
        let wrapper = versioned(path).map(|(root, name)| format!("{root}\\{name}"));
        self.desktop
            .iter()
            .find(|item| {
                wrapper
                    .as_ref()
                    .is_some_and(|w| item.eq_ignore_ascii_case(w))
            })
            .or_else(|| {
                self.desktop
                    .iter()
                    .find(|item| item.eq_ignore_ascii_case(path))
            })
            .map(String::as_str)
    }

    fn store_id(&self, path: &str) -> Option<&str> {
        let (name, publisher, _) = package(path)?;
        let family = format!("{name}_{publisher}");
        let mut ids = self.store.iter().filter(|id| {
            id.split_once('!')
                .is_some_and(|(f, _)| f.eq_ignore_ascii_case(&family))
        });
        let first = ids.next()?;
        ids.next().is_none().then_some(first.as_str())
    }
}

pub enum Started {
    Waiting,
    NeedsApproval,
    Unavailable,
}

pub struct Launcher {
    trusted: BTreeSet<String>,
    catalog: Option<Catalog>,
    initialized: bool,
}

impl Launcher {
    pub fn new() -> Self {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
        let initialized = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
        Self {
            trusted: authorized(),
            catalog: None,
            initialized,
        }
    }
    pub fn open(&mut self, slot: &Slot, approved: Option<&str>) -> Started {
        let path = &slot.path;
        if !fixed_exe(path) {
            return Started::Unavailable;
        }
        if package(path).is_some() {
            let catalog = self
                .catalog
                .get_or_insert_with(|| Catalog::read().unwrap_or_default());
            let Some(id) = catalog.store_id(path) else {
                return Started::Unavailable;
            };
            let result = unsafe {
                CoCreateInstance::<_, IApplicationActivationManager>(
                    &ApplicationActivationManager,
                    None,
                    CLSCTX_LOCAL_SERVER,
                )
                .and_then(|mgr| {
                    mgr.ActivateApplication(&HSTRING::from(id), PCWSTR::null(), AO_NONE)
                })
            };
            return if result.is_ok() {
                Started::Waiting
            } else {
                Started::Unavailable
            };
        }
        let exists = Path::new(path).is_file();
        let authorized =
            slot.live.is_some() || self.trusted.contains(path) || approved == Some(path.as_str());
        let path = if authorized && exists {
            path.as_str()
        } else {
            let catalog = self
                .catalog
                .get_or_insert_with(|| Catalog::read().unwrap_or_default());
            match catalog.desktop_target(path) {
                Some(target) if fixed_exe(target) && Path::new(target).is_file() => target,
                _ if exists => return Started::NeedsApproval,
                _ => return Started::Unavailable,
            }
        };
        let mut app = std::process::Command::new(path);
        if let Some(dir) = Path::new(path).parent() {
            app.current_dir(dir);
        }
        if app.spawn().is_ok() {
            Started::Waiting
        } else {
            Started::Unavailable
        }
    }
}

impl Drop for Launcher {
    fn drop(&mut self) {
        if self.initialized {
            unsafe {
                windows::Win32::System::Com::CoUninitialize();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn registered_wrapper_survives_an_app_update_without_trusting_siblings() {
        let old = r"C:\Tools\Chat\app-1.2.3\Chat.exe";
        let current = r"C:\Tools\Chat\app-2.0.0\Chat.exe";
        let wrapper = r"C:\Tools\Chat\Chat.exe";
        let mut catalog = Catalog::default();
        assert_eq!(catalog.desktop_target(old), None);
        catalog.desktop.push(wrapper.into());
        assert_eq!(catalog.desktop_target(old), Some(wrapper));
        assert!(same_install(old, current));
        for other in [
            r"D:\Tools\Chat\app-2.0.0\Chat.exe",
            r"C:\Tools\Chat\app-test\Chat.exe",
            r"C:\Tools\Chat\app-1.2.3\other.exe",
        ] {
            assert_eq!(catalog.desktop_target(other), None);
            assert!(!same_install(old, other));
        }
    }

    #[test]
    fn store_matches_family_and_app_but_never_guesses_between_apps() {
        let app = r"C:\Program Files\WindowsApps\Company.Music_1.2_x64__abc\player.exe";
        let mut catalog = Catalog {
            store: vec!["Company.Music_abc!Music".into()],
            ..Default::default()
        };
        assert_eq!(catalog.store_id(app), Some("Company.Music_abc!Music"));
        assert!(same_package_app(app, &app.replace("1.2", "2.0")));
        assert!(!same_package_app(app, &app.replace("abc", "xyz")));
        assert!(!same_package_app(app, &app.replace("player", "setup")));
        catalog.store.push("Company.Music_abc!Second".into());
        assert!(catalog.store_id(app).is_none());
    }
}
