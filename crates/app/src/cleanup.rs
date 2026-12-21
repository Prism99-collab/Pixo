//! A user-initiated cleanup session. Never runs on a timer or in the background
//! except to finish a requested scan or confirmed removal.
mod cache;
mod ram;
use cache::Plan;
use pixo_core::{loc::t, Wake};
use pixo_kit::{capsule, fill_shape, row_button, Cmd, Cx, MenuItem, Page, Tone};
use pixo_ui::{id, pt, rect, rgb, Paint, Rect, Stroke, Ui};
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
type ScanResult = (Plan, Option<(usize, u64, usize)>);
pub struct CleanupPage {
    wake: Option<Wake>,
    ram: Memory,
    next: f64,
    plan: Option<Plan>,
    days: u64,
    pending: Option<mpsc::Receiver<ScanResult>>,
    enabled: [bool; 3],
    tab: usize,
    apps: Vec<ram::App>,
    ram_job: Option<mpsc::Receiver<(Vec<ram::App>, String)>>,
    index: usize,
    review: Option<Instant>,
    status: String,
}
impl CleanupPage {
    pub fn new(wake: Wake) -> Self {
        Self {
            wake: Some(wake),
            ram: Memory::default(),
            next: 0.,
            plan: None,
            days: 7,
            pending: None,
            enabled: [true, false, false],
            tab: 0,
            apps: vec![],
            ram_job: None,
            index: 0,
            review: None,
            status: String::new(),
        }
    }
    pub fn sample() -> Self {
        let mut p = Self::new(pixo_core::no_wake());
        p.wake = None;
        p.ram = Memory {
            used: Some(62),
            available: Some(6_500_000_000),
            pixo: Some(95_000_000),
        };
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
        let old = self.plan.take().filter(|_| remove);
        let selected = self.enabled;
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
                    let total = p.totals(selected).0;
                    let (n, b) = cache::clear(&p, selected, days);
                    (n, b, total - n)
                });
                let _ = tx.send((cache::scan(days), result));
                wake();
            });
    }
    fn ram_job(&mut self, app: Option<ram::App>) {
        let Some(wake) = self.wake.clone() else {
            return;
        };
        if self.ram_job.is_some() || self.pending.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.ram_job = Some(rx);
        self.apps.clear();
        self.index = 0;
        self.status = t(if app.is_some() {
            "Optimizing…"
        } else {
            "Checking activity for 2 seconds…"
        });
        let _ = std::thread::Builder::new()
            .name("cleanup-ram".into())
            .spawn(move || {
                let result = if let Some(app) = app {
                    let status = match ram::trim(&app) {
                        Some(0) => t("Trimmed · no measured drop"),
                        Some(n) => format!("{} · {}", t("Working set down"), bytes(n)),
                        None => t("App changed or busy · skipped"),
                    };
                    (vec![], status)
                } else {
                    let apps = ram::scan();
                    let status = if apps.is_empty() {
                        t("No eligible idle apps")
                    } else {
                        String::new()
                    };
                    (apps, status)
                };
                let _ = tx.send(result);
                wake();
            });
    }
    fn poll(&mut self) {
        if let Some(rx) = self.ram_job.as_ref() {
            match rx.try_recv() {
                Ok((apps, status)) => {
                    self.apps = apps;
                    self.status = status;
                    self.next = 0.;
                }
                Err(mpsc::TryRecvError::Empty) => return,
                Err(_) => self.status = t("Interrupted. Try again."),
            }
            self.ram_job = None;
        }
        let Some(rx) = self.pending.as_ref() else {
            return;
        };
        match rx.try_recv() {
            Ok((p, done)) => {
                self.status = if let Some((n, b, skipped)) = done {
                    format!(
                        "{} {n} · {} · {} {skipped}",
                        t("Removed"),
                        bytes(b),
                        t("Skipped")
                    )
                } else {
                    String::new()
                };
                self.plan = Some(p);
            }
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => {
                self.status = t("Scan interrupted. Try again.");
            }
        }
        self.pending = None;
    }
}

impl Page for CleanupPage {
    fn shown(&mut self, _: &mut Cx) {
        self.next = 0.;
    }
    fn hidden(&mut self) {
        self.review = None;
        self.index = 0;
    }
    fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        self.poll();
        if cx.current && self.wake.is_some() {
            if ui.st.time >= self.next {
                self.ram = memory();
                self.next = ui.st.time + 2.;
            }
            ui.wake_in((self.next - ui.st.time).max(0.01));
        }
        let th = cx.th;
        let at = |x, y, w, h| rect(r.x + x + 17., r.y + y + 5., w, h);
        let mint = rgb(0x57E2BD).mix(th.ink, 0.15);
        let ice = rgb(0x74C9FF).mix(th.ink, 0.15);
        let gold = rgb(0xFFC573).mix(th.ink, 0.12);
        let card = at(0., 0., 132., 164.);
        let center = pt(card.cx(), card.y + 56.);
        ui.cv.fill_oval(
            rect(center.x - 65., center.y - 55., 130., 138.),
            Paint::glow(mint.a(0.135)),
        );
        let perc = self.ram.used.unwrap_or(0) as f32;
        let animated = ui
            .spring_with(id("clean.ram"), perc, 0.32, 1.)
            .clamp(0., 100.);
        let stroke = Stroke::round(4.);
        ui.cv.arc(center, 44., 132., 276., th.ink.a(0.11), &stroke);
        if animated > 0.1 {
            ui.cv.arc(
                center,
                44.,
                132.,
                276. * animated / 100.,
                if perc > 86. { gold } else { mint },
                &stroke,
            );
        }
        ui.cv.text(
            &self
                .ram
                .used
                .map_or_else(|| "—".into(), |n| format!("{n}%")),
            at(0., 32., 132., 32.),
            &th.number(23.).semibold().middle().center(),
        );
        ui.cv.text(
            &t("RAM used"),
            at(0., 62., 132., 19.),
            &th.text_dim(11.).middle().center().trim(),
        );
        ui.cv.text(
            &self.ram.available.map_or_else(|| "—".into(), bytes),
            at(0., 100., 132., 25.),
            &th.number(16.).semibold().middle().center().color(mint),
        );
        ui.cv.text(
            &t("Available"),
            at(0., 123., 132., 17.),
            &th.text_dim(11.).middle().center().trim(),
        );
        ui.cv.fill_rect(at(139., 6., 1., 152.), th.ink.a(0.1));

        let busy = self.pending.is_some() || self.ram_job.is_some();
        let live = cx.current && self.wake.is_some();
        if capsule(
            ui,
            th,
            id("clean.storage"),
            at(0., 168., 134., 30.),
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
        ui.push_disabled(busy || self.review.is_some());
        let tab = pixo_kit::tab_segment(
            ui,
            th,
            id("clean.tabs"),
            at(151., 0., 252., 27.),
            &[&t("Memory"), &t("Disk cache")],
            self.tab,
        );
        ui.pop();
        if let Some(tab) = tab.filter(|i| *i != self.tab && !busy && self.review.is_none()) {
            self.tab = tab;
            self.index = 0;
            self.status.clear();
            if tab == 1 && self.plan.is_none() {
                self.scan(false);
            }
            ui.animate();
        }
        let (count, size) = self
            .plan
            .as_ref()
            .map_or((0, 0), |p| p.totals(self.enabled));
        let disk = self.tab == 1;
        if let Some(start) = self.review {
            let remaining = 60. - start.elapsed().as_secs_f64();
            ui.wake_in(remaining.max(0.01));
            if remaining <= 0.
                || capsule(
                    ui,
                    th,
                    id("clean.back"),
                    at(151., 168., 100., 30.),
                    &t("Cancel"),
                    Tone::Plain,
                )
                .clicked
            {
                self.review = None;
                if disk {
                    self.index = 0;
                }
                ui.animate();
                return;
            }
            let (title, detail, action) = if disk {
                self.pager(ui, cx, r, count);
                if let Some((name, n)) = self
                    .plan
                    .as_ref()
                    .and_then(|p| p.preview(self.enabled, self.index))
                {
                    let region = at(151., 65., 252., 20.);
                    let info = format!("{}  ·  {name}", bytes(n));
                    ui.cv.text(&info, region, &th.text(11.).middle().trim());
                    let resp = ui.interact(id("clean.detail"), region);
                    ui.tip(&resp, region, &info);
                }
                let warn = if self.enabled[2] {
                    t("Shaders may stutter while rebuilding.")
                } else {
                    t("Caches rebuild when needed.")
                };
                (
                    format!("{} {} · {}", count, t("files"), bytes(size)),
                    format!("{}\n{warn}", t("Permanently remove all selected files?")),
                    t("Delete files"),
                )
            } else if let Some(app) = self.apps.get(self.index) {
                (format!("{} · PID {}",app.name,app.pid),
                    format!("{} · {}\n{}",bytes(app.size),t("Working set"),t("Trim this minimized app? It may respond more slowly when restored. RAM can refill.")),t("Trim app"))
            } else {
                (t("Pixo graphics"), t("Release cached graphics in Pixo only. Other apps and files stay untouched."), t("Release cache"))
            };
            ui.cv.text(
                &title,
                at(151., if disk { 87. } else { 37. }, 252., 21.),
                &th.title(13.).middle().trim(),
            );
            ui.cv.text(
                &detail,
                at(
                    151.,
                    if disk { 110. } else { 66. },
                    252.,
                    if disk { 55. } else { 96. },
                ),
                &th.text(11.5).wrap(),
            );
            if capsule(
                ui,
                th,
                id("clean.confirm"),
                at(258., 168., 145., 30.),
                &action,
                Tone::Accent,
            )
            .clicked
                && live
                && !busy
            {
                self.review = None;
                if disk {
                    self.scan(true);
                    self.index = 0;
                } else if let Some(app) = self.apps.get(self.index).cloned() {
                    self.ram_job(Some(app));
                } else {
                    cx.cmds.push(Cmd::TrimGraphics);
                    self.status = t("Pixo graphics cache released");
                    self.next = 0.;
                }
                ui.animate();
            }
            return;
        }

        ui.push_disabled(busy);
        if !disk {
            self.pager(ui, cx, r, self.apps.len() + 1);
            let (label, usage, desc) = if let Some(app) = self.apps.get(self.index) {
                (
                    app.name.clone(),
                    format!("{} · PID {}", bytes(app.size), app.pid),
                    t("Minimized · working set, not guaranteed savings"),
                )
            } else {
                (
                    t("Pixo graphics"),
                    self.ram.pixo.map_or_else(|| "—".into(), bytes),
                    t("Pixo RAM · only graphics cache is released"),
                )
            };
            ui.cv.text(
                &label,
                at(151., 69., 250., 22.),
                &th.title(15.).middle().trim(),
            );
            ui.cv.text(
                &usage,
                at(151., 92., 250., 22.),
                &th.number(15.).semibold().middle().color(mint).trim(),
            );
            ui.cv
                .text(&desc, at(151., 116., 252., 28.), &th.text_dim(10.5).wrap());
        } else {
            let age = id("clean.age");
            let b = at(151., 31., 115., 24.);
            if capsule(
                ui,
                th,
                age,
                b,
                &format!("{}+ {}  ▾", self.days, t("days")),
                Tone::Plain,
            )
            .clicked
            {
                cx.menu.open(
                    ui,
                    age,
                    b,
                    [7, 14, 30, 90]
                        .iter()
                        .map(|d| {
                            MenuItem::new(&format!("{d}+ {}", t("days"))).checked(*d == self.days)
                        })
                        .collect(),
                );
            }
            if let Some(&days) = cx
                .menu
                .picked(age)
                .and_then(|i| [7, 14, 30, 90].get(i))
                .filter(|_| !busy)
            {
                self.days = days;
                self.scan(false);
            }
            if capsule(
                ui,
                th,
                id("clean.temp"),
                at(270., 31., 133., 24.),
                &t("Windows temp ↗"),
                Tone::Plain,
            )
            .clicked
                && live
            {
                if !crate::search_page::launch("ms-settings:storagerecommendations") {
                    self.status = t("Storage → Temporary files");
                }
            }
            for (i, (label, tip, c)) in [
                (
                    "Pixo previews",
                    "Download thumbnails and temporary previews",
                    mint,
                ),
                (
                    "Windows thumbnails",
                    "Unused Explorer thumbnail caches",
                    ice,
                ),
                (
                    "DirectX shaders",
                    "Games may stutter while shaders rebuild",
                    gold,
                ),
            ]
            .iter()
            .enumerate()
            {
                let b = at(151., 58. + i as f32 * 29., 252., 28.);
                let hit = row_button(ui, th, id("clean.option") + i as u64, b);
                if hit.hovered {
                    fill_shape(ui, th, b, 7., c.a(0.09));
                }
                ui.tip(&hit, b, &t(tip));
                if hit.clicked && !busy {
                    self.enabled[i] = !self.enabled[i];
                    self.status.clear();
                    ui.animate();
                }
                let active = self.enabled[i];
                ui.cv.text(
                    if active { "\u{E73E}" } else { "\u{E739}" },
                    rect(b.x, b.y, 23., 28.),
                    &th.icon(14.)
                        .middle()
                        .color(if active { *c } else { th.dim }),
                );
                ui.cv.text(
                    &t(label),
                    rect(b.x + 24., b.y, 155., 28.),
                    &th.text(11.5).middle().trim(),
                );
                let detail = self
                    .plan
                    .as_ref()
                    .map_or_else(|| "…".into(), |p| bytes(p.bytes[i]));
                ui.cv.text(
                    &detail,
                    rect(b.x + 180., b.y, 72., 28.),
                    &th.number(11.).middle().right().color(*c).trim(),
                );
            }
        }
        let hint = if !self.status.is_empty() {
            self.status.clone()
        } else if !disk {
            t("Scan minimized apps idle for 2 seconds")
        } else if self.plan.as_ref().is_some_and(|p| p.partial) {
            t("Partial scan · some files skipped")
        } else {
            format!("{} · {count} · {}", t("Selected"), bytes(size))
        };
        ui.cv.text(
            &hint,
            at(151., 145., 252., 19.),
            &th.text_dim(10.5).middle().trim(),
        );
        if capsule(
            ui,
            th,
            id("clean.scan"),
            at(151., 168., 118., 30.),
            &t(if disk { "Rescan" } else { "Scan apps" }),
            Tone::Plain,
        )
        .clicked
            && live
            && !busy
        {
            if disk {
                self.scan(false);
            } else {
                self.ram_job(None);
            }
        }
        let can = (!disk || count > 0) && self.pending.is_none() && self.ram_job.is_none();
        ui.push_disabled(!can);
        if capsule(
            ui,
            th,
            id("clean.review"),
            at(275., 168., 128., 30.),
            &t("Review"),
            Tone::Accent,
        )
        .clicked
            && can
            && live
        {
            self.review = Some(Instant::now());
            ui.animate();
        }
        ui.pop();
        ui.pop();
    }
}
impl CleanupPage {
    fn pager(&mut self, ui: &mut Ui, cx: &Cx, r: Rect, len: usize) {
        if len == 0 {
            return;
        }
        let b = rect(r.x + 168., r.y + 37., 252., 28.);
        let step = ui.wheel_over(b);
        let prev = capsule(
            ui,
            cx.th,
            id("clean.prev"),
            rect(b.x, b.y, 43., 28.),
            "‹",
            Tone::Plain,
        );
        let next = capsule(
            ui,
            cx.th,
            id("clean.next"),
            rect(b.right() - 43., b.y, 43., 28.),
            "›",
            Tone::Plain,
        );
        if prev.clicked || step > 0. {
            self.index = (self.index + len - 1) % len;
            ui.animate();
        }
        if next.clicked || step < 0. {
            self.index = (self.index + 1) % len;
            ui.animate();
        }
        let label = if self.tab == 1 { t("File") } else { t("App") };
        ui.cv.text(
            &format!("{label} {} / {len}", self.index + 1),
            rect(b.x + 45., b.y, 162., 28.),
            &cx.th.text(11.).middle().center().trim(),
        );
    }
}
