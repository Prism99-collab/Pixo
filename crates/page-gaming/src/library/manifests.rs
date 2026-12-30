use super::*;
use serde_json::Value;
use windows::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

pub(super) fn local_disks() -> Vec<PathBuf> {
    // SAFETY: the string for each drive is valid for the synchronous query.
    let mask = unsafe { GetLogicalDrives() };
    (0..26)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| format!("{}:\\", (b'A' + i) as char))
        .filter(
            |root| match unsafe { GetDriveTypeW(&HSTRING::from(root)) } {
                3 => true,                                                      // fixed
                2 => !root.starts_with(['A', 'B']) && Path::new(root).is_dir(), // mounted removable media
                _ => false, // network, optical, missing
            },
        )
        .map(PathBuf::from)
        .collect()
}

pub(super) fn steam_client() -> Option<PathBuf> {
    for (base, subkey, name) in [
        (HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath"),
        (
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\WOW6432Node\Valve\Steam",
            "InstallPath",
        ),
        (HKEY_LOCAL_MACHINE, r"SOFTWARE\Valve\Steam", "InstallPath"),
    ] {
        if let Some(root) = registered::string(base, subkey, name) {
            let root = PathBuf::from(root);
            if local(&root) && root.join("steamapps").is_dir() {
                return Some(root);
            }
        }
    }
    for pf in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Some(dir) = std::env::var_os(pf) {
            let root = PathBuf::from(dir).join("Steam");
            if local(&root) && root.join("steamapps").is_dir() {
                return Some(root);
            }
        }
    }
    None
}

pub(super) fn discover(disks: &[PathBuf], libraries: &[PathBuf], out: &mut Vec<Game>) {
    let mut roots = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |p: PathBuf| {
        if local(&p) && seen.insert(key(&text(&p))) && p.join("steamapps").is_dir() {
            roots.push(p);
        }
    };
    if let Some(client) = steam_client() {
        add(client);
    }
    for disk in disks {
        add(disk.clone());
        add(disk.join("SteamLibrary"));
        add(disk.join("Steam"));
        add(disk.join(r"Program Files (x86)\Steam"));
        add(disk.join(r"Program Files\Steam"));
        for path in files(disk).take(512).filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().to_lowercase().contains("steam"))
        }) {
            if roots::real_dir(&path) {
                add(path);
            }
        }
    }
    for library in libraries {
        add(library.clone());
        for path in files(library).take(512).filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().to_lowercase().contains("steam"))
        }) {
            if roots::real_dir(&path) {
                add(path);
            }
        }
    }
    if let Some(client) = roots.first() {
        let cache = client.join(r"appcache\librarycache");
        let mut scanned = HashSet::new();
        for root in &roots {
            for p in std::iter::once(root.clone()).chain(steam_libraries(root)) {
                if scanned.insert(key(&text(&p))) {
                    steam(&p.join("steamapps"), &cache, out);
                }
            }
        }
    }
    if let Some(data) = std::env::var_os("ProgramData") {
        let data = PathBuf::from(data).join("Epic");
        let dir = data.join(r"EpicGamesLauncher\Data\Manifests");
        for p in files(&dir).filter(|p| extension(p, "item")) {
            if let Some(game) = read(&p, 4 << 20).and_then(|s| epic(&s)) {
                out.push(game);
            }
        }
        epic_install_list(
            &data.join(r"UnrealEngineLauncher\LauncherInstalled.dat"),
            out,
        );
    }
}

// Steam emits one quoted pair per line. Keep backslashes in old, unescaped
// Windows paths, and support escaped quotes in names.
fn pair(line: &str) -> Option<(String, String)> {
    fn quoted(s: &str) -> Option<(String, &str)> {
        let mut chars = s.trim_start().strip_prefix('"')?.chars();
        let mut v = String::new();
        while let Some(c) = chars.next() {
            match c {
                '"' => return Some((v, chars.as_str())),
                '\\' if chars.as_str().starts_with(['\\', '"']) => v.push(chars.next()?),
                _ => v.push(c),
            }
        }
        None
    }
    let (k, rest) = quoted(line)?;
    Some((k.to_ascii_lowercase(), quoted(rest)?.0))
}

fn steam_libraries(client: &Path) -> Vec<PathBuf> {
    let mut paths = vec![];
    for source in [
        r"steamapps\libraryfolders.vdf",
        r"config\libraryfolders.vdf",
    ] {
        let Some(input) = read(&client.join(source), 4 << 20) else {
            continue;
        };
        paths.extend(
            input
                .lines()
                .filter_map(pair)
                .filter(|(k, _)| k == "path" || k.parse::<u32>().is_ok())
                .map(|(_, v)| PathBuf::from(v))
                .filter(|p| local(p))
                .take(256),
        );
    }
    paths
}

pub(super) fn is_game(id: u32, name: &str) -> bool {
    let lower = name.to_lowercase();
    !matches!(id, 0 | 1007 | 1840 | 228980 | 250820 | 431960)
        && !name.trim().is_empty()
        && ![
            "dedicated server",
            " redistributable",
            " sdk",
            "steam linux runtime",
            "proton experimental",
            " soundtrack",
        ]
        .iter()
        .any(|tag| lower.contains(tag))
}

// Current Steam caches an icon as a 40-character hash and artwork by name
// in a per-app directory. Older clients used <appid>_header.jpg, etc.
fn art(cache: &Path, id: u32) -> (String, String) {
    let mut cover = String::new();
    let mut icon = String::new();
    let names = ["header.jpg", "library_hero.jpg", "library_600x900.jpg"];
    let mut priority = names.len();
    for p in files(&cache.join(id.to_string())).take(128) {
        let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if let Some(i) = names.iter().position(|&n| n == name) {
            if i < priority {
                priority = i;
                cover = text(&p);
            }
        } else if name
            .strip_suffix(".jpg")
            .is_some_and(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            icon = text(&p);
        }
    }
    if cover.is_empty() {
        cover = names
            .into_iter()
            .map(|f| cache.join(format!("{id}_{f}")))
            .find(|p| p.is_file())
            .map(|p| text(&p))
            .unwrap_or_default();
    }
    (icon, cover)
}

/// No requests per game. Intersect imported IDs with local cache directories
/// before looking up individual images, even for a very large Steam library.
pub(super) fn cached_art(games: &mut [Game]) {
    let Some(client) = steam_client() else { return };
    let cache = client.join(r"appcache\librarycache");
    let cached: HashSet<u32> = files(&cache)
        .filter_map(|p| p.file_name()?.to_str()?.split('_').next()?.parse().ok())
        .collect();
    for game in games {
        let Some(id) = game.id.strip_prefix("steam:").and_then(|s| s.parse().ok()) else {
            continue;
        };
        if cached.contains(&id) {
            (game.icon, game.cover) = art(&cache, id);
        }
    }
}

fn steam(apps: &Path, cache: &Path, out: &mut Vec<Game>) {
    for p in files(apps)
        .take(8192)
        .filter(|p| extension(p, "acf") && roots::real_file(p))
    {
        let Some(id) = p
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| s.strip_prefix("appmanifest_"))
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        if let Some(game) = read(&p, 2 << 20).and_then(|s| steam_game(&s, id, apps, cache)) {
            out.push(game);
        }
    }
}

/// A user may choose any level of a Steam installation. Restrict a selection
/// inside common/ to that game even if the library contains hundreds more.
pub(super) fn selected(path: &Path, out: &mut Vec<Game>) -> bool {
    let named = |dir: &Path, name: &str| {
        dir.file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case(name))
    };
    let (apps, single) = if roots::real_dir(&path.join("steamapps")) {
        (path.join("steamapps"), false)
    } else if named(path, "steamapps") {
        (path.to_owned(), false)
    } else if named(path, "common") && path.parent().is_some_and(|p| named(p, "steamapps")) {
        (path.parent().unwrap().to_owned(), false)
    } else if path.parent().is_some_and(|p| named(p, "common"))
        && path
            .ancestors()
            .nth(2)
            .is_some_and(|p| named(p, "steamapps"))
    {
        (path.ancestors().nth(2).unwrap().to_owned(), true)
    } else {
        return false;
    };
    if !roots::real_dir(&apps.join("common")) {
        return true;
    }
    let cache = steam_client()
        .unwrap_or_else(|| apps.parent().unwrap_or(&apps).to_owned())
        .join(r"appcache\librarycache");
    let mut matches = vec![];
    steam(&apps, &cache, &mut matches);
    if single {
        matches.retain(|g| key(&g.folder) == key(&text(path)));
    }
    out.extend(matches);
    true
}

fn steam_game(input: &str, id: u32, apps: &Path, cache: &Path) -> Option<Game> {
    let fields = input
        .lines()
        .filter_map(pair)
        .filter(|(k, _)| {
            matches!(
                k.as_str(),
                "appid" | "name" | "stateflags" | "installdir" | "sizeondisk"
            )
        })
        .collect::<std::collections::HashMap<_, _>>();
    let name = fields.get("name")?.trim();
    let dir = fields.get("installdir")?;
    if fields.get("appid")?.parse::<u32>().ok()? != id
        || !is_game(id, name)
        || dir.trim().is_empty()
        || dir.contains([':', '\\', '/'])
        || matches!(dir.as_str(), "." | "..")
        || fields.get("stateflags")?.parse::<u32>().ok()? & 4 == 0
    {
        return None;
    }
    let folder = apps.join("common").join(dir);
    if !roots::real_dir(&folder) {
        return None;
    }
    let (mut icon, cover) = art(cache, id);
    if icon.is_empty() {
        icon = roots::game_exe(&folder, name)
            .map(|exe| roots::icon(&folder, &exe))
            .unwrap_or_default();
    }
    Some(Game {
        id: format!("steam:{id}"),
        name: name.into(),
        store: "Steam".into(),
        launch: format!("steam://rungameid/{id}"),
        folder: text(&folder),
        icon,
        cover,
        installed: true,
        bytes: fields.get("sizeondisk").and_then(|n| n.parse().ok()),
        ..Game::default()
    })
}

fn epic(input: &str) -> Option<Game> {
    let v: Value = serde_json::from_str(input).ok()?;
    let app = v["AppName"].as_str()?;
    let name = v["DisplayName"].as_str()?.trim();
    let folder = Path::new(v["InstallLocation"].as_str()?);
    let relative = Path::new(v["LaunchExecutable"].as_str()?);
    let exe = folder.join(relative);
    if v["bIsIncompleteInstall"] == true
        || v["bIsApplication"] == false
        || v["bIsDLC"] == true
        || v["MainGameAppName"]
            .as_str()
            .is_some_and(|main| !main.is_empty() && main != app)
        || !token(app)
        || app.starts_with("UE_")
        || name.starts_with("Unreal Engine")
        || name.is_empty()
        || !local(folder)
        || !local(&exe)
        || !relative.components().all(|c| {
            matches!(
                c,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        })
        || !extension(&exe, "exe")
        || !exe.is_file()
    {
        return None;
    }
    let launch = epic_launch(app, &v["CatalogNamespace"], &v["CatalogItemId"]);
    Some(Game {
        id: format!("epic:{}", app.to_lowercase()),
        name: name.into(),
        store: "Epic Games".into(),
        launch,
        folder: text(folder),
        icon: roots::icon(folder, &exe),
        executable: text(&exe),
        installed: true,
        bytes: v["InstallSize"].as_u64(),
        ..Game::default()
    })
}

fn epic_launch(app: &str, namespace: &Value, item: &Value) -> String {
    let artifact = match (namespace.as_str(), item.as_str()) {
        (Some(ns), Some(item)) if token(ns) && token(item) => format!("{ns}%3A{item}%3A{app}"),
        _ => app.to_owned(),
    };
    format!("com.epicgames.launcher://apps/{artifact}?action=launch&silent=true")
}

// Epic keeps this installation list even on PCs missing individual .item
// files. Require both a local executable and a completed install marker.
fn epic_install_list(file: &Path, out: &mut Vec<Game>) {
    let Some(v) = read(file, 4 << 20).and_then(|s| serde_json::from_str::<Value>(&s).ok()) else {
        return;
    };
    for entry in v["InstallationList"].as_array().into_iter().flatten() {
        let (Some(app), Some(path)) =
            (entry["AppName"].as_str(), entry["InstallLocation"].as_str())
        else {
            continue;
        };
        let folder = Path::new(path);
        let id = format!("epic:{}", app.to_lowercase());
        if !token(app)
            || app.starts_with("UE_")
            || !local(folder)
            || out
                .iter()
                .any(|g| g.id == id || key(&g.folder) == key(path))
            || !files(&folder.join(".egstore"))
                .take(128)
                .any(|p| extension(&p, "mancpn"))
        {
            continue;
        }
        let Some(name) = folder.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let Some(exe) = roots::game_exe(folder, name) else {
            continue;
        };
        out.push(Game {
            id,
            name: name.to_owned(),
            store: "Epic Games".into(),
            folder: path.into(),
            launch: epic_launch(app, &entry["NamespaceId"], &entry["ItemId"]),
            icon: roots::icon(folder, &exe),
            executable: text(&exe),
            installed: true,
            ..Game::default()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_drive_and_quoted_names() {
        assert_eq!(
            pair(r#""path"   "D:\\Games\\日本語""#).unwrap().1,
            r"D:\Games\日本語"
        );
        assert_eq!(pair(r#""1" "F:\Steam""#).unwrap().1, r"F:\Steam");
        assert_eq!(
            pair(r#""name" "An \"Odd\" Game""#).unwrap().1,
            "An \"Odd\" Game"
        );
        assert!(!is_game(228980, "Steamworks Common Redistributables"));
        assert!(!is_game(431960, "Wallpaper Engine"));
    }

    #[test]
    fn real_layout_only_accepts_installed_games() {
        let root = std::env::temp_dir().join(format!("pixo-game-manifests-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let dir = root.join(r"steamapps\common\Été");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("Game.exe"), []).unwrap();
        let input = "\"appid\" \"42\"\n\"name\" \"Été\"\n\"StateFlags\" \"6\"\n\"installdir\" \"Été\"\n\"SizeOnDisk\" \"8450000000\"";
        let parse = |s: &str| steam_game(s, 42, &root.join("steamapps"), &root);
        let game = parse(input).unwrap();
        assert_eq!(game.bytes, Some(8450000000));
        assert_eq!(game.launch, "steam://rungameid/42");
        assert!(parse(&input.replace("\"6\"", "\"2\"")).is_none());
        let mut manifest = serde_json::json!({"AppName":"abc","CatalogNamespace":"ns","CatalogItemId":"item",
            "DisplayName":"Été","InstallLocation":dir,"LaunchExecutable":"Game.exe","InstallSize":42});
        let game = epic(&manifest.to_string()).unwrap();
        assert_eq!(
            game.launch,
            "com.epicgames.launcher://apps/ns%3Aitem%3Aabc?action=launch&silent=true"
        );
        manifest["bIsIncompleteInstall"] = true.into();
        assert!(epic(&manifest.to_string()).is_none());
        fs::remove_dir_all(root).unwrap();
    }
}
