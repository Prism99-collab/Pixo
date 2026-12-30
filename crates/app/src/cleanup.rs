//! A user-initiated cleanup session. Never runs on a timer or in the background
//! except to finish a requested scan or confirmed removal.
mod cache;
mod drives;
mod ram;
use cache::{Plan, Selection, CATEGORIES};
use pixo_core::{loc::t, Wake};
use pixo_kit::{capsule, row_button, Cmd, Cx, MenuItem, Page, Theme, Tone};
use pixo_ui::{id, mix, pt, rect, rgb, Color, Paint, Rect, Stroke, Ui};
use std::{sync::mpsc, time::Instant};
use windows::Win32::System::{
    ProcessStatus::*, SystemInformation::*, Threading::GetCurrentProcess,
};

fn bytes(n: u64) -> String {
    let mb = n as f64 / 1048576.;
    if n == 0 {
        "0 B".into()
    } else if mb < 1. {
        format!("{:.0} KB", (mb * 1024.).ceil())
    } else if mb < 1024. {
        format!("{mb:.1} MB")
    } else {
        format!("{:.1} GB", mb / 1024.)
    }
}
#[derive(Default)]
struct Memory {
    used: Option<u32>,
    available: Option<u64>,
    pixo: Option<u64>,
}
fn memory() -> Memory {
    let mut ram = MEMORYSTATUSEX::default();
    ram.dwLength = std::mem::size_of_val(&ram) as u32;
    let mut pm = PROCESS_MEMORY_COUNTERS::default();
    pm.cb = std::mem::size_of_val(&pm) as u32;
    unsafe {
        let ok = GlobalMemoryStatusEx(&mut ram).is_ok();
        let has = K32GetProcessMemoryInfo(GetCurrentProcess(), &mut pm, pm.cb).as_bool();
        Memory {
            used: ok.then_some(ram.dwMemoryLoad.min(100)),
            available: ok.then_some(ram.ullAvailPhys),
            pixo: has.then_some(pm.WorkingSetSize as u64),
        }
    }
}
type ScanResult = (Plan, Option<(usize, u64, usize)>, Instant);
type RamResult = (Vec<ram::App>, String, Option<bool>, Instant);

// Workers may finish with the page closed. Update the status on return,
// but don't celebrate an old result or an ordinary scan.
fn outcome(cleaned: Option<bool>, finished: Instant) -> Option<&'static str> {
    if finished.elapsed().as_millis() > 750 { return None; }
    cleaned.map(|success| if success { "Done" } else { "Oops" })
}

// The mixer only lists sessions on the default playback device. Calls and
// recordings may use a different headset, or only have a microphone open.
fn audio_in_use(snapshot: &pixo_audio::Snapshot, app: &ram::App) -> bool {
    let matches_exe = |path: &String| {
        std::path::Path::new(path)
            .file_name()
            .is_some_and(|file| file.to_string_lossy().eq_ignore_ascii_case(&app.name))
    };
    !snapshot.ready
        || snapshot
            .playing
            .iter()
            .chain(&snapshot.recording)
            .any(matches_exe)
        || snapshot.apps.iter().any(|session| {
            session.active
                && (session.pid == app.pid || session.path.as_ref().is_some_and(matches_exe))
        })
}

pub struct CleanupPage {
    wake: Option<Wake>,
    ram: Memory,
    next: f64,
    plan: Option<Plan>,
    days: u64,
    pending: Option<mpsc::Receiver<ScanResult>>,
    enabled: Selection,
    drive: Option<u8>,
    graphics: bool,
    tab: usize,
    apps: Vec<ram::App>,
    ram_job: Option<mpsc::Receiver<RamResult>>,
    chosen: Vec<bool>,
    review: Option<Instant>,
    status: String,
    ram_status: String,
    checked: Option<Instant>,
    wider: bool,
    audio: Option<std::sync::Arc<pixo_audio::Audio>>,
}
impl CleanupPage {
    pub fn new(wake: Wake) -> Self {
        Self {
            wake: Some(wake),
            ram: Memory::default(),
            next: 0.,
            plan: None,
            days: 1,
            pending: None,
            enabled: [false; CATEGORIES.len()],
            drive: None,
            graphics: false,
            tab: 0,
            apps: vec![],
            ram_job: None,
            chosen: vec![],
            review: None,
            status: String::new(),
            ram_status: String::new(),
            checked: None,
            wider: false,
            audio: None,
        }
    }
    pub fn with_audio(mut self, audio: std::sync::Arc<pixo_audio::Audio>) -> Self {
        self.audio = Some(audio);
        self
    }
    pub fn sample() -> Self {
        Self::sample_tab(0)
    }
    pub fn sample_tab(tab: usize) -> Self {
        let mut p = Self::new(pixo_core::no_wake());
        p.wake = None;
        p.ram = Memory {
            used: Some(62),
            available: Some(6_500_000_000),
            pixo: Some(95_000_000),
        };
        p.tab = tab.min(2);
        p.apps = [("Browser", 872), ("Editor", 412), ("Viewer", 188)]
            .into_iter()
            .enumerate()
            .map(|(i, (name, mb))| ram::App::sample(name, i as u32 + 100, mb << 20))
            .collect();
        p.chosen = vec![true, false, false];
        p.enabled[1] = true;
        p.plan = Some(Plan::sample());
        p
    }
    fn scan(&mut self, remove: bool) {
        let Some(wake) = self.wake.clone() else {
            return;
        };
        if self.pending.is_some() {
            return;
        }
        if !remove {
            self.enabled.fill(false);
        }
        let old = self.plan.take().filter(|_| remove);
        let selected = self.enabled;
        let drive = self.drive;
        let days = self.days;
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.status = t(if remove {
            "Cleaning caches…"
        } else {
            "Scanning local caches…"
        });
        let _ = std::thread::Builder::new()
            .name("cleanup".into())
            .spawn(move || {
                let result = old.map(|p| {
                    let total = p.totals(selected, drive).0;
                    let (n, b) = cache::clear(&p, selected, drive, days);
                    (n, b, total - n)
                });
                let _ = tx.send((cache::scan(days), result, Instant::now()));
                wake();
            });
    }
    fn ram_job(&mut self, trim: bool) {
        let Some(wake) = self.wake.clone() else {
            return;
        };
        if self.ram_job.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.ram_job = Some(rx);
        self.checked = Some(Instant::now());
        let selected: Vec<_> = self
            .apps
            .drain(..)
            .zip(self.chosen.drain(..))
            .filter_map(|(app, on)| on.then_some(app))
            .collect();
        let wider = self.wider;
        let audio = self.audio.clone();
        let in_use = move |app: &ram::App| {
            let Some(a) = &audio else {
                return true;
            };
            audio_in_use(&a.snapshot(), app)
        };
        self.graphics = false;
        self.ram_status = t(if trim {
            "Optimizing…"
        } else {
            "Checking activity for 2 seconds…"
        });
        let _ = std::thread::Builder::new()
            .name("cleanup-ram".into())
            .spawn(move || {
                let result = if trim {
                    let mut saved = 0;
                    let requested = selected.len();
                    let mut skipped = 0;
                    // Re-sample just before trimming. A review can stay open for a minute.
                    let fresh = ram::scan(wider);
                    for chosen in selected {
                        let Some(app) = fresh.iter().find(|a| ram::same_process(a, &chosen)) else {
                            skipped += 1;
                            continue;
                        };
                        if in_use(app) {
                            skipped += 1;
                            continue;
                        }
                        match ram::trim(app, wider) {
                            Some(n) => saved += n,
                            None => skipped += 1,
                        }
                    }
                    (
                        vec![],
                        format!(
                            "{} {} · {} {skipped}",
                            t("Working set down"),
                            bytes(saved),
                            t("Skipped")
                        ),
                        Some(skipped < requested),
                        Instant::now(),
                    )
                } else {
                    let mut apps = ram::scan(wider);
                    for app in &mut apps {
                        if in_use(app) {
                            app.protected = Some("Audio");
                        }
                    }
                    apps.sort_by_key(|a| a.protected.is_some());
                    let status = if apps.is_empty() {
                        t("No eligible idle apps")
                    } else {
                        String::new()
                    };
                    (apps, status, None, Instant::now())
                };
                let _ = tx.send(result);
                wake();
            });
    }
    fn poll(&mut self) -> Option<&'static str> {
        let mut cue = None;
        if let Some(result) = self
            .ram_job
            .as_ref()
            .map(|rx| rx.try_recv())
            .filter(|r| !matches!(r, Err(mpsc::TryRecvError::Empty)))
        {
            match result {
                Ok((apps, status, cleaned, finished)) => {
                    cue = outcome(cleaned, finished);
                    self.checked = Some(Instant::now());
                    self.chosen = vec![false; apps.len()];
                    self.apps = apps;
                    self.ram_status = status;
                    self.next = 0.;
                }
                Err(mpsc::TryRecvError::Empty) => (),
                Err(_) => self.ram_status = t("Interrupted. Try again."),
            }
            self.ram_job = None;
        }
        let Some(rx) = self.pending.as_ref() else {
            return cue;
        };
        match rx.try_recv() {
            Ok((p, done, finished)) => {
                self.status = if let Some((n, b, skipped)) = done {
                    cue = outcome(Some(n > 0), finished);
                    self.enabled.fill(false);
                    format!(
                        "{} {n} · {} · {} {skipped}",
                        t("Removed"),
                        bytes(b),
                        t("Skipped")
                    )
                } else {
                    String::new()
                };
                if self
                    .drive
                    .is_some_and(|l| !p.drives.iter().any(|v| v.letter == l))
                {
                    self.drive = None;
                    self.enabled.fill(false);
                }
                self.plan = Some(p);
            }
            Err(mpsc::TryRecvError::Empty) => return cue,
            Err(_) => {
                self.status = t("Scan interrupted. Try again.");
            }
        }
        self.pending = None;
        cue
    }
}

const MINT: Color = rgb(0x54e2bd);
const SKY: Color = rgb(0x75c6ff);
const AMBER: Color = rgb(0xffbf75);
const TINTS: [Color; CATEGORIES.len()] = [
    SKY,
    MINT,
    rgb(0xbea5ff),
    AMBER,
    rgb(0xff9cad),
    rgb(0xa4de65),
    rgb(0xff776d),
];
fn line(
    ui: &mut Ui,
    th: &Theme,
    b: Rect,
    key: pixo_ui::Id,
    name: &str,
    size: &str,
    hue: Color,
    on: bool,
) -> pixo_ui::Response {
    let hit = row_button(ui, th, key, b);
    if hit.hovered {
        ui.cv.fill_rrect(b, 5., hue.a(0.08));
    }
    let mark = rect(b.x + 4., b.cy() - 7., 14., 14.);
    if on {
        ui.cv.fill_rrect(mark, 4., hue);
        let pen = Stroke::round(1.6);
        let bend = pt(mark.cx() - 1., mark.cy() + 2.5);
        let ink = rgb(0x10161e);
        ui.cv.line(pt(mark.cx() - 3.5, mark.cy()), bend, ink, &pen);
        ui.cv.line(bend, pt(mark.cx() + 3.5, mark.cy() - 2.5), ink, &pen);
    } else {
        ui.cv.stroke_rrect(mark.inset(0.5), 3.5, th.ink.a(if hit.hovered { 0.85 } else { 0.48 }), 1.);
    }
    ui.cv.text(
        name,
        rect(b.x + 25., b.y, b.w - 101., b.h),
        &th.text(11.5).middle().trim(),
    );
    ui.cv.text(
        size,
        rect(b.right() - 74., b.y, 72., b.h),
        &th.number(11.)
            .middle()
            .right()
            .trim()
            .color(if on { hue } else { th.dim }),
    );
    hit
}

impl Page for CleanupPage {
    fn face_signal(&self) -> pixo_kit::page::FaceSignal {
        use pixo_kit::page::FaceSignal::*;
        if self.pending.is_some() || self.ram_job.is_some() { Busy } else { Quiet }
    }

    fn shown(&mut self, _: &mut Cx) {
        self.next = 0.;
        if self.checked.is_some_and(|t| t.elapsed().as_secs() > 30)
            && !self.graphics
            && !self.chosen.contains(&true)
        {
            self.checked = None;
        }
        if self.tab != 0 && self.plan.is_none() {
            self.scan(false);
        }
    }
    fn hidden(&mut self) {
        self.review = None;
    }
    fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        if let Some(cue) = self.poll().filter(|_| cx.current) {
            ui.st.control_cue = Some(cue);
            ui.animate();
        }
        let live = cx.current && self.wake.is_some();
        if live && self.tab == 0 {
            if ui.st.time >= self.next {
                self.ram = memory();
                self.next = ui.st.time + 2.;
            }
            ui.wake_in((self.next - ui.st.time).max(0.01));
        }
        let th = cx.th;
        let at = |x, y, w, h| rect(r.x + 16. + x, r.y + 5. + y, w, h);
        ui.push_disabled(self.review.is_some());
        let tabs = [t("Memory"), t("Disk cache"), t("Drives")];
        let tab = pixo_kit::tab_segment(
            ui,
            th,
            id("clean.tabs"),
            at(0., 0., 408., 27.),
            &tabs.each_ref().map(String::as_str),
            self.tab,
        );
        ui.pop();
        if let Some(tab) = tab.filter(|i| *i != self.tab && self.review.is_none()) {
            self.tab = tab;
            self.next = 0.;
            if tab != 0 && self.plan.is_none() && live {
                self.scan(false);
            }
            ui.animate();
        }
        let disk = self.tab != 0;
        if live
            && !disk
            && self.review.is_none()
            && self.checked.is_none()
            && self.ram_job.is_none()
        {
            self.ram_job(false);
        }
        let busy = if disk {
            self.pending.is_some()
        } else {
            self.ram_job.is_some()
        };
        if busy {
            ui.wake_in(0.25);
        }
        let review = self.review.is_some();
        let side = at(0., 35., 116., 164.);
        let main = at(130., 35., 278., 164.);
        let cell = |y, h| rect(main.x, main.y + y, main.w, h);
        self.gauge(ui, th, side, live && !busy);
        ui.cv.fill_rect(at(122., 39., 1., 157.), th.line);
        if review {
            self.confirm(ui, cx, main, live);
            return;
        }
        ui.push_disabled(busy);
        if !disk {
            let scope = rect(main.x, main.y, 180., 22.);
            let switch = pixo_kit::tab_segment(
                ui,
                th,
                id("clean.scope"),
                scope,
                &["Minimized", "All idle"],
                self.wider as usize,
            );
            if let Some(mode) = switch.filter(|&i| i != self.wider as usize && live && !busy) {
                self.wider = mode != 0;
                self.ram_job(false);
                ui.st.scroll(id("clean.apps")).jump(0.);
                ui.animate();
            }
            if !self.apps.is_empty() {
                let eligible = self.apps.iter().filter(|a| a.protected.is_none()).count();
                let all = eligible > 0 && self.chosen.iter().filter(|&&on| on).count() == eligible;
                ui.push_disabled(eligible == 0);
                if capsule(
                    ui,
                    th,
                    id("clean.all"),
                    rect(main.right() - 90., main.y, 90., 22.),
                    &t(if all { "Deselect all" } else { "Select all" }),
                    Tone::Plain,
                )
                .clicked
                {
                    for (app, on) in self.apps.iter().zip(&mut self.chosen) {
                        *on = !all && app.protected.is_none();
                    }
                    self.ram_status.clear();
                    ui.animate();
                }
                ui.pop();
            } else {
                ui.cv.text(
                    &t(if self.ram_job.is_some() {
                        "Measuring CPU and disk activity…"
                    } else if self.wider {
                        "No idle apps to trim. Apps in use stay untouched."
                    } else {
                        "Try All idle to include apps behind other windows."
                    }),
                    cell(27., 42.),
                    &th.text_dim(11.5).wrap(),
                );
            }
            let list = if self.apps.is_empty() {
                cell(68., 27.)
            } else {
                cell(23., 81.)
            };
            let key = id("clean.apps");
            ui.scroll_begin(key, list);
            for i in 0..=self.apps.len() {
                let b = rect(list.x, list.y + i as f32 * 27., list.w - 10., 26.);
                if !ui.visible(b) {
                    continue;
                }
                if let Some(app) = self.apps.get(i) {
                    let name = app.name.strip_suffix(".exe").unwrap_or(&app.name);
                    if let Some(reason) = app.protected {
                        ui.cv.text(
                            &format!("{name} · {}", bytes(app.size)),
                            rect(b.x + 5., b.y, b.w - 80., b.h),
                            &th.text_dim(11.).middle().trim(),
                        );
                        let reason = t(reason);
                        let tag = rect(b.right() - 72., b.y, 70., b.h);
                        ui.cv.text(&reason, tag, &th.text_dim(10.5).right().middle().trim());
                        let hit = ui.interact(mix(id("clean.protected"), app.pid as u64), b);
                        if hit.hovered { ui.tip(&hit, b, &format!("{name} · {reason}")); }
                        continue;
                    }
                    let hit = line(
                        ui,
                        th,
                        b,
                        mix(id("clean.app"), app.pid as u64),
                        name,
                        &bytes(app.size),
                        MINT,
                        self.chosen[i],
                    );
                    if hit.hovered {
                        ui.tip(&hit, b, &format!("{} · PID {}", app.name, app.pid));
                    }
                    if hit.clicked {
                        self.chosen[i] = !self.chosen[i];
                        self.ram_status.clear();
                        ui.animate();
                    }
                } else {
                    let hit = line(
                        ui,
                        th,
                        b,
                        id("clean.graphics"),
                        &t("Pixo graphics"),
                        &t("Cache"),
                        SKY,
                        self.graphics,
                    );
                    if hit.hovered {
                        ui.tip(
                            &hit,
                            b,
                            &format!(
                                "Pixo · {} · {}",
                                self.ram.pixo.map_or_else(|| "—".into(), bytes),
                                t("Working set")
                            ),
                        );
                    }
                    if hit.clicked {
                        self.graphics = !self.graphics;
                        self.ram_status.clear();
                        ui.animate();
                    }
                }
            }
            ui.scroll_end(
                key,
                list,
                (self.apps.len() + 1) as f32 * 27.,
                &Paint::from(th.dim),
            );
        } else if self.tab == 1 {
            self.filters(ui, cx, cell(0., 24.), live && !busy);
            let amounts = self
                .plan
                .as_ref()
                .map_or([0; CATEGORIES.len()], |p| p.amounts(self.drive));
            let list = cell(28., 78.);
            let key = id("clean.files");
            ui.scroll_begin(key, list);
            let mut order = std::array::from_fn::<_, { CATEGORIES.len() }, _>(|i| i);
            order.sort_unstable_by_key(|&i| (std::cmp::Reverse(amounts[i]), i));
            for (row, i) in order.into_iter().enumerate() {
                let label = CATEGORIES[i];
                let b = rect(list.x, list.y + row as f32 * 26., list.w - 10., 25.);
                if !ui.visible(b) {
                    continue;
                }
                let value = if self.plan.is_some() {
                    bytes(amounts[i])
                } else {
                    "—".into()
                };
                let hit = line(
                    ui,
                    th,
                    b,
                    mix(id("clean.option"), i as u64),
                    &t(label),
                    &value,
                    TINTS[i],
                    self.enabled[i],
                );
                if hit.hovered {
                    ui.tip(
                        &hit,
                        b,
                        &t([
                            "Marked temporary files · 7 days or older",
                            "Unused Explorer thumbnail caches",
                            "Windows rebuilds these icons",
                            "Games may stutter while shaders rebuild",
                            "Download thumbnails and temporary previews",
                            "NVIDIA DirectX shaders · rebuilt on demand",
                            "AMD DirectX shaders · rebuilt on demand",
                        ][i]),
                    );
                }
                if hit.clicked && amounts[i] > 0 {
                    self.enabled[i] = !self.enabled[i];
                    self.status.clear();
                    ui.animate();
                }
            }
            ui.scroll_end(
                key,
                list,
                CATEGORIES.len() as f32 * 26.,
                &Paint::from(th.dim),
            );
        } else {
            self.volumes(ui, th, cell(0., 106.));
        }
        let (count, size) = self.selected();
        let can_review = self.can_review(count);
        let message = if !disk && !self.ram_status.is_empty() {
            self.ram_status.clone()
        } else if disk && !self.status.is_empty() {
            self.status.clone()
        } else if self.tab == 1 && count == 0 && can_review {
            t("Review files to include items again")
        } else if self.tab == 1
            && count == 0
            && self.plan.is_some()
            && !self.plan.as_ref().is_some_and(|p| p.partial)
        {
            let total = self
                .plan
                .as_ref()
                .unwrap()
                .amounts(self.drive)
                .iter()
                .sum::<u64>();
            if total == 0 {
                t("No unlocked caches at this age")
            } else {
                format!("{} · {}", bytes(total), t("Select caches to clean"))
            }
        } else if disk && self.plan.as_ref().is_some_and(|p| p.partial) {
            t("Partial scan · some files skipped")
        } else if self.tab == 2 {
            t("Select a drive to review its caches")
        } else if disk {
            format!(
                "{} · {count} {} · {}",
                t("Selected"),
                if count == 1 {
                    t("File").to_lowercase()
                } else {
                    t("files")
                },
                bytes(size)
            )
        } else if count == 0
            && !self.apps.is_empty()
            && self.apps.iter().all(|a| a.protected.is_some())
        {
            t("Active apps are protected · rescan later")
        } else if count == 0 {
            t("Select an app or scan again")
        } else if self.graphics && size == 0 {
            t("Pixo graphics")
        } else {
            format!("{}   {}", t("Working set"), bytes(size))
        };
        ui.cv.text(
            &message,
            cell(108., 21.),
            &th.text_dim(10.5).middle().trim(),
        );
        let left = rect(main.x, main.bottom() - 30., 115., 30.);
        let right = rect(left.right() + 6., left.y, 157., 30.);
        if capsule(
            ui,
            th,
            id("clean.scan"),
            left,
            &t(if disk { "Rescan" } else { "Rescan apps" }),
            Tone::Plain,
        )
        .clicked
            && live
            && !busy
        {
            if disk {
                self.scan(false);
                ui.st.scroll(id("clean.files")).jump(0.);
                ui.st.scroll(id("clean.volumes")).jump(0.);
            } else {
                self.ram_job(false);
                ui.st.scroll(id("clean.apps")).jump(0.);
            }
        }
        if self.tab == 2 {
            if capsule(
                ui,
                th,
                id("clean.storage"),
                right,
                &t("Windows storage"),
                Tone::Plain,
            )
            .clicked
                && live
            {
                if !crate::search_page::launch("ms-settings:storagesense") {
                    self.status = t("Open Storage in Windows Settings");
                }
            }
        } else {
            ui.push_disabled(!can_review);
            if capsule(
                ui,
                th,
                id("clean.review"),
                right,
                &t(if disk { "Review files" } else { "Review RAM" }),
                Tone::Accent,
            )
            .clicked
                && can_review
                && live
                && !busy
            {
                self.review = Some(Instant::now());
                ui.st.scroll(id("clean.review.list")).jump(0.);
                ui.animate();
            }
            ui.pop();
        }
        ui.pop();
    }
}

impl CleanupPage {
    fn can_review(&self, count: usize) -> bool {
        // A review may exclude every individual file. Keep the checklist
        // reachable without lifting any exclusions or enabling Delete.
        count > 0
            || (self.tab == 1
                && self.plan.as_ref().is_some_and(|p| {
                    p.files
                        .iter()
                        .any(|f| self.enabled[f.slot()] && f.on_drive(self.drive))
                }))
    }

    fn selected(&self) -> (usize, u64) {
        if self.tab == 0 {
            self.apps
                .iter()
                .zip(&self.chosen)
                .filter(|(_, on)| **on)
                .fold((self.graphics as usize, 0), |(n, v), (a, _)| {
                    (n + 1, v + a.size)
                })
        } else {
            self.plan
                .as_ref()
                .map_or((0, 0), |p| p.totals(self.enabled, self.drive))
        }
    }
    fn gauge(&mut self, ui: &mut Ui, th: &Theme, r: Rect, live: bool) {
        let center = pt(r.cx(), r.y + 50.);
        let disk = self.tab != 0;
        let (used, free, all) = if disk {
            let (total, free) = self
                .plan
                .iter()
                .flat_map(|p| &p.drives)
                .filter(|d| self.tab == 2 || self.drive.is_none_or(|l| l == d.letter))
                .fold((0u64, 0u64), |(a, b), d| {
                    (a.saturating_add(d.total), b.saturating_add(d.free))
                });
            (
                (total > 0).then(|| ((1. - free as f64 / total as f64) * 100.).round() as u32),
                (total > 0).then_some(free),
                total,
            )
        } else {
            (self.ram.used, self.ram.available, 0)
        };
        let pct = used.unwrap_or_default() as f32;
        let hue = if pct >= 90. {
            AMBER
        } else if disk {
            SKY
        } else {
            MINT
        };
        ui.cv.fill_oval(
            rect(center.x - 57., center.y - 50., 114., 106.),
            Paint::glow(hue.a(0.115)),
        );
        let v = ui.spring_fine(id(if disk { "clean.disk" } else { "clean.usage" }), pct / 100., 0.30, 1.).clamp(0., 1.) * 100.;
        let pen = Stroke::round(4.);
        ui.cv.arc(center, 43., 220., 280., th.ink.a(0.10), &pen);
        for tick in 0..=10 {
            let angle = 220. + tick as f32 * 28.;
            let from = if tick % 5 == 0 { 33. } else { 35. };
            let tone = if tick as f32 * 10. <= v { hue.a(0.65) } else { th.ink.a(0.16) };
            ui.cv.line(pixo_kit::motion::dial_point(center, from, angle),
                pixo_kit::motion::dial_point(center, 37., angle), tone, &Stroke::round(1.));
        }
        if used.is_some() && v > 0.1 {
            ui.cv.arc(center, 43., 220., 2.8 * v, hue, &pen);
            pixo_kit::motion::dial_tip(ui, center, 43., 220. + 2.8 * v, hue, th.top);
        }
        let slot = |y, h| rect(r.x, r.y + y, r.w, h);
        ui.cv.text(
            &used.map_or_else(|| "—".into(), |n| format!("{n}%")),
            slot(26., 27.),
            &th.number(21.).semibold().middle().center(),
        );
        ui.cv.text(
            &t(if disk { "Disk used" } else { "RAM used" }),
            slot(54., 16.),
            &th.text_dim(10.5).middle().center().trim(),
        );
        ui.cv.text(
            &free.map_or_else(|| "—".into(), bytes),
            slot(95., 22.),
            &th.number(15.).color(hue).middle().center().trim(),
        );
        ui.cv.text(
            &t("Available"),
            slot(117., 15.),
            &th.text_dim(10.5).middle().center(),
        );
        if self.tab == 1 && self.review.is_none() {
            if capsule(
                ui,
                th,
                id("clean.temp"),
                slot(139., 24.),
                &t("Windows temp ↗"),
                Tone::Plain,
            )
            .clicked
                && live
                && !crate::search_page::launch("ms-settings:storagerecommendations")
            {
                self.status = t("Storage → Temporary files");
            }
        } else if self.tab == 2 && all > 0 {
            ui.cv.text(
                &format!("{} · {}", t("Total"), bytes(all)),
                slot(139., 22.),
                &th.number(11.).middle().center().trim(),
            );
        } else if self.tab == 0 {
            ui.cv.text(
                &format!("{} {}", self.selected().0, t("Selected").to_lowercase()),
                slot(139., 22.),
                &th.text_dim(10.5).middle().center().trim(),
            );
        }
    }
}

impl CleanupPage {
    fn filters(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect, live: bool) {
        let th = cx.th;
        let drive = id("clean.drive");
        let b = rect(r.x, r.y, 157., r.h);
        let label = self
            .drive
            .map_or_else(|| t("All drives"), |l| format!("{}:", l as char));
        if capsule(ui, th, drive, b, &format!("{label}  ▾"), Tone::Plain).clicked {
            let mut items = vec![MenuItem::new(&t("All drives")).checked(self.drive.is_none())];
            if let Some(p) = &self.plan {
                for d in &p.drives {
                    items.push(
                        MenuItem::new(&format!("{}: · {}", d.letter as char, d.medium))
                            .checked(self.drive == Some(d.letter)),
                    );
                }
            }
            cx.menu.open(ui, drive, b, items);
        }
        if let Some(i) = cx.menu.picked(drive).filter(|_| live) {
            ui.st.scroll(id("clean.files")).jump(0.);
            self.enabled.fill(false);
            self.drive = i
                .checked_sub(1)
                .and_then(|j| self.plan.as_ref()?.drives.get(j))
                .map(|d| d.letter);
            self.status.clear();
            ui.animate();
        }
        let age = id("clean.age");
        let b = rect(b.right() + 6., b.y, 115., b.h);
        let ages = [1, 3, 7, 14, 30, 90];
        if capsule(
            ui,
            th,
            age,
            b,
            &format!(
                "{}+ {}  ▾",
                self.days,
                t(if self.days == 1 { "day" } else { "days" })
            ),
            Tone::Plain,
        )
        .clicked
        {
            cx.menu.open(
                ui,
                age,
                b,
                ages.iter()
                    .map(|d| {
                        MenuItem::new(&format!("{d}+ {}", t(if *d == 1 { "day" } else { "days" })))
                            .checked(*d == self.days)
                    })
                    .collect(),
            );
        }
        if let Some(&d) = cx
            .menu
            .picked(age)
            .and_then(|i| ages.get(i))
            .filter(|_| live)
        {
            if self.days != d {
                ui.st.scroll(id("clean.files")).jump(0.);
                self.enabled.fill(false);
                self.days = d;
                self.scan(false);
            }
        }
    }
    fn volumes(&mut self, ui: &mut Ui, th: &Theme, list: Rect) {
        let key = id("clean.volumes");
        ui.scroll_begin(key, list);
        let mut y = list.y;
        if let Some(p) = &self.plan {
            for d in &p.drives {
                let b = rect(list.x, y, list.w - 10., 49.);
                y += 53.;
                if !ui.visible(b) {
                    continue;
                }
                let hit = row_button(ui, th, mix(key, d.letter as u64), b);
                if hit.hovered {
                    let hint = format!(
                        "{} {} · {}",
                        bytes(d.free),
                        t("Available"),
                        t("Drive type estimated from seek penalty")
                    );
                    ui.tip(&hit, b, &hint);
                }
                if hit.hovered {
                    ui.cv.fill_rrect(b, 5., th.ink.a(0.07));
                }
                ui.cv.text(
                    &format!("{}:  ·  {}", d.letter as char, d.medium),
                    rect(b.x + 4., b.y, 94., 20.),
                    &th.title(12.).middle(),
                );
                ui.cv.text(
                    &format!(
                        "{} / {}   ›",
                        bytes(d.total.saturating_sub(d.free)),
                        bytes(d.total)
                    ),
                    rect(b.x + 98., b.y, b.w - 102., 20.),
                    &th.number(10.).right().middle().trim(),
                );
                let pct = (1. - d.free as f64 / d.total as f64) as f32;
                let ink = if pct > 0.9 { AMBER } else { SKY };
                let bar = rect(b.x + 4., b.y + 23., b.w - 8., 4.);
                ui.cv.fill_rrect(bar, 2., th.ink.a(0.12));
                let v = ui
                    .spring_with(mix(id("clean.capacity"), d.letter as u64), pct, 0.31, 1.)
                    .clamp(0., 1.);
                if v > 0. {
                    ui.cv.fill_rrect(rect(bar.x, bar.y, bar.w * v, 4.), 2., ink);
                }
                let total = p.amounts(Some(d.letter)).iter().sum::<u64>();
                ui.cv.text(
                    &format!("{} · {}", t("Disk cache"), bytes(total)),
                    rect(b.x + 4., b.y + 30., b.w - 8., 16.),
                    &th.text_dim(10.).middle().trim(),
                );
                if hit.clicked {
                    if self.drive != Some(d.letter) {
                        self.enabled.fill(false);
                    }
                    self.drive = Some(d.letter);
                    self.tab = 1;
                    ui.st.scroll(id("clean.files")).jump(0.);
                    self.status.clear();
                    ui.animate();
                }
            }
        }
        ui.scroll_end(key, list, y - list.y, &Paint::from(th.dim));
    }
    fn confirm(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect, live: bool) {
        let th = cx.th;
        let remaining = 60. - self.review.unwrap().elapsed().as_secs_f64();
        let disk = self.tab == 1;
        let left = rect(r.x, r.bottom() - 30., 105., 30.);
        let right = rect(left.right() + 6., left.y, 167., 30.);
        if remaining <= 0.
            || ui.take_key(27, false, false)
            || capsule(ui, th, id("clean.back"), left, &t("Cancel"), Tone::Plain).clicked
        {
            self.review = None;
            ui.animate();
            return;
        }
        ui.wake_in(remaining);
        let list = rect(r.x, r.y + 22., r.w, 69.);
        let key = id("clean.review.list");
        ui.scroll_begin(key, list);
        let mut y = list.y;
        let mut shaders = false;
        if disk {
            if let Some(p) = &mut self.plan {
                for (i, file) in p.files.iter_mut().enumerate() {
                    if !self.enabled[file.slot()] || !file.on_drive(self.drive) {
                        continue;
                    }
                    let b = rect(list.x, y, list.w - 10., 22.);
                    y += 23.;
                    if ui.visible(b) {
                        let hit = line(
                            ui,
                            th,
                            b,
                            mix(id("clean.review.item"), i as u64),
                            &file.name,
                            &bytes(file.size()),
                            TINTS[file.slot()],
                            file.included,
                        );
                        if hit.hovered {
                            ui.tip(&hit, b, &file.path());
                        }
                        if hit.clicked {
                            file.included = !file.included;
                            ui.animate();
                        }
                    }
                    shaders |= file.included && matches!(file.slot(), cache::SHADERS | 5 | 6);
                }
            }
        } else {
            for (a, on) in self.apps.iter().zip(&self.chosen) {
                if !on {
                    continue;
                }
                let b = rect(list.x, y, list.w - 10., 22.);
                y += 23.;
                ui.cv.text(
                    &format!("{} · PID {} · {}", a.name, a.pid, bytes(a.size)),
                    b,
                    &th.text(11.).middle().trim(),
                );
            }
            if self.graphics {
                ui.cv.text(
                    &t("Pixo graphics"),
                    rect(list.x, y, list.w - 10., 22.),
                    &th.text(11.).middle().trim(),
                );
                y += 23.;
            }
        }
        ui.scroll_end(key, list, y - list.y, &Paint::from(th.dim));
        let (n, size) = self.selected();
        let title = if disk {
            format!(
                "{} {} · {}",
                n,
                if n == 1 {
                    t("File").to_lowercase()
                } else {
                    t("files")
                },
                bytes(size)
            )
        } else {
            t("Review")
        };
        ui.cv.text(
            &title,
            rect(r.x, r.y, r.w, 21.),
            &th.title(12.).middle().trim(),
        );
        let note = if disk {
            format!(
                "{} {}",
                t("Permanently remove all selected files?"),
                t(if shaders {
                    "Shaders may stutter while rebuilding."
                } else {
                    "Caches rebuild when needed."
                })
            )
        } else if !self.chosen.contains(&true) {
            t("Release cached graphics in Pixo only. Other apps and files stay untouched.")
        } else {
            t("Apps may be slower to restore. RAM can refill.")
        };
        ui.cv.text(
            &note,
            rect(r.x, r.y + 94., r.w, 38.),
            &th.text_dim(10.5).wrap(),
        );
        let action = if disk {
            "Delete files"
        } else if self.chosen.contains(&true) {
            "Trim selected"
        } else {
            "Release cache"
        };
        ui.push_disabled(n == 0);
        let go = capsule(
            ui,
            th,
            id("clean.confirm"),
            right,
            &t(action),
            if disk { Tone::Danger } else { Tone::Accent },
        )
        .clicked;
        ui.pop();
        if go && live && n > 0 {
            self.review = None;
            if disk {
                self.scan(true);
            } else {
                if self.graphics {
                    cx.cmds.push(Cmd::TrimGraphics);
                    self.ram_status = t("Pixo graphics cache released");
                    self.graphics = false;
                    self.next = 0.;
                }
                if self.chosen.contains(&true) {
                    self.ram_job(true);
                }
            }
            ui.animate();
        }
    }
}

#[test]
fn cleanup_feedback_only_for_recent_actions() {
    let now = Instant::now();
    assert_eq!(outcome(None, now), None);
    assert_eq!(outcome(Some(true), now), Some("Done"));
    assert_eq!(outcome(Some(false), now), Some("Oops"));
    assert_eq!(outcome(Some(true), now - std::time::Duration::from_secs(3)), None);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protect_calls_and_non_default_audio_from_memory_cleanup() {
        let app = ram::App::sample("Discord.exe", 42, 32 << 20);
        let mut snapshot = pixo_audio::Snapshot::default();
        assert!(audio_in_use(&snapshot, &app));
        snapshot.ready = true;
        snapshot.playing.push(r"C:\Apps\discord.exe".into());
        assert!(audio_in_use(&snapshot, &app));
        snapshot.playing.clear();
        snapshot.recording.push(r"C:\Apps\DISCORD.EXE".into());
        assert!(audio_in_use(&snapshot, &app));
        snapshot.recording.clear();
        snapshot.recording.push(r"C:\Apps\other-discord.exe".into());
        assert!(!audio_in_use(&snapshot, &app));
    }

    #[test]
    fn excluded_files_can_be_reviewed_again_without_becoming_selected() {
        let mut page = CleanupPage::sample_tab(1);
        for file in &mut page.plan.as_mut().unwrap().files {
            file.included = false;
        }
        assert!(page.can_review(page.selected().0));
        assert_eq!(page.selected(), (0, 0));
        page.drive = Some(b'D');
        assert!(!page.can_review(page.selected().0));
        page.drive = None;
        page.enabled.fill(false);
        assert!(!page.can_review(page.selected().0));
    }
    #[test]
    fn preview_selection_isolated_by_tab_and_drive() {
        let mut page = CleanupPage::sample_tab(0);
        assert!(page.wake.is_none());
        assert_eq!(page.selected(), (1, 872 << 20));
        page.chosen[2] = true;
        assert_eq!(page.selected(), (2, 1060 << 20));
        page.tab = 1;
        assert_eq!(page.selected(), (1, 12 << 20));
        page.enabled.fill(true);
        page.drive = Some(b'D');
        assert_eq!(page.selected(), (0, 0));
        page.drive = Some(b'C');
        assert_eq!(page.selected(), (5, 44 << 20));
        // Fixtures never start OS workers, including from review.
        page.scan(true);
        page.ram_job(true);
        assert!(page.pending.is_none() && page.ram_job.is_none());
    }
}
