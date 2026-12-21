mod catalog;
mod clocks;
mod overlay;
mod sounds;
mod diagnostics;
mod style;
mod providers;
pub(crate) use providers::KeyField;
#[cfg(test)]
mod tests;
use pixo_core::{loc::t, settings::Settings};
use pixo_kit::{
    capsule, field, fill_shape, pages, row_button, switch, theme, Menu, MenuItem, Theme, Tone,
};
use pixo_ui::{id, mix, rect, rgb, EditStyle, Paint, Rect, TextStyle, Ui};

// Appearance subpages share a sidebar entry and retain direct shortcut names.
const MUSIC_PAGE: usize = 17;
const FPS_PAGE: usize = 18;
const CLOCKS_PAGE: usize = 19;
const SIDEBAR: [usize; 16] = [0, 1, 2, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
const LOOK_PAGES: [usize; 5] = [2, 3, CLOCKS_PAGE, MUSIC_PAGE, FPS_PAGE];
const SECTIONS: [(&str, &str, &str); 20] = [
    ("General", "\u{E713}", "Language, startup and power"),
    (
        "Updates",
        "\u{E895}",
        "Installed version and release checks",
    ),
    ("Appearance", "\u{E790}", "Notch shape, placement and size"),
    ("Themes", "\u{E771}", "Colors and surface style"),
    ("Sounds", "\u{E767}", "Volume, voice and individual cues"),
    ("Behaviour", "\u{E8AB}", "Opening, movement and fullscreen"),
    ("Search", "\u{E721}", "Launcher, results and shortcuts"),
    ("AI chat", "\u{E8BD}", "Provider, model and history"),
    ("Calls", "\u{E717}", "Controls, audio and quick replies"),
    ("Downloads", "\u{E896}", "Folder, formats and quality"),
    ("Phone", "\u{E8EA}", "Local transfers and connection"),
    (
        "Toolbox",
        "\u{EC7A}",
        "Output files, image and video quality",
    ),
    (
        "Alerts",
        "\u{EA8F}",
        "Notifications, hardware and reminders",
    ),
    ("Pages", "\u{E8A9}", "Visibility, pins and navigation order"),
    ("Shortcuts", "\u{E765}", "Keyboard and mouse controls"),
    ("Diagnostics", "\u{E9D9}", "Local services and usage limits"),
    ("About", "\u{E946}", "Version, storage and recovery"),
    ("Music", "", "Music"),
    ("Game overlay", "", "FPS"),
    ("Salat clock", "", "Clocks"),
];

#[derive(Default)]
pub(super) struct Panel {
    page: usize,
    filter: String,
    overlay_colors: [Option<String>; 13],
    menu: Menu,
    providers: [providers::KeyField; 3],
    saved_until: f64,
    update: Option<std::sync::mpsc::Receiver<Option<[u32; 3]>>>,
    version: String,
    reset: bool,
    diagnostics: diagnostics::Diagnostics,
}
#[test]
fn overlay_shortcut_targets_appearance_and_can_return_to_behaviour() {
    let mut panel = Panel::default();
    panel.select("Game overlay");
    assert_eq!(panel.page, FPS_PAGE);
    assert!(panel.filter.is_empty());
    panel.select("Behaviour");
    assert!(panel.filter.is_empty());
}

fn section(name: &str) -> usize {
    SECTIONS
        .iter()
        .position(|(n, _, _)| n.eq_ignore_ascii_case(name))
        .unwrap_or(match name {
            "ai" => 7,
            "behavior" => 5,
            "notifications" => 12,
            "logs" | "log" | "errors" => 15,
            _ => 0,
        })
}
impl Panel {
    pub fn select(&mut self, name: &str) {
        self.page = section(name);
        self.diagnostics = Default::default();
        self.filter.clear();
        self.menu.close();
        self.reset = false;
    }
    pub fn draw(&mut self, ui: &mut Ui, s: &mut Settings, w: f32, h: f32, taken: bool) -> bool {
        let th = &Theme::from_settings(s, pixo_core::time::local_now().hour);
        let r = rect(0., 0., w, h);
        let compact = w < 660.;
        let rail = if compact { 62. } else { 204. };
        style::background(ui, th, r, rail);
        let nav = rect(8., 60., rail - 16., (h - 70.).max(1.));
        let nav_key = id("prefs.nav");
        self.menu.capture_wheel(ui);
        let current = if LOOK_PAGES.contains(&self.page) { 2 } else { self.page };
        let active = SIDEBAR.iter().position(|&i| i == current).unwrap_or(0);
        if !self.menu.is_open() {
            if let Some(next) = pixo_kit::wheel_selection(ui, nav_key, rect(0., nav.y, rail, nav.h), SIDEBAR.len(), active) {
                self.select(SECTIONS[SIDEBAR[next]].0);
                ui.set_focus(0);
                ui.st.scroll(id("prefs.body")).jump(0.);
                let sc = ui.st.scroll(nav_key);
                let top = next as f32 * 36.;
                sc.target = sc.target.clamp((top + 36. - nav.h).max(0.).min(top), top);
            }
        }
        ui.scroll_begin(nav_key, nav);
        let mut nav_y = nav.y;
        for i in SIDEBAR {
            let (name, icon, _) = SECTIONS[i];
            let b = rect(nav.x, nav_y, nav.w - 4., 33.);
            nav_y += 36.;
            let on = self.filter.is_empty() && (self.page == i || i == 2 && LOOK_PAGES.contains(&self.page));
            if on {
                pixo_kit::faded_surface(ui, b, th.pills.unwrap_or(th.accent), 0.16, true);
                ui.cv
                    .fill_rrect(rect(b.x + 1., b.y + 7., 3., 19.), 1.5, th.accent);
            }
            if row_button(ui, th, mix(nav_key, i as u64), b).clicked {
                self.select(name);
                ui.set_focus(0);
                ui.st.scroll(id("prefs.body")).jump(0.);
            }
            ui.cv.text(
                icon,
                rect(b.x + 5., b.y, 32., b.h),
                &TextStyle::icon(14., if on { th.accent } else { th.dim }),
            );
            if !compact {
                ui.cv.text(
                    &t(name),
                    rect(b.x + 40., b.y, b.w - 44., b.h),
                    &th.text(13.)
                        .color(if on { th.accent } else { th.ink })
                        .middle()
                        .trim(),
                );
            }
        }
        ui.scroll_end(
            nav_key,
            nav,
            nav_y - nav.y,
            &Paint::from(th.dim),
        );
        let x = rail + 24.;
        let width = (w - x - 24.).max(1.);
        if width < 330. || h < 230. {
            ui.cv.text(
                &t("Enlarge the window"),
                rect(x, 0., width, h),
                &th.text(13.).middle(),
            );
            return false;
        }
        let search = id("prefs.find");
        if ui.take_key(70, true, false) {
            ui.set_focus(search);
        }
        if !self.menu.is_open() && ui.take_key(27, false, false) {
            self.filter.clear();
            ui.set_focus(0);
        }
        let bar = rect(x, 16., (width - 110.).min(424.), 34.);
        if field(ui, th, search, bar, &mut self.filter, &t("Find a setting")).changed {
            ui.st.scroll(id("prefs.body")).jump(0.);
        }
        if !self.filter.is_empty()
            && pixo_kit::circle_button(
                ui,
                th,
                id("prefs.clear"),
                rect(bar.right() + 4., bar.y, 34., 34.),
                "\u{E711}",
                12.,
            )
            .clicked
        {
            self.filter.clear();
            ui.set_focus(search);
        }
        if self.saved_until > ui.st.time {
            ui.cv.text(
                &t("Saved"),
                rect(w - 94., 16., 66., 34.),
                &th.text(12.).color(th.accent).right().middle(),
            );
            ui.wake_in(self.saved_until - ui.st.time);
        }
        let query = self.filter.trim().to_lowercase();
        let look = LOOK_PAGES.iter().position(|&i| i == self.page);
        let (heading, _, sub) = SECTIONS[if look.is_some() { 2 } else { self.page }];
        let overlay = query == "fps";
        let title = if query.is_empty() {
            heading
        } else if overlay {
            "Game overlay"
        } else {
            "Search results"
        };
        ui.cv.text(
            &t(title),
            rect(x, 62., width, 34.),
            &th.text(24.).semibold().middle(),
        );
        if let Some(active) = look.filter(|_| query.is_empty()) {
            let names = ["Layout", "Themes", "Clocks", "Music", "FPS"].map(t);
            let labels = names.each_ref().map(String::as_str);
            if let Some(next) = pixo_kit::tab_segment(ui, th, id("prefs.look"), rect(x, 97., width - 10., 28.), &labels, active) {
                if next != active {
                    self.select(SECTIONS[LOOK_PAGES[next]].0);
                    ui.set_focus(0);
                    ui.st.scroll(id("prefs.body")).jump(0.);
                }
            }
        } else {
        ui.cv.text(
            &t(if query.is_empty() {
                sub
            } else if overlay {
                "Choose what appears beside the frame rate. Unavailable readings stay hidden."
            } else {
                "All preferences"
            }),
            rect(x, 98., width, 20.),
            &th.text_dim(12.).middle().trim(),
        );
        }
        let viewport = rect(x, 132., width, (h - 148.).max(1.));
        let body = id("prefs.body");
        ui.scroll_begin(body, viewport);
        let mut form = Form {
            ui,
            th,
            menu: &mut self.menu,
            overlay_colors: &mut self.overlay_colors,
            query: &query,
            page: self.page,
            area: viewport,
            y: viewport.y,
            changed: false,
        };
        form.settings(s, taken, &mut self.providers);
        if query.is_empty() {
            match self.page {
                1 => {
                    if let Some(rx) = &self.update {
                        let result = rx.try_recv();
                        if !matches!(result, Err(std::sync::mpsc::TryRecvError::Empty)) {
                            self.version = match result.ok().flatten() {
                                Some([a, b, c]) => format!("Latest release   {a}.{b}.{c}"),
                                None => t("Could not check for updates"),
                            };
                            self.update = None;
                        } else {
                            form.ui.wake_in(0.2);
                        }
                    }
                    if form.action(
                        "Installed version",
                        env!("CARGO_PKG_VERSION"),
                        if self.update.is_some() {
                            "Checking…"
                        } else {
                            "Check now"
                        },
                    ) && self.update.is_none()
                    {
                        let (tx, rx) = std::sync::mpsc::channel();
                        self.update = Some(rx);
                        std::thread::spawn(move || {
                            let _ = tx.send(pixo_page_settings::check_release());
                        });
                        form.ui.wake_in(0.2);
                    }
                    if !self.version.is_empty() {
                        form.info("Release status", &self.version);
                    }
                    if form.action("Release notes and installers", "Choose x64 or ARM64 on GitHub", "View release") {
                        crate::search_page::launch(crate::updates::RELEASE);
                    }
                }
                8 => {
                    for (i, line) in s.call_replies.iter_mut().enumerate() {
                        form.text(&format!("Quick reply {}", i + 1), line);
                    }
                    if s.call_replies.len() < 10
                        && form.action("Quick replies", "Add another response", "Add")
                    {
                        s.call_replies.push(String::new());
                        form.changed = true;
                    }
                }
                13 => form.pages(s),
                14 => {
                    for (name, key) in [
                        ("Open or close the notch", "Win + Alt + N"),
                        ("Search", s.search_hotkey.as_str()),
                        ("Ask AI", "Tab in empty search"),
                        ("Switch search tabs", "Ctrl + Tab"),
                        ("New chat or note", "Ctrl + N"),
                        ("Find a preference", "Ctrl + F"),
                        ("Change page", "Shift + wheel"),
                        ("Return or close", "Esc"),
                    ] {
                        form.info(name, key);
                    }
                }
                15 => {
                    self.diagnostics.draw(&mut form, s, taken);
                }
                16 => {
                    form.info("Pixo for Windows", env!("CARGO_PKG_VERSION"));
                    if form.action("Diagnostic report", "Review recent issues and device checks", "Diagnostics") {
                        self.page = 15;
                        self.diagnostics = Default::default();
                        form.ui.st.scroll(id("prefs.body")).jump(0.);
                        form.ui.animate();
                    }
                    if form.action(
                        "Application data",
                        "Settings, local history and tools",
                        "Open folder",
                    ) {
                        open_path(pixo_core::paths::data_dir().to_path_buf());
                    }
                    if form.action(
                        "Reset appearance",
                        "Restore notch shape and theme only",
                        if self.reset { "Confirm" } else { "Reset" },
                    ) {
                        if self.reset {
                            pixo_page_settings::shape_prefs::reset_shape(s);
                            s.theme = "mono".into();
                            s.neon = false;
                            s.body_opacity = 100;
                            form.changed = true;
                        }
                        self.reset = !self.reset;
                    }
                }
                _ => {}
            }
        }
        let height = form.y - viewport.y;
        let changed = form.changed;
        if height < 1. {
            ui.cv.text(
                &t("No matching settings"),
                viewport,
                &th.text_dim(14.).center().middle(),
            );
        }
        ui.scroll_end(body, viewport, height, &Paint::from(th.dim));
        self.menu.draw(ui, th, r);
        if changed {
            self.saved_until = ui.st.time + 1.4;
            ui.animate();
        }
        changed
    }
}
fn open_path(path: std::path::PathBuf) {
    if path.exists() {
        let _ = std::process::Command::new("explorer.exe").arg(path).spawn();
    }
}

struct Form<'a, 'b, 'g> {
    ui: &'a mut Ui<'b, 'g>,
    th: &'a Theme,
    menu: &'a mut Menu,
    overlay_colors: &'a mut [Option<String>; 13],
    query: &'a str,
    page: usize,
    area: Rect,
    y: f32,
    changed: bool,
}
impl Form<'_, '_, '_> {
    fn visible(&self, page: usize, label: &str) -> bool {
        if self.query.is_empty() {
            return self.page == page;
        }
        let parent = if LOOK_PAGES.contains(&page) { t("Appearance") } else { String::new() };
        let all = format!("{parent} {} {} {} {}", SECTIONS[page].0, t(SECTIONS[page].0), label, t(label)).to_lowercase();
        self.query.split_whitespace().all(|q| all.contains(q))
    }
    fn next(&mut self) -> Rect {
        let b = rect(self.area.x, self.y, self.area.w - 10., 50.);
        self.y += 52.;
        if self.ui.contains_mouse(b) {
            pixo_kit::faded_surface(self.ui, b, self.th.ink, 0.055, false);
        }
        self.ui.cv.fill_rect(
            rect(b.x + 12., b.bottom() + 0.5, b.w - 24., 1.),
            self.th.ink.a(0.075),
        );
        b
    }
    fn label(&mut self, b: Rect, name: &str, sub: &str, space: f32) {
        let w = b.w - 32. - space;
        let top = if sub.is_empty() { b.y + 14. } else { b.y + 5. };
        self.ui.cv.text(
            &t(name),
            rect(b.x + 16., top, w, 22.),
            &self.th.text(13.).middle().trim(),
        );
        if !sub.is_empty() {
            self.ui.cv.text(
                &t(sub),
                rect(b.x + 16., b.y + 26., w, 18.),
                &self.th.text_dim(11.).middle().trim(),
            );
        }
    }
    fn info(&mut self, name: &str, sub: &str) {
        let b = self.next();
        self.label(b, name, sub, 0.);
    }
    fn action(&mut self, name: &str, sub: &str, action: &str) -> bool {
        let b = self.next();
        self.label(b, name, sub, 124.);
        capsule(
            self.ui,
            self.th,
            id(name),
            rect(b.right() - 130., b.y + 10., 118., 30.),
            &t(action),
            Tone::Plain,
        )
        .clicked
    }
    fn toggle(&mut self, name: &str, sub: &str, v: &mut bool) {
        let b = self.next();
        self.label(b, name, sub, 58.);
        if switch(
            self.ui,
            self.th,
            id(name),
            rect(b.right() - 56., b.y + 6., 40., 38.),
            *v,
        ) || row_button(
            self.ui,
            self.th,
            mix(id(name), 107),
            rect(b.x, b.y, b.w - 62., 50.),
        )
        .clicked
        {
            *v = !*v;
            self.changed = true;
        }
    }
    fn text(&mut self, name: &str, value: &mut String) {
        let b = self.next();
        let width = (b.w * 0.54).min(360.);
        self.label(b, name, "", width);
        let edit = field(
            self.ui,
            self.th,
            id(name),
            rect(b.right() - width - 10., b.y + 8., width, 34.),
            value,
            &t("Default"),
        );
        self.changed |= edit.changed;
    }
    fn choice(&mut self, name: &str, value: &mut String, options: &[&str]) -> bool {
        let b = self.next();
        let button = rect(b.right() - 156., b.y + 9., 144., 32.);
        self.label(b, name, "", 154.);
        let key = id(name);
        let display = |v: &str| match v {
            "gemini" => "Gemini + Groq".into(),
            "openrouter" => "OpenRouter".into(),
            "openrouter/free" if name == "Gemini model" => t("Auto"),
            "gemini-flash-lite-latest" => "Flash-Lite".into(),
            "gemini-flash-latest" => "Flash".into(),
            "gemma-4-31b-it" => "Gemma 4 31B".into(),
            "gemma-4-26b-a4b-it" => "Gemma 4 26B".into(),
            "c" => "°C".into(),
            "f" => "°F".into(),
            "ms" => "m/s".into(),
            "kmh" => "km/h".into(),
            "mph" | "kn" => v.into(),
            "duckduckgo" => "DuckDuckGo".into(),
            "en" => "English".into(),
            "fr" => "Français".into(),
            "ar" => "العربية".into(),
            "breaks" if name == "Auto-start next timer" => t("Breaks only"),
            "both" if name == "Auto-start next timer" => t("Focus and breaks"),
            "capsule" => t("Dynamic Island"),
            "xl" => t("Extra large"),
            "alt-space" => "Alt + Space".into(),
            "ctrl-space" => "Ctrl + Space".into(),
            "win-alt-space" => "Win + Alt + Space".into(),
            "ctrl-alt-space" => "Ctrl + Alt + Space".into(),
            v if name == "Theme" => theme::name_of(v).to_string(),
            v => {
                let mut c = v.chars();
                match c.next() {
                    Some(a) => t(&format!("{}{}", a.to_uppercase(), c.as_str())),
                    None => t("Default"),
                }
            }
        };
        if capsule(
            self.ui,
            self.th,
            key,
            button,
            &format!("{}  ▾", display(value)),
            Tone::Plain,
        )
        .clicked
        {
            self.menu.open(
                self.ui,
                key,
                button,
                options
                    .iter()
                    .map(|s| MenuItem::new(&display(s)).checked(*s == value))
                    .collect(),
            );
        }
        if let Some(opt) = self.menu.picked(key).and_then(|i| options.get(i)) {
            *value = (*opt).into();
            self.changed = true;
            return true;
        }
        false
    }
    fn stepper(
        &mut self,
        name: &str,
        n: f64,
        min: f64,
        max: f64,
        step: f64,
        b: Rect,
    ) -> Option<f64> {
        self.label(b, name, "", 144.);
        let k = id(name);
        let mut change = 0.;
        for (offset, sign, label) in [(136., -1., "−"), (44., 1., "+")] {
            if capsule(
                self.ui,
                self.th,
                mix(k, offset as u64),
                rect(b.right() - offset, b.y + 10., 32., 30.),
                label,
                Tone::Plain,
            )
            .clicked
            {
                change = sign * step;
            }
        }
        self.ui.cv.text(
            &n.to_string(),
            rect(b.right() - 104., b.y, 60., b.h),
            &self.th.number(13.).middle().center(),
        );
        if change == 0. {
            None
        } else {
            self.changed = true;
            Some((((n + change) * 100.).round() / 100.).clamp(min, max))
        }
    }
    fn pages(&mut self, s: &mut Settings) {
        let mut order = pages::order(&s.page_order);
        let pins = pixo_page_settings::bar_pages(s, false);
        let visible = pixo_page_settings::bar_pages(s, s.show_all_page_icons);
        let bar = rect(self.area.x, self.y + 4., self.area.w - 10., 40.);
        self.y += 52.;
        fill_shape(self.ui, self.th, bar, 10., self.th.ink.a(0.05));
        let spacing = ((bar.w - 14.) / visible.len().max(1) as f32).min(32.);
        let start = bar.cx() - visible.len() as f32 * spacing / 2.;
        for (i, &page) in visible.iter().enumerate() {
            let b = rect(start + i as f32 * spacing, bar.y, spacing, bar.h);
            let hit = self.ui.interact(mix(id("prefs.bar.preview"), page as u64), b);
            let name = if page == 0 { "Home" } else { pages::NAMES[page] };
            self.ui.tip(&hit, b, &t(name));
            let ink = if hit.hovered { self.th.accent } else { self.th.ink };
            self.ui.cv.text(pages::GLYPHS[page], b,
                &TextStyle::icon(14_f32.min(spacing * 0.78), ink).middle().center());
        }
        for i in 0..order.len() {
            let page = order[i];
            let k = mix(id("prefs.page"), page as u64);
            let b = self.next();
            let name = if page == 0 {
                "Home"
            } else {
                pages::NAMES[page]
            };
            self.ui.cv.text(
                pages::GLYPHS[page],
                rect(b.x + 8., b.y, 30., b.h),
                &TextStyle::icon(15., self.th.accent),
            );
            self.label(rect(b.x + 28., b.y, b.w - 28., b.h), name, "", 182.);
            for (off, delta, icon) in [(185., -1, "\u{E70E}"), (151., 1, "\u{E70D}")] {
                let dest = i.checked_add_signed(delta);
                if let Some(dest) = dest.filter(|j| *j < order.len()) {
                    if pixo_kit::circle_button(
                        self.ui,
                        self.th,
                        mix(k, off as u64),
                        rect(b.right() - off, b.y + 10., 30., 30.),
                        icon,
                        12.,
                    )
                    .clicked
                    {
                        order.swap(i, dest);
                        s.page_order = order.iter().map(|n| *n as i32).collect();
                        self.changed = true;
                    }
                }
            }
            if page != 0 && !pixo_page_settings::page_hidden(s, page) {
                if capsule(
                    self.ui,
                    self.th,
                    mix(k, 1),
                    rect(b.right() - 114., b.y + 11., 52., 28.),
                    &t(if pins.contains(&page) { "Unpin" } else { "Pin" }),
                    Tone::Plain,
                )
                .clicked
                {
                    pixo_page_settings::change_pin(s, page);
                    self.changed = true;
                }
            }
            if !matches!(page, pages::HOME | pages::SETTINGS) {
                let hidden = pixo_page_settings::page_hidden(s, page);
                if switch(
                    self.ui,
                    self.th,
                    k,
                    rect(b.right() - 52., b.y + 10., 38., 30.),
                    !hidden,
                ) {
                    if hidden {
                        s.hidden_pages.retain(|n| *n != page as i32);
                    } else {
                        s.hidden_pages.push(page as i32);
                    }
                    self.changed = true;
                }
            }
        }
    }
}
