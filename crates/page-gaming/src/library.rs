//! Local game manifests, registered installations and explicit imports.
//! All disk, shell and network work belongs on a worker. Discovery is offline.

pub(super) mod awards;
mod manifests;
mod registered;
mod roots;
mod store;

pub use store::{import, metadata, steam_owned};

use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use windows::core::{w, Interface, HSTRING, PCWSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED, STGM_READ,
};
use windows::Win32::UI::Shell::{
    IShellLinkW, ShellExecuteExW, ShellLink, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC,
    SHELLEXECUTEINFOW, SLGP_RAWPATH,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

#[derive(Default, Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Game {
    pub id: String,
    pub name: String,
    pub store: String,
    pub launch: String,
    pub folder: String,
    pub icon: String,
    pub cover: String,
    pub description: String,
    pub byline: String,
    pub installed: bool,
    pub bytes: Option<u64>,
    /// Shortcut target, used for matching a manually added game.
    pub executable: String,
}

pub fn size_bytes(game: &Game) -> Option<u64> {
    game.bytes.filter(|&n| n != 0 && game.installed)
}

fn key(s: &str) -> String {
    s.replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

fn text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn local(p: &Path) -> bool {
    let s = p.as_os_str().as_encoded_bytes();
    s.len() >= 3
        && s[0].is_ascii_alphabetic()
        && s[1] == b':'
        && matches!(s[2], b'\\' | b'/')
        && !s[3..].contains(&b':')
        && !s.contains(&0)
        && !p
            .components()
            .any(|part| part == std::path::Component::ParentDir)
}

fn extension(p: &Path, ext: &str) -> bool {
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

fn read(p: &Path, limit: u64) -> Option<String> {
    let mut buf = Vec::new();
    fs::File::open(p)
        .ok()?
        .take(limit + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() as u64 > limit {
        return None;
    }
    if buf.starts_with(&[0xff, 0xfe]) {
        return String::from_utf16(
            &buf[2..]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect::<Vec<_>>(),
        )
        .ok();
    }
    Some(
        String::from_utf8(buf)
            .ok()?
            .trim_start_matches('\u{feff}')
            .to_owned(),
    )
}

fn files(dir: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
}

fn tool(exe: &str) -> bool {
    [
        "crashreport",
        "crashpad",
        "crashhandler",
        "unins",
        "redist",
        "setup",
        "anticheat",
        "helper",
        "updater",
        "bootstrapper",
        "overlay",
        "easyanticheat",
        "unitycrash",
        "vc_redist",
    ]
    .iter()
    .any(|s| exe.contains(s))
}

pub fn discover() -> Vec<Game> {
    let mut games = Vec::new();
    let disks = manifests::local_disks();
    let libraries = roots::libraries(&disks);
    manifests::discover(&disks, &libraries, &mut games);
    registered::discover(&mut games);
    roots::discover(&libraries, &mut games);
    finish(games)
}

/// Explicit folder import on a worker. Never follow a junction into another
/// library or walk a selected drive's unrelated folders.
pub(super) fn scan_folder(path: &Path) -> Vec<Game> {
    if !local(path)
        || !manifests::local_disks().iter().any(|disk| {
            disk.as_os_str().as_encoded_bytes()[0]
                .eq_ignore_ascii_case(&path.as_os_str().as_encoded_bytes()[0])
        })
        || !path.ancestors().all(roots::real_dir)
    {
        return vec![];
    }
    let mut games = Vec::new();
    if path.parent().is_none() {
        let libraries = roots::libraries(&[path.to_owned()]);
        for library in &libraries {
            manifests::selected(library, &mut games);
        }
        for dir in files(path).take(512).filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().to_lowercase().contains("steam"))
        }) {
            if roots::real_dir(&dir) {
                manifests::selected(&dir, &mut games);
            }
        }
        manifests::selected(path, &mut games);
        roots::discover(&libraries, &mut games);
    } else if !manifests::selected(path, &mut games) {
        if let Some(game) = roots::standalone(path) {
            games.push(game);
        } else {
            for dir in files(path)
                .take(512)
                .filter(|p| roots::real_dir(p) && roots::real_dir(&p.join("steamapps")))
            {
                manifests::selected(&dir, &mut games);
            }
            roots::discover(&[path.to_owned()], &mut games);
        }
    }
    finish(games)
}

fn finish(mut games: Vec<Game>) -> Vec<Game> {
    // Prefer a publisher's installation manifest over a second uninstall record.
    let mut ids = HashSet::new();
    let mut folders = HashSet::new();
    games.retain(|g| {
        !g.name.trim().is_empty()
            && !g.launch.is_empty()
            && ids.insert(g.id.clone())
            && (g.folder.is_empty() || folders.insert(key(&g.folder)))
    });
    for g in &mut games {
        // Launchers often store forward slashes. Shell image providers expect
        // ordinary Windows paths (particularly for multi-frame .ico files).
        if !g.icon.is_empty() && local(Path::new(&g.icon)) {
            g.icon = g.icon.replace('/', "\\");
        }
        if g.description.is_empty() {
            g.description = store::description(&g.name).to_owned();
        }
    }
    games.sort_by_cached_key(|g| g.name.to_lowercase());
    games
}

/// Only these exact binaries can be identified if Windows withholds a path.
/// Keep the two GTA V editions separate even when their artwork is identical.
pub(super) fn match_binary(game: &Game) -> Option<&'static str> {
    if game.id.starts_with("riot:valorant.") {
        return Some("valorant-win64-shipping.exe");
    }
    if game.id.starts_with("riot:league_of_legends.") {
        return Some("league of legends.exe");
    }
    if game.id.starts_with("riot:teamfighttactics.") {
        return Some("tftclient-win64-shipping.exe");
    }
    if game.store == "Epic Games" {
        return match game.name.as_str() {
            "Grand Theft Auto V" | "Grand Theft Auto V Legacy" => Some("gta5.exe"),
            "Grand Theft Auto V Enhanced" => Some("gta5_enhanced.exe"),
            _ => None,
        };
    }
    None
}

pub fn matches_process(game: &Game, path: &str) -> bool {
    if !game.installed || path.is_empty() {
        return false;
    }
    let path = key(path.strip_prefix(r"\\?\").unwrap_or(path));
    if !path.ends_with(".exe") {
        return false;
    }
    if game.store == "Manual" {
        return path == key(&game.executable) || path == key(&game.launch);
    }
    let folder = key(&game.folder);
    if folder.len() <= 3
        || !path
            .strip_prefix(&folder)
            .is_some_and(|tail| tail.starts_with('\\'))
    {
        return false;
    }
    let file = path.rsplit('\\').next().unwrap_or_default();
    // Riot starts bootstrap executables and helpers beside the game itself.
    // Count the actual match process only.
    if let Some(binary) = match_binary(game) {
        return file == binary;
    }
    !tool(file)
        && !file.contains("launcher")
        && !matches!(
            file,
            "leagueclient.exe"
                | "leagueclientux.exe"
                | "leagueclientuxrender.exe"
                | "riotclientservices.exe"
                | "steam.exe"
                | "battle.net.exe"
                | "playgtav.exe"
                | "playrdr2.exe"
        )
}

struct Com(bool);

impl Com {
    fn sta() -> Self {
        // SAFETY: calls are balanced on this same worker, including S_FALSE.
        Self(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() }
        }
    }
}

fn shortcut_target(p: &Path) -> Option<PathBuf> {
    let _com = Com::sta();
    let mut target = [0u16; 4096];
    // SAFETY: the link and file stay in this apartment. Read stored metadata only.
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        let file: IPersistFile = link.cast().ok()?;
        file.Load(&HSTRING::from(p.as_os_str()), STGM_READ).ok()?;
        link.GetPath(&mut target, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32)
            .ok()?;
    }
    let end = target.iter().position(|&c| c == 0)?;
    let exe = PathBuf::from(String::from_utf16(&target[..end]).ok()?);
    (local(&exe) && extension(&exe, "exe") && exe.is_file()).then_some(exe)
}

/// Only a user-picked executable or app shortcut. No command-line parsing.
pub fn manual(path: &str) -> Option<Game> {
    let p = Path::new(path.trim().trim_matches('"'));
    if !local(p) || !p.is_file() {
        return None;
    }
    if extension(p, "url") {
        let input = read(p, 32768)?;
        let url = input.lines().find_map(|l| l.trim().strip_prefix("URL="))?;
        let (id, store, launch) = shortcut_uri(url)?;
        let name = p.file_stem()?.to_str()?;
        return Some(Game {
            id,
            name: name.into(),
            store: store.into(),
            launch,
            description: store::description(name).into(),
            installed: true,
            icon: text(p),
            ..Game::default()
        });
    }
    let exe = if extension(p, "exe") {
        p.to_owned()
    } else if extension(p, "lnk") {
        shortcut_target(p)?
    } else {
        return None;
    };
    let name = p.file_stem()?.to_str()?.trim();
    Some(Game {
        id: format!("manual:{}", key(&text(p))),
        name: name.to_owned(),
        store: "Manual".into(),
        launch: text(p),
        folder: text(exe.parent()?),
        executable: text(&exe),
        icon: text(p),
        description: store::description(name).to_owned(),
        installed: true,
        ..Game::default()
    })
}

fn shortcut_uri(url: &str) -> Option<(String, &'static str, String)> {
    if let Some(artifact) = url.strip_prefix("com.epicgames.launcher://apps/") {
        let parts = artifact.strip_suffix("?action=launch&silent=true")?;
        if !parts.split("%3A").all(token) || !matches!(parts.split("%3A").count(), 1 | 3) {
            return None;
        }
        let app = parts.rsplit("%3A").next()?.to_lowercase();
        return Some((format!("epic:{app}"), "Epic Games", url.into()));
    }
    if let Some(launch) = url.strip_prefix("uplay://launch/") {
        let id = launch.strip_suffix("/0")?.parse::<u32>().ok()?;
        return Some((
            format!("ubisoft connect:uplay install {id}"),
            "Ubisoft Connect",
            url.into(),
        ));
    }
    let id = url
        .strip_prefix("steam://rungameid/")
        .or_else(|| url.strip_prefix("steam://run/"))?;
    let id = id
        .trim_end_matches('/')
        .parse::<u32>()
        .ok()
        .filter(|&n| n != 0)?;
    Some((
        format!("steam:{id}"),
        "Steam",
        format!("steam://rungameid/{id}"),
    ))
}

/// Whitelist the forms emitted by the scanners. No command interpreter and no
/// launch arguments from imported files, display names or manifest text.
fn launch_target(game: &Game) -> Option<(String, String)> {
    let target = &game.launch;
    if let Some(id) = game.id.strip_prefix("steam:") {
        let id = id.parse::<u32>().ok().filter(|&n| n > 0)?;
        let action = if game.installed {
            "rungameid"
        } else {
            "install"
        };
        return Some((format!("steam://{action}/{id}"), String::new()));
    }
    if !game.installed || target.contains('\0') {
        return None;
    }
    let mut args = String::new();
    if target.starts_with("com.epicgames.launcher:") || target.starts_with("uplay:") {
        shortcut_uri(target)?;
    } else if let Some(id) = target.strip_prefix("shell:AppsFolder\\") {
        let (family, app) = id.split_once('!')?;
        if !token(family) || !token(app) {
            return None;
        }
    } else {
        let p = Path::new(target);
        if !local(p) || !(extension(p, "exe") || extension(p, "lnk")) || !p.is_file() {
            return None;
        }
        if let Some(product) = game.id.strip_prefix("riot:") {
            let (name, patch) = product.split_once('.')?;
            if !token(name)
                || !token(patch)
                || !p
                    .file_name()?
                    .eq_ignore_ascii_case("RiotClientServices.exe")
            {
                return None;
            }
            args = format!("--launch-product={name} --launch-patchline={patch}");
        }
    }
    Some((target.clone(), args))
}

fn token(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 200
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}

pub fn launch(game: &Game) -> Result<(), String> {
    let (target, args) = launch_target(game).ok_or("Game unavailable. Refresh the library.")?;
    let _com = Com::sta();
    let dir = Path::new(&target)
        .parent()
        .filter(|_| extension(Path::new(&target), "exe"))
        .map(|p| HSTRING::from(p.as_os_str()));
    let file = HSTRING::from(target);
    let args = HSTRING::from(args);
    // This worker exits after the handoff, so the shell must finish handling
    // the shortcut or URI before we release its COM apartment.
    let mut run = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        lpVerb: w!("open"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: if args.is_empty() {
            PCWSTR::null()
        } else {
            PCWSTR(args.as_ptr())
        },
        lpDirectory: dir.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: all strings and the structure live through the synchronous call.
    unsafe { ShellExecuteExW(&mut run) }.map_err(|_| {
        format!(
            "Could not open {}. Check the installation and launcher.",
            game.name
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture(PathBuf);
    impl Fixture {
        fn new(name: &str) -> Self {
            let root =
                std::env::temp_dir().join(format!("pixo-game-{name}-{}", std::process::id()));
            fs::create_dir(&root).unwrap();
            Self(root)
        }
        fn write(&self, file: &str, data: &str) {
            let path = self.0.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, data.as_bytes()).unwrap();
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn selected_game_library_is_shallow_and_filters_helpers() {
        let f = Fixture::new("local");
        f.write(r"Games\Cascade\bin\x64\Cascade.exe", "");
        f.write(r"Games\Cascade\icon.ico", "");
        f.write(r"Games\Frost\app.exe", "");
        f.write(r"Games\Frost\UnityPlayer.dll", "");
        f.write(r"Games\Tool\setup.exe", "");
        f.write(r"Games\Logs\old\backup\backup.exe", "");
        f.write(r"Games\Support\support.exe", "");
        f.write(r"Games\Saga\bin\play.exe", "");
        f.write(r"Games\Saga\goggame-42.info",r#"{"gameId":"42","name":"Saga VII","playTasks":[{"path":"bin/play.exe","isPrimary":true}]}"#);
        f.write(
            r"Games\Bad\goggame-43.info",
            r#"{"gameId":"43","name":"Bad","playTasks":[{"path":"../Saga/bin/play.exe"}]}"#,
        );
        let games = scan_folder(&f.0.join("Games"));
        assert_eq!(
            games.iter().map(|g| g.name.as_str()).collect::<Vec<_>>(),
            ["Cascade", "Frost", "Saga VII"]
        );
        assert!(games[0].icon.ends_with("icon.ico"));
        assert_eq!(games[2].id, "gog:42");
        assert_eq!(scan_folder(&f.0.join(r"Games\Cascade"))[0].id, games[0].id);
        assert!(scan_folder(Path::new(r"\\server\share\Games")).is_empty());
        assert!(scan_folder(&f.0.join(r"Games\..\Games")).is_empty());
    }

    #[test]
    fn selected_steam_title_excludes_other_installed_titles() {
        let f = Fixture::new("steam");
        for (id, name) in [(41, "One"), (42, "Two")] {
            f.write(&format!(r"Home\My Store\steamapps\appmanifest_{id}.acf"),
                &format!("\"appid\" \"{id}\"\n\"name\" \"{name}\"\n\"installdir\" \"{name}\"\n\"StateFlags\" \"4\""));
            f.write(
                &format!(r"Home\My Store\steamapps\common\{name}\{name}.exe"),
                "",
            );
        }
        for sub in [
            r"Home",
            r"Home\My Store",
            r"Home\My Store\steamapps",
            r"Home\My Store\steamapps\common",
        ] {
            assert_eq!(scan_folder(&f.0.join(sub)).len(), 2);
        }
        let one = scan_folder(&f.0.join(r"Home\My Store\steamapps\common\Two"));
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].id, "steam:42");
    }

    #[test]
    fn process_match_confines_activity_to_the_game() {
        let mut game = Game {
            folder: "D:/Games/Été/".into(),
            installed: true,
            ..Game::default()
        };
        assert!(matches_process(
            &game,
            r"\\?\D:\Games\été\Game\Bin\GameClient-Win64-Shipping.exe"
        ));
        for path in [
            r"D:\Games\Été 2\Game.exe",
            r"D:\Games\Été\Setup.exe",
            r"D:\Games\Été\Launcher.exe",
            r"D:\Games\Été\CrashReportClient.exe",
            r"D:\Games\Été\LeagueClientUxRender.exe",
        ] {
            assert!(!matches_process(&game, path), "{path}");
        }
        game.installed = false;
        assert!(!matches_process(&game, r"D:\Games\Été\Game.exe"));
    }

    #[test]
    fn manual_entry_tracks_only_the_chosen_executable() {
        let exe = std::env::current_exe().unwrap();
        let game = manual(&text(&exe)).unwrap();
        assert!(matches_process(&game, &text(&exe)));
        assert!(!matches_process(
            &game,
            &text(&exe.with_file_name("other.exe"))
        ));
        assert!(manual("cmd.exe /c exit").is_none());
        assert!(manual("https://example.org/").is_none());
        assert!(manual(r"\\server\share\Game.exe").is_none());
    }

    #[test]
    fn reject_untrusted_launch_instructions() {
        for target in [
            "file:///C:/run.cmd",
            "javascript:1",
            "steam://run/42//+param",
            "shell:AppsFolder\\bad!id \"",
            "com.epicgames.launcher://apps/a&x?action=launch&silent=true",
            "uplay://launch/2?a=1/0",
        ] {
            let game = Game {
                installed: true,
                launch: target.to_owned(),
                ..Game::default()
            };
            assert!(launch_target(&game).is_none(), "{target}");
        }
    }

    #[test]
    fn launcher_shortcut_ids_match_manifest_ids() {
        let epic = "com.epicgames.launcher://apps/ns%3Aitem%3AExample?action=launch&silent=true";
        assert_eq!(shortcut_uri(epic).unwrap().0, "epic:example");
        assert_eq!(shortcut_uri("steam://run/42/").unwrap().0, "steam:42");
        assert_eq!(
            shortcut_uri("uplay://launch/53/0").unwrap().0,
            "ubisoft connect:uplay install 53"
        );
    }

    #[test]
    #[ignore = "read-only smoke test against this PC's game installations"]
    fn local_discovery() {
        let start = std::time::Instant::now();
        let games = discover();
        let mut stores = std::collections::BTreeMap::new();
        for game in &games {
            assert!(game.installed && !game.id.is_empty() && launch_target(game).is_some());
            if let Some(exe) = match_binary(game) {
                assert!(matches_process(
                    game,
                    &text(&Path::new(&game.folder).join(exe))
                ));
            }
            *stores.entry(&game.store).or_insert(0usize) += 1;
        }
        println!(
            "Found {stores:?} in {:?} ({} icons, {} descriptions)",
            start.elapsed(),
            games.iter().filter(|g| !g.icon.is_empty()).count(),
            games.iter().filter(|g| !g.description.is_empty()).count()
        );
    }
}
