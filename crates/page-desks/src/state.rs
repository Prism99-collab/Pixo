use crate::{
    desktop::{self, Undo},
    icons::Icons,
    layout::{read_book, Arrangement, Book, Bounds, Counts, Layout, Slot, MAX_WINDOWS},
    shelf::Shelf,
};
use pixo_core::{
    loc::{fmt, tr},
    store, Wake,
};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

const FILE: &str = "desks.json";

#[test]
fn template_edits_are_reversible_and_confined_to_selected_windows_on_each_display() {
    let mut page = DesksPage::sample_editor();
    let original = page.choices[1].0.bounds;
    page.choices[2].0.screen = 1;
    page.arrange(Arrangement::Grid);
    assert_eq!(page.choices[0].0.bounds.w, 0.5);
    assert_eq!(page.choices[1].0.bounds.x, 0.5);
    assert!(page.choices[2].0.maximized);
    page.choices[1].1 = false;
    page.arrange(Arrangement::Main);
    assert!(page.choices[0].0.maximized);
    assert_eq!(page.choices[1].0.bounds, original);
    page.arrange(Arrangement::Current);
    assert!(!page.choices[0].0.maximized);
    assert_eq!(page.choices[0].0.bounds.w, 0.6);
    assert!(page.book[0]
        .as_ref()
        .unwrap()
        .slots
        .iter()
        .all(|s| s.screen == 0));
}

#[derive(PartialEq, Eq)]
pub(super) enum Screen {
    Home,
    Edit,
    Delete,
    Missing,
    Launch(usize),
}

enum ResultMsg {
    Loaded(Arc<Book>),
    Review(Vec<Slot>),
    Saved(Arc<Book>),
    Arranged(desktop::ResultInfo),
    Cleared(desktop::ResultInfo),
    Undone(usize),
}

pub struct DesksPage {
    wake: Wake,
    pending: Option<Receiver<Result<ResultMsg, &'static str>>>,
    pub(super) book: Arc<Book>,
    pub(super) shelf: Shelf,
    pub(super) displays: Vec<desktop::Screen>,
    pub(super) target: Option<desktop::Screen>,
    loaded: bool,
    pub(super) counts: Option<Counts>,
    count_job: Option<Receiver<Option<desktop::Snapshot>>>,
    count_again: bool,
    last_check: Option<std::time::Instant>,
    merge_undo: bool,
    queued: Option<usize>,
    pub(super) chat_desk: Option<String>,
    undo: Vec<Undo>,
    pub(super) selected: usize,
    pub(super) icons: Icons,
    pub(super) screen: Screen,
    pub(super) name: String,
    pub(super) style: bool,
    pub(super) profile: crate::layout::Profile,
    pub(super) color: String,
    pub(super) choices: Vec<(Slot, bool)>,
    original: Vec<(Bounds, bool)>,
    pub(super) arrangement: Arrangement,
    pub(super) missing: Vec<String>,
    pub(super) permission: Vec<String>,
    pub(super) cancel: Option<Arc<AtomicBool>>,
    pub(super) status: String,
    pub(super) demo: bool,
}

impl DesksPage {
    pub fn new(wake: Wake) -> Self {
        Self {
            wake,
            pending: None,
            book: Default::default(),
            shelf: Shelf::default(),
            displays: vec![],
            target: None,
            loaded: false,
            counts: None,
            count_job: None,
            count_again: false,
            last_check: None,
            merge_undo: false,
            queued: None,
            chat_desk: None,
            undo: vec![],
            selected: 0,
            icons: Default::default(),
            screen: Screen::Home,
            name: String::new(),
            style:false, profile:Default::default(), color:String::new(),
            choices: vec![],
            original: vec![],
            arrangement: Arrangement::Current,
            missing: vec![],
            permission: vec![],
            cancel: None,
            status: String::new(),
            demo: false,
        }
    }

    pub fn sample() -> Self {
        fn slot(app: &str, x: f32, y: f32, w: f32, h: f32) -> Slot {
            Slot {
                path: format!("{app}.exe"),
                class: "Sample".into(),
                screen: 0,
                bounds: Bounds { x, y, w, h },
                multiple: false,
                maximized: false,
                live: None,
                minimized: false,
            }
        }
        let mut s = Self::new(pixo_core::no_wake());
        s.demo = true;
        s.loaded = true;
        let mut book = Book::default();
        let samples = [
            Some(Layout {
                profile: Default::default(),
                name: "Code".into(),
                slots: vec![
                    slot("Code", 0., 0., 0.6, 1.),
                    slot("Browser", 0.6, 0., 0.4, 0.6),
                    slot("Terminal", 0.6, 0.6, 0.4, 0.4),
                ],
            }),
            Some(Layout {
                profile: Default::default(),
                name: "Writing".into(),
                slots: vec![
                    slot("Notes", 0., 0., 0.54, 1.),
                    slot("Files", 0.54, 0., 0.46, 1.),
                ],
            }),
            Some(Layout {
                profile: Default::default(),
                name: "Research".into(),
                slots: vec![slot("Browser", 0., 0., 1., 1.)],
            }),
            Some(Layout {
                profile: Default::default(),
                name: "Inbox".into(),
                slots: vec![
                    slot("Mail", 0., 0., 0.62, 1.),
                    slot("Notes", 0.62, 0., 0.38, 1.),
                ],
            }),
            Some(Layout {
                profile: Default::default(),
                name: "Review".into(),
                slots: vec![slot("Files", 0., 0., 1., 1.)],
            }),
        ];
        let mut counts = Counts::default();
        for (index, (desk, open)) in samples.into_iter().zip([3, 1, 1, 0, 1]).enumerate() {
            counts[index].open = open;
            book[index] = desk;
        }
        s.book = Arc::new(book);
        s.counts = Some(counts);
        s
    }

    pub fn sample_editor() -> Self {
        let mut demo = Self::sample();
        demo.edit(0);
        demo
    }

    pub fn sample_profile() -> Self {
        let mut demo=Self::sample_editor();
        demo.style=true;
        demo.color="#3871F0".into();
        demo
    }

    pub fn sample_empty() -> Self {
        let mut demo = Self::sample();
        demo.book = Default::default();
        demo
    }

    pub(super) fn busy(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn refresh_if_stale(&mut self) {
        if self.count_job.is_none() && self.last_check.is_none_or(|t| t.elapsed().as_secs() >= 5) {
            self.refresh();
        }
    }

    // A separate one-shot lookup keeps the page clickable while it refreshes.
    // If a layout changes during the lookup, discard stale counts.
    pub(super) fn refresh(&mut self) {
        if self.demo {
            return;
        }
        if !self.loaded {
            self.load();
            return;
        }
        if self.count_job.is_some() {
            self.count_again = true;
            return;
        }
        if self.book.iter().all(Option::is_none) {
            self.counts = None;
            return;
        }
        let book = self.book.clone();
        let (tx, rx) = channel();
        let wake = self.wake.clone();
        if std::thread::Builder::new()
            .name("pixo-desk-count".into())
            .spawn(move || {
                let _ = tx.send(desktop::open_counts(&book));
                wake();
            })
            .is_ok()
        {
            self.count_job = Some(rx);
            self.last_check = Some(std::time::Instant::now());
        }
    }
    pub(super) fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub(super) fn clear_screen(&mut self) {
        if self.busy() || self.demo || self.screen != Screen::Home {
            return;
        }
        let target = self.target.clone();
        self.merge_undo = false;
        self.run("Minimizing…", move || {
            desktop::clear(target.as_ref()).map(ResultMsg::Cleared)
        });
    }
    pub(super) fn stop_waiting(&mut self) {
        if let Some(flag) = &self.cancel {
            flag.store(true, Ordering::Relaxed);
        }
    }

    fn run(
        &mut self,
        status: &str,
        job: impl FnOnce() -> Result<ResultMsg, &'static str> + Send + 'static,
    ) {
        if self.busy() || self.demo {
            return;
        }
        let (tx, rx) = channel();
        let wake = self.wake.clone();
        if std::thread::Builder::new()
            .name("pixo-desks".into())
            .spawn(move || {
                let _ = tx.send(job());
                wake();
            })
            .is_err()
        {
            self.status = "Couldn’t start. Please try again.".into();
            return;
        }
        self.status = status.into();
        self.pending = Some(rx);
    }

    pub(super) fn load(&mut self) {
        if self.loaded || self.busy() {
            return;
        }
        self.run("Reading layouts…", || {
            let book = match store::load::<Vec<Option<Layout>>>(FILE).and_then(read_book) {
                Some(b) => b,
                None if !pixo_core::paths::data(FILE).exists() => Book::default(),
                _ => return Err("Couldn’t read saved layouts. Your file is untouched."),
            };
            Ok(ResultMsg::Loaded(Arc::new(book)))
        })
    }

    pub(super) fn home(&mut self) {
        self.screen = Screen::Home;
        self.style=false;
        self.choices.clear();
        self.original.clear();
        self.arrangement = Arrangement::Current;
        self.name.clear();
        self.status.clear();
    }

    pub(super) fn restore_named(&mut self, name: &str) {
        if !self.loaded {
            self.queued = None;
            self.chat_desk = Some(name.to_owned());
            self.load();
            return;
        }
        let selected = desk_index(&self.book, name);
        match selected {
            Some(i) if !self.busy() => self.request_restore(i),
            Some(_) => self.status = "Wait for the current layout to finish.".into(),
            None => self.status = "Choose a saved desk or use its number.".into(),
        }
    }

    pub(super) fn request_restore(&mut self, n: usize) {
        self.restore(n, None);
    }

    fn restore(&mut self, n: usize, approved: Option<String>) {
        if n >= self.book.len() {
            return;
        }
        if !self.loaded {
            self.chat_desk = None;
            self.queued = Some(n);
            self.load();
            return;
        }
        if self.busy() || self.demo {
            return;
        }
        if self.screen == Screen::Edit || self.screen == Screen::Delete {
            self.status = "Finish editing this layout first.".into();
            return;
        }
        self.merge_undo &= self.screen == Screen::Missing && self.selected == n;
        self.home();
        self.selected = n;
        if let Some(d) = self.book[n].clone() {
            self.shelf.reveal(&self.book, n);
            let target = self.target.clone();
            let flag = Arc::new(AtomicBool::new(false));
            let worker = flag.clone();
            let consent = approved.map(|path| (path, self.book.clone(), self.permission.clone()));
            self.run("Opening and arranging apps…", move || {
                let approval = consent.as_ref().map(|(path, book, pending)| {
                    crate::launch::remember(book, Some(path));
                    (path.as_str(), pending.as_slice())
                });
                desktop::restore(&d, target.as_ref(), approval, &worker).map(ResultMsg::Arranged)
            });
            if self.busy() {
                self.cancel = Some(flag);
            }
        } else {
            self.status = fmt("Layout {0} is empty. Use + to add a layout.", &[&(n + 1)]);
        }
    }

    fn remember_positions(&mut self) {
        self.original = self
            .choices
            .iter()
            .map(|(s, _)| (s.bounds, s.maximized))
            .collect();
        self.arrange(self.arrangement);
    }

    // Recalculate only after changing a selection or template. No OS window
    // operations happen here. Save persists exactly what the editor shows.
    pub(super) fn arrange(&mut self, mode: Arrangement) {
        self.arrangement = mode;
        let mut screens = std::collections::BTreeMap::new();
        for (slot, _) in self.choices.iter().filter(|(_, on)| *on) {
            screens.entry(slot.screen).or_insert((0, 0)).0 += 1;
        }
        for ((slot, on), &original) in self.choices.iter_mut().zip(&self.original) {
            if !*on || mode == Arrangement::Current {
                (slot.bounds, slot.maximized) = original;
            } else if let Some((count, index)) = screens.get_mut(&slot.screen) {
                slot.bounds = mode.placement(*index, *count);
                slot.maximized = *count == 1;
                *index += 1;
            }
        }
    }

    pub(super) fn capture(&mut self, n: usize) {
        if !self.loaded || self.demo || self.busy() {
            return;
        }
        self.selected = n;
        self.run("Finding windows…", || {
            desktop::capture().map(ResultMsg::Review)
        })
    }

    pub(super) fn edit(&mut self, n: usize) {
        if let Some(layout) = &self.book[n] {
            self.status.clear();
            self.selected = n;
            self.screen = Screen::Edit;
            self.choices = layout.slots.iter().cloned().map(|s| (s, true)).collect();
            self.name = layout.name.clone();
            self.profile=layout.profile;
            self.style=false;
            self.arrangement = Arrangement::Current;
            self.remember_positions();
        }
    }

    pub(super) fn persist(&mut self, delete: bool) {
        if !self.loaded {
            return;
        }
        let mut book = (*self.book).clone();
        if delete {
            book[self.selected] = None;
        } else {
            let layout = Layout {
                profile: self.profile,
                name: self.name.trim().to_string(),
                slots: self
                    .choices
                    .iter()
                    .filter(|s| s.1)
                    .map(|s| s.0.clone())
                    .collect(),
            };
            if !layout.valid() {
                self.status = "Choose a name and 1–24 windows.".into();
                return;
            }
            book[self.selected] = Some(layout);
        }
        self.run("Saving…", move || {
            if !store::save(FILE, &book) {
                return Err("Couldn’t save. Your previous layout is safe.");
            }
            if delete {
                store::delete_backup(&pixo_core::paths::data(FILE));
            }
            crate::launch::remember(&book, None);
            Ok(ResultMsg::Saved(Arc::new(book)))
        });
    }

    pub(super) fn revert(&mut self) {
        if self.undo.is_empty() {
            return;
        }
        let list = self.undo.clone();
        self.run("Undoing…", move || {
            desktop::undo(&list).map(ResultMsg::Undone)
        })
    }

    pub(super) fn launch(&mut self, index: usize) {
        let Some(path) = self.missing.get(index).cloned() else {
            return;
        };
        if self.permission.contains(&path) {
            self.screen = Screen::Missing;
            self.restore(self.selected, Some(path));
        }
    }

    pub(super) fn finish(&mut self) {
        if let Some(rx) = &self.count_job {
            let res = rx.try_recv();
            if !matches!(res, Err(TryRecvError::Empty)) {
                self.count_job = None;
                if std::mem::take(&mut self.count_again) {
                    self.refresh();
                } else {
                    self.counts = res.ok().flatten().map(|snapshot| {
                        self.icons.live = snapshot.live;
                        snapshot.counts
                    });
                }
            }
        }
        let Some(rx) = &self.pending else {
            return;
        };
        let result = match rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err("The operation stopped. Try again."),
            Ok(r) => r,
        };
        self.pending = None;
        let cancelled = self
            .cancel
            .take()
            .is_some_and(|f| f.load(Ordering::Relaxed));
        self.status.clear();
        match result {
            Err(e) => {
                self.queued = None;
                self.chat_desk = None;
                if self.screen == Screen::Delete {
                    self.screen = Screen::Edit;
                }
                self.status = e.into();
            }
            Ok(ResultMsg::Loaded(b)) => {
                self.loaded = true;
                self.book = b;
                if let Some(name) = self.chat_desk.take() {
                    self.restore_named(&name);
                } else if let Some(i) = self.queued.take() {
                    self.request_restore(i);
                } else {
                    self.refresh();
                }
            }
            Ok(ResultMsg::Review(windows)) => {
                if self.screen != Screen::Edit {
                    self.style=false;
                    self.profile=self.book[self.selected].as_ref().map(|l| l.profile).unwrap_or_default();
                    self.name = self.book[self.selected]
                        .as_ref()
                        .map(|x| x.name.clone())
                        .unwrap_or_else(|| format!("Desk {}", self.selected + 1));
                }
                self.choices = windows
                    .into_iter()
                    .enumerate()
                    .map(|(i, s)| {
                        let selected = i < MAX_WINDOWS && !s.minimized;
                        (s, selected)
                    })
                    .collect();
                self.remember_positions();
                self.screen = Screen::Edit;
            }
            Ok(ResultMsg::Saved(b)) => {
                self.book = b;
                self.shelf.reveal(&self.book, self.selected);
                self.counts = None;
                self.refresh();
                self.home();
                self.missing.clear();
                self.icons = Default::default();
                self.status = if self.book[self.selected].is_some() {
                    "Layout saved."
                } else {
                    "Layout removed."
                }
                .into();
            }
            Ok(ResultMsg::Undone(count)) => {
                self.refresh();
                let total = self.undo.len();
                self.undo.clear();
                self.home();
                self.status = format!("Undo applied to {count} of {total} windows.");
            }
            Ok(ResultMsg::Cleared(info)) => {
                if info.minimized > 0 {
                    self.undo = info.undo;
                    self.status = fmt("{0} minimized", &[&info.minimized]);
                } else {
                    self.status = "No windows to minimize".into();
                }
                if info.skipped > 0 {
                    self.status
                        .push_str(&format!(" · {}", fmt("{0} skipped", &[&info.skipped])));
                }
            }
            Ok(ResultMsg::Arranged(info)) => {
                self.refresh();
                let n = info.placed;
                if self.merge_undo {
                    for u in info.undo {
                        if !self.undo.iter().any(|old| old.same_window(&u)) {
                            self.undo.push(u);
                        }
                    }
                } else if n > 0 {
                    self.undo = info.undo;
                }
                // Retry continues only this attempt. An empty first restore
                // must never make a later Undo move an unrelated desk.
                self.merge_undo = !info.missing.is_empty() && (n > 0 || self.merge_undo);
                self.status = fmt("{0} placed", &[&n]);
                if info.minimized > 0 {
                    self.status
                        .push_str(&format!(" · {}", fmt("{0} minimized", &[&info.minimized])));
                }
                if info.skipped > 0 {
                    self.status
                        .push_str(&format!(" · {}", fmt("{0} skipped", &[&info.skipped])));
                }
                if info.remapped {
                    self.status.push_str(" · ");
                    self.status.push_str(tr("Adjusted to your displays"));
                }
                self.missing = info.missing;
                self.permission = info.permission;
                if cancelled {
                    self.status = "Stopped".into();
                } else if !self.missing.is_empty() {
                    self.screen = Screen::Missing;
                } else if info.skipped > 0 {
                    self.status.push_str(" · ");
                    self.status.push_str(tr("Check duplicate or busy apps"));
                }
            }
        }
    }

    pub(super) fn receive_icons(&mut self, ui: &pixo_ui::Ui) {
        self.icons.receive(ui);
    }
    pub(super) fn request_icons(&mut self) {
        if !self.demo {
            self.icons.request(&self.wake);
        }
    }
}

// Resolve against the live book. Never guess between similarly named layouts.
fn desk_index(book: &Book, name: &str) -> Option<usize> {
    let key = name.trim().to_lowercase();
    if key.is_empty() { return None; }
    if let Ok(n) = key.parse::<usize>() {
        let index = n.checked_sub(1)?;
        return book.get(index)?.as_ref().map(|_| index);
    }
    let mut hits = book.iter().enumerate().filter(|(_, d)| {
        d.as_ref().is_some_and(|d| d.name.trim().to_lowercase() == key)
    });
    let (index, _) = hits.next()?;
    hits.next().is_none().then_some(index)
}

#[test]
fn chat_desks_resolve_only_exact_names_or_saved_numbers() {
    let mut book = Book::default();
    book[19] = Some(Layout { profile:Default::default(), name: "Editing".into(), slots: vec![] });
    assert_eq!(desk_index(&book, "EDITING"), Some(19));
    assert_eq!(desk_index(&book, "20"), Some(19));
    for name in ["", "edit", "1", "0", "21"] { assert_eq!(desk_index(&book, name), None); }
    book[2] = book[19].clone();
    assert_eq!(desk_index(&book, "editing"), None);
}
