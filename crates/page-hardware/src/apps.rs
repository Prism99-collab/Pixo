use super::*;
use pixo_hw::App;
use pixo_kit::{capsule, Tone};

#[derive(Default)]
pub(super) struct State {
    pub sort: usize,
    pub armed: Option<(String, f64)>,
    pub ready: bool,
    offset: usize,
    rows: Vec<App>,
}
impl State {
    pub fn visible(&self, count: usize) -> &[App] {
        let start = if count == 1 { 0 } else { self.offset };
        &self.rows[start..(start + count).min(self.rows.len())]
    }
    pub fn fresh(&mut self, apps: &[App], _wake: &Wake) {
        self.ready = true;
        self.rows.clear();
        self.rows.extend_from_slice(apps);
        self.reorder();
    }
    pub(super) fn reorder(&mut self) {
        self.rows.sort_by(|a, b| {
            match self.sort {
                1 => b.gpu.total_cmp(&a.gpu),
                2 => b.memory.cmp(&a.memory),
                3 => io_total(b).cmp(&io_total(a)),
                _ => b.cpu.total_cmp(&a.cpu),
            }
            .then_with(|| a.name.cmp(&b.name))
        });
        self.offset = self.offset.min(self.rows.len().saturating_sub(6));
    }
}
fn io_total(app: &App) -> Option<u64> {
    app.io.map(|[r, w]| r.saturating_add(w))
}

impl HardwarePage {
    pub(super) fn apps_view(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let st = &mut self.apps;
        let totals = [
            self.snap.cpu,
            self.snap.gpu_load(),
            (self.snap.memory.total > 0).then(|| self.snap.memory.percent()),
        ];
        let sort_bar = rect(r.x, r.y, 332., 27.);
        let wheel = pixo_kit::wheel_selection(ui, id("hw.sort.tabs"), sort_bar, 4, st.sort);
        let tabs_motion = pixo_kit::TabStrip::new(th, id("hw.sort.tabs"), sort_bar, st.sort);
        for (by, label) in ["CPU", "GPU", "RAM", "I/O"].iter().enumerate() {
            let rr = rect(r.x + by as f32 * 84., r.y, 80., 27.);
            let b = ui.interact(mix(id("hw.sort"), by as u64), rr);
            let color = metric(th, by);
            if b.hovered {
                ui.cursor(Cursor::Hand);
            }
            let hover = ui.feedback(mix(id("hw.sort.hover"), by as u64), &b, 0.78);
            tabs_motion.draw_above_meter(ui, by, rr, color, hover);
            ui.cv.text(
                label,
                rect(rr.x + 5., rr.y, if by == 3 { 70. } else { 30. }, 25.),
                &th.text(11.).middle().color(color),
            );
            if by < 3 {
                let value =
                    totals[by].map_or_else(|| fmt::DASH.to_string(), |v| format!("{v:.0}%"));
                ui.cv.text(
                    &value,
                    rect(rr.x + 35., rr.y, 41., 25.),
                    &th.number(13.).middle().right(),
                );
                draw::meter(
                    ui,
                    th,
                    mix(id("hw.total"), by as u64),
                    rect(rr.x + 4., rr.bottom() - 3., 72., 2.),
                    totals[by].map(|v| v / 100.),
                    color,
                    None,
                );
            } else {
                ui.cv.text(
                    "↕",
                    rect(rr.right() - 24., rr.y, 16., 25.),
                    &th.text(12.).middle().color(color),
                );
            }
            if b.hovered {
                ui.tip(&b, rr, &format!("{} · {}", t("Sort by"), label));
            }
            if b.clicked || wheel == Some(by) {
                st.sort = by;
                ui.animate();
                st.offset = 0;
                st.armed = None;
                st.reorder();
            }
        }
        ui.cv.text(
            &t("Apps"),
            rect(r.x, r.y + 30., 100., 14.),
            &th.text_dim(10.).middle(),
        );
        headings(ui, th, rect(r.x, r.y + 30., 265., 14.), st.sort);
        let wheel = ui.wheel_over(r);
        if wheel != 0. {
            st.offset = st
                .offset
                .saturating_add_signed(if wheel > 0. { -1 } else { 1 })
                .min(st.rows.len().saturating_sub(6));
            st.armed = None;
        }
        if st.rows.is_empty() {
            let label = if st.ready { "No apps" } else { "Reading…" };
            ui.cv
                .text(&t(label), rect(r.x, r.y + 54., r.w, 24.), &th.text_dim(12.));
        }
        for (i, app) in st.rows.iter().skip(st.offset).take(6).enumerate() {
            let y = r.y + 46. + 26. * i as f32;
            let rr = rect(r.x, y, 265., 25.);
            let b = ui.interact(mix(id("hw.app.row"), id(&app.name)), rr);
            if b.hovered {
                fill_shape(ui, th, rr, th.radius(5.), th.surface(0.075));
                ui.tip(
                    &b,
                    rr,
                    &format!("{} · {} {}", app.display, app.count, t("processes")),
                );
            }
            let share = match st.sort {
                0 => app.cpu / 100.,
                1 if totals[1].is_some() => app.gpu / 100.,
                2 => app.memory as f32 / self.snap.memory.total.max(1) as f32,
                3 => {
                    io_total(app).unwrap_or(0) as f32
                        / st.rows.first().and_then(io_total).unwrap_or(1).max(1) as f32
                }
                _ => 0.,
            };
            if share > 0. {
                let width = (rr.w - 23.) * share.clamp(0., 1.);
                ui.cv.fill_rrect(
                    rect(rr.x + 23., rr.bottom() - 2., width, 2.),
                    1.,
                    metric(th, st.sort).a(0.75),
                );
            }
            row(ui, th, &self.icons, app, rr, totals[1].is_some(), st.sort);
            let Some(path) = app
                .path
                .as_ref()
                .filter(|_| app.can_end && self.monitor.is_some())
            else {
                continue;
            };
            let armed = st
                .armed
                .as_ref()
                .is_some_and(|(p, when)| p == path && ui.st.time - *when < 3.);
            let (label, tone) = if armed {
                ("Confirm", Tone::Danger)
            } else {
                ("End", Tone::Plain)
            };
            if capsule(
                ui,
                th,
                mix(id("hw.apps.end"), id(path)),
                rect(r.x + 270., y + 1., 62., 23.),
                &t(label),
                tone,
            )
            .clicked
            {
                if armed {
                    st.armed = None;
                    let (path, name, wake) = (path.clone(), app.name.clone(), self.wake.clone());
                    std::thread::spawn(move || {
                        pixo_hw::end_app(&name, &path);
                        wake();
                    });
                } else {
                    st.armed = Some((path.clone(), ui.st.time));
                }
            }
        }
    }
}

pub(super) fn metric(th: &Theme, i: usize) -> pixo_ui::Color {
    use pixo_kit::sys;
    if th.is_neon() {
        // Keep identity stable across the rail, graphs, app rows and reports.
        return [
            pixo_kit::theme::NEON_CYAN,
            pixo_ui::rgb(0xC59AFF),
            pixo_ui::rgb(0x43EAC1),
            pixo_ui::rgb(0xFFA769),
        ][i];
    }
    if th.key == "mono" {
        return th.ink;
    }
    th.c([sys::CYAN, sys::PURPLE, sys::TEAL, sys::ORANGE][i])
        .mix(th.ink, 0.20)
}
fn column(r: Rect, i: usize) -> Rect {
    let x = r.right() - 146.;
    match i {
        0 => rect(x, r.y, 43., r.h),
        1 => rect(x + 45., r.y, 43., r.h),
        _ => rect(x + 90., r.y, 56., r.h),
    }
}
pub(super) fn headings(ui: &mut Ui, th: &Theme, r: Rect, sort: usize) {
    if sort == 3 {
        for (i, key) in ["Read", "Write"].iter().enumerate() {
            ui.cv.text(
                &t(key),
                io_column(r, i),
                &th.text(10.).middle().right().color(metric(th, i + 2)),
            );
        }
        return;
    }
    for (i, key) in ["CPU", "GPU", "RAM"].iter().enumerate() {
        let text = if sort == i {
            format!("{key} ↓")
        } else {
            key.to_string()
        };
        ui.cv.text(
            &text,
            column(r, i),
            &th.text(10.).color(metric(th, i)).middle().right(),
        );
    }
}
fn io_column(r: Rect, i: usize) -> Rect {
    rect(r.right() - 146. + 74. * i as f32, r.y, 72., r.h)
}
pub(super) fn row(
    ui: &mut Ui,
    th: &Theme,
    icons: &icons::Icons,
    app: &App,
    r: Rect,
    gpu_known: bool,
    sort: usize,
) {
    icons.draw(ui, th, app, rect(r.x + 1., r.cy() - 9., 18., 18.));
    let name = if app.display.is_empty() {
        &app.name
    } else {
        &app.display
    };
    ui.cv.text(
        name,
        rect(r.x + 24., r.y, r.w - 174., r.h),
        &th.text(11.).middle().trim(),
    );
    if sort == 3 {
        for i in 0..2 {
            let rate = app
                .io
                .map_or_else(|| fmt::DASH.to_owned(), |io| fmt::speed_text(io[i] as f64));
            ui.cv.text(
                &rate,
                io_column(r, i),
                &th.text(10.5)
                    .tabular()
                    .middle()
                    .right()
                    .trim()
                    .color(metric(th, i + 2)),
            );
        }
        return;
    }
    let values = [
        format!("{:.1}%", app.cpu),
        if gpu_known {
            format!("{:.1}%", app.gpu)
        } else {
            fmt::DASH.to_owned()
        },
        fmt::app_memory(app.memory),
    ];
    for (i, value) in values.iter().enumerate() {
        ui.cv.text(
            value,
            column(r, i),
            &th.text(10.5)
                .tabular()
                .middle()
                .right()
                .color(metric(th, i))
                .trim(),
        );
    }
}

#[test]
fn neon_metrics_keep_distinct_colors_before_a_warning() {
    let theme = Theme::for_key("neon", 14);
    for index in 0..4 {
        for other in 0..index {
            assert_ne!(metric(&theme, index), metric(&theme, other));
        }
    }
}
