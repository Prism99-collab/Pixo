//! Fallbacks for game libraries moved/copied to another local volume.
//! Restrict enumeration to known library roots and direct title folders.
use super::*;
use serde_json::Value;
use std::os::windows::fs::MetadataExt;

pub(super) fn real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && m.file_attributes() & 0x400 == 0)
}

pub(super) fn real_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.file_attributes() & 0x400 == 0)
}

fn subdir(folder: &Path, path: &Path) -> bool {
    path.ancestors().take_while(|p| *p != folder).all(real_dir)
}

pub(super) fn libraries(disks: &[PathBuf]) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut dirs = Vec::new();
    let mut add = |p: PathBuf| {
        if seen.insert(key(&text(&p))) && real_dir(&p) {
            dirs.push(p);
        }
    };
    for disk in disks {
        for name in [
            "Games",
            "Gaming",
            "PC Games",
            "My Games",
            "Jeux",
            "Game Library",
            "Installed Games",
        ] {
            let library = disk.join(name);
            if !real_dir(&library) {
                continue;
            }
            for child in [
                "GOG Games",
                "Epic Games",
                "EA Games",
                "Origin Games",
                "Ubisoft",
                "Blizzard",
            ] {
                add(library.join(child));
            }
            add(library);
        }
        for base in ["", "Program Files", "Program Files (x86)"] {
            for name in [
                "Epic Games",
                "GOG Games",
                r"GOG Galaxy\Games",
                "EA Games",
                "Origin Games",
                r"Ubisoft\Ubisoft Game Launcher\games",
                r"Ubisoft Game Launcher\games",
                "Blizzard",
                "Battle.net Games",
                "Rockstar Games",
                "Itch Games",
            ] {
                add(disk.join(base).join(name));
            }
        }
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let apps = PathBuf::from(appdata).join(r"itch\apps");
        if disks.iter().any(|disk| apps.starts_with(disk)) {
            add(apps);
        }
    }
    dirs
}

fn folded(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn game_file(p: &Path) -> bool {
    if !extension(p, "exe") {
        return false;
    }
    let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let file = name.to_lowercase();
    !tool(&file)
        && ![
            "config",
            "install",
            "editor",
            "service",
            "patcher",
            "reporter",
            "benchmark",
            "dedicatedserver",
            "diagnostic",
            "webview",
            "eadesktop",
            "epicgameslauncher",
            "galaxyclient",
            "ubisoftconnect",
            "battle.net.exe",
            "_be.exe",
            "dxsetup",
            "vc_redist",
            "launcher.exe.bak",
        ]
        .iter()
        .any(|n| file.contains(n))
        && !matches!(
            file.as_str(),
            "launcher.exe" | "steam.exe" | "origin.exe" | "rockstargameslauncher.exe"
        )
        && real_file(p)
}

/// Pick the title's real executable over a store bootstrapper. In ambiguous
/// folders with no match, leave selection to the manual file picker.
pub(super) fn game_exe(folder: &Path, name: &str) -> Option<PathBuf> {
    let expected = folded(name);
    let mut found = None;
    let mut ambiguous = false;
    for sub in [
        "",
        "bin",
        r"bin\x64",
        "x64",
        "win64",
        r"Binaries\Win64",
        "_retail_",
    ] {
        let dir = folder.join(sub);
        if !sub.is_empty() && !subdir(folder, &dir) {
            continue;
        }
        for p in files(&dir).take(512).filter(|p| game_file(p)) {
            let stem = p.file_stem()?.to_str()?;
            if folded(stem) == expected
                || stem.eq_ignore_ascii_case("GTA5")
                || stem.eq_ignore_ascii_case("GTA5_Enhanced")
            {
                return Some(p);
            }
            ambiguous |= found.is_some();
            if found.is_none() {
                found = Some(p);
            }
        }
        if found.is_some() {
            break;
        }
    }
    if ambiguous {
        None
    } else {
        found
    }
}

pub(super) fn icon(folder: &Path, exe: &Path) -> String {
    for candidate in [
        exe.with_extension("ico"),
        folder.join("game.ico"),
        folder.join("icon.ico"),
        folder.join("icon.png"),
    ] {
        if real_file(&candidate) {
            return text(&candidate);
        }
    }
    // Both GTA V editions ship the same PlayGTAV bootstrapper. The actual game
    // contains its own icon. Continue launching through the store.
    if exe
        .file_name()
        .is_some_and(|s| s.eq_ignore_ascii_case("PlayGTAV.exe"))
    {
        for name in ["GTA5_Enhanced.exe", "GTA5.exe"] {
            let target = folder.join(name);
            if real_file(&target) {
                return text(&target);
            }
        }
    }
    text(exe)
}

fn gog(folder: &Path, file: &Path) -> Option<Game> {
    let data: Value = serde_json::from_str(&read(file, 1 << 20)?).ok()?;
    let id = data["gameId"].as_str()?.parse::<u64>().ok()?;
    if data["rootGameId"]
        .as_str()
        .is_some_and(|r| r.parse::<u64>().ok() != Some(id))
    {
        return None;
    }
    let name = data["name"].as_str()?.trim();
    let tasks = data["playTasks"].as_array()?;
    let task = tasks
        .iter()
        .find(|t| t["isPrimary"] == true)
        .or_else(|| tasks.first())?;
    let rel = Path::new(task["path"].as_str()?);
    if name.is_empty()
        || !rel.components().all(|c| {
            matches!(
                c,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        })
        || task["arguments"]
            .as_str()
            .is_some_and(|s| !s.trim().is_empty())
    {
        return None;
    }
    let exe = folder.join(rel);
    if !local(&exe) || !subdir(folder, exe.parent()?) || !game_file(&exe) {
        return None;
    }
    let logo = file.with_extension("ico");
    Some(Game {
        id: format!("gog:{id}"),
        store: "GOG".into(),
        name: name.into(),
        folder: text(folder),
        icon: if real_file(&logo) {
            text(&logo)
        } else {
            icon(folder, &exe)
        },
        executable: text(&exe),
        launch: text(&exe),
        installed: true,
        ..Game::default()
    })
}

pub(super) fn standalone(folder: &Path) -> Option<Game> {
    let name = folder.file_name()?.to_str()?;
    let folder_name = name.to_lowercase();
    if [
        "launcher",
        "redist",
        "prereq",
        "server",
        "engine",
        "support",
        "tools",
        "benchmark",
        "sdk",
        "driver",
        "update",
    ]
    .iter()
    .any(|s| folder_name.contains(s))
        || folder_name.starts_with('.')
        || matches!(
            folder_name.as_str(),
            "steam" | "common" | "battle.net" | "origin" | "social club"
        )
        || folder.join("steamapps").is_dir()
        || folder.join(".egstore").is_dir()
    {
        return None;
    }
    for file in files(folder).take(512) {
        if extension(&file, "info")
            && file.file_stem()?.to_string_lossy().starts_with("goggame-")
            && real_file(&file)
        {
            if let Some(game) = gog(folder, &file) {
                return Some(game);
            }
        }
    }
    let exe = game_exe(folder, name)?;
    let stem = exe.file_stem()?.to_str()?;
    let store = if folder.join(".build.info").is_file() {
        "Battle.net"
    } else if folder.join(r"__Installer\installerdata.xml").is_file() {
        "EA"
    } else if folded(stem) == folded(name)
        || folder.join("UnityPlayer.dll").is_file()
        || folder.join(format!("{stem}_Data")).is_dir()
        || folder.join("Engine").is_dir()
        || exe.with_file_name("steam_api64.dll").is_file()
        || exe.with_file_name("steam_api.dll").is_file()
        || stem.to_ascii_lowercase().ends_with("-shipping")
    {
        "Local"
    } else {
        return None;
    };
    Some(Game {
        id: format!("manual:{}", key(&text(&exe))),
        name: name.to_owned(),
        store: store.into(),
        folder: text(folder),
        launch: text(&exe),
        executable: text(&exe),
        icon: icon(folder, &exe),
        installed: true,
        ..Game::default()
    })
}

pub(super) fn discover(roots: &[PathBuf], out: &mut Vec<Game>) {
    let mut known: HashSet<_> = out.iter().map(|g| key(&g.folder)).collect();
    known.extend(roots.iter().map(|p| key(&text(p))));
    for folder in roots.iter().flat_map(|dir| files(dir).take(512)).take(4096) {
        if !known.insert(key(&text(&folder))) || !real_dir(&folder) {
            continue;
        }
        if let Some(game) = standalone(&folder) {
            out.push(game);
        }
    }
}
