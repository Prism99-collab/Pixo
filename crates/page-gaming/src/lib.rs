//! Gaming uses local launcher manifests and the shell's existing frame tracker.
mod art;
mod customize;
mod details;
pub mod history;
mod library;
mod library_ui;
pub mod profiles;
mod recap;
mod sample;
#[cfg(test)]
mod tests;

use history::Session;
use library::Game;
use pixo_core::store::{self, SaveQueue};
use pixo_kit::{capsule, circle_button, Cmd, Cx, MenuItem, Page, Theme, Tone};
use pixo_search::launcher::LauncherIndex;
use pixo_ui::{id, mix, pt, rect, rgb, stop, Color, Paint, Rect, Stroke, Ui};
use profiles::Profile;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{mpsc, Arc, OnceLock, RwLock},
    time::{Duration, Instant},
};

type Wake = Arc<dyn Fn() + Send + Sync>;
#[derive(Clone, Copy, PartialEq)]
pub enum Pick {
    Games,
    Folder,
    Json,
}
type Picker = fn(Pick) -> Result<Vec<PathBuf>, String>;
const SAVE: &str = "gaming-library.json";
#[derive(Default, Serialize, Deserialize, Clone)]
#[serde(default)]
struct Library {
    games: Vec<Game>,
    imports: Vec<Game>,
    pinned: HashSet<String>,
    hidden: HashSet<String>,
    profiles: HashMap<String, Profile>,
    award_files: HashMap<String, PathBuf>,
    league_tracking: HashSet<String>,
}
static INDEX: OnceLock<RwLock<Arc<Library>>> = OnceLock::new();
fn index() -> &'static RwLock<Arc<Library>> {
    INDEX.get_or_init(Default::default)
}
fn lookup<'a>(db: &'a Library, path: &str) -> Option<&'a Game> {
    db.games
        .iter()
        .filter(|g| library::matches_process(g, path))
        .max_by_key(|g| (g.store == "Manual", g.folder.len()))
}
// When anti-cheat hides the path, only associate an unambiguous installed game.
// This fallback is for stats only, never for starting companion apps.
fn tracked<'a>(db: &'a Library, path: &str) -> Option<&'a Game> {
    if path.contains(['\\', '/']) {
        return lookup(db, path);
    }
    let mut found = db.games.iter().filter(|g| {
        g.installed && library::match_binary(g).is_some_and(|file| file.eq_ignore_ascii_case(path))
    });
    let game = found.next()?;
    found.next().is_none().then_some(game)
}
pub fn league_enabled(id: &str) -> bool {
    index()
        .read()
        .is_ok_and(|db| db.league_tracking.contains(id))
}
pub fn identify(path: &str) -> Option<(String, String)> {
    let db = index().read().ok()?;
    tracked(&db, path).map(|g| (g.id.clone(), g.name.clone()))
}
pub fn profile(path: &str) -> Profile {
    let Ok(db) = index().read() else {
        return Profile::default();
    };
    if db.profiles.is_empty() {
        return Profile::default();
    }
    lookup(&db, path)
        .and_then(|g| db.profiles.get(&g.id))
        .cloned()
        .unwrap_or_default()
}
pub fn library_revision() -> usize {
    index()
        .read()
        .map(|db| Arc::as_ptr(&db) as usize)
        .unwrap_or_default()
}
pub fn has_profiles() -> bool {
    index().read().is_ok_and(|db| !db.profiles.is_empty())
}

impl Library {
    fn import(&mut self, games: Vec<Game>) {
        // A folder scan can resolve a previously uninstalled Steam entry or
        // refresh its paths after a move. A later account import must not
        // demote that installed game or lose its profile.
        let mut positions: HashMap<String, usize> = self
            .imports
            .iter()
            .enumerate()
            .map(|(i, g)| (g.id.clone(), i))
            .collect();
        let mut updated = HashSet::new();
        for g in games {
            self.hidden.remove(&g.id);
            if g.installed {
                updated.insert(g.id.clone());
            }
            if let Some(&i) = positions.get(&g.id) {
                if g.installed || !self.imports[i].installed {
                    self.imports[i] = g;
                }
            } else {
                positions.insert(g.id.clone(), self.imports.len());
                self.imports.push(g);
            }
        }
        let mut previous = self.games.clone();
        previous.retain(|g| !updated.contains(&g.id));
        self.rebuild(previous);
    }

    fn rebuild(&mut self, mut found: Vec<Game>) {
        let old: HashMap<_, _> = self.games.iter().map(|g| (g.id.as_str(), g)).collect();
        let mut seen = HashSet::new();
        found.extend(self.imports.iter().cloned());
        // Prefer the registered launch target when a folder scan finds its
        // standalone executable too. Manual shortcuts can share a directory.
        let mut folders = HashSet::new();
        found.retain(|g| {
            !g.id.is_empty()
                && seen.insert(g.id.clone())
                && (!g.installed
                    || g.store == "Manual"
                    || g.folder.is_empty()
                    || folders.insert(
                        g.folder
                            .replace('/', "\\")
                            .trim_end_matches('\\')
                            .to_lowercase(),
                    ))
        });
        for g in &mut found {
            if let Some(prev) = old.get(g.id.as_str()) {
                if prev.description.len() > g.description.len() {
                    g.description.clone_from(&prev.description)
                }
                if g.byline.is_empty() {
                    g.byline.clone_from(&prev.byline)
                }
                if g.cover.is_empty() {
                    g.cover.clone_from(&prev.cover)
                }
            }
        }
        self.games = found;
    }
}

#[derive(Default, PartialEq, Clone, Copy)]
enum View {
    #[default]
    Library,
    Details,
    Recap,
    Matches,
    Awards,
    Reset,
    Stats,
    Profile,
    Steam,
    Tracking,
    Sessions,
}
enum Event {
    Loaded(Library),
    Found(Vec<Game>),
    Imported(Vec<Game>),
    Info(Game),
    Awards(
        String,
        Option<PathBuf>,
        Result<library::awards::Awards, String>,
    ),
    Played,
    Cancelled,
}
#[derive(Default)]
pub struct Feed {
    pub reset: Option<history::Reset>,
    pub active: Option<(String, u32)>,
    pub live: Option<Option<Session>>,
    pub report: Option<Session>,
    pub react: bool,
}
pub type Shared = std::rc::Rc<std::cell::RefCell<Feed>>;

#[derive(Default)]
pub struct GamingPage {
    pub feed: Shared,
    db: Arc<Library>,
    writer: SaveQueue,
    wake: Option<Wake>,
    picker: Option<Picker>,
    launcher: Arc<OnceLock<LauncherIndex>>,
    worker: Option<mpsc::Receiver<Result<Event, String>>>,
    busy: &'static str,
    picking: bool,
    loaded: bool,
    scan: Option<Instant>,
    totals: HashMap<String, history::Playtime>,
    hist_rx: Option<mpsc::Receiver<history::Book>>,
    revision: Option<u64>,
    sessions: Vec<Session>,
    live: Option<Session>,
    report: Option<Session>,
    recap: recap::State,
    art: art::Cache,
    query: String,
    sort: usize,
    order: Vec<usize>,
    refilter: bool,
    view: View,
    selected: String,
    context: String,
    session: usize,
    metric: usize,
    steam_id: String,
    steam_key: String,
    feedback: Option<(String, Instant)>,
    demo: bool,
    hidden_only: bool,
    focus: bool,
    held: bool,
    volume_drag: Option<u8>,
    from_sessions: bool,
    from_matches: bool,
    companions: Vec<(String, String)>,
}
impl GamingPage {
    pub fn new(wake: Wake, launcher: Arc<OnceLock<LauncherIndex>>, picker: Picker) -> Self {
        let mut page = Self {
            wake: Some(wake),
            launcher,
            picker: Some(picker),
            ..Self::default()
        };
        page.run("Loading library", || {
            Ok(Event::Loaded(store::load(SAVE).unwrap_or_default()))
        });
        page
    }

    fn save(&mut self) {
        if self.demo {
            return;
        }
        *index().write().unwrap_or_else(|e| e.into_inner()) = self.db.clone();
        let data = self.db.clone();
        self.writer
            .replace_after(Duration::from_millis(250), move || {
                store::save(SAVE, &*data);
            });
        self.refilter = true;
    }
    fn flash(&mut self, s: impl Into<String>) {
        self.feedback = Some((s.into(), Instant::now() + Duration::from_secs(4)))
    }
    fn run(
        &mut self,
        label: &'static str,
        job: impl FnOnce() -> Result<Event, String> + Send + 'static,
    ) {
        if self.worker.is_some() {
            self.flash("Wait for the current task to finish");
            return;
        }
        let Some(wake) = self.wake.clone() else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        if std::thread::Builder::new()
            .name("gaming-library".into())
            .spawn(move || {
                let _ = tx.send(job());
                wake()
            })
            .is_ok()
        {
            self.busy = label;
            self.worker = Some(rx);
        } else {
            self.flash("Couldn’t start task. Try again.")
        }
    }
    fn refresh(&mut self) {
        if !self.loaded || self.worker.is_some() {
            return;
        }
        self.scan = Some(Instant::now());
        self.run("Finding games", || Ok(Event::Found(library::discover())));
    }
    fn history(&mut self) {
        let v = history::revision();
        if self.revision == Some(v) || self.hist_rx.is_some() {
            return;
        }
        let Some(wake) = self.wake.clone() else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        if std::thread::Builder::new()
            .name("gaming-history".into())
            .spawn(move || {
                let _ = tx.send(history::book());
                wake()
            })
            .is_ok()
        {
            self.revision = Some(v);
            self.hist_rx = Some(rx);
        }
    }
    fn poll(&mut self) {
        self.poll_reset();
        if let Some(res) = self.hist_rx.as_ref().map(|rx| rx.try_recv()) {
            match res {
                Ok(data) => {
                    self.sessions = data.sessions;
                    self.totals = data.totals;
                    self.refilter = true;
                    self.hist_rx = None
                }
                Err(mpsc::TryRecvError::Disconnected) => self.hist_rx = None,
                _ => {}
            }
        }
        let Some(res) = self.worker.as_ref().map(|rx| rx.try_recv()) else {
            return;
        };
        let result = match res {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err("Task stopped. Try again.".into()),
        };
        self.worker = None;
        self.picking = false;
        self.busy = "";
        match result {
            Ok(Event::Loaded(data)) => {
                self.loaded = true;
                self.db = Arc::new(data);
                self.refilter = true;
                *index().write().unwrap_or_else(|e| e.into_inner()) = self.db.clone();
                // First run populates the process index even for games started outside Pixo.
                if self.db.games.is_empty() {
                    self.refresh()
                }
            }
            Ok(Event::Found(data)) => {
                self.art.retry_missing();
                Arc::make_mut(&mut self.db).rebuild(data);
                self.save()
            }
            Ok(Event::Imported(games)) => {
                Arc::make_mut(&mut self.db).import(games);
                self.art.retry_missing();
                self.save();
                self.query.clear();
                self.hidden_only = false;
                self.sort = 0;
                self.view = View::Library;
                self.flash("Library updated");
            }
            Ok(Event::Info(g)) => {
                if let Some(item) = Arc::make_mut(&mut self.db)
                    .games
                    .iter_mut()
                    .find(|x| x.id == g.id)
                {
                    *item = g;
                    self.save()
                }
            }
            Ok(Event::Awards(key, link, data)) => {
                if let Some(path) = link.filter(|_| data.is_ok()) {
                    Arc::make_mut(&mut self.db)
                        .award_files
                        .insert(key.clone(), path);
                    self.save()
                }
                if self.view == View::Awards && self.selected == key {
                    self.recap.awards = Some(data)
                }
            }
            Ok(Event::Played) => {
                self.feed.borrow_mut().react = true;
                self.flash("Opened in launcher")
            }
            Ok(Event::Cancelled) => {}
            Err(e) => self.flash(e),
        }
    }
    fn pick(&mut self, kind: Pick) {
        let Some(pick) = self.picker else { return };
        if self.worker.is_some() {
            self.flash("Please wait for the scan");
            return;
        }
        self.run(
            if kind == Pick::Folder {
                "Scan folder"
            } else {
                "Select file"
            },
            move || {
                let paths = pick(kind)?;
                if paths.is_empty() {
                    return Ok(Event::Cancelled);
                }
                if kind == Pick::Json {
                    return library::import(&paths[0].to_string_lossy()).map(Event::Imported);
                }
                add_files(paths)
            },
        );
        self.picking = self.worker.is_some()
    }
    fn running(&self, g: &Game) -> bool {
        self.feed
            .borrow()
            .active
            .as_ref()
            .is_some_and(|(key, _)| key == &g.id)
    }
    fn play(&mut self, g: &Game) {
        let active = self
            .feed
            .borrow()
            .active
            .as_ref()
            .filter(|(key, _)| key == &g.id)
            .map(|(_, pid)| *pid);
        if let Some(pid) = active {
            if resume(pid) {
                self.feed.borrow_mut().react = true
            } else {
                self.flash("Game is running. Use Alt+Tab to switch.")
            }
            return;
        }
        let game = g.clone();
        self.run("Opening", move || {
            library::launch(&game).map(|_| Event::Played)
        });
    }
    fn toggle_pin(&mut self, key: &str) {
        let pins = &mut Arc::make_mut(&mut self.db).pinned;
        if !pins.remove(key) {
            pins.insert(key.into());
        }
        self.save();
    }
    fn select(&mut self, key: &str, view: View) {
        self.selected = key.to_owned();
        self.session = 0;
        self.metric = 0;
        self.from_sessions = self.view == View::Sessions;
        self.from_matches = false;
        self.view = view;
        self.focus = false;
        self.volume_drag = None;
    }
}
impl Page for GamingPage {
    fn shown(&mut self, _cx: &mut Cx) {
        self.poll();
        self.history();
        if self
            .scan
            .is_none_or(|t| t.elapsed() > Duration::from_secs(120))
        {
            self.refresh()
        }
    }
    fn picker_open(&self) -> bool {
        self.picking
    }
    fn hidden(&mut self) {
        if matches!(self.view, View::Awards | View::Reset) {
            self.view = View::Recap
        }
        self.recap.awards = None;
        self.recap.online = false;
        self.art = Default::default();
        self.volume_drag = None;
        self.focus = false;
        self.held = false;
        self.steam_id.clear();
        self.steam_key.clear();
    }
    fn background(&mut self, _: &mut pixo_core::settings::Settings) {
        self.poll()
    }
    fn release_graphics(&mut self) {
        self.art = Default::default()
    }
    fn drop_files(&mut self, files: Vec<PathBuf>, _: Option<String>) {
        self.run("Adding games", move || add_files(files))
    }
    fn open_section(&mut self, s: &str, _: &pixo_core::settings::Settings) {
        if s == "report" {
            let report = self.feed.borrow_mut().report.take();
            if let Some(session) = report {
                self.select(&session.id, View::Stats);
                self.report = Some(session)
            }
        }
    }
    fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        self.poll();
        self.history();
        self.art.pump(ui);
        if let Some(live) = self.feed.borrow_mut().live.take() {
            self.refilter |= self.live.as_ref().map(|s| &s.id) != live.as_ref().map(|s| &s.id);
            self.live = live;
        }
        let r = r.inset_xy(18., 0.);
        if cx.current && !cx.menu.is_open() && ui.take_key(pixo_ui::vk::ESCAPE, false, false) {
            if self.focus {
                ui.set_focus(0)
            } else if self.view != View::Library {
                self.view = View::Library
            } else if !self.query.is_empty() {
                self.query.clear();
                self.refilter = true
            } else {
                cx.cmds.push(Cmd::Close)
            }
        }
        self.focus = false;
        if self.view != View::Awards {
            self.recap.online = false;
            self.recap.awards = None;
        }
        if self.view != View::Steam && !self.recap.online {
            self.steam_key.clear();
        }
        if self.view != View::Profile {
            self.volume_drag = None;
        }
        match self.view {
            View::Library => self.library(ui, cx, r),
            View::Sessions => self.sessions_view(ui, cx, r),
            View::Recap
            | View::Matches
            | View::Awards
            | View::Reset
            | View::Details
            | View::Stats
            | View::Profile => self.details(ui, cx, r),
            View::Tracking | View::Steam => self.settings(ui, cx, r),
        }
        if cx.current {
            let hold = self.focus || self.picking;
            if hold != self.held {
                cx.cmds.push(Cmd::WantKeyboard(hold));
                cx.cmds.push(Cmd::HoldOpen(hold));
                self.held = hold
            }
        }
        if self
            .feedback
            .as_ref()
            .is_some_and(|f| f.1 <= Instant::now())
        {
            self.feedback = None
        }
        if let Some((msg, until)) = &self.feedback {
            let b = rect(r.x + 8., r.bottom() - 34., r.w - 16., 31.);
            ui.cv.fill_rrect(b, 8., cx.th.sheet.a(1.));
            ui.cv.text(
                msg,
                b.inset_xy(6., 0.),
                &cx.th.text(11.).wrap().max_lines(2).middle().center().trim(),
            );
            ui.wake_in(
                until
                    .saturating_duration_since(Instant::now())
                    .as_secs_f64(),
            );
        } else if !self.busy.is_empty() {
            let b = rect(r.center().x - 73., r.bottom() - 29., 146., 25.);
            ui.cv.fill_rrect(b, 7., cx.th.sheet.a(1.));
            ui.cv.text(self.busy, b, &cx.th.text(11.).middle().center());
        }
    }
}

/// Resume only a visible, unowned top-level window for the tracked game PID.
fn resume(pid: u32) -> bool {
    use windows::core::BOOL;
    use windows::Win32::{
        Foundation::{HWND, LPARAM},
        UI::WindowsAndMessaging::*,
    };
    struct Find {
        pid: u32,
        window: Option<HWND>,
    }
    unsafe extern "system" fn inspect(hwnd: HWND, arg: LPARAM) -> BOOL {
        let state = &mut *(arg.0 as *mut Find);
        let mut owner = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut owner));
        if owner == state.pid
            && IsWindowVisible(hwnd).as_bool()
            && GetWindow(hwnd, GW_OWNER).is_err()
        {
            state.window = Some(hwnd);
            return BOOL(0);
        }
        BOOL(1)
    }
    let mut state = Find { pid, window: None };
    // EnumWindows calls back synchronously. Recheck ownership before activating.
    unsafe {
        let _ = EnumWindows(Some(inspect), LPARAM(&mut state as *mut Find as isize));
        let Some(hwnd) = state.window else {
            return false;
        };
        let mut actual = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut actual));
        if actual != pid {
            return false;
        }
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindowAsync(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd).as_bool()
    }
}
fn add_files(paths: Vec<PathBuf>) -> Result<Event, String> {
    let mut games = Vec::new();
    let mut scanned = HashSet::new();
    for path in paths {
        if !matches!(path.components().next(), Some(std::path::Component::Prefix(prefix)) if matches!(prefix.kind(), std::path::Prefix::Disk(_)))
        {
            continue;
        }
        if path.is_dir() {
            if !scanned.insert(path.clone()) {
                continue;
            }
            if scanned.len() > 8 {
                return Err("Choose up to eight game folders at a time".into());
            }
            games.extend(library::scan_folder(&path));
        } else if let Some(g) = library::manual(&path.to_string_lossy()) {
            games.push(g);
        }
    }
    if games.is_empty() {
        Err(if scanned.is_empty() {
            "Choose a game, shortcut or games folder"
        } else {
            "No games found. Try adding the game EXE."
        }
        .into())
    } else {
        Ok(Event::Imported(games))
    }
}
