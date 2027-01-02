//! The six ways to save a link. Grab owns the queue and the persisted history.
mod folder;
mod inspector;
mod list;
mod previews;
mod sources;
use pixo_core::{loc::t, settings::Settings, Wake};
use pixo_kit::{capsule, circle_button, field, segment, tab_segment, Cmd, Cx, Page, Tone};
use pixo_tools::grab::{self, Grab, Job, Kind, Mode, Snapshot, Stage, State, Status};
use pixo_ui::{id, mix, rect, vk, Image, Rect, Ui};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
};

const QUALITY: [(&str, &str); 6] = [
    ("best", "Best quality"),
    ("2160", "4K"),
    ("1440", "1440p"),
    ("1080", "1080p"),
    ("720", "720p"),
    ("480", "480p"),
];
#[cfg(test)]
fn opt(s: &Settings) -> Option<String> {
    option_for(s, Mode::from_key(&s.dl_kind))
}
fn option_for(s: &Settings, mode: Mode) -> Option<String> {
    Some(match mode {
        Mode::File => return None,
        Mode::Page => s.dl_page.to_uppercase(),
        Mode::Audio => s.dl_audio.to_uppercase(),
        Mode::Images => t(if s.dl_large_images {
            "Large only"
        } else {
            "All sizes"
        }),
        _ => t(QUALITY
            .iter()
            .find(|q| q.0 == s.dl_quality)
            .unwrap_or(&QUALITY[0])
            .1),
    })
}
#[cfg(test)]
fn cycle(s: &mut Settings, forward: bool) {
    cycle_for(s, Mode::from_key(&s.dl_kind), forward)
}
fn cycle_for(s: &mut Settings, mode: Mode, forward: bool) {
    match mode {
        Mode::File => {}
        Mode::Page => s.dl_page = if s.dl_page == "pdf" { "html" } else { "pdf" }.into(),
        Mode::Audio => s.dl_audio = if s.dl_audio == "mp3" { "m4a" } else { "mp3" }.into(),
        Mode::Images => s.dl_large_images = !s.dl_large_images,
        _ => {
            let n = QUALITY.len();
            let i = QUALITY
                .iter()
                .position(|q| q.0 == s.dl_quality)
                .unwrap_or(0);
            s.dl_quality = QUALITY[(i + if forward { 1 } else { n - 1 }) % n].0.into();
        }
    }
}
fn destination(s: &Settings) -> PathBuf {
    if s.dl_folder.trim().is_empty() {
        pixo_core::paths::downloads_dir()
    } else {
        PathBuf::from(&s.dl_folder)
    }
}
pub struct DownloadsPage {
    grab: Option<Grab>,
    wake: Wake,
    snap: Snapshot,
    anticipated: Option<u64>,
    hint: sources::Hint,
    sources: Option<sources::Picker>,
    draft: String,
    inspect: Option<u64>,
    repair: Option<String>,
    typing: bool,
    focus_reset: bool,
    visible: bool,
    clipboard: Option<u32>,
    reading: Option<(u32, Receiver<Option<String>>)>,
    offer: Option<(String, String)>,
    picker: Option<Receiver<Option<String>>>,
    thumbs: previews::Previews,
    asked: HashSet<u64>,
    samples: HashMap<u64, VecDeque<f64>>,
    last_sample: f64,
    drag: Option<u64>,
    prefs: bool,
    missing: HashSet<u64>,
    checking: Option<Receiver<Vec<(u64, bool)>>>,
    next_check: f64,
    check_ids: Vec<u64>,
    parallel: i32,
}
impl DownloadsPage {
    pub fn new(wake: Wake) -> Self {
        Self::with_grab(wake.clone(), Grab::new(wake))
    }
    pub fn with_grab(wake: Wake, grab: Grab) -> Self {
        Self::build(wake, Some(grab), Snapshot::default())
    }
    fn build(wake: Wake, grab: Option<Grab>, snap: Snapshot) -> Self {
        Self {
            wake,
            grab,
            snap,
            anticipated: None,
            hint: sources::Hint::default(),
            sources: None,
            draft: String::new(),
            inspect: None,
            repair: None,
            typing: false,
            focus_reset: false,
            visible: false,
            clipboard: None,
            reading: None,
            offer: None,
            picker: None,
            thumbs: previews::Previews::default(),
            asked: HashSet::new(),
            samples: HashMap::new(),
            last_sample: -1.,
            drag: None,
            prefs: false,
            missing: HashSet::new(),
            checking: None,
            next_check: 0.,
            check_ids: Vec::new(),
            parallel: 0,
        }
    }
    pub fn sample() -> Self {
        Self::sample_view("")
    }
    pub fn sample_view(view: &str) -> Self {
        let state = State {
            done: 43_500_000,
            total: 75_000_000,
            speed: 4_500_000.,
            eta: 7.,
            ..Default::default()
        };
        let jobs = vec![
            Job {
                id: 1,
                title: "Casablanca at sunset".into(),
                kind: Kind::Video,
                status: Status::Running,
                state,
                height: 1080,
                ..Default::default()
            },
            Job {
                id: 2,
                title: "Midnight Drive.mp3".into(),
                file: r"C:\Downloads\Midnight Drive.mp3".into(),
                url: "https://soundcloud.com/example/midnight-drive".into(),
                kind: Kind::Audio,
                status: Status::Done,
                duration: 215.,
                size: 9_300_000,
                ..Default::default()
            },
            Job {
                id: 3,
                title: "Travel guide.pdf".into(),
                url: "https://example.org/guide.pdf".into(),
                error: "This link has expired. Get a new link from the site and try again.".into(),
                kind: Kind::Page,
                status: Status::Failed,
                ..Default::default()
            },
        ];
        let mut page = Self::build(
            pixo_core::no_wake(),
            None,
            Snapshot {
                loaded: true,
                jobs,
                running: 1,
                speed: 4_500_000.,
                bytes: 43_500_000.,
                share: Some(0.58),
            },
        );
        page.samples.insert(1, [1.2, 1.7, 2.9, 2.3, 4.2, 3.9, 4.5, 3.8, 4.2, 4.5].map(|v| v * 1_000_000.).into());
        page.inspect = match view {
            "download-preview" => Some(2),
            "download-error" => Some(3),
            _ => None,
        };
        page
    }
    // A delayed-render clipboard can wait on another process. Only one read
    // may run at a time, even if the page is closed and reopened meanwhile.
    fn refresh_offer(&mut self, seq: u32, read: impl FnOnce() -> Option<String> + Send + 'static) {
        if self.clipboard != Some(seq) {
            self.offer = None;
        }
        if let Some((requested, rx)) = &self.reading {
            let text = match rx.try_recv() {
                Err(TryRecvError::Empty) => return,
                Ok(text) => text,
                Err(TryRecvError::Disconnected) => None,
            };
            if *requested == seq {
                self.clipboard = Some(seq);
                self.offer = text.and_then(|url| self.grab.as_ref()?.offer_for(&url).map(|host| (url, host)));
            }
            self.reading = None;
        }
        if self.clipboard == Some(seq) {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let wake = self.wake.clone();
        if std::thread::Builder::new().name("download-link".into()).spawn(move || {
            if tx.send(read()).is_ok() { wake(); }
        }).is_ok() {
            self.reading = Some((seq, rx));
        } else {
            self.clipboard = Some(seq);
        }
    }
    fn keyboard(&mut self, ui: &mut Ui, cx: &mut Cx, on: bool) {
        if on == self.typing {
            return;
        }
        self.typing = on;
        if !on && (ui.st.focus == id("dl.url") || ui.st.focus == id("dl.repair")) {
            ui.set_focus(0);
        }
        cx.cmds.push(Cmd::WantKeyboard(on));
        cx.cmds.push(Cmd::HoldOpen(on || self.picker.is_some()));
    }
    fn submit(&mut self, ui: &mut Ui, cx: &mut Cx, url: &str, draft: bool) {
        let Some(g) = &self.grab else { return };
        if url.trim().is_empty() {
            return;
        }
        if g.start(url, cx.settings).is_some() {
            if draft {
                self.draft.clear();
                self.hint = sources::Hint::default();
                self.keyboard(ui, cx, false);
            }
            self.offer = None;
            ui.st.scroll(id("dl.history")).jump(0.);
            pixo_sound::play("Tap");
        } else {
            cx.cmds.push(Cmd::Notice {
                glyph: "\u{E7BA}".into(),
                title: t("Paste a link or type a song"),
                sub: String::new(),
            });
        }
    }
    fn controls(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let mode = Mode::from_key(&cx.settings.dl_kind);
        let choose = self.hint.can_choose(mode) && !self.hint.choose_on_submit(mode);
        let width = r.w - 134. - if choose { 75. } else { 0. };
        let edit = field(
            ui,
            th,
            id("dl.url"),
            rect(r.x, r.y, width, 32.),
            &mut self.draft,
            &t("Paste a link or type a song"),
        );
        if edit.changed {
            self.hint = sources::Hint::parse(&self.draft);
        }
        if edit.gained_focus {
            self.keyboard(ui, cx, true);
        }
        if self.typing
            && (!edit.focused && !edit.gained_focus || ui.take_key(vk::ESCAPE, false, false))
        {
            self.keyboard(ui, cx, false);
        }
        if choose {
            let versions = rect(r.x + width + 5., r.y + 1., 70., 30.);
            let hit = capsule(ui, th, id("dl.versions"), versions, &t("Versions"), Tone::Plain);
            ui.tip(&hit, versions, &t("Choose a matching recording"));
            if hit.clicked && self.hint.can_choose(mode) {
                self.keyboard(ui, cx, false);
                self.sources = Some(sources::Picker::start(&self.draft, self.wake.clone()));
                return;
            }
        }
        let go = capsule(
            ui,
            th,
            id("dl.go"),
            rect(r.right() - 129., r.y + 1., 96., 30.),
            &t(self.hint.label(mode)),
            Tone::Accent,
        );
        if go.clicked || edit.submitted {
            if self.hint.choose_on_submit(mode) {
                self.keyboard(ui, cx, false);
                self.sources = Some(sources::Picker::start(&self.draft, self.wake.clone()));
                return;
            }
            self.submit(ui, cx, &self.draft.clone(), true);
        }
        let gear = rect(r.right() - 28., r.y + 2., 28., 28.);
        let hit = circle_button(ui, th, id("dl.settings"), gear, "\u{E713}", 13.);
        ui.tip(&hit, gear, &t("Download settings"));
        if hit.clicked {
            self.keyboard(ui, cx, false);
            self.prefs = true;
        }
        let names = ["Auto", "Video", "Audio", "Images", "Page", "File"].map(pixo_core::loc::tr);
        let selected = Mode::ALL
            .iter()
            .position(|m| m.key() == cx.settings.dl_kind)
            .unwrap_or(0);
        let w = if self.hint.mode(mode) == Mode::File { r.w } else { r.w - 96. };
        if let Some(i) = tab_segment(
            ui,
            th,
            id("dl.kind"),
            rect(r.x, r.y + 39., w, 27.),
            &names,
            selected,
        ) {
            cx.settings.dl_kind = Mode::ALL[i].key().into();
            cx.cmds.push(Cmd::SettingsChanged);
            pixo_sound::play("Tap");
        }
        let effective = self.hint.mode(mode);
        if effective != Mode::File {
            if let Some(label) = option_for(cx.settings, effective) {
                let b = rect(r.right() - 91., r.y + 39., 91., 27.);
                let hit = capsule(ui, th, id("dl.option"), b, &label, Tone::Plain);
                let wheel = pixo_kit::wheel_step(ui, id("dl.option"), b);
                if hit.clicked || hit.right_clicked || wheel != 0. {
                    cycle_for(cx.settings, effective, hit.clicked || wheel < 0.);
                    cx.cmds.push(Cmd::SettingsChanged);
                    pixo_sound::play("Pick");
                }
            }
        }
        let path = destination(cx.settings);
        let folder = rect(r.x, r.y + 68., r.w * 0.52, 23.);
        let hit = pixo_kit::row_button(ui, th, id("dl.folder"), folder);
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy();
        ui.cv.text("\u{E8B7}", rect(folder.x, folder.y, 20., folder.h), &pixo_ui::TextStyle::icon(11., th.dim));
        ui.cv.text(
            &name,
            folder.margin(23., 0., 4., 0.),
            &th.text_dim(10.5).middle().trim(),
        );
        if hit.hovered {
            ui.tip(
                &hit,
                folder,
                &pixo_core::loc::tr("Saves to {0} · click for another folder, right-click to open it")
                    .replace("{0}", &path.to_string_lossy()),
            );
        }
        if self.grab.is_some() && hit.right_clicked {
            grab::open_result(&path, false);
        }
        if self.grab.is_some() && hit.clicked && self.picker.is_none() {
            let (tx, rx) = mpsc::channel();
            let wake = self.wake.clone();
            self.picker = Some(rx);
            cx.cmds.push(Cmd::HoldOpen(true));
            std::thread::spawn(move || {
                let _ = tx.send(folder::choose(&path));
                wake();
            });
        }
        if self.snap.running > 0 {
            let mut summary = pixo_core::loc::fmt("{0} active", &[&self.snap.running]);
            if self.snap.speed > 0. {
                summary.push_str(&format!("  ·  {}/s", grab::size_text(self.snap.speed)));
            } else if self.snap.bytes > 0. {
                summary.push_str(&format!("  ·  {}", grab::size_text(self.snap.bytes)));
            }
            ui.cv.text(
                &summary,
                rect(folder.right(), folder.y, r.w - folder.w, 23.),
                &th.text_dim(10.5).right().middle().trim(),
            );
        } else if self
            .snap
            .jobs
            .iter()
            .any(|j| matches!(j.status, Status::Done | Status::Stopped | Status::Failed))
        {
            let b = rect(r.right() - 62., folder.y, 62., 22.);
            let hit = capsule(ui, th, id("dl.clear"), b, &t("Clear"), Tone::Plain);
            ui.tip(
                &hit,
                b,
                &t("Empty the list (the files stay where they are)"),
            );
            if hit.clicked {
                if let Some(g) = &self.grab {
                    g.clear();
                    ui.st.control_cue = Some("Clear");
                }
                self.clipboard = None;
            }
        }
    }
    fn settings(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        if capsule(
            ui,
            th,
            id("dl.back"),
            rect(r.x, r.y, 66., 25.),
            &t("Back"),
            Tone::Plain,
        )
        .clicked
            || ui.take_key(vk::ESCAPE, false, false)
        {
            self.prefs = false;
        }
        ui.cv.text(
            &t("Download settings"),
            rect(r.x + 75., r.y, r.w - 150., 25.),
            &th.title(13.).middle().center().trim(),
        );
        let viewport = r.margin(0., 30., 0., 0.);
        let sid = id("dl.pref.scroll");
        ui.scroll_begin(sid, viewport);
        let r = r.margin(0., 0., 8., 0.);
        let s = &mut *cx.settings;
        let mut changed = false;
        for (i, label) in ["At once", "When finished"].iter().enumerate() {
            let y = r.y + 35. + i as f32 * 40.;
            ui.cv.text(
                &t(label),
                rect(r.x, y, 122., 29.),
                &th.text(12.).middle().trim(),
            );
            let area = rect(r.x + 125., y, r.w - 125., 29.);
            if i == 0 {
                if let Some(n) = segment(
                    ui,
                    th,
                    id("dl.parallel"),
                    area,
                    &["1", "2", "3", "4"],
                    (s.dl_at_once.clamp(1, 4) - 1) as usize,
                ) {
                    s.dl_at_once = n as i32 + 1;
                    if let Some(g) = &self.grab {
                        g.set_at_once(s.dl_at_once);
                    }
                    changed = true;
                }
            } else {
                let opts = ["nothing", "folder", "open"];
                let selected = opts.iter().position(|k| *k == s.dl_then).unwrap_or(0);
                if let Some(n) = segment(
                    ui,
                    th,
                    id("dl.then"),
                    area,
                    &[&t("Nothing"), &t("Folder"), &t("Open")],
                    selected,
                ) {
                    s.dl_then = opts[n].into();
                    changed = true;
                }
            }
        }
        for (i, (text, on)) in [
            ("Playlists on other sites", &mut s.dl_playlist),
            ("Notify when finished", &mut s.dl_notify),
        ]
        .into_iter()
        .enumerate()
        {
            if pixo_kit::switch_row(
                ui,
                th,
                mix(id("dl.pref"), i as u64),
                rect(r.x, r.y + 115. + i as f32 * 40., r.w, 34.),
                &t(text),
                "",
                *on,
            ) {
                *on = !*on;
                changed = true;
            }
        }
        let mode_labels = ["Auto", "Video", "Audio", "Images", "Page", "File"].map(t);
        let selected = Mode::ALL
            .iter()
            .position(|m| m.key() == s.dl_kind)
            .unwrap_or(0);
        if let Some(i) = segment(
            ui,
            th,
            id("dl.default"),
            rect(r.x, r.y + 198., r.w, 27.),
            &mode_labels.each_ref().map(String::as_str),
            selected,
        ) {
            s.dl_kind = Mode::ALL[i].key().into();
            changed = true;
        }
        for (i, (mode, label)) in [
            (Mode::Video, "Video quality"),
            (Mode::Audio, "Audio format"),
            (Mode::Page, "Web page format"),
            (Mode::Images, "Pictures"),
        ]
        .into_iter()
        .enumerate()
        {
            let row = rect(r.x, r.y + 232. + i as f32 * 35., r.w, 30.);
            ui.cv.text(
                &t(label),
                row.margin(0., 0., 130., 0.),
                &th.text(12.).middle().trim(),
            );
            let b = rect(row.right() - 125., row.y, 125., 28.);
            let label = option_for(s, mode).unwrap_or_default();
            let hit = capsule(
                ui,
                th,
                mix(id("dl.format"), i as u64),
                b,
                &label,
                Tone::Plain,
            );
            if hit.clicked || hit.right_clicked {
                cycle_for(s, mode, hit.clicked);
                changed = true;
            }
        }
        ui.scroll_end(sid, viewport, 342., &th.dim.a(0.45).into());
        if changed {
            cx.cmds.push(Cmd::SettingsChanged);
        }
    }
}
#[test]
fn anticipate_only_measured_transfers_once_per_running_batch() {
    let mut page = DownloadsPage::sample();
    assert!(!page.take_download_anticipation());
    page.snap.jobs[0].state.done = 70_000_000;
    page.snap.jobs[0].state.stage = Stage::Read;
    assert!(!page.take_download_anticipation());
    page.snap.jobs[0].state.stage = Stage::None;
    assert!(page.take_download_anticipation());
    page.snap.jobs[0].state.stage = Stage::Join;
    assert!(!page.take_download_anticipation());
    page.snap.jobs[0].state.stage = Stage::None;
    assert!(!page.take_download_anticipation());
    page.snap.jobs[0].status = Status::Stopped;
    page.snap.running = 0;
    assert!(!page.take_download_anticipation());
    page.snap.jobs[0].status = Status::Running;
    page.snap.running = 1;
    assert!(page.take_download_anticipation());
}

impl Page for DownloadsPage {
    fn face_signal(&self) -> pixo_kit::page::FaceSignal {
        use pixo_kit::page::FaceSignal::*;
        if self.snap.running > 0 { Busy } else { Quiet }
    }

    fn picker_open(&self) -> bool { self.picker.is_some() }

    fn take_download_anticipation(&mut self) -> bool {
        // Read the page's existing snapshot. A helper download or conversion
        // reaching 90% says nothing about the file the user is waiting for.
        if self.snap.running == 0 {
            self.anticipated = None;
            return false;
        }
        let mut near_end = None;
        for job in self.snap.jobs.iter().filter(|j| j.status == Status::Running) {
            // Keep the latch through multi-part transfers and conversion.
            if Some(job.id) == self.anticipated { return false; }
            if job.state.stage == Stage::None && job.state.fraction().is_some_and(|f| (0.9..1.).contains(&f)) {
                near_end = Some(job.id);
            }
        }
        self.anticipated = near_end;
        near_end.is_some()
    }

    fn show_download_issue(&mut self, job: u64) -> bool {
        if let Some(g) = &self.grab {
            g.refresh(&mut self.snap);
        }
        if !self.snap.jobs.iter().any(|j| j.id == job && j.status == Status::Failed) {
            return false;
        }
        self.prefs = false;
        self.sources = None;
        self.drag = None;
        self.focus_reset = true;
        self.repair = None;
        self.inspect = Some(job);
        true
    }

    fn release_graphics(&mut self) {
        self.thumbs.clear();
    }

    fn shown(&mut self, _: &mut Cx) {
        self.visible = true;
        self.thumbs.resume();
        self.next_check = 0.;
        self.clipboard = None;
        if let Some(g) = &self.grab {
            g.refresh(&mut self.snap);
        }
    }
    fn hidden(&mut self) {
        self.sources = None;
        self.visible = false;
        self.typing = false;
        self.focus_reset = true;
        self.drag = None;
        self.offer = None;
        self.thumbs.pause();
        self.samples.clear();
        self.asked.clear();
    }
    fn background(&mut self, settings: &mut Settings) {
        // Changes from the separate Preferences window also affect queued jobs.
        let count = settings.dl_at_once.clamp(1, 4);
        if count != self.parallel {
            self.parallel = count;
            if let Some(g) = &self.grab {
                g.set_at_once(count);
            }
        }
        if self.visible {
            if let Some(g) = &self.grab {
                g.refresh(&mut self.snap);
                self.samples.retain(|id, _| {
                    self.snap
                        .jobs
                        .iter()
                        .any(|j| j.id == *id && j.status == Status::Running)
                });
                if self.asked.len() > 256 {
                    self.asked
                        .retain(|id| self.snap.jobs.iter().any(|j| j.id == *id));
                }
            }
        }
    }
    fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        if self.visible && cx.current && std::mem::take(&mut self.focus_reset) {
            self.keyboard(ui, cx, false);
            if ui.st.focus == id("dl.url") || ui.st.focus == id("dl.repair") {
                ui.set_focus(0);
            }
        }
        if let Some(rx) = &self.picker {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => {}
                result => {
                    if let Ok(Some(path)) = result {
                        cx.settings.dl_folder = path;
                        cx.cmds.push(Cmd::SettingsChanged);
                    }
                    self.picker = None;
                    cx.cmds.push(Cmd::HoldOpen(self.typing));
                }
            }
        }
        let body = r.inset_xy(if cx.th.is_neon() { 20. } else { 22. }, 5.);
        if self.sources.is_some() {
            self.sources(ui, cx, body);
            return;
        }
        if let Some(job) = self.inspect {
            if let Some(index) = self.snap.jobs.iter().position(|j| j.id == job) {
                self.check_results(ui, index..index + 1);
                let j = self.snap.jobs[index].clone();
                self.inspector(ui, cx, body, &j);
                return;
            }
            self.close_inspector(ui, cx);
        }
        if self.prefs {
            self.settings(ui, cx, body);
            return;
        }
        if self.visible && self.grab.is_some() && cx.current && self.snap.loaded {
            let seq = unsafe { windows::Win32::System::DataExchange::GetClipboardSequenceNumber() };
            self.refresh_offer(seq, pixo_tools::clipboard::copied_link_text);
            ui.wake_in(0.8);
        }
        self.controls(ui, cx, body);
        self.list(ui, cx, body.margin(0., 93., 0., 0.));
    }
}

#[test]
fn delayed_clipboard_reads_coalesce_and_ignore_stale_results() {
    use std::time::Duration;
    let mut p = DownloadsPage::sample();
    let (tx, wake) = mpsc::channel();
    p.wake = std::sync::Arc::new(move || { let _ = tx.send(()); });
    let (go, gate) = mpsc::channel();
    p.clipboard = Some(1);
    p.offer = Some(("old".into(), "old".into()));
    p.refresh_offer(2, move || { gate.recv_timeout(Duration::from_secs(2)).unwrap(); Some("old".into()) });
    assert!(p.offer.is_none());
    p.hidden();
    p.refresh_offer(3, || panic!("must not start a second reader"));
    assert_eq!(p.reading.as_ref().unwrap().0, 2);
    go.send(()).unwrap();
    wake.recv_timeout(Duration::from_secs(3)).unwrap();
    p.refresh_offer(4, || None);
    assert_ne!(p.clipboard, Some(2));
    assert_eq!(p.reading.as_ref().unwrap().0, 4);
    wake.recv_timeout(Duration::from_secs(3)).unwrap();
    p.refresh_offer(4, || panic!("unchanged clipboard"));
    assert_eq!(p.clipboard, Some(4));
    assert!(p.reading.is_none() && p.offer.is_none());
}

#[test]
fn reopen_keeps_preferences_and_draft() {
    let mut p = DownloadsPage::sample();
    p.prefs = true;
    p.draft = "draft".into();
    p.drag = Some(3);
    p.hidden();
    assert!(p.prefs && p.draft == "draft" && p.drag.is_none());
}
