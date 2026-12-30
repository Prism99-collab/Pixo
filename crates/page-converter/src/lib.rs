//! Notch converter. Input and rates live independently so late replies never replace edits.
mod rates;
mod sheet;
mod state;

use pixo_core::{loc::t, store, Wake};
use pixo_kit::{capsule, circle_button, fill_shape, tab_segment, stroke_shape, Cmd, Cx, Page, Tone};
use pixo_search::converter as cv;
use pixo_ui::{id, rect, vk, EditStyle, Rect, Ui};
use rates::Rates;
use state::State;
use std::sync::mpsc::{Receiver, TryRecvError};

#[derive(Clone, Copy, PartialEq)]
enum Sheet {
    Category,
    Side(usize),
    Results,
}

pub struct ConverterPage {
    wake: Wake,
    live: bool,
    loaded: bool,
    loading: Option<Receiver<(State, Rates)>>,
    saves: store::SaveQueue,
    state: State,
    input: String,
    rates: Rates,
    pending: Option<Receiver<Option<Rates>>>,
    failed: bool,
    sheet: Option<Sheet>,
    choices: Option<sheet::Choices>,
    query: String,
    offset: usize,
    typing: bool,
    saved_at: Option<f64>,
    copied_until: f64,
}
impl ConverterPage {
    pub fn new(wake: Wake) -> Self {
        Self {
            wake,
            live: true,
            loaded: false,
            loading: None,
            saves: Default::default(),
            state: State::default(),
            input: "100".into(),
            rates: Rates::default(),
            pending: None,
            failed: false,
            sheet: None,
            choices: None,
            query: String::new(),
            offset: 0,
            typing: false,
            saved_at: None,
            copied_until: 0.,
        }
    }
    pub fn sample() -> Self {
        let mut preview = Self::new(pixo_core::no_wake());
        preview.live = false;
        preview.loaded = true;
        preview
    }
    fn save(&mut self) {
        if self.saved_at.take().is_some() && self.live {
            self.saves.save("converter.json", self.state.clone());
        }
    }
    fn accept_saved(&mut self, (state, rates): (State, Rates)) {
        self.loading = None;
        self.loaded = true;
        self.input.clone_from(&state.value);
        self.state = state;
        self.rates = rates;
        self.refresh(false);
    }
    fn refresh(&mut self, forced: bool) {
        if self.live
            && self.pending.is_none()
            && self.state.money()
            && (forced || !self.rates.fresh())
        {
            self.pending = Some(rates::request(self.wake.clone()));
            self.failed = false;
        }
    }
    fn keyboard(&mut self, ui: &mut Ui, cx: &mut Cx, on: bool) {
        if on == self.typing {
            return;
        }
        self.typing = on;
        if !on {
            ui.set_focus(0);
        }
        cx.cmds.push(Cmd::WantKeyboard(on));
        cx.cmds.push(Cmd::HoldOpen(on));
    }
    fn open(&mut self, ui: &mut Ui, cx: &mut Cx, sheet: Option<Sheet>) {
        if sheet.is_some() && cx.current {
            *ui.edit_state(id("cv.search")) = Default::default();
            ui.set_focus(id("cv.search"));
            self.keyboard(ui, cx, true);
        } else {
            self.keyboard(ui, cx, false);
        }
        self.sheet = sheet;
        self.choices = None;
        self.query.clear();
        self.offset = 0;
    }
    fn changed(&mut self, ui: &mut Ui) {
        self.saved_at = Some(ui.st.time + 0.45);
        ui.wake_in(0.46);
    }
    fn amount(&self, to: &str) -> String {
        cv::try_parse(&self.input)
            .and_then(|v| self.state.result(v, to, &self.rates))
            .unwrap_or_default()
    }
    fn fields(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let money = self.state.money();
        let tabs = rect(r.x, r.y, 186., 28.);
        if let Some(i) = tab_segment(
            ui,
            th,
            id("cv.mode"),
            tabs,
            &[&t("Units"), &t("Currency")],
            money as usize,
        ) {
            self.state.mode = if i == 1 { "currency" } else { "units" }.into();
            self.changed(ui);
            self.refresh(false);
            pixo_sound::play("Pick");
        }
        let money = self.state.money();
        let head = rect(tabs.right() + 12., r.y, r.w - tabs.w - 12., 28.);
        if money {
            let status = if self.pending.is_some() {
                t("Updating…")
            } else if self.failed {
                t("Retry")
            } else {
                self.rates.date.clone()
            };
            if capsule(
                ui,
                th,
                id("cv.refresh"),
                head,
                &format!("{}  ↻", status),
                Tone::Plain,
            )
            .clicked
            {
                self.refresh(true);
            }
        } else {
            let label = format!("{}  ·  {}  ▾", t("Category"), t(&self.state.cat));
            if capsule(ui, th, id("cv.category"), head, &label, Tone::Plain).clicked {
                self.open(ui, cx, Some(Sheet::Category));
            }
            let wheel = pixo_kit::wheel_step(ui, id("cv.category"), head);
            if wheel != 0. {
                let n = cv::CATEGORIES.len();
                let i = cv::CATEGORIES
                    .iter()
                    .position(|c| c.key == self.state.cat)
                    .unwrap_or(0);
                self.state.cat = cv::CATEGORIES[(i + if wheel < 0. { 1 } else { n - 1 }) % n]
                    .key
                    .into();
                self.changed(ui);
            }
        }
        let pair = self.state.pair().map(String::from);
        let w = (r.w - 42.) * 0.5;
        let left = rect(r.x, r.y + 40., w, 95.);
        let right = rect(r.right() - w, left.y, w, left.h);
        for (i, a) in [left, right].into_iter().enumerate() {
            fill_shape(ui, th, a, th.radius(15.), &th.tile);
            stroke_shape(
                ui,
                th,
                a.inset(0.5),
                th.radius(15.),
                if i == 0 && ui.has_focus(id("cv.input")) {
                    th.accent.a(0.78)
                } else {
                    th.line
                },
                1.,
            );
            let key = &pair[i];
            let name = cv::find_unit(&self.state.cat, key)
                .map(|u| format!("{}  ·  {}", self.state.symbol(key), t(u.name)))
                .unwrap_or_else(|| key.clone());
            let area = rect(a.x + 8., a.y + 8., a.w - 16., 26.);
            let resp =
                pixo_kit::row_button(ui, th, id(if i == 0 { "cv.from" } else { "cv.to" }), area);
            ui.cv.text(
                &name,
                rect(area.x + 4., area.y, area.w - 23., area.h),
                &th.text(11.5).semibold().middle().trim(),
            );
            ui.cv.text(
                "▾",
                rect(area.right() - 15., area.y, 14., area.h),
                &th.text_dim(12.).middle(),
            );
            if resp.clicked {
                self.open(ui, cx, Some(Sheet::Side(i)));
            }
            ui.cv
                .fill_rect(rect(a.x + 12., a.y + 39., a.w - 24., 1.), th.line);
        }
        let entry = rect(left.x + 12., left.y + 45., w - 24., 44.);
        // Windows routes Shift+wheel to the horizontal axis for page navigation.
        // Claim it here only over the amount, reversing the horizontal sign.
        let wheel = if cx.current && ui.input.shift && ui.contains_mouse(entry) {
            let ticks = -std::mem::take(&mut ui.input.wheel_h);
            pixo_kit::accumulate_step(ui, id("cv.tens"), ticks)
        } else {
            pixo_kit::wheel_step(ui, id("cv.ones"), entry)
        };
        if wheel != 0. {
            let step = if ui.input.shift { 10. } else { 1. };
            let mut v = cv::try_parse(&self.input).unwrap_or(0.) + step * wheel.signum() as f64;
            v = (v * 1e6).round_ties_even() / 1e6;
            if money || self.state.cat != "Temperature" {
                v = v.max(0.)
            }
            self.input = if money {
                cv::money(v, false)
            } else {
                cv::format(v)
            };
            ui.edit_state(id("cv.input")).to_end(&self.input);
            self.state.value.clone_from(&self.input);
            self.changed(ui);
        }
        let sz = match self.input.len() {
            0..=9 => 26.,
            10..=11 => 22.,
            12..=15 => 18.,
            _ => 14.,
        };
        let edit = ui.edit(
            id("cv.input"),
            entry,
            &mut self.input,
            &EditStyle::new(th.number(sz).semibold()).placeholder("0"),
        );
        if edit.changed && cv::try_parse(&self.input).is_some() {
            self.state.value.clone_from(&self.input);
            self.changed(ui);
        }
        if edit.gained_focus {
            self.keyboard(ui, cx, true);
        }
        if self.sheet.is_none()
            && (edit.submitted || (self.typing && !edit.focused && !edit.gained_focus))
        {
            self.keyboard(ui, cx, false);
        }
        let result = self.amount(&pair[1]);
        let sz = if result.len() > 11 {
            14.
        } else if result.len() > 8 {
            19.
        } else {
            25.
        };
        ui.cv.text(
            if result.is_empty() { "—" } else { &result },
            rect(right.x + 12., entry.y, w - 24., entry.h),
            &th.number(sz).semibold().middle().trim().color(th.accent),
        );
        let swap = rect(r.cx() - 16., left.cy() - 16., 32., 32.);
        let turn = ui.tween(id("cv.swap.spin"), 0., 0.32, pixo_ui::Ease::OutCubic);
        ui.cv.push_rotate(turn, swap.center());
        let resp = circle_button(ui, th, id("cv.swap"), swap, "\u{E8CB}", 13.);
        ui.cv.pop();
        ui.tip(&resp, swap, &t("Swap"));
        if resp.clicked {
            if !ui.st.reduce_motion {
                ui.tween_restart(id("cv.swap.spin"), turn - 180.);
                ui.animate();
            }
            self.state.pick(0, &pair[1]);
            if !result.is_empty() {
                self.input = result.replace(',', "");
                self.state.value.clone_from(&self.input);
            }
            self.keyboard(ui, cx, false);
            self.changed(ui);
            pixo_sound::play("Tap");
        }
        let rate = self
            .state
            .result(1., &pair[1], &self.rates)
            .map(|v| {
                format!(
                    "1 {}  =  {} {}",
                    self.state.symbol(&pair[0]),
                    v,
                    self.state.symbol(&pair[1])
                )
            })
            .unwrap_or_else(|| t("Rates unavailable"));
        let note = rect(r.x + 2., r.y + 141., r.w - 4., 21.);
        let provider = match (money, self.rates.source.as_str()) {
            (true, "er") => Some(("ExchangeRate-API", "https://www.exchangerate-api.com")),
            (true, "ecb") => Some(("ECB", "https://www.frankfurter.app")),
            _ => None,
        };
        let mut rate_box = note;
        if let Some((label, url)) = provider {
            let link = rect(note.right() - 110., note.y, 110., note.h);
            rate_box.w -= link.w + 6.;
            let hit = ui.interact(id("cv.provider"), link);
            if hit.hovered {
                ui.cursor(pixo_ui::Cursor::Hand);
            }
            ui.tip(&hit, link, url);
            let ink = if hit.hovered { th.accent } else { th.dim };
            ui.cv
                .text(label, link, &th.text_dim(10.).color(ink).right().middle());
            if hit.clicked && cx.current && self.live {
                let opened = std::process::Command::new("explorer.exe")
                    .arg(url)
                    .spawn()
                    .is_ok();
                pixo_sound::play(if opened { "Open" } else { "Oops" });
            }
        }
        ui.cv
            .text(&rate, rate_box, &th.text_dim(11.).middle().trim());
        let more = rect(r.x, r.bottom() - 30., w, 29.);
        if capsule(
            ui,
            th,
            id("cv.more"),
            more,
            &t("Other results"),
            Tone::Plain,
        )
        .clicked
        {
            self.open(ui, cx, Some(Sheet::Results));
        }
        let copied = ui.st.time < self.copied_until;
        if copied {
            ui.wake_in(self.copied_until - ui.st.time);
        }
        let copy = rect(right.x, more.y, w, 29.);
        let label = t(if copied { "Copied" } else { "Copy the result" });
        if capsule(
            ui,
            th,
            id("cv.copy"),
            copy,
            &label,
            if result.is_empty() {
                Tone::Plain
            } else {
                Tone::Accent
            },
        )
        .clicked
            && !result.is_empty()
            && pixo_ui::win::set_clipboard_text(&result)
        {
            self.copied_until = ui.st.time + 1.2;
            ui.wake_in(1.21);
            pixo_sound::play("Copy");
        }
    }
}
impl Page for ConverterPage {
    fn shown(&mut self, _: &mut Cx) {
        if self.loaded {
            self.refresh(false);
        } else if self.loading.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            let wake = self.wake.clone();
            let load = || {
                let mut state: State = store::load("converter.json").unwrap_or_default();
                state.normalize();
                (state, store::load("fx.json").unwrap_or_default())
            };
            if std::thread::Builder::new().name("converter-load".into()).spawn(move || {
                if tx.send(load()).is_ok() { wake(); }
            }).is_ok() {
                self.loading = Some(rx);
            } else {
                self.accept_saved(load());
            }
        }
    }
    fn hidden(&mut self) {
        self.typing = false;
        self.save();
    }
    fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        if let Some(rx) = &self.loading {
            match rx.try_recv() {
                Ok(data) => self.accept_saved(data),
                Err(TryRecvError::Empty) => {
                    ui.cv.text(&t("Loading…"), r, &cx.th.text_dim(12.).middle().center());
                    return;
                }
                Err(TryRecvError::Disconnected) => {
                    self.loading = None;
                    self.shown(cx);
                    ui.animate();
                    return;
                }
            }
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(Some(rates)) => {
                    self.rates = rates;
                    self.choices = None;
                    self.pending = None;
                }
                Err(TryRecvError::Empty) => {}
                _ => {
                    self.pending = None;
                    self.failed = true;
                }
            }
        }
        if let Some(at) = self.saved_at {
            if ui.st.time >= at {
                self.save()
            } else {
                ui.wake_in(at - ui.st.time)
            }
        }
        if cx.current && ui.take_key(vk::ESCAPE, false, false) {
            self.open(ui, cx, None);
        }
        let body = r.inset_xy(18., 7.);
        if let Some(sheet) = self.sheet {
            self.draw_sheet(ui, cx, body, sheet);
        } else {
            self.fields(ui, cx, body);
        }
    }
}
#[test]
fn pending_load_survives_reopening_and_only_applies_once() {
    let mut page = ConverterPage::sample();
    let (tx, rx) = std::sync::mpsc::channel();
    page.loaded = false;
    page.loading = Some(rx);
    page.hidden();
    let mut settings = Default::default();
    let mut menu = Default::default();
    let mut cmds = Vec::new();
    let mut cx = Cx {
        settings: &mut settings, th: &pixo_kit::Theme::for_key("mono", 12),
        menu: &mut menu, cmds: &mut cmds, current: true,
    };
    page.shown(&mut cx);
    let mut state = State::default();
    state.value = "42".into();
    tx.send((state, Rates::default())).unwrap();
    let saved = page.loading.as_ref().unwrap().try_recv().unwrap();
    page.accept_saved(saved);
    assert!(page.loading.is_none() && page.loaded);
    assert_eq!(page.input, "42");
    page.input = "53".into();
    page.shown(&mut cx);
    assert_eq!(page.input, "53");
}

#[test]
fn amount_wheel_and_sheet_focus_stay_local() {
    pixo_ui::win::init_com();
    let gfx = pixo_ui::Gfx::new(true).unwrap();
    let surface = gfx.offscreen(440, 216, 1.).unwrap();
    let mut page = ConverterPage::sample();
    let th = pixo_kit::Theme::for_key("mono", 12);
    let mut settings = Default::default();
    let mut menu = Default::default();
    let mut cmds = vec![];
    let mut cx = Cx {
        settings: &mut settings,
        th: &th,
        menu: &mut menu,
        cmds: &mut cmds,
        current: true,
    };
    let mut st = pixo_ui::UiState::default();
    let mut input = pixo_ui::Input::default();
    input.focused = true;
    input.mouse_in = true;
    input.shift = true;
    input.mouse = pixo_ui::pt(72., 100.);
    input.wheel_h = -1.;
    let mut ui = Ui::begin(surface.begin(&gfx), &mut input, &mut st, 1.);
    page.draw(&mut ui, &mut cx, rect(0., 0., 440., 216.));
    assert_eq!(page.input, "110");
    assert_eq!(ui.input.wheel_h, 0.);
    page.open(&mut ui, &mut cx, Some(Sheet::Side(1)));
    assert_eq!(ui.st.focus, id("cv.search"));
    assert!(page.typing);
    page.open(&mut ui, &mut cx, None);
    assert_eq!(ui.st.focus, 0);
    assert!(!page.typing);
    surface.end(&gfx, ui.end()).unwrap();
}

impl Drop for ConverterPage {
    fn drop(&mut self) {
        self.save();
    }
}

#[test]
fn reopen_keeps_filtered_unit_picker() {
    let mut p = ConverterPage::sample();
    p.sheet = Some(Sheet::Side(1));
    p.query = "meter".into();
    p.typing = true;
    p.hidden();
    assert!(matches!(p.sheet, Some(Sheet::Side(1))));
    assert!(p.query == "meter" && !p.typing);
}
