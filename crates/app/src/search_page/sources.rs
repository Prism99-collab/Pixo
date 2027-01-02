//! Local-only sources. Results are never fed to chat or learned as search history.
use super::*;
use pixo_core::settings::Settings;
use pixo_notify::calls::{visible_windows, Win};
use pixo_search::{engine::SearchPlan, launcher::Kind, win_search::WindowsSearch};
use pixo_tools::{
    clipboard::{looks_like_secret, ClipSnapshot, ClipboardHistory},
    shelf::Shelf,
};
type Row = (String, String, Action);

#[derive(Default)]
pub(super) struct Sources {
    history: Option<Arc<ClipboardHistory>>,
    shelf: Option<Arc<Shelf>>,
    windows: Vec<Win>,
    scan: Option<std::sync::mpsc::Receiver<Vec<Win>>>,
    refresh: Option<Wake>,
    documents: Option<WindowsSearch>,
    asked: Option<(String, bool, bool)>,
    cache: Option<(String, Arc<ClipSnapshot>, Vec<Row>)>,
}
impl SearchPage {
    pub fn sources(&mut self, history: Option<Arc<ClipboardHistory>>, shelf: Option<Arc<Shelf>>) {
        self.sources.history = history;
        self.sources.shelf = shelf;
    }
}

fn contains(text: &str, words: &[&str]) -> bool {
    let lower = text.to_lowercase();
    words.iter().all(|w| lower.contains(w))
}
fn label(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(90)
        .collect()
}
impl Sources {
    pub(super) fn enter(&mut self, s: &Settings, wake: Wake, search: bool) {
        self.leave();
        if !search || pixo_core::paths::is_test_copy() {
            return;
        }
        if s.search_whole_pc {
            self.documents = Some(WindowsSearch::new(wake.clone()));
        }
        if s.search_windows {
            self.refresh = Some(wake);
            self.poll_windows();
        }
    }

    // Enumerating windows opens a process handle per app. Never make the
    // first frame of a swipe wait for that, or queue a scan per reversal.
    pub(super) fn poll_windows(&mut self) {
        if let Some(scan) = &self.scan {
            match scan.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => return,
                Ok(list) if self.refresh.is_none() => self.windows = list,
                _ => {} // A new visit needs a new snapshot.
            }
            self.scan = None;
        }
        let Some(wake) = self.refresh.take() else { return };
        let (tx, rx) = std::sync::mpsc::channel();
        if std::thread::Builder::new().name("Search windows".into()).spawn(move || {
            let list = visible_windows().into_iter()
                .filter(|w| !w.title.trim().is_empty() && w.title != "Program Manager" && w.area > 0)
                .collect();
            if tx.send(list).is_ok() { wake(); }
        }).is_ok() {
            self.scan = Some(rx);
        }
    }

    pub(super) fn scanning_windows(&self) -> bool {
        self.scan.is_some() || self.refresh.is_some()
    }

    pub(super) fn leave(&mut self) {
        self.refresh = None;
        self.documents = None;
        self.windows.clear();
        self.asked = None;
        self.cache = None;
    }
    pub(super) fn recopy(&self, id: u64) -> bool {
        self.history.as_ref().is_some_and(|h| h.copy_again(id))
    }
    pub(super) fn append(
        &mut self,
        rows: &mut Vec<Row>,
        plan: &SearchPlan,
        s: &Settings,
        ready: bool,
        leading: usize,
    ) {
        let q = plan.terms.trim();
        if q.is_empty() || !plan.intents.is_empty() || plan.fact.is_some() {
            return;
        }
        if plan.filter.is_none() {
            let lower = q.to_lowercase();
            let words: Vec<_> = lower.split_whitespace().collect();
            if s.search_windows {
                let pos = rows.len().min(1.max(leading));
                let hits = self
                    .windows
                    .iter()
                    .filter(|win| {
                        let app = std::path::Path::new(&win.path)
                            .file_stem()
                            .unwrap_or_default()
                            .to_string_lossy();
                        contains(&win.title, &words) || contains(&app, &words)
                    })
                    .map(|win| {
                        (
                            win.title.clone(),
                            t("Window"),
                            Action::Window(win.hwnd, win.pid),
                        )
                    });
                rows.splice(pos..pos, hits);
            }
            if s.search_clipboard {
                if let Some(snapshot) = self.history.as_ref().map(|h| h.snapshot()) {
                    if self
                        .cache
                        .as_ref()
                        .is_none_or(|(term, old, _)| term != q || !Arc::ptr_eq(old, &snapshot))
                    {
                        let mut hits = vec![];
                        for clip in &snapshot.clips {
                            let Some(text) = &clip.text else { continue };
                            if contains(text, &words) && !looks_like_secret(text) {
                                hits.push((
                                    label(text),
                                    t(if clip.pinned { "Pinned" } else { "Copied" }),
                                    Action::Clip(clip.id),
                                ));
                            }
                        }
                        if let Some(shelf) = &self.shelf {
                            for entry in shelf.snapshot().items {
                                let item = entry.item;
                                if let Some(text) = item.text {
                                    if contains(&text, &words) && !looks_like_secret(&text) {
                                        hits.push((label(&text), t("Shelf"), Action::Copy(text)));
                                    }
                                } else if let Some(path) =
                                    item.path.filter(|_| contains(&entry.name, &words))
                                {
                                    hits.push((
                                        entry.name.clone(),
                                        t("Shelf"),
                                        Action::Open(Entry::new(
                                            entry.name,
                                            path,
                                            Kind::File,
                                            None,
                                        )),
                                    ));
                                }
                            }
                        }
                        self.cache = Some((q.into(), snapshot, hits));
                    }
                    if let Some((_, _, hits)) = &self.cache {
                        let pos = rows.len().min(3.max(leading));
                        rows.splice(pos..pos, hits.iter().cloned());
                    }
                }
            }
        }
        if !s.search_whole_pc
            || (ready && !s.search_inside_files)
            || q.chars().count() < 2
            || plan.filter.as_ref().is_some_and(|f| f.downloads)
        {
            return;
        }
        let Some(ws) = self.documents.as_ref().filter(|w| w.available()) else {
            return;
        };
        if self.asked.as_ref().is_none_or(|(term, inside, names)| {
            term != q || *inside != s.search_inside_files || *names == ready
        }) {
            ws.set_inside(s.search_inside_files);
            ws.set_names_too(!ready);
            ws.query(q);
            self.asked = Some((q.into(), s.search_inside_files, !ready));
        }
        let (term, items) = ws.results();
        if term != q {
            return;
        }
        for item in items.iter() {
            if (item.by_content&&!s.search_inside_files)||plan.filter.as_ref().is_some_and(|f|item.size<f.min_size||!f.allows(&item.name,item.folder,item.modified))
                ||rows.iter().any(|(_,_,a)|matches!(a,Action::Open(e) if e.target.eq_ignore_ascii_case(&item.path))){continue}
            let kind = if item.folder {
                Kind::Folder
            } else {
                Kind::File
            };
            rows.push((
                item.name.clone(),
                t(if item.by_content {
                    "Contents"
                } else {
                    kind.name()
                }),
                Action::Open(Entry::new(&item.name, &item.path, kind, None)),
            ));
        }
    }
}
pub(super) fn activate(handle: isize, expected: u32) -> bool {
    use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};
    let hwnd = HWND(handle as _);
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid != expected || !IsWindowVisible(hwnd).as_bool() {
            return false;
        }
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindowAsync(hwnd, SW_RESTORE);
        }
        SetForegroundWindow(hwnd).as_bool()
    }
}

#[test]
fn window_scan_does_not_block_search_or_replace_a_live_snapshot_early() {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut sources = Sources { scan: Some(rx), ..Default::default() };
    sources.poll_windows();
    assert!(sources.scan.is_some() && sources.windows.is_empty());
    tx.send(vec![Win { title: "Editor".into(), ..Default::default() }]).unwrap();
    sources.poll_windows();
    assert!(sources.scan.is_none());
    assert_eq!(sources.windows[0].title, "Editor");
    sources.leave();
    assert!(sources.windows.is_empty());
}

#[test]
fn windows_match_title_or_executable_and_respect_the_switch() {
    let mut sources = Sources::default();
    for i in 1..=2 {
        sources.windows.push(Win {
            hwnd: i,
            pid: i as u32,
            path: "Editor.exe".into(),
            title: format!("Sample document {i}"),
            ..Default::default()
        });
    }
    let mut s = Settings::default();
    s.search_windows = true;
    for (q, expected) in [
        ("Editor", 2),
        ("sample doc", 2),
        ("document 2", 1),
        ("other", 0),
    ] {
        let plan = SearchPlan {
            terms: q.into(),
            ..Default::default()
        };
        let mut rows = vec![];
        sources.append(&mut rows, &plan, &s, true, 0);
        assert_eq!(rows.len(), expected);
    }
    let mut rows = vec![];
    let plan = SearchPlan {
        terms: "Editor".into(),
        ..Default::default()
    };
    s.search_windows = false;
    sources.append(&mut rows, &plan, &s, true, 0);
    assert!(rows.is_empty());
    sources.leave();
    assert!(sources.windows.is_empty());
}
