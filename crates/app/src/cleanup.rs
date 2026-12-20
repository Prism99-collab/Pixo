//! A user-initiated cleanup session. Never runs on a timer or in the background
//! except to finish a requested scan or confirmed removal.
mod cache;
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
            enabled: [true, true, true],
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
        let selected = [self.enabled[1], self.enabled[2]];
        let days = self.days;
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.status = t(if remove {
            "Cleaning previews…"
        } else {
            "Scanning Pixo cache…"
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
    fn poll(&mut self) {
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
        if self.plan.is_none() {
            self.scan(false)
        }
    }
    fn hidden(&mut self) {
        self.review = None;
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
        let (count, size) = self
            .plan
            .as_ref()
            .map_or((0, 0), |p| p.totals([self.enabled[1], self.enabled[2]]));
        let busy = self.pending.is_some();
        if let Some(start) = self.review {
            let expired = start.elapsed().as_secs() >= 60;
            let text = if count > 0 {
                format!(
                    "{}  ·  {count}  ·  {}\n{}{}",
                    t("Pixo previews"),
                    bytes(size),
                    t("Permanently remove selected cache files? Originals stay untouched."),
                    if self.enabled[0] {
                        format!("\n{}", t("Also release Pixo graphics cache."))
                    } else {
                        String::new()
                    }
                )
            } else {
                t("Release Pixo graphics cache only. Apps and files stay open. Windows manages system RAM.")
            };
            ui.cv.text(
                &t("Review cleanup"),
                at(153., 2., 253., 26.),
                &th.title(15.).middle().trim(),
            );
            ui.cv
                .text(&text, at(153., 34., 251., 106.), &th.text(12.).wrap());
            if expired
                || capsule(
                    ui,
                    th,
                    id("clean.back"),
                    at(153., 164., 106., 33.),
                    &t("Cancel"),
                    Tone::Plain,
                )
                .clicked
            {
                self.review = None;
                ui.animate();
                return;
            }
            if capsule(
                ui,
                th,
                id("clean.confirm"),
                at(266., 164., 140., 33.),
                &t(if count > 0 {
                    "Delete cache"
                } else {
                    "Release cache"
                }),
                Tone::Accent,
            )
            .clicked
                && cx.current
                && self.wake.is_some()
            {
                self.review = None;
                if self.enabled[0] {
                    cx.cmds.push(Cmd::TrimGraphics);
                    self.status = t("Pixo graphics cache released");
                    self.next = 0.;
                }
                if count > 0 {
                    self.scan(true)
                }
                ui.animate();
            }
            return;
        }
        let age = id("clean.age");
        let age_box = at(151., 0., 120., 26.);
        if capsule(
            ui,
            th,
            age,
            age_box,
            &format!("{}+ {}  ▾", self.days, t("days")),
            Tone::Plain,
        )
        .clicked
            && !busy
        {
            cx.menu.open(
                ui,
                age,
                age_box,
                [7, 14, 30, 90]
                    .iter()
                    .map(|d| MenuItem::new(&format!("{d}+ {}", t("days"))).checked(*d == self.days))
                    .collect(),
            );
        }
        if let Some(&days) = cx.menu.picked(age).and_then(|i| [7, 14, 30, 90].get(i)) {
            self.days = days;
            self.scan(false);
        }
        if capsule(
            ui,
            th,
            id("clean.scan"),
            at(278., 0., 128., 26.),
            &t(if busy { "Working…" } else { "Scan again" }),
            Tone::Plain,
        )
        .clicked
            && !busy
        {
            self.scan(false)
        }
        let rows = [
            ("Pixo RAM", "Clears cached graphics only", "\u{E950}", mint),
            (
                "Download previews",
                "Cached pictures, never downloads",
                "\u{EB9F}",
                ice,
            ),
            (
                "Temporary previews",
                "Abandoned thumbnail files",
                "\u{E8A5}",
                gold,
            ),
        ];
        for (i, (label, tip, glyph, c)) in rows.iter().enumerate() {
            let b = at(151., 31. + i as f32 * 38., 255., 36.);
            let active = self.enabled[i];
            let hit = row_button(ui, th, id("clean.option") + i as u64, b);
            if hit.hovered {
                fill_shape(ui, th, b, 7., c.a(0.09));
            }
            ui.tip(&hit, b, &t(tip));
            if hit.clicked && !busy {
                self.enabled[i] = !active;
                ui.animate();
            }
            ui.cv.text(
                glyph,
                rect(b.x, b.y, 24., 36.),
                &th.icon(15.).color(*c).middle().center(),
            );
            ui.cv.text(
                &t(label),
                rect(b.x + 31., b.y, 188., 19.),
                &th.text(12.).semibold().middle().trim(),
            );
            let detail = if i == 0 {
                format!(
                    "{}  ·  {}",
                    self.ram.pixo.map_or_else(|| "—".into(), bytes),
                    t("Current use")
                )
            } else if let Some(p) = &self.plan {
                format!(
                    "{}  ·  {} {}",
                    bytes(p.bytes[i - 1]),
                    p.counts[i - 1],
                    t("files")
                )
            } else {
                "…".into()
            };
            ui.cv.text(
                &detail,
                rect(b.x + 31., b.y + 17., 187., 17.),
                &th.text_dim(10.5).middle().trim(),
            );
            ui.cv.text(
                if active { "\u{E73E}" } else { "\u{E739}" },
                rect(b.right() - 29., b.y, 28., 36.),
                &th.icon(15.)
                    .color(if active { *c } else { th.dim })
                    .middle()
                    .center(),
            );
        }
        let hint = if !self.status.is_empty() {
            self.status.clone()
        } else if self.plan.as_ref().is_some_and(|p| p.partial) {
            t("Partial scan · some files skipped")
        } else {
            format!("{}  ·  {}", t("Selected files"), bytes(size))
        };
        ui.cv.text(
            &hint,
            at(153., 146., 253., 18.),
            &th.text_dim(10.5).middle().trim(),
        );
        if capsule(
            ui,
            th,
            id("clean.storage"),
            at(0., 172., 134., 31.),
            &t("Windows storage"),
            Tone::Plain,
        )
        .clicked
            && cx.current
            && self.wake.is_some()
        {
            if !crate::search_page::launch("ms-settings:storagesense") {
                self.status = t("Open Storage in Windows Settings");
            }
        }
        let can = !busy && (self.enabled[0] || count > 0);
        ui.push_disabled(!can);
        if capsule(
            ui,
            th,
            id("clean.review"),
            at(151., 172., 255., 31.),
            &t(if can {
                "Review cleanup"
            } else if busy {
                "Working…"
            } else {
                "Nothing selected"
            }),
            if can { Tone::Accent } else { Tone::Plain },
        )
        .clicked
            && can
            && cx.current
        {
            self.review = Some(Instant::now());
            ui.animate();
        }
        ui.pop();
    }
}
