//! Local Toolbox. Each new input gets a separate reply channel, so stale workers
//! cannot replace the current preview or send an old result to the clipboard.
mod options;
mod pdf_preview;
mod view;
mod windows_io;
use pixo_core::{settings::Settings, Wake};
use pixo_kit::{Cmd, Cx, Page};
use pixo_search::icons;
use pixo_tools::{
    new_cancel,
    toolbox::{self as tb, Act, Done, Job, Kind, Progress, Recent, ToolboxError, ToolboxOptions},
    Cancel,
};
use pixo_ui::{Rect, Ui};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::Ordering,
        mpsc::{self, Receiver, TryRecvError},
        Arc,
    },
};

#[derive(Default)]
struct Selection {
    copied: Option<Arc<tb::CopiedPicture>>,
    files: Vec<PathBuf>,
    text: Option<String>,
}
struct Item {
    source: Selection,
    name: String,
    meta: String,
    kind: Kind,
    acts: Vec<Act>,
    preview: Option<Arc<icons::Icon>>,
}
impl Item {
    fn inspect(mut source: Selection) -> Result<Self, String> {
        let mut seen = std::collections::HashSet::new();
        source.files.retain(|path| seen.insert(path.clone()));
        if source.files.len() > 200 {
            return Err("Choose up to 200 files at a time".into());
        }
        if let Some(missing) = source.files.iter().find(|path| !path.exists()) {
            return Err(format!("File unavailable: {}", missing.display()));
        }
        if !source.files.is_empty() {
            source.text = None;
        }
        if source.files.is_empty() && source.text.as_deref().is_none_or(|s| s.trim().is_empty()) {
            return Err("No files found".into());
        }
        let files = &source.files;
        let text = source.text.as_deref();
        let (name, meta) = tb::describe(files, text);
        let kind = if files.is_empty() {
            Kind::Text
        } else {
            tb::kind_of_all(files)
        };
        let acts = tb::acts_for(files, text, true);
        let preview = files.first().and_then(|path| {
            let p = path.to_string_lossy();
            icons::shell_thumb(&p, 256)
                .or_else(|| {
                    if tb::kind_of_all(std::slice::from_ref(path)) == Kind::Pdf {
                        pdf_preview::first_page(path).ok()
                    } else {
                        None
                    }
                })
                .map(Arc::new)
                .or_else(|| icons::for_file(&p))
        });
        Ok(Self {
            source,
            name,
            meta,
            kind,
            acts,
            preview,
        })
    }
}
enum Reply {
    Folder(Option<String>),
    Loaded(Result<Option<Item>, String>),
    Progress(Progress),
    NeedsFfmpeg(Act, Option<&'static str>),
    Finished(Result<Done, ToolboxError>),
}

pub struct ToolboxPage {
    wake: Wake,
    sample: bool,
    item: Option<Item>,
    image: Option<pixo_ui::Image>,
    choice: Option<Act>,
    pending_ffmpeg: Option<(Act, Option<&'static str>)>,
    recent: Vec<Recent>,
    recent_check: Option<Receiver<Vec<String>>>,
    initialized: bool,
    rx: Option<Receiver<Reply>>,
    cancel: Cancel,
    progress: Progress,
    label: String,
    error: Option<String>,
    done: Option<Done>,
    dialog: bool,
    drag: bool,
    reset_scroll: bool,
    tab: Option<usize>,
}
impl ToolboxPage {
    pub fn new(wake: Wake) -> Self {
        Self {
            wake,
            sample: false,
            item: None,
            image: None,
            choice: None,
            pending_ffmpeg: None,
            recent: vec![],
            recent_check: None,
            initialized: false,
            rx: None,
            cancel: new_cancel(),
            progress: Default::default(),
            label: String::new(),
            error: None,
            done: None,
            dialog: false,
            drag: false,
            reset_scroll: true,
            tab: None,
        }
    }
    pub fn sample_empty() -> Self {
        let mut page = Self::new(pixo_core::no_wake());
        page.sample = true;
        page.initialized = true;
        page
    }
    pub fn sample_options(tab: usize) -> Self {
        let mut p = Self::sample_empty();
        p.tab = Some(tab.min(2));
        p
    }
    pub fn sample_files(names: &[&str]) -> Self {
        let mut page = Self::sample_empty();
        let files: Vec<_> = names.iter().map(PathBuf::from).collect();
        page.item = Some(Item {
            kind: tb::kind_of_all(&files),
            acts: tb::acts_for(&files, None, true),
            name: if names.len() == 1 {
                names[0].into()
            } else {
                format!("{} files", names.len())
            },
            meta: "2.8 MB".into(),
            preview: None,
            source: Selection {
                files,
                ..Default::default()
            },
        });
        page
    }
    pub fn sample() -> Self {
        let mut p = Self::new(pixo_core::no_wake());
        p.sample = true;
        p.initialized = true;
        p.item = Item::inspect(Selection {
            copied: None,
            files: vec![],
            text: Some("{\n  \"project\": \"Pixo\",\n  \"version\": 3,\n  \"tools\": 24\n}".into()),
        })
        .ok();
        p
    }
    fn reset(&mut self) {
        self.cancel.store(true, Ordering::Release);
        self.rx = None;
        self.cancel = new_cancel();
        self.done = None;
        self.error = None;
        self.choice = None;
        self.pending_ffmpeg = None;
        self.progress = Progress::default();
        self.label.clear();
    }
    fn choose(&mut self, cx: &mut Cx, kind: Kind) {
        if self.sample || self.rx.is_some() {
            return;
        }
        cx.cmds.push(Cmd::HoldOpen(true));
        self.dialog = true;
        self.load(move || windows_io::pick(kind));
    }
    fn load(
        &mut self,
        source: impl FnOnce() -> Result<Option<Selection>, String> + Send + 'static,
    ) {
        if self.sample {
            return;
        }
        self.reset();
        self.label = "Reading…".into();
        let wake = self.wake.clone();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        std::thread::spawn(move || {
            pixo_ui::win::init_com();
            let reply = source().and_then(|s| s.map(Item::inspect).transpose());
            let _ = tx.send(Reply::Loaded(reply));
            wake();
        });
    }
    fn run(&mut self, act: Act, option: Option<&'static str>, s: &Settings, allow_ffmpeg_download: bool) {
        if self.sample || self.rx.is_some() {
            return;
        }
        self.reset();
        let Some(item) = self.item.as_ref() else {
            return;
        };
        self.label = act.label.into();
        let (files, text) = (item.source.files.clone(), item.source.text.clone());
        let copied = item.source.copied.clone();
        let (wake, cancel) = (self.wake.clone(), self.cancel.clone());
        let options = ToolboxOptions { allow_ffmpeg_download, ..ToolboxOptions::from_settings(s) };
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        std::thread::spawn(move || {
            pixo_ui::win::init_com();
            let _keep_picture = copied;
            let job = Job {
                key: act.key,
                option,
                files: &files,
                text: text.as_deref(),
                options: &options,
                pdf_text: Some(&pdf_text),
            };
            let mut last = None;
            let result = tb::run(
                &job,
                &mut |p| {
                    let now = std::time::Instant::now();
                    if last.is_none_or(|then| now.duration_since(then).as_millis() >= 40) {
                        last = Some(now);
                        let _ = tx.send(Reply::Progress(p.clone()));
                        wake();
                    }
                },
                &cancel,
            );
            // Drop the worker and decoded image while waiting for the decision.
            // A new selection discards this channel and any pending request.
            let reply = match result {
                Err(ToolboxError::NeedsFfmpeg) => Reply::NeedsFfmpeg(act, option),
                result => Reply::Finished(result),
            };
            let _ = tx.send(reply);
            wake();
        });
    }
    // Mapped drives can take seconds to respond. Show the saved list immediately,
    // and only remove paths positively identified as missing, never access errors.
    fn check_recent(&mut self) {
        let paths: Vec<_> = self.recent.iter()
            .filter(|item| !item.path.starts_with(r"\\"))
            .map(|item| item.path.clone())
            .collect();
        if paths.is_empty() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let wake = self.wake.clone();
        if std::thread::Builder::new().name("toolbox-recent".into()).spawn(move || {
            let missing = paths.into_iter()
                .filter(|path| matches!(Path::new(path).try_exists(), Ok(false)))
                .collect();
            if tx.send(missing).is_ok() {
                wake();
            }
        }).is_ok() {
            self.recent_check = Some(rx);
        }
    }

    fn save_recent(&self, s: &mut Settings) {
        let lines = tb::recent_to_settings(&self.recent, s.toolbox_keep);
        if !self.sample && lines != s.toolbox_recent {
            s.toolbox_recent = lines;
            s.save();
        }
    }
    fn receive(&mut self, s: &mut Settings) {
        if let Some(check) = &self.recent_check {
            match check.try_recv() {
                Ok(missing) => {
                    self.recent_check = None;
                    if !missing.is_empty() {
                        self.recent.retain(|item| !missing.contains(&item.path));
                        self.save_recent(s);
                    }
                }
                Err(TryRecvError::Disconnected) => self.recent_check = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        while let Some(rx) = self.rx.as_ref() {
            let msg = match rx.try_recv() {
                Ok(Reply::Progress(p)) => {
                    self.progress = p;
                    continue;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    Reply::Loaded(Err("Could not complete the operation".into()))
                }
                Ok(m) => m,
            };
            self.rx = None;
            // Stop may arrive after the worker has already published a file.
            // Keep the result visible, but do not auto-open or copy it.
            let stopped = self.cancel.load(Ordering::Acquire);
            if stopped && !matches!(&msg, Reply::Finished(Ok(done)) if !done.files.is_empty()) {
                return;
            }
            match msg {
                Reply::Folder(Some(path)) => {
                    s.toolbox_folder = path;
                    s.toolbox_save_to = "folder".into();
                    s.save();
                }
                Reply::Loaded(Ok(Some(item))) => {
                    self.image = None;
                    self.item = Some(item);
                    self.reset_scroll = true;
                    pixo_sound::play("Pick");
                }
                Reply::Loaded(Err(e)) | Reply::Finished(Err(ToolboxError::Refused(e))) => {
                    self.error = Some(e)
                }
                Reply::NeedsFfmpeg(act, option) => self.pending_ffmpeg = Some((act, option)),
                Reply::Finished(Ok(mut done)) => {
                    if let Some(copy) = done.copy.as_ref() {
                        if !s.toolbox_copy_text {
                            done.note = tb::uncopied(&done.note).into();
                        } else if pixo_ui::win::set_clipboard_text(copy) {
                            done.copy = None;
                        } else {
                            done.note = "Made, but the clipboard was busy".into();
                        }
                    }
                    if let Some(first) = done.files.first() {
                        // A conversion may have recreated a path checked on first open.
                        self.recent_check = None;
                        tb::recent_add(&mut self.recent, &done);
                        self.save_recent(s);
                        match if stopped { "" } else { s.toolbox_then.as_str() } {
                            "open" if done.files.len() == 1 => windows_io::launch(first, false),
                            "open" | "folder" => windows_io::launch(first, true),
                            _ => {}
                        }
                    }
                    self.done = Some(done);
                }
                _ => {}
            }
        }
    }
}
fn pdf_text(path: &Path) -> Result<String, String> {
    let result = pixo_docs::reader::read(path).ok_or("No text found")?;
    if result.starts_with("Error:") || result.trim().is_empty() {
        return Err("Could not read PDF text".into());
    }
    Ok(result)
}

impl Drop for ToolboxPage {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}
impl Page for ToolboxPage {
    fn face_signal(&self) -> pixo_kit::page::FaceSignal {
        use pixo_kit::page::FaceSignal::*;
        if self.rx.is_some() { Busy } else { Quiet }
    }

    fn restart_blocked(&self) -> bool { self.rx.is_some() || self.dialog }
    fn picker_open(&self) -> bool { self.dialog }

    fn release_graphics(&mut self) {
        self.image = None;
    }

    fn hidden(&mut self) {
        self.drag = false;
    }
    fn shown(&mut self, cx: &mut Cx) {
        if !self.initialized {
            self.recent = tb::recent_from_settings(cx.settings);
            self.initialized = true;
            self.check_recent();
            self.save_recent(cx.settings);
            if let Ok(dev) = std::env::var("DYNAMICNOTCH_TOOLBOX") {
                if !dev.is_empty() && self.rx.is_none() {
                    self.drop_files(dev.split('|').map(PathBuf::from).collect(), None);
                }
            }
        }
    }
    fn background(&mut self, s: &mut Settings) {
        self.receive(s);
    }
    fn drop_files(&mut self, files: Vec<PathBuf>, text: Option<String>) {
        self.tab = None;
        self.load(move || {
            Ok(Some(Selection {
                files,
                text,
                copied: None,
            }))
        });
    }
    fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        self.receive(cx.settings);
        if self.dialog && self.rx.is_none() {
            cx.cmds.push(Cmd::HoldOpen(false));
            self.dialog = false;
        }
        if let Some(tab) = self.tab {
            self.options(ui, cx, r.inset_xy(18., 6.), tab);
            return;
        }
        if cx.current && self.rx.is_none() && !self.sample && ui.take_key(79, true, false) {
            self.choose(cx, Kind::Other);
        }
        if cx.current && self.rx.is_none() && !self.sample && ui.take_key(86, true, false) {
            self.load(windows_io::paste);
        }
        if cx.current && ui.take_key(27, false, false) {
            if self.pending_ffmpeg.take().is_none() && self.choice.take().is_none() {
                self.reset();
                self.item = None;
                self.image = None;
            }
        }
        let area = r.inset_xy(18., 6.);
        if self.pending_ffmpeg.is_some() {
            self.confirm_ffmpeg(ui, cx, area);
            return;
        }
        let bar = self.rx.is_some() || self.done.is_some() || self.error.is_some();
        let body = area.margin(0., 0., 0., if bar { 38. } else { 0. });
        if self.item.is_some() {
            self.loaded(ui, cx, body);
        } else {
            self.empty(ui, cx, body);
        }
        if bar {
            self.bar(
                ui,
                cx,
                pixo_ui::rect(area.x, area.bottom() - 32., area.w, 32.),
            );
        }
        if self.rx.is_none() && self.choice.is_none() {
            let y = body.y + if self.item.is_some() { 0. } else { 5. };
            let gear = pixo_ui::rect(body.right() - 29., y, 24., 24.);
            let resp =
                pixo_kit::circle_button(ui, cx.th, pixo_ui::id("tb.gear"), gear, "\u{E713}", 11.);
            ui.tip(&resp, gear, &pixo_core::loc::t("Settings"));
            if resp.clicked {
                self.tab = Some(0);
            }
        }
        if !ui.input.down[pixo_ui::LEFT] {
            self.drag = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn download_confirmation_belongs_to_the_current_selection_only() {
        let mut page = ToolboxPage::sample_files(&["picture.webp"]);
        let mut s = Settings::default();
        let (tx, rx) = mpsc::channel();
        page.rx = Some(rx);
        let resize = Act { key: "resize", label: "Resize", ..Default::default() };
        tx.send(Reply::NeedsFfmpeg(resize.clone(), Some("50%"))).unwrap();
        page.receive(&mut s);
        assert!(page.rx.is_none() && !page.restart_blocked());
        assert_eq!(page.pending_ffmpeg, Some((resize.clone(), Some("50%"))));
        page.reset();
        assert!(page.pending_ffmpeg.is_none());
        let (tx, rx) = mpsc::channel();
        page.rx = Some(rx);
        page.cancel.store(true, Ordering::Release);
        tx.send(Reply::NeedsFfmpeg(resize, Some("25%"))).unwrap();
        page.receive(&mut s);
        assert!(page.pending_ffmpeg.is_none());
    }
    #[test]
    fn delayed_recent_check_only_prunes_missing_results() {
        let mut p = ToolboxPage::sample_empty();
        let mut settings = Settings::default();
        let (tx, rx) = mpsc::channel();
        p.recent_check = Some(rx);
        p.recent = ["keep", "missing", r"\\share\image"].map(|path| Recent {
            path: path.into(), note: String::new()
        }).to_vec();
        p.receive(&mut settings);
        assert_eq!(p.recent.len(), 3);
        tx.send(vec!["missing".into()]).unwrap();
        p.receive(&mut settings);
        assert!(p.recent_check.is_none());
        assert_eq!(p.recent[0].path, "keep");
        assert_eq!(p.recent[1].path, r"\\share\image");
        assert_eq!(p.recent.len(), 2);
    }
    #[test]
    fn preview_exposes_the_text_jobs_without_disk_or_network() {
        let p = ToolboxPage::sample();
        let item = p.item.as_ref().expect("preview");
        let jobs: Vec<_> = item.acts.iter().map(|a| a.key).collect();
        for key in ["json", "case", "count", "b64", "qr"] {
            assert!(jobs.contains(&key), "{jobs:?}");
        }
        assert!(p.rx.is_none() && item.source.files.is_empty());
    }
    #[test]
    fn discarded_job_cannot_replace_a_newer_selection() {
        let mut p = ToolboxPage::sample_empty();
        let (tx, rx) = mpsc::channel();
        p.rx = Some(rx);
        let token = p.cancel.clone();
        p.reset();
        assert!(token.load(Ordering::Acquire));
        assert!(tx.send(Reply::Finished(Ok(Done::default()))).is_err());
        assert!(p.done.is_none());
    }
    #[test]
    fn selections_are_never_silently_truncated() {
        let files = (0..201)
            .map(|i| PathBuf::from(format!("missing-{i}")))
            .collect();
        assert!(Item::inspect(Selection {
            files,
            ..Default::default()
        })
        .err()
        .unwrap()
        .contains("200"));
        let files = vec![
            std::env::current_exe().unwrap(),
            PathBuf::from("missing-file-2f9c"),
        ];
        assert!(Item::inspect(Selection {
            files,
            ..Default::default()
        })
        .err()
        .unwrap()
        .contains("missing-file-2f9c"));
    }
    #[test]
    fn empty_input_is_not_actionable() {
        assert!(Item::inspect(Selection {
            copied: None,
            files: vec![],
            text: Some("   ".into())
        })
        .is_err());
    }
    #[test]
    fn manual_copy_keeps_the_result() {
        let mut page = ToolboxPage::new(pixo_core::no_wake());
        let mut s = Settings::default();
        s.toolbox_copy_text = false;
        let (tx, rx) = mpsc::channel();
        page.rx = Some(rx);
        let result = Done {
            files: vec![],
            note: "Tidy JSON copied".into(),
            copy: Some("{}".into()),
        };
        tx.send(Reply::Finished(Ok(result))).unwrap();
        page.receive(&mut s);
        let done = page.done.take().unwrap_or_default();
        assert_eq!(done.copy.as_deref(), Some("{}"));
        assert_eq!(done.note, "Tidy JSON");
    }
}

#[test]
fn reopen_keeps_options_without_drag() {
    let mut p = ToolboxPage::sample_options(2);
    p.drag = true;
    p.hidden();
    assert!(p.tab == Some(2) && !p.drag);
}
