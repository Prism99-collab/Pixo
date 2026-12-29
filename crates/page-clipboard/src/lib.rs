//! Clipboard and Files. No shell reads or clipboard access in preview mode.
pub mod icons;
mod rows;
mod library;
use pixo_core::{loc::t, settings::Settings, Wake};
use pixo_kit::{circle_button, field, tab_segment, Cmd, Cx, Page};
use pixo_search::files::{FilesService, RecentFile};
use pixo_tools::{
    clipboard::{Clip, ClipOptions, ClipSnapshot, ClipboardHistory},
    shelf::{Shelf, ShelfEntry, ShelfItem},
    shelf_transfer,
};
use pixo_ui::{id, rect, vk, Rect, Ui};
use std::{
    path::PathBuf,
    sync::{
        mpsc::{self, Receiver},
        Arc,
    },
    thread,
};

#[test]
fn pending_refresh_discards_stale_recent_files() {
    let mut page = ClipboardPage::new(pixo_core::no_wake());
    let settings = Settings::default();
    let (tx, rx) = mpsc::channel();
    page.reading = Some(rx);
    page.load_recent(&settings);
    page.load_recent(&settings);
    assert!(page.refresh_pending);
    tx.send(vec![RecentFile::default()]).unwrap();
    page.poll_recent(&settings);
    assert!(page.recent.is_empty() && !page.refresh_pending && page.reading.is_none());
}

struct Live {
    history: Arc<ClipboardHistory>,
    shelf: Arc<Shelf>,
    options: ClipOptions,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum List {
    History,
    Shelf,
    Recent,
}
pub struct ClipboardPage {
    wake: Wake,
    preview: bool,
    live: Option<Live>,
    clips: Arc<ClipSnapshot>,
    shelf: Vec<ShelfEntry>,
    shelf_revision: u64,
    recent: Vec<RecentFile>,
    reading: Option<Receiver<Vec<RecentFile>>>,
    refresh_pending: bool,
    files: List,
    library: library::Library,
    icons: icons::Cache,
    query: String,
    searching: bool,
    typing: bool,
    copied: Option<(u64, f64)>,
    copying: Option<Receiver<(u64, bool)>>,
    dragged: Option<u64>,
    confirm: Option<(List, f64)>,
}
impl ClipboardPage {
    pub fn new(wake: Wake) -> Self {
        Self {
            wake,
            preview: false,
            live: None,
            clips: Arc::default(),
            shelf: vec![],
            shelf_revision: 0,
            recent: vec![],
            reading: None,
            refresh_pending: false,
            files: List::Shelf,
            library:Default::default(),
            icons: Default::default(),
            query: String::new(),
            searching: false,
            typing: false,
            copied: None,
            copying: None,
            dragged: None,
            confirm: None,
        }
    }
    pub fn sample() -> Self {
        let mut p = Self::new(pixo_core::no_wake());
        p.preview = true;
        let now = pixo_core::time::now_unix();
        let clips = [
            "Studio notes",
            "https://example.org/design",
            "Send the latest mockup",
            "Casablanca • Morocco",
            "Warm grey #928C82",
        ]
        .iter()
        .enumerate()
        .map(|(i, v)| Clip {
            id: i as u64 + 1,
            text: Some(v.to_string()),
            image: None,
            at: now - i as i64 * 1200,
            pinned: i == 0,
            favorite:i==0,
            collection:if i==0 {"Studio".into()}else{String::new()},
        })
        .collect();
        p.clips = Arc::new(ClipSnapshot {
            clips,
            ..Default::default()
        });
        for (name, n) in [
            ("Lookbook.pdf", 2890000),
            ("Soundtrack.wav", 9300000),
            ("Cover.png", 692300),
        ] {
            p.shelf.push(ShelfEntry {
                item: ShelfItem::file(name),
                name: name.into(),
                size: Some(n),
                known: true,
            });
            p.recent.push(RecentFile {
                path: name.into(),
                name: name.into(),
                modified: now - 800,
                size: n,
            });
        }
        p
    }
    pub fn shelf(&self) -> Option<Arc<Shelf>> {
        self.live.as_ref().map(|l| l.shelf.clone())
    }
    pub fn history(&self) -> Option<Arc<ClipboardHistory>> {
        self.live.as_ref().map(|l|l.history.clone())
    }
    pub fn configure(&mut self, s: &Settings) {
        if self.preview {
            return;
        }
        let options = ClipOptions::from_settings(s);
        if let Some(l) = &mut self.live {
            if options != l.options {
                l.options = options;
                l.history.set_options(options);
            }
        } else {
            self.live = Some(Live {
                history: Arc::new(ClipboardHistory::start(self.wake.clone(), options)),
                shelf: Arc::new(Shelf::load(self.wake.clone())),
                options,
            });
        }
    }
    fn look(&self) {
        if let Some(l) = &self.live {
            let shelf = l.shelf.clone();
            if !shelf.is_empty() {
                thread::spawn(move || shelf.look());
            }
        }
    }
    fn load_recent(&mut self, s: &Settings) {
        if self.preview {
            return;
        }
        // Reopening Recent or hiding several items while a slow folder is
        // being listed must not start overlapping copies of the same scan.
        if self.reading.is_some() {
            self.refresh_pending = true;
            return;
        }
        let hidden = s.recent_hidden.clone();
        let wake = self.wake.clone();
        let (tx, rx) = mpsc::channel();
        let task = thread::Builder::new().name("pixo-recent".into()).spawn(move || {
            let service = FilesService::new(pixo_core::no_wake());
            let items = service
                .recent((50 + hidden.len()).min(400))
                .into_iter()
                .filter(|item| !hidden.iter().any(|h| h.eq_ignore_ascii_case(&item.path)))
                .take(50)
                .collect();
            if tx.send(items).is_ok() {
                wake();
            }
        });
        if task.is_ok() { self.reading = Some(rx); }
    }

    fn poll_recent(&mut self, s: &Settings) {
        let Some(rx) = &self.reading else { return };
        let result = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => None,
            Ok(items) => Some(items),
        };
        self.reading = None;
        if std::mem::take(&mut self.refresh_pending) {
            // Discard superseded results so hidden items cannot reappear.
            if self.files == List::Recent { self.load_recent(s); }
        } else if let Some(items) = result {
            self.recent = items;
        }
    }

    fn hide(&mut self, cx: &mut Cx, paths: Vec<String>) {
        if !self.preview {
            hide_paths(&mut cx.settings.recent_hidden, &paths);
            cx.cmds.push(Cmd::SettingsChanged);
            self.load_recent(cx.settings);
        }
        self.recent.retain(|f| !paths.contains(&f.path));
    }
    fn keyboard(&mut self, cx: &mut Cx, on: bool) {
        if self.typing != on {
            self.typing = on;
            cx.cmds.push(Cmd::WantKeyboard(on));
            cx.cmds.push(Cmd::HoldOpen(on));
        }
    }
    fn header(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect, list: List, count: usize) {
        let th = cx.th;
        let button = |ui: &mut Ui, x: f32, key: &str, glyph: &str, label: &str| {
            let a = rect(x, r.y + 3., 23., 24.);
            let res = circle_button(ui, th, id(key), a, glyph, 11.5);
            ui.tip(&res, a, &t(label));
            res.clicked
        };
        if list == List::History {
            if self.searching {
                let edit = field(
                    ui,
                    th,
                    id("clips.filter"),
                    rect(r.x, r.y + 2., r.w - 51., 26.),
                    &mut self.query,
                    &t("Search"),
                );
                if edit.gained_focus {
                    self.keyboard(cx, true);
                }
                if edit.changed {
                    for key in ["clips.history", "clips.shelf", "clips.recent"] {
                        ui.st.scroll(id(key)).jump(0.);
                    }
                }
                if edit.submitted {
                    ui.set_focus(0);
                    self.keyboard(cx, false);
                }
            } else {
                ui.cv.text(
                    &self.library.title(),
                    rect(r.x + 6., r.y, r.w - 84., 30.),
                    &th.title(13.).middle().trim(),
                );
            }
            if !self.searching && button(ui,r.right()-74.,"clips.collections","\u{E8B7}","Collections and favorites"){
                self.open_library(ui,cx,None);
            }
            if button(
                ui,
                r.right() - 48.,
                "clips.search",
                if self.searching {
                    "\u{E711}"
                } else {
                    "\u{E721}"
                },
                "Search",
            ) || (cx.current && ui.take_key(70, true, false))
                || (self.searching && ui.take_key(vk::ESCAPE, false, false))
            {
                self.searching = !self.searching;
                self.query.clear();
                ui.set_focus(if self.searching {
                    id("clips.filter")
                } else {
                    0
                });
                self.keyboard(cx, self.searching);
            }
        } else {
            let name = if self.shelf.is_empty() {
                t("Shelf")
            } else {
                format!("{} · {}", t("Shelf"), self.shelf.len())
            };
            if let Some(n) = tab_segment(
                ui,
                th,
                id("clips.files"),
                rect(r.x, r.y + 2., r.w - 52., 26.),
                &[&name, &t("Recent")],
                usize::from(list == List::Recent),
            ) {
                self.files = if n == 1 { List::Recent } else { List::Shelf };
                self.confirm = None;
                if n == 1 {
                    self.load_recent(cx.settings);
                } else {
                    self.look();
                }
            }
            if list == List::Recent
                && button(
                    ui,
                    r.right() - 48.,
                    "clips.downloads",
                    "\u{E838}",
                    "Open Downloads",
                )
                && !self.preview
            {
                rows::open(&pixo_core::paths::downloads_dir().to_string_lossy(), false);
            }
        }
        if count == 0 || (list==List::History && self.library.filtered()) {
            return;
        }
        let armed = self
            .confirm
            .is_some_and(|(l, until)| l == list && until > ui.st.time);
        let hint = match list {
            List::History => "Clear (pinned items stay)",
            List::Recent => "Clear the Recent list (the files stay)",
            List::Shelf => "Clear the shelf",
        };
        if button(
            ui,
            r.right() - 23.,
            if list == List::History {
                "clips.clear"
            } else {
                "files.clear"
            },
            if armed { "\u{E73E}" } else { "\u{E74D}" },
            if armed { "Confirm" } else { hint },
        ) {
            if !armed {
                self.confirm = Some((list, ui.st.time + 3.));
                ui.wake_in(3.01);
                return;
            }
            self.confirm = None;
            ui.st.control_cue = Some("Clear");
            match list {
                List::History => {
                    if let Some(l) = &self.live {
                        l.history.clear();
                    } else {
                        Arc::make_mut(&mut self.clips).clips.retain(|c| c.pinned);
                    }
                }
                List::Shelf => {
                    if let Some(l) = &self.live {
                        l.shelf.clear();
                    }
                    self.shelf.clear();
                }
                List::Recent => self.hide(cx, self.recent.iter().map(|f| f.path.clone()).collect()),
            }
        }
    }
}
fn hide_paths(hidden: &mut Vec<String>, paths: &[String]) {
    for p in paths {
        if !hidden.iter().any(|s| s.eq_ignore_ascii_case(p)) {
            hidden.push(p.clone());
        }
    }
    hidden.drain(..hidden.len().saturating_sub(500));
}
impl Page for ClipboardPage {
    fn release_graphics(&mut self) {
        self.icons = Default::default();
    }

    fn shown(&mut self, cx: &mut Cx) {
        self.configure(cx.settings);
        if self.files == List::Recent {
            self.load_recent(cx.settings);
        } else {
            self.look();
        }
    }
    fn hidden(&mut self) {
        self.confirm = None;
        self.typing = false;
        self.library.editor=None;
        self.dragged = None;
        self.icons = Default::default();
    }
    fn background(&mut self, s: &mut Settings) {
        if self.live.is_some() {
            self.configure(s);
        }
    }
    fn drop_files(&mut self, files: Vec<PathBuf>, text: Option<String>) {
        let Some(l) = &self.live else { return };
        let mut items: Vec<_> = files
            .into_iter()
            .map(|p| ShelfItem::file(p.to_string_lossy().into_owned()))
            .collect();
        if items.is_empty() {
            if let Some(v) = text.filter(|v| !v.trim().is_empty()) {
                items.push(ShelfItem::text(v.chars().take(20000).collect::<String>()));
            }
        }
        if items.is_empty() {
            return;
        }
        l.shelf.add(&items);
        // An explicit drop should reveal the new item despite an old filter.
        self.searching = false;
        self.query.clear();
        self.files = List::Shelf;
        self.look();
    }
    fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        if cx.current && !self.searching && self.typing && self.library.editor.is_none() {
            ui.set_focus(0);
            self.keyboard(cx, false);
        }
        if let Some(l) = &self.live {
            self.clips = l.history.snapshot();
            if let Some(snapshot) = l.shelf.snapshot_if_changed(&mut self.shelf_revision) {
                self.shelf = snapshot.items;
            }
        }
        self.poll_recent(cx.settings);
        if let Some((key, ok)) = self.copying.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.copying = None;
            if ok {
                self.copied = Some((key, ui.st.time + 1.1));
                ui.wake_in(1.11);
            } else {
                cx.cmds.push(Cmd::Notice {
                    glyph: "!".into(),
                    title: t("Copy failed"),
                    sub: String::new(),
                });
            }
        }
        let r = r.margin(12., 0., 12., 4.);
        if self.library.editor.is_some(){self.library_panel(ui,cx,r);return;}
        ui.cv
            .fill_rect(rect(r.cx(), r.y + 6., 1., r.h - 16.), cx.th.line);
        let left = r.col(0, 2, 14.);
        let right = r.col(1, 2, 14.);
        self.header(ui, cx, left, List::History, self.clips.clips.len());
        self.header(
            ui,
            cx,
            right,
            self.files,
            if self.files == List::Recent {
                self.recent.len()
            } else {
                self.shelf.len()
            },
        );
        self.list(ui, cx, left.margin(0., 32., 0., 0.), List::History);
        self.list(ui, cx, right.margin(0., 32., 0., 0.), self.files);
    }
}
#[test]
fn hiding_is_case_insensitive_and_bounded() {
    let mut h: Vec<_> = (0..499).map(|i| i.to_string()).collect();
    hide_paths(&mut h, &["File".into(), "FILE".into(), "another".into()]);
    assert_eq!(h.len(), 500);
    assert_eq!(h[0], "1");
    assert_eq!(h.last().unwrap(), "another");
}

#[test]
fn reopen_keeps_filter_without_keyboard_or_pending_clear() {
    let mut p = ClipboardPage::sample();
    p.searching = true;
    p.query = "note".into();
    p.typing = true;
    p.confirm = Some((List::History, 10.));
    p.hidden();
    assert!(p.searching && p.query == "note");
    assert!(!p.typing && p.confirm.is_none());
}
