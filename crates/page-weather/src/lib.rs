//! Weather loads only on first use. Each request owns its reply channel, so changing
//! cities or dismissing search makes older replies harmless.
mod data;
mod forecast;
mod salat;
pub use salat::SalatPage;
pub use data::report;
use data::{Forecast, Place, State};
use pixo_core::{loc::t, store, time, Wake};
use pixo_kit::{capsule, field, row_button, Cmd, Cx, Page, Tone};
use pixo_ui::{id, mix, rect, Cursor, Rect, Ui};
use std::sync::mpsc::{self, Receiver, Sender};

pub struct WeatherPage {
    wake: Wake,
    state: State,
    preview: bool,
    loaded: bool,
    loading: Option<Receiver<State>>,
    fetching: Option<Receiver<Option<Forecast>>>,
    search: Option<Receiver<Option<Vec<Place>>>>,
    saving: Option<Sender<State>>,
    finding: bool,
    query: String,
    found: Vec<Place>,
    note: &'static str,
    failed: bool,
    default_f: bool,
    twelve_hour: bool,
    selected: Option<String>,
    hour: Option<String>,
    offset: usize,
    overview: bool,
    checked: bool,
    next_idle_check: Option<std::time::Instant>,
    release_keys: bool,
}
fn task<T: Send + 'static>(wake: Wake, f: impl FnOnce() -> T + Send + 'static) -> Receiver<T> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        if tx.send(f()).is_ok() {
            wake();
        }
    });
    rx
}
impl WeatherPage {
    pub fn new(wake: Wake) -> Self {
        Self {
            wake,
            state: State::default(),
            preview: false,
            loaded: false,
            loading: None,
            fetching: None,
            search: None,
            saving: None,
            finding: false,
            query: String::new(),
            found: vec![],
            note: "",
            failed: false,
            default_f: data::regional_fahrenheit(),
            twelve_hour: data::twelve_hour(),
            selected: None,
            hour: None,
            offset: 0,
            overview: false,
            checked: false,
            next_idle_check: None,
            release_keys: false,
        }
    }
    pub fn sample() -> Self {
        Self {
            preview: true,
            loaded: true,
            state: data::sample(),
            ..Self::new(pixo_core::no_wake())
        }
    }
    fn select_day(&mut self, day: Option<String>) {
        self.selected = day;
        self.hour = None;
        self.offset = 0;
    }
    fn save(&mut self) {
        if self.preview {
            return;
        }
        let sender = self.saving.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel::<State>();
            std::thread::spawn(move || {
                while let Ok(mut state) = rx.recv() {
                    for latest in rx.try_iter() {
                        state = latest;
                    }
                    store::save("weather.json", &state);
                }
            });
            tx
        });
        let _ = sender.send(self.state.clone());
    }
    fn refresh(&mut self) {
        if self.preview || self.fetching.is_some() {
            return;
        }
        if let Some(place) = self.state.place.clone() {
            self.failed = false;
            self.fetching = Some(task(self.wake.clone(), move || data::fetch(&place)));
        }
    }
    fn check(&mut self) {
        let Some(last) = &self.state.last else {
            self.refresh();
            return;
        };
        let short = !self.checked && (last.days.len() <= 7 || last.current_at.is_empty());
        self.checked |= short;
        if short
            || time::parse_iso(&last.fetched_utc)
                .is_none_or(|n| !(0..900).contains(&(time::now_unix() - n)))
        {
            self.refresh();
        }
    }
    fn receive(&mut self) {
        if let Some(s) = self.loading.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.loading = None;
            self.loaded = true;
            self.state = s;
            self.check();
        }
        self.receive_forecast();
        self.receive_search();
    }
    fn receive_forecast(&mut self) {
        if let Some(f) = self.fetching.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.fetching = None;
            self.failed = f.is_none();
            if let Some(f) = f {
                self.state.last = Some(f);
                self.save();
            }
        }
    }
    fn receive_search(&mut self) {
        if let Some(found) = self.search.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.search = None;
            self.note = match &found {
                None => "No connection · try again",
                Some(v) if v.is_empty() => "No place found by that name",
                _ => "",
            };
            self.found = found.unwrap_or_default();
        }
    }
    fn finish_search(&mut self, ui: &mut Ui, cx: &mut Cx) {
        self.search = None;
        self.finding = false;
        self.note = "";
        self.found.clear();
        self.query.clear();
        ui.set_focus(0);
        self.release_keys = false;
        cx.cmds.push(Cmd::WantKeyboard(false));
    }
    fn find_view(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let x = r.x + 20.;
        let y = r.y + 3.;
        let w = r.w - 40.;
        ui.cv.text(
            &t("Weather for a place"),
            rect(x, y, w - 40., 24.),
            &th.title(16.).middle().trim(),
        );
        if self.state.place.is_some()
            && capsule(
                ui,
                th,
                id("wx.cancel"),
                rect(x + w - 33., y, 33., 23.),
                "×",
                Tone::Plain,
            )
            .clicked
            || cx.current && ui.take_key(27, false, false)
        {
            self.finish_search(ui, cx);
            return;
        }
        let hint = if cx.settings.idle_part("weather") {
            "Your saved city also updates the temperature on the closed notch."
        } else {
            "Choose a city to see its hourly and daily forecast."
        };
        ui.cv.text(&t(hint), rect(x, y + 24., w, 18.), &th.text_dim(10.5).middle().trim());
        let ed = field(
            ui,
            th,
            id("wx.city"),
            rect(x, y + 46., w - 83., 31.),
            &mut self.query,
            &t("Type a city"),
        );
        if ed.gained_focus {
            cx.cmds.push(Cmd::WantKeyboard(true));
        }
        if ed.changed {
            self.search = None;
            self.found.clear();
            self.note = "";
        }
        let go = capsule(
            ui,
            th,
            id("wx.search"),
            rect(x + w - 77., y + 46., 77., 31.),
            &t("Search"),
            Tone::Accent,
        );
        if (ed.submitted || go.clicked) && self.query.trim().chars().count() >= 2 && !self.preview {
            let q = self.query.clone();
            self.found.clear();
            self.search = Some(task(self.wake.clone(), move || data::search(&q)));
            ui.set_focus(id("wx.city"));
        }
        let mut chosen = None;
        for (i, p) in self.found.iter().enumerate() {
            let row = rect(x, y + 81. + i as f32 * 25., w, 25.);
            let hit = row_button(ui, th, mix(id("wx.place"), i as u64), row);
            let area = [p.region.as_deref(), p.country.as_deref()]
                .into_iter()
                .flatten()
                .filter(|n| *n != p.name)
                .collect::<Vec<_>>()
                .join(", ");
            ui.cv.text(
                &p.name,
                rect(x + 8., row.y, 157., row.h),
                &th.title(12.).middle().trim(),
            );
            ui.cv.text(
                &area,
                rect(x + 170., row.y, w - 178., row.h),
                &th.text_dim(11.).middle().right().trim(),
            );
            ui.tip(&hit, row, &format!("{}  {area}", p.name));
            if hit.clicked {
                chosen = Some(p.clone());
            }
        }
        if let Some(p) = chosen {
            pixo_sound::play("Tap");
            self.finish_search(ui, cx);
            self.state.place = Some(p);
            self.state.last = None;
            self.select_day(None);
            self.fetching = None;
            self.save();
            self.refresh();
            return;
        }
        if self.found.is_empty() {
            let note = if self.search.is_some() {
                "Looking…"
            } else {
                self.note
            };
            ui.cv
                .text(&t(note), rect(x, y + 86., w, 24.), &th.text_dim(12.));
            ui.cv.text(
                "Open-Meteo",
                rect(x, y + 182., w, 20.),
                &th.text_faint(10.5).right(),
            );
        }
    }
}
impl Page for WeatherPage {
    fn face_signal(&self) -> pixo_kit::page::FaceSignal {
        use pixo_kit::page::FaceSignal::*;
        let Some(f) = self.state.last.as_ref().filter(|_| !self.finding) else { return Quiet };
        if !self.preview && time::parse_iso(&f.fetched_utc).is_none_or(|t| !(0..3600).contains(&(time::now_unix() - t))) {
            return Quiet;
        }
        let now = &f.current;
        match now.code {
            95..=99 => Storm,
            71..=77 | 85..=86 => Chilly,
            51..=67 | 80..=82 => Rain,
            _ if now.temp <= 8. => Chilly,
            _ if now.temp >= 32. => Hot,
            2 | 3 | 45 | 48 => Overcast,
            0 | 1 if now.is_day => Sun,
            0 | 1 => Moon,
            _ => Quiet,
        }
    }

    fn shown(&mut self, _cx: &mut Cx) {
        if self.preview {
            return;
        }
        if !self.loaded {
            if self.loading.is_none() {
                self.loading = Some(task(self.wake.clone(), || {
                    store::load("weather.json").unwrap_or_default()
                }));
            }
        } else {
            self.check();
        }
    }
    fn hidden(&mut self) {
        self.release_keys = true;
    }
    fn outside_temperature(&self) -> Option<(i16, bool)> {
        let last = self.state.last.as_ref()?;
        if !self.preview {
            let age = time::now_unix() - time::parse_iso(&last.fetched_utc)?;
            if !(0..3600).contains(&age) { return None; }
        }
        let f = self.state.fahrenheit.unwrap_or(self.default_f);
        let c = last.current.temp;
        c.is_finite().then(|| ((if f { c * 1.8 + 32. } else { c }).round() as i16, f))
    }
    fn background(&mut self, s: &mut pixo_core::settings::Settings) {
        if !self.preview && s.idle_part("weather") {
            if !self.loaded && self.loading.is_none() {
                self.loading = Some(task(self.wake.clone(), || store::load("weather.json").unwrap_or_default()));
            }
            if self.loading.is_some() {
                self.receive();
                self.next_idle_check = Some(std::time::Instant::now());
            } else if self.next_idle_check.is_none_or(|at| at.elapsed().as_secs() >= 300) {
                self.next_idle_check = Some(std::time::Instant::now());
                self.check();
            }
        }
        if self.fetching.is_some() {
            self.receive_forecast();
        }
    }
    fn draw(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        if std::mem::take(&mut self.release_keys) && ui.st.focus == id("wx.city") {
            ui.set_focus(0);
            cx.cmds.push(Cmd::WantKeyboard(false));
        }
        if cx.current {
            self.receive();
        }
        if !self.loaded {
            ui.cv
                .text(&t("Loading…"), r, &cx.th.text_dim(12.).center().middle());
            return;
        }
        if self.finding || self.state.place.is_none() {
            self.find_view(ui, cx, r);
            return;
        }
        if self.state.last.is_none() {
            let name = &self.state.place.as_ref().unwrap().name;
            if capsule(
                ui,
                cx.th,
                id("wx.choose"),
                rect(r.cx() - 148., r.cy() - 38., 296., 32.),
                name,
                Tone::Plain,
            )
            .clicked
            {
                self.finding = true;
            }
            let hint = if self.failed {
                "No connection · try again"
            } else {
                "Getting the forecast…"
            };
            let b = rect(r.cx() - 140., r.cy() + 5., 280., 28.);
            ui.cv
                .text(&t(hint), b, &cx.th.text_dim(12.).center().middle());
            if self.failed {
                let hit = ui.interact(id("wx.retry"), b);
                if hit.hovered {
                    ui.cursor(Cursor::Hand);
                }
                if hit.clicked {
                    self.refresh();
                }
            }
            return;
        }
        self.forecast(ui, cx, r);
    }
}

#[test]
fn header_uses_current_conditions_in_celsius_and_ignores_stale_forecasts() {
    use pixo_kit::page::FaceSignal::*;
    let mut page = WeatherPage::sample();
    page.state.fahrenheit = Some(true);
    for (code,temp,day,signal) in [(0,6.,true,Chilly),(3,21.,true,Overcast),
        (0,18.,false,Moon),(1,23.,true,Sun),(95,7.,true,Storm),(63,16.,true,Rain),(0,36.,true,Hot)] {
        let current = &mut page.state.last.as_mut().unwrap().current;
        (current.code,current.temp,current.is_day) = (code,temp,day);
        assert_eq!(page.face_signal(),signal);
    }
    page.preview = false;
    page.state.last.as_mut().unwrap().fetched_utc.clear();
    assert_eq!(page.face_signal(),Quiet);
}

#[test]
fn idle_weather_uses_saved_units_and_rejects_stale_data() {
    let mut page = WeatherPage::sample();
    page.state.last.as_mut().unwrap().current.temp = -5.;
    page.state.fahrenheit = Some(false);
    assert_eq!(page.outside_temperature(), Some((-5, false)));
    page.state.fahrenheit = Some(true);
    assert_eq!(page.outside_temperature(), Some((23, true)));
    page.preview = false;
    page.state.last.as_mut().unwrap().fetched_utc = "2000-01-01T01:00:00Z".into();
    assert_eq!(page.outside_temperature(), None);
}
