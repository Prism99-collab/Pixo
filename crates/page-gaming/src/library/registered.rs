use super::*;
use windows::core::PWSTR;
use windows::Management::Deployment::PackageManager;
use windows::Win32::System::Registry::*;
use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};

pub(super) fn string(base: HKEY, path: &str, name: &str) -> Option<String> {
    let mut buf = [0u16; 2048];
    let mut bytes = std::mem::size_of_val(&buf) as u32;
    // SAFETY: valid registry handle, two terminated names and a buffer sized in bytes.
    unsafe {
        RegGetValueW(
            base,
            &HSTRING::from(path),
            &HSTRING::from(name),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
        .ok()
        .ok()?;
    }
    let s = String::from_utf16_lossy(&buf[..(bytes as usize / 2).min(buf.len())]);
    let s = s.trim_end_matches('\0').trim();
    (!s.is_empty()).then(|| s.to_owned())
}

fn estimated_bytes(base: HKEY, path: &str) -> Option<u64> {
    let mut kib = 0u32;
    let mut size = 4;
    // SAFETY: EstimatedSize is a DWORD in KiB.
    unsafe {
        RegGetValueW(
            base,
            &HSTRING::from(path),
            w!("EstimatedSize"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut kib as *mut u32).cast()),
            Some(&mut size),
        )
        .ok()
        .ok()?;
    }
    Some(u64::from(kib) * 1024)
}

fn children(base: HKEY, path: &str) -> Vec<String> {
    let mut children = vec![];
    let mut handle = HKEY::default();
    // SAFETY: open a read-only key and close it exactly once. Each query gets
    // the full subkey name buffer in UTF-16 code units.
    unsafe {
        if RegOpenKeyExW(
            base,
            &HSTRING::from(path),
            None,
            KEY_ENUMERATE_SUB_KEYS,
            &mut handle,
        )
        .is_err()
        {
            return children;
        }
        for i in 0..16384 {
            let mut buf = [0u16; 256];
            let mut len = buf.len() as u32;
            if RegEnumKeyExW(
                handle,
                i,
                Some(PWSTR(buf.as_mut_ptr())),
                &mut len,
                None,
                None,
                None,
                None,
            )
            .is_err()
            {
                break;
            }
            children.push(String::from_utf16_lossy(&buf[..len as usize]));
        }
        let _ = RegCloseKey(handle);
    }
    children
}

pub(super) fn discover(out: &mut Vec<Game>) {
    let riot = riot_client();
    for prefix in [r"SOFTWARE\WOW6432Node", r"SOFTWARE"] {
        let gog = format!(r"{prefix}\GOG.com\Games");
        for id in children(HKEY_LOCAL_MACHINE, &gog)
            .into_iter()
            .filter(|s| s.parse::<u64>().is_ok())
        {
            let get = |field| string(HKEY_LOCAL_MACHINE, &format!(r"{gog}\{id}"), field);
            let (Some(name), Some(folder), Some(exe)) = (get("gameName"), get("path"), get("exe"))
            else {
                continue;
            };
            let exe = Path::new(&folder).join(exe.trim_matches('"'));
            if valid_game_exe(&folder, &exe) {
                out.push(Game {
                    id: format!("gog:{id}"),
                    name,
                    store: "GOG".into(),
                    folder: folder.clone(),
                    launch: text(&exe),
                    executable: text(&exe),
                    icon: roots::icon(Path::new(&folder), &exe),
                    installed: true,
                    ..Game::default()
                });
            }
        }
        let uninstall = format!(r"{prefix}\Microsoft\Windows\CurrentVersion\Uninstall");
        for base in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            for id in children(base, &uninstall) {
                if let Some(game) = registered_game(base, &uninstall, &id, riot.as_deref()) {
                    out.push(game);
                }
            }
        }
    }
    if let (Some(client), Some(data)) = (riot.as_deref(), std::env::var_os("ProgramData")) {
        riot_metadata(
            &PathBuf::from(data).join(r"Riot Games\Metadata"),
            client,
            out,
        );
    }
    xbox(out);
}

fn riot_binary(product: &str) -> Option<(&'static str, &'static str)> {
    match product.split_once('.')?.0 {
        "valorant" => Some((
            "VALORANT",
            r"ShooterGame\Binaries\Win64\VALORANT-Win64-Shipping.exe",
        )),
        "league_of_legends" => Some(("League of Legends", r"Game\League of Legends.exe")),
        "teamfighttactics" => Some((
            "Teamfight Tactics",
            r"TFT\Binaries\Win64\TFTClient-Win64-Shipping.exe",
        )),
        _ => None,
    }
}

// Read only the product's path from the installation metadata. Some Riot
// installs have no uninstall entry, or one pointing at a previous drive.
fn riot_metadata(root: &Path, client: &Path, out: &mut Vec<Game>) {
    for dir in files(root).take(96) {
        let Some(product) = dir.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let Some((name, binary)) = riot_binary(product) else {
            continue;
        };
        let Some((_, patch @ ("live" | "pbe"))) = product.split_once('.') else {
            continue;
        };
        let id = format!("riot:{product}");
        if out.iter().any(|g| g.id == id && !g.executable.is_empty()) {
            continue;
        }
        let Some(settings) = read(
            &dir.join(format!("{product}.product_settings.yaml")),
            256 << 10,
        ) else {
            continue;
        };
        let Some(path) = settings
            .lines()
            .find_map(|l| l.trim().strip_prefix("product_install_full_path:"))
        else {
            continue;
        };
        let folder = PathBuf::from(path.trim().trim_matches(['\'', '"']).replace("\\\\", "\\"));
        let exe = folder.join(binary);
        if !local(&folder) || !exe.is_file() {
            continue;
        }
        let icon = dir.join(format!("{product}.ico"));
        out.retain(|g| g.id != id);
        out.push(Game {
            id,
            name: if patch == "pbe" {
                format!("{name} (PBE)")
            } else {
                name.into()
            },
            store: "Riot Games".into(),
            folder: text(&folder),
            launch: text(client),
            executable: text(&exe),
            icon: if icon.is_file() {
                text(&icon)
            } else {
                text(&exe)
            },
            installed: true,
            ..Game::default()
        });
    }
}

fn riot_client() -> Option<PathBuf> {
    let file =
        PathBuf::from(std::env::var_os("ProgramData")?).join(r"Riot Games\RiotClientInstalls.json");
    let config: serde_json::Value = serde_json::from_str(&read(&file, 512 << 10)?).ok()?;
    ["rc_live", "rc_default"]
        .into_iter()
        .filter_map(|field| config[field].as_str())
        .map(PathBuf::from)
        .find(|p| {
            local(p)
                && p.file_name()
                    .is_some_and(|n| n.eq_ignore_ascii_case("RiotClientServices.exe"))
                && p.is_file()
        })
}

#[test]
fn moved_riot_install_uses_product_metadata_and_real_match_binary() {
    let root = std::env::temp_dir().join(format!("pixo-riot-scan-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let product = "teamfighttactics.live";
    let metadata = root.join("Metadata").join(product);
    let new_folder = root.join(r"Other Drive\TFT");
    let binary = new_folder.join(riot_binary(product).unwrap().1);
    fs::create_dir_all(&metadata).unwrap();
    fs::create_dir_all(binary.parent().unwrap()).unwrap();
    fs::write(&binary, []).unwrap();
    fs::write(
        metadata.join(format!("{product}.product_settings.yaml")),
        format!(
            "product_install_full_path: \"{}\"",
            text(&new_folder).replace('\\', "/")
        ),
    )
    .unwrap();
    fs::write(metadata.join(format!("{product}.ico")), []).unwrap();
    let mut games = vec![Game {
        id: format!("riot:{product}"),
        folder: "D:/old".into(),
        ..Game::default()
    }];
    riot_metadata(
        &root.join("Metadata"),
        &root.join("RiotClientServices.exe"),
        &mut games,
    );
    assert_eq!(games.len(), 1);
    assert!(games[0].icon.ends_with(".ico"));
    assert!(matches_process(&games[0], &text(&binary)));
    assert!(!matches_process(
        &games[0],
        &text(&new_folder.join("TFTClient.exe"))
    ));
    fs::remove_dir_all(root).unwrap();
}

fn valid_game_exe(folder: &str, p: &Path) -> bool {
    local(p)
        && extension(p, "exe")
        && key(&text(p)).starts_with(&format!("{}\\", key(folder)))
        && p.file_name()
            .is_some_and(|s| !tool(&s.to_string_lossy().to_lowercase()))
        && p.is_file()
}

fn icon_file(raw: &str) -> PathBuf {
    let file = raw
        .rsplit_once(',')
        .filter(|(_, i)| i.trim().parse::<i32>().is_ok())
        .map_or(raw, |(f, _)| f);
    PathBuf::from(file.trim().trim_matches('"'))
}

fn registered_game(base: HKEY, parent: &str, id: &str, riot: Option<&Path>) -> Option<Game> {
    let path = format!(r"{parent}\{id}");
    let get = |name| string(base, &path, name);
    let publisher = get("Publisher").unwrap_or_default().to_lowercase();
    let store = if id.starts_with("Steam App ") {
        "Steam"
    } else if id.starts_with("Riot Game ") {
        "Riot Games"
    } else if id.starts_with("Uplay Install ") {
        "Ubisoft Connect"
    } else if publisher.starts_with("blizzard entertainment") {
        "Battle.net"
    } else if publisher.starts_with("electronic arts") || publisher == "ea games" {
        "EA"
    } else if publisher == "rockstar games" {
        "Rockstar Games"
    } else if publisher == "gog.com" {
        "GOG"
    } else {
        return None;
    };
    let name = get("DisplayName")?;
    let lower = name.to_lowercase();
    if lower == "origin"
        || [
            "launcher",
            "riot client",
            "battle.net",
            "sdk",
            "social club",
            "updater",
            "runtime",
            "redistributable",
            "gog galaxy",
            "ea app",
            "ea desktop",
            "punkbuster",
            "anti-cheat",
            "anticheat",
            "ubisoft connect",
        ]
        .iter()
        .any(|s| lower.contains(s))
    {
        return None;
    }
    let folder = get("InstallLocation")?.trim_matches('"').to_owned();
    let dir = Path::new(&folder);
    if !local(dir) || key(&folder).len() <= 3 || !dir.is_dir() {
        return None;
    }
    let icon = icon_file(&get("DisplayIcon").unwrap_or_default());
    let mut game = Game {
        id: format!("{}:{}", store.to_lowercase(), id.to_lowercase()),
        name,
        store: store.to_owned(),
        folder: folder.clone(),
        installed: true,
        bytes: estimated_bytes(base, &path),
        ..Game::default()
    };
    if local(&icon) && (extension(&icon, "exe") || extension(&icon, "ico")) && icon.is_file() {
        game.icon = text(&icon);
    }
    if let Some(app) = id.strip_prefix("Steam App ") {
        let app = app.parse::<u32>().ok()?;
        if !manifests::is_game(app, &game.name) || !key(&folder).contains(r"\steamapps\common\") {
            return None;
        }
        game.id = format!("steam:{app}");
        game.launch = format!("steam://rungameid/{app}");
        if let Some(exe) = roots::game_exe(dir, &game.name) {
            game.executable = text(&exe);
            if game.icon.is_empty() || key(&game.icon).ends_with(r"\steam.exe") {
                game.icon = roots::icon(dir, &exe);
            }
        }
    } else if let Some(product) = id.strip_prefix("Riot Game ") {
        let (app, patch) = product.split_once('.')?;
        if !token(app) || !token(patch) || app.eq_ignore_ascii_case("Riot_Client") {
            return None;
        }
        game.id = format!("riot:{product}");
        game.launch = text(riot?);
        if let Some((_, binary)) = riot_binary(product) {
            let exe = dir.join(binary);
            if exe.is_file() {
                game.executable = text(&exe);
                if game.icon.is_empty() {
                    game.icon = text(&exe);
                }
            }
        }
    } else if let Some(id) = id.strip_prefix("Uplay Install ") {
        game.launch = format!("uplay://launch/{}/0", id.parse::<u32>().ok()?);
    } else {
        // Some publishers register a .ico instead of a launchable executable.
        // Only fall back to an unambiguous game or launcher inside this install.
        let exe = if valid_game_exe(&folder, &icon) {
            icon
        } else {
            let mut exes = files(dir).take(256).filter(|p| valid_game_exe(&folder, p));
            let first = exes.next()?;
            if exes.next().is_some() {
                return None;
            }
            first
        };
        game.executable = text(&exe);
        game.launch = text(&exe);
        if game.icon.is_empty() {
            game.icon = text(&exe);
        }
    }
    Some(game)
}

fn xbox(out: &mut Vec<Game>) {
    // Look at package locations for the current Windows user only. This
    // includes non-default volumes without walking protected WindowsApps.
    struct Runtime;
    impl Drop for Runtime {
        fn drop(&mut self) {
            unsafe { RoUninitialize() }
        }
    }
    // SAFETY: Runtime balances each successful initialization on this worker.
    let _runtime = unsafe { RoInitialize(RO_INIT_MULTITHREADED) }
        .ok()
        .map(|_| Runtime);
    let Ok(packages) =
        PackageManager::new().and_then(|pm| pm.FindPackagesByUserSecurityId(&HSTRING::new()))
    else {
        return;
    };
    for pkg in packages {
        if pkg.IsFramework().unwrap_or(true) || pkg.IsResourcePackage().unwrap_or(true) {
            continue;
        }
        let Ok(folder) = pkg.EffectivePath().or_else(|_| pkg.InstalledPath()) else {
            continue;
        };
        let folder = folder.to_string_lossy();
        let normalized = key(&folder);
        if !local(Path::new(&folder))
            || !(normalized.contains(r"\xboxgames\")
                || normalized.contains(r"\windowsapps\microsoft.minecraftuwp_")
                || Path::new(&folder).join("MicrosoftGame.config").is_file())
        {
            continue;
        }
        let Some(app) = pkg
            .GetAppListEntries()
            .ok()
            .and_then(|entries| entries.GetAt(0).ok())
        else {
            continue;
        };
        let Ok(aumid) = app.AppUserModelId() else {
            continue;
        };
        let Ok(info) = app.DisplayInfo() else {
            continue;
        };
        let Ok(name) = info.DisplayName() else {
            continue;
        };
        let launch = format!("shell:AppsFolder\\{aumid}");
        let description = info
            .Description()
            .map(|v| v.to_string_lossy())
            .unwrap_or_default();
        out.push(Game {
            id: format!("xbox:{aumid}"),
            name: name.to_string_lossy(),
            store: "Xbox".into(),
            launch: launch.clone(),
            icon: launch,
            installed: true,
            folder,
            description,
            ..Game::default()
        });
    }
}
