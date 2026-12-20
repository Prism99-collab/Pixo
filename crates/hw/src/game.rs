//! What's a game? Something from a game library folder (Steam, Epic, Xbox, Riot, EA, Ubisoft, GOG, Battle.net…)
//! once it fills the screen, or any full-screen app that keeps the GPU busy (and isn't a browser or a video player).
//!
//! Plain rules, no Windows calls: the app says what's in front (`process_path` / `process_name`, whether its window
//! fills the screen) and gets a verdict. For `Verdict::Probe` it watches the app's GPU share for a few seconds
//! (`Monitor::watch_process`, then `Snapshot::watched_gpu` into `Probe::feed`).

const GAME_FOLDERS: &[&str] = &[
    r"\steamapps\common\", r"\epic games\", r"\xboxgames\", r"\windowsapps\microsoft.minecraft", r"\riot games\", r"\ea games\",
    r"\electronic arts\", r"\ubisoft game launcher\games\", r"\gog galaxy\games\", r"\gog games\", r"\battle.net\", r"\blizzard\",
    r"\rockstar games\", r"\games\", r"\minecraft", r"\gaming\", r"\steamlibrary\",
];

// full screen, busy GPU, still not a game
const NOT_GAMES: &[&str] = &[
    "brave", "chrome", "msedge", "firefox", "opera", "opera_gx", "vivaldi", "arc", "vlc", "mpv", "mpc-hc64", "mpc-be64", "potplayer",
    "potplayermini64", "wmplayer", "video.ui", "microsoft.media.player", "netflix", "spotify", "discord", "obs64", "explorer", "powerpnt",
    "blender", "resolve", "premiere", "afterfx", "photoshop", "unity", "unrealeditor", "steamwebhelper", "epicgameslauncher", "riotclientux",
    "riotclientservices", "battle.net", "eadesktop", "ubisoftconnect", "galaxyclient",
    // parts of Windows, and Pixo itself
    "shellexperiencehost", "startmenuexperiencehost", "searchhost", "searchapp", "lockapp", "textinputhost", "applicationframehost",
    "dllhost", "rundll32", "consent", "openwith", "pickerhost", "shellhost", "systemsettingsbroker", "pixo", "dynamicnotch", "conhost",
    "smartscreen", "werfault", "credentialuibroker", "useroobebroker",
];

// in a game library folder but not the game: launchers, clients, helpers, updaters, crash reporters, overlays
const NOT_THE_GAME: &[&str] = &[
    "launcher", "client", "helper", "service", "updater", "update", "crash", "report", "setup", "install", "patch", "redist", "bootstrap",
    "webhelper", "cef", "overlay", "socialclub", "agent", "anticheat", "battleye", "uninstall", "prereq",
];

/// A real game binary ("…-Win64-Shipping" and friends pass even with "client" in the name).
fn looks_like_the_game(exe: &str) -> bool {
    exe.contains("shipping") || exe.contains("-win64") || !NOT_THE_GAME.iter().any(|w| exe.contains(w))
}

/// The app in front, as far as its window goes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Window {
    /// Covers its whole monitor (98 % of it or more).
    pub fullscreen: bool,
    /// Covers most of its monitor (60 %): a game in a big window; a launcher is a small one.
    pub covers_screen: bool,
    /// Windows reports "Direct3D full screen": the app took the screen for itself.
    pub exclusive: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Game mode, now.
    Game,
    /// Not a game: no need to look again while its window stays as it is.
    NotGame,
    /// Could become one (a library game still in a small window): look again at the next foreground check.
    NotYet,
    /// Full screen and unknown: watch its GPU use (`Probe`).
    Probe,
}

/// `path`: the executable (`None` when Windows hides it: a game behind an anti-cheat). `name`: the process name.
pub fn classify(path: Option<&str>, name: &str, window: Window) -> Verdict {
    let exe = name.to_lowercase();
    let exe = exe.strip_suffix(".exe").unwrap_or(&exe);
    if NOT_GAMES.contains(&exe) || !looks_like_the_game(exe) {
        return Verdict::NotGame;
    }
    let Some(path) = path else {
        // protected by an anti-cheat (League with Vanguard…): Windows hides its path but not its name. A protected
        // app filling its screen is a game.
        return if window.fullscreen { Verdict::Game } else { Verdict::NotYet };
    };
    let path = path.to_lowercase();
    // from a game library: the game, once its window fills the screen (a launcher there is just a window)
    if GAME_FOLDERS.iter().any(|f| path.contains(f)) {
        return if window.fullscreen || window.covers_screen { Verdict::Game } else { Verdict::NotYet };
    }
    match window {
        // exclusive full screen: only games take the screen like that
        Window { fullscreen: true, exclusive: true, .. } => Verdict::Game,
        Window { fullscreen: true, .. } => Verdict::Probe,
        _ => Verdict::NotGame,
    }
}

/// Watching a full-screen app, one reading a second: three busy GPU readings in a row make it a game; fifteen
/// readings ending on a calm one, and it isn't.
#[derive(Clone, Copy, Debug, Default)]
pub struct Probe {
    hits: u32,
    reads: u32,
}

impl Probe {
    /// `gpu`: the app's own GPU load, 0–100. `Some(true)`: a game. `Some(false)`: not one. `None`: keep watching.
    pub fn feed(&mut self, gpu: f32) -> Option<bool> {
        self.hits = if gpu >= 25.0 { self.hits + 1 } else { 0 };
        self.reads += 1;
        if self.reads > 15 && self.hits == 0 {
            return Some(false);
        }
        (self.hits >= 3).then_some(true)
    }
}

/// While a game is in front, once a second: is it still showing frames? Three silent seconds restart the trace
/// once (something may have stopped it); seven, and the FPS pill rests until frames come back.
#[derive(Clone, Copy, Debug, Default)]
pub struct Silence(u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quiet {
    Fine,
    RestartTrace,
    Rest,
}

impl Silence {
    /// `fps`: `FrameCounter::read()`.
    pub fn feed(&mut self, fps: Option<f64>) -> Quiet {
        self.0 = if fps.is_some_and(|r| r >= 1.0) { 0 } else { self.0 + 1 };
        match self.0 {
            3 => Quiet::RestartTrace,
            7.. => Quiet::Rest,
            _ => Quiet::Fine,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: Window = Window { fullscreen: true, covers_screen: true, exclusive: false };
    const SMALL: Window = Window { fullscreen: false, covers_screen: false, exclusive: false };

    #[test]
    fn library_games() {
        let game = r"D:\SteamLibrary\steamapps\common\Hades II\Ship\Hades2.exe";
        assert_eq!(classify(Some(game), "Hades2", FULL), Verdict::Game);
        assert_eq!(classify(Some(game), "Hades2.exe", Window { covers_screen: true, ..SMALL }), Verdict::Game); // a big window
        assert_eq!(classify(Some(game), "Hades2", SMALL), Verdict::NotYet); // still loading in a small one
        // the launcher next to it never is
        assert_eq!(classify(Some(r"C:\Program Files\Epic Games\Launcher\Portal\EpicGamesLauncher.exe"), "EpicGamesLauncher", FULL), Verdict::NotGame);
        assert_eq!(classify(Some(r"C:\Riot Games\Riot Client\RiotClientCrashHandler.exe"), "RiotClientCrashHandler", FULL), Verdict::NotGame);
        // but a shipping binary with "client" in its name is the game
        assert_eq!(classify(Some(r"C:\Riot Games\VALORANT\live\ShooterGame\Binaries\Win64\VALORANT-Win64-Shipping.exe"), "VALORANT-Win64-Shipping", FULL), Verdict::Game);
        assert_eq!(classify(Some(r"D:\Games\FortniteClient-Win64-Shipping.exe"), "FortniteClient-Win64-Shipping", FULL), Verdict::Game);
    }

    #[test]
    fn everything_else() {
        let app = r"C:\Program Files\Some Studio\Thing.exe";
        assert_eq!(classify(Some(app), "Thing", FULL), Verdict::Probe); // full screen: its GPU use decides
        assert_eq!(classify(Some(app), "Thing", Window { exclusive: true, ..FULL }), Verdict::Game);
        assert_eq!(classify(Some(app), "Thing", SMALL), Verdict::NotGame);
        // a browser playing a video full screen, a player, Windows itself, Pixo
        for name in ["chrome", "VLC", "explorer", "ApplicationFrameHost", "Pixo"] {
            assert_eq!(classify(Some(r"C:\Games\x.exe"), name, Window { exclusive: true, ..FULL }), Verdict::NotGame, "{name}");
        }
        // behind an anti-cheat: no path, the name and a full screen are all there is
        assert_eq!(classify(None, "League of Legends", FULL), Verdict::Game);
        assert_eq!(classify(None, "League of Legends", SMALL), Verdict::NotYet);
        assert_eq!(classify(None, "vgc-service", FULL), Verdict::NotGame);
    }

    #[test]
    fn the_gpu_probe() {
        // three busy readings in a row
        let mut p = Probe::default();
        assert_eq!([30.0, 10.0, 40.0, 26.0, 25.0].map(|g| p.feed(g)), [None, None, None, None, Some(true)]);
        // fifteen readings and calm: not a game
        let mut p = Probe::default();
        assert!((0..15).all(|_| p.feed(3.0).is_none()));
        assert_eq!(p.feed(3.0), Some(false));
        // busy at the very end: it gets its chance
        let mut p = Probe::default();
        (0..15).for_each(|_| _ = p.feed(0.0));
        assert_eq!([p.feed(50.0), p.feed(50.0), p.feed(50.0)], [None, None, Some(true)]);
    }

    #[test]
    fn a_game_that_stops_showing_frames() {
        let mut s = Silence::default();
        assert_eq!(s.feed(Some(144.0)), Quiet::Fine);
        let got: Vec<Quiet> = (0..8).map(|_| s.feed(Some(0.0))).collect();
        assert_eq!(got[..3], [Quiet::Fine, Quiet::Fine, Quiet::RestartTrace]);
        assert_eq!(got[3..], [Quiet::Fine, Quiet::Fine, Quiet::Fine, Quiet::Rest, Quiet::Rest]);
        assert_eq!(s.feed(Some(60.0)), Quiet::Fine); // frames again
        assert_eq!(s.feed(None), Quiet::Fine);
    }
}
