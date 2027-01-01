mod catalog;
mod edits;
mod reorder;
mod idle;
const IDLE_PAGE: usize = 20;
mod clocks;
mod faces;
mod overlay;
mod sounds;
mod shortcuts;
mod diagnostics;
mod style;
mod providers;
mod profiles;
pub(crate) use providers::KeyField;
#[cfg(test)]
mod tests;
use pixo_core::{loc::{t, tr}, settings::Settings};
use pixo_kit::{
    capsule, field, fill_shape, pages, row_button, switch, theme, Menu, MenuItem, Theme, Tone,
};
use pixo_ui::{id, mix, rect, rgb, EditStyle, Paint, Rect, TextStyle, Ui};

// Appearance subpages share a sidebar entry and retain direct shortcut names.
const MUSIC_PAGE: usize = 17;
const FPS_PAGE: usize = 18;
const CLOCKS_PAGE: usize = 19;
const FACE_PAGE: usize = 22;
const PROFILES_PAGE: usize = 23;
const SIDEBAR: [usize; 18] = [0, 1, PROFILES_PAGE, 2, 4, 21, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
const LOOK_PAGES: [usize; 7] = [2, IDLE_PAGE, FACE_PAGE, 3, CLOCKS_PAGE, MUSIC_PAGE, FPS_PAGE];
const SECTIONS: [(&str, &str, &str); 24] = [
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
    ("Idle", "", "Collapsed display"),
    ("Audio", "\u{E9E9}", "Equalizer, pitch and speaker routing"),
    ("Face", "", "Personality, outfit and reactions"),
    ("Profiles", "\u{E77B}", "Swipe left or use the pencil to edit a profile."),
];

#[derive(Default)]
pub(super) struct Panel {
    pub(super) desk_conflicts: u8,
    pub(super) page_conflicts: u32,
    shortcuts: shortcuts::Editor,
    page: usize,
    reveal_section: bool,
    filter: String,
    overlay_colors: [Option<String>; 13],
    menu: Menu,
    volume_tracks: Vec<Rect>,
    providers: [providers::KeyField; 3],
    edits: edits::History,
    order_open: bool,
    effects_tab: usize,
    motion: crate::ambient::Motion,
    face_demo: faces::Demo,
    resize: style::Resize,
    reorder: reorder::Preview,
    reset: bool,
    diagnostics: diagnostics::Diagnostics,
    profiles: profiles::Gallery,
    bound_profile: Option<pixo_core::profiles::Profile>,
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
    pub(super) fn edit_profile(&mut self, profile: &pixo_core::profiles::Profile) {
        self.profiles.request(profile);
    }
    // The quick bar can switch profiles while this window stays open. The
    // previous profile's drafts and replacement prompt must not follow it.
    fn sync_profile(&mut self, ui: &mut Ui, s: &Settings) {
        let active = &s.profiles.items()[s.profiles.active()];
        if let Some(previous) = &self.bound_profile {
            if previous.same_snapshot(active) { return; }
            self.profiles.cancel();
            self.menu = Default::default();
            self.overlay_colors = Default::default();
            self.shortcuts = Default::default();
            self.reorder = Default::default();
            self.order_open = false;
            self.reset = false;
            self.volume_tracks.clear();
            ui.set_focus(0);
            ui.st.active = 0;
        }
        self.bound_profile = Some(active.clone());
    }

    pub fn select(&mut self, name: &str) {
        self.page = section(name);
        self.reveal_section = true;
        self.order_open=false;
        self.reorder=Default::default();
        self.diagnostics = Default::default();
        self.profiles = Default::default();
        self.face_demo = Default::default();
        self.filter.clear();
        self.volume_tracks.clear();
        self.menu.close();
        self.reset = false;
        self.shortcuts = Default::default();
    }
    pub fn draw(&mut self, ui: &mut Ui, s: &mut Settings, w: f32, h: f32, taken: bool) -> bool {
        self.sync_profile(ui, s);
        let th = &Theme::from_settings(s, pixo_core::time::local_now().hour);
        let r = rect(0., 0., w, h);
        let compact = w < 660.;
        let rail = if compact { 62. } else { 204. };
        style::background(ui, th, r, rail);
        // Fit the last section on a standard window. On short windows keep
        // comfortable hit areas and let the rail scroll with the selection.
        let available = (h - 70.).max(1.);
        let slots = (available / 34.).floor().clamp(1., SIDEBAR.len() as f32);
        let step = (available / slots).floor().clamp(34., 36.);
        let nav = rect(8., 60., rail - 16., available.min(slots * step));
        let nav_key = id("prefs.nav");
        self.menu.capture_wheel(ui);
        let current = if LOOK_PAGES.contains(&self.page) { 2 } else { self.page };
        let active = SIDEBAR.iter().position(|&i| i == current).unwrap_or(0);
        let sc = ui.st.scroll(nav_key);
        if std::mem::take(&mut self.reveal_section) || sc.viewport != nav.h {
            let top = active as f32 * step;
            sc.content = SIDEBAR.len() as f32 * step;
            sc.viewport = nav.h;
            let max = sc.max();
            let aligned = (sc.target / step).round() * step;
            sc.jump(aligned.clamp((top + step - nav.h).clamp(0., top), top).min(max));
        }
        if !self.menu.is_open() {
            if let Some(next) = pixo_kit::wheel_selection(ui, nav_key, rect(0., nav.y, rail, nav.h), SIDEBAR.len(), active) {
                self.select(SECTIONS[SIDEBAR[next]].0);
                self.reveal_section = false;
                ui.set_focus(0);
                ui.st.scroll(id("prefs.body")).jump(0.);
                let sc = ui.st.scroll(nav_key);
                let top = next as f32 * step;
                sc.target = sc.target.clamp((top + step - nav.h).max(0.).min(top), top);
            }
        }
        ui.scroll_begin(nav_key, nav);
        let mut nav_y = nav.y;
        // Use one selection snapshot for the entire pass. Clicking a later
        // section used to paint both rows selected for a frame.
        let selected = if LOOK_PAGES.contains(&self.page) { 2 } else { self.page };
        let browsing = self.filter.trim().is_empty();
        for i in SIDEBAR {
            let (name, icon, _) = SECTIONS[i];
            let b = rect(nav.x, nav_y, nav.w - 4., step - 3.);
            nav_y += step;
            let on = browsing && selected == i;
            let level = ui.fade(mix(id("prefs.nav.current"), i as u64), on, 0.125);
            if level > 0.001 {
                let tint = th.pills.unwrap_or(th.accent).mix(th.ink, 0.18);
                fill_shape(ui, th, b.inset_xy(3. * (1. - level), 0.), 7., tint.a(0.15 * level));
                let h = 5. + 14. * level;
                ui.cv.fill_rrect(rect(b.x + 1., b.cy() - h * 0.5, 3., h), 1.5, th.accent.a(level));
            }
            let item = row_button(ui, th, mix(nav_key, i as u64), b);
            if compact { ui.tip(&item, b, &t(name)); }
            if item.clicked {
                self.select(name);
                ui.set_focus(0);
                ui.st.scroll(id("prefs.body")).jump(0.);
                ui.animate();
            }
            ui.cv.text(
                icon,
                rect(b.x + 5., b.y, 32., b.h),
                &TextStyle::icon(14., th.dim.mix(th.accent.mix(th.ink, 0.25), level)),
            );
            if !compact {
                let label = if on { th.text(13.).semibold() } else { th.text(13.) };
                ui.cv.text(
                    tr(name),
                    rect(b.x + 40., b.y, b.w - 44., b.h),
                    &label.middle().trim(),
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
            self.menu.close();
            ui.set_focus(search);
        }
        if !self.menu.is_open() && ui.take_key(27, false, false) {
            self.profiles.cancel();
            if !self.filter.is_empty() {
                self.volume_tracks.clear();
                ui.st.scroll(id("prefs.body")).jump(0.);
                ui.animate();
            }
            self.filter.clear();
            ui.set_focus(0);
        }
        let bar = rect(x, 16., (width - 200.).clamp(80.,424.), 34.);
        if field(ui, th, search, bar, &mut self.filter, &t("Find a setting")).changed {
            self.profiles.cancel();
            self.volume_tracks.clear();
            ui.st.scroll(id("prefs.body")).jump(0.);
            ui.animate();
        }
        if self.filter.is_empty() && !ui.has_focus(search) && bar.w >= 250. {
            let key = rect(bar.right() - 62., bar.y + 6., 54., 22.);
            ui.cv.fill_rrect(key, 5., th.ink.a(0.06));
            ui.cv.text("Ctrl + F", key, &th.text_dim(11.).center().middle());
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
            self.volume_tracks.clear();
            ui.st.scroll(id("prefs.body")).jump(0.);
            ui.animate();
        }
        let (undone, mut save) = self.edits.header(ui, th, s, w-28., self.menu.is_open());
        if undone {
            self.profiles.cancel();
            self.overlay_colors=Default::default();
            self.shortcuts=Default::default();
        }
        self.edits.begin(ui,s);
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
        if self.page == 4 && query.is_empty() {
            let key = id("prefs.sounds.tab");
            let active = *ui.keep(key, 0.) as usize;
            let names = ["Mixer", "Actions", "Face", "Alerts"].map(t);
            let labels = names.each_ref().map(String::as_str);
            if let Some(next) = pixo_kit::tab_segment(ui, th, key, rect(x, 97., width - 10., 28.), &labels, active) {
                if next != active {
                    *ui.keep(key, 0.) = next as f32;
                    ui.set_focus(0);
                    self.volume_tracks.clear();
                    ui.st.scroll(id("prefs.body")).jump(0.);
                    self.menu.close();
                }
            }
        } else if let Some(active) = look.filter(|_| query.is_empty()) {
            let names = ["Layout", "Idle", "Face", "Themes", "Clocks", "Music", "FPS"].map(t);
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
        // Reserve wheel packets only on the last painted slider tracks. The
        // parent scroll would otherwise consume them before controls draw.
        let adjust = ui.input.wheel != 0. && ui.contains_mouse(viewport)
            && self.volume_tracks.iter().any(|r| r.contains(ui.input.mouse));
        self.volume_tracks.clear();
        let wheel = if adjust {
            let scroll = ui.st.scroll(body);
            scroll.jump(scroll.y);
            std::mem::take(&mut ui.input.wheel)
        } else { 0. };
        if self.page == PROFILES_PAGE && query.is_empty() {
            self.profiles.prepare(ui, s, viewport.h);
        }
        ui.scroll_begin(body, viewport);
        if adjust { ui.input.wheel = wheel; }
        let mut form = Form {
            ui,
            th,
            menu: &mut self.menu,
            volume_tracks: &mut self.volume_tracks,
            overlay_colors: &mut self.overlay_colors,
            order_open: &mut self.order_open,
            effects_tab: &mut self.effects_tab,
            motion: &mut self.motion,
            face_demo: &mut self.face_demo,
            resize: &mut self.resize,
            reorder: &mut self.reorder,
            query: &query,
            page: self.page,
            area: viewport,
            y: viewport.y,
            changed: false,
        };
        form.settings(s, taken, &mut self.providers);
        if form.visible(8, "Quick replies") || form.visible(8, "Quick reply") {
            form.replies(s);
        }
        form.shortcuts(s, &mut self.shortcuts, self.page_conflicts, self.desk_conflicts);
        let mut open_profiles = false;
        if !query.is_empty() {
            if form.visible(PROFILES_PAGE, "Save a profile")
                && form.action("Profiles", "Layout, colors, sounds and timing", "Open profiles")
            {
                form.ui.st.scroll(id("prefs.body")).jump(0.);
                form.ui.set_focus(0);
                form.ui.animate();
                open_profiles = true;
            }
            form.pages(s);
        } else {
            match self.page {
                PROFILES_PAGE => self.profiles.draw(&mut form, s, &mut save),
                1 => {
                    if form.action("Installed version", env!("CARGO_PKG_VERSION"), "Check now") {
                        pixo_page_settings::request_update();
                    }
                    if form.action("Release notes and installers", "Choose x64 or ARM64 on GitHub", "View release") {
                        crate::search_page::launch(crate::updates::RELEASE);
                    }
                }
                13 => form.pages(s),
                15 => {
                    self.diagnostics.draw(&mut form, s, taken);
                }
                16 => {
                    form.info("Pixo for Windows", env!("CARGO_PKG_VERSION"));
                    if form.action("Diagnostic report", "Review recent issues and device checks", "Diagnostics") {
                        self.page = 15;
                        self.reveal_section = true;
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
                            reset_appearance(s);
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
        if open_profiles {
            self.select("Profiles");
        }
        if height < 1. {
            ui.cv.text(
                &t("No matching settings"),
                viewport,
                &th.text_dim(14.).center().middle(),
            );
        }
        ui.scroll_end(body, viewport, height, &Paint::from(th.dim));
        if s.hover_hints && !self.menu.is_open() {
            style::hint(ui, th, r, rail);
        }
        let menu_was_open = self.menu.is_open();
        self.menu.draw(ui, th, r);
        // Menu::picked is delivered during the next draw. Keep this release's
        // snapshot for one more frame so Undo also covers drop-down changes.
        if !changed && menu_was_open && !self.menu.is_open() && ui.input.released[0] {
            ui.animate();
        } else {
            self.edits.end(ui,s,changed);
        }
        if save { self.edits.save(ui, s); }
        if changed || undone {ui.animate();}
        changed || undone
    }
}
fn reset_appearance(s: &mut Settings) {
    let defaults = Settings::default();
    pixo_page_settings::shape_prefs::reset_shape(s);
    s.closed_style = defaults.closed_style;
    s.island_look = defaults.island_look;
    s.island_style = defaults.island_style;
    s.theme = defaults.theme;
    s.neon = defaults.neon;
    s.body_opacity = defaults.body_opacity;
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
    volume_tracks: &'a mut Vec<Rect>,
    order_open: &'a mut bool,
    effects_tab: &'a mut usize,
    motion: &'a mut crate::ambient::Motion,
    face_demo: &'a mut faces::Demo,
    resize: &'a mut style::Resize,
    reorder: &'a mut reorder::Preview,
    overlay_colors: &'a mut [Option<String>; 13],
    query: &'a str,
    page: usize,
    area: Rect,
    y: f32,
    changed: bool,
}

/// Queries are normalized once per frame. Avoid constructing and lowercasing
/// a combined label for every setting while the results scroll or animate.
fn matches_setting(query: &str, page: usize, label: &str) -> bool {
    let parent = if LOOK_PAGES.contains(&page) { "Appearance" } else { "" };
    let section = SECTIONS[page].0;
    let fields = [parent, section, label];
    query.split_whitespace().all(|word| {
        let contains = |text: &str| {
            if word.is_ascii() {
                text.as_bytes().windows(word.len()).any(|part| part.eq_ignore_ascii_case(word.as_bytes()))
            } else {
                !text.is_ascii() && text.to_lowercase().contains(word)
            }
        };
        fields.iter().any(|&field| {
            let translated = tr(field);
            contains(field) || (translated != field && contains(translated))
        })
    })
}

impl Form<'_, '_, '_> {
    fn visible(&self, page: usize, label: &str) -> bool {
        if self.query.is_empty() {
            return self.page == page;
        }
        matches_setting(self.query, page, label)
    }
    fn next(&mut self) -> Rect {
        self.row(50.)
    }
    fn row(&mut self, height: f32) -> Rect {
        let b = rect(self.area.x, self.y, self.area.w - 10., height);
        self.y += height + 2.;
        if !self.ui.visible(b) {
            return b;
        }
        // Let controls own input. A second hit target here would steal slider
        // drags or light up the row through an open drop-down.
        let key = mix(mix(id("prefs.row"), self.page as u64), (b.y - self.area.y).to_bits() as u64);
        let hover = pixo_ui::Response {
            hovered: !self.menu.is_open() && self.ui.contains_mouse(b) && !self.ui.input.touch,
            ..Default::default()
        };
        let level = self.ui.feedback(key, &hover, 1.);
        if level > 0.01 {
            pixo_kit::faded_surface(self.ui, b, self.th.ink, 0.055 * level, false);
        }
        self.ui.cv.fill_rect(
            rect(b.x + 12., b.bottom() + 0.5, b.w - 24., 1.),
            self.th.ink.a(0.075),
        );
        b
    }
    fn label(&mut self, b: Rect, name: &str, sub: &str, space: f32) {
        if !self.ui.visible(b) { return; }
        let w = b.w - 32. - space;
        let title = tr(name);
        let detail = tr(sub);
        let title_st = self.th.text(13.).middle().trim();
        let detail_st = self.th.text_dim(11.).middle().trim();
        let label = rect(b.x + 16., b.y, w, b.h);
        let overflow = !detail.is_empty() && self.ui.cv.measure(detail, &detail_st, f32::INFINITY).w > w;
        let wrap = overflow && b.h >= 50.;
        let top = if sub.is_empty() { b.cy() - 11. } else if wrap { b.y } else { b.y + 5. };
        self.ui.cv.text(title, rect(label.x, top, w, 22.), &title_st);
        if wrap {
            self.ui.cv.text(detail, rect(label.x, b.y + 21., w, 27.),
                &detail_st.line_height(13.).wrap().max_lines(2));
        } else if !detail.is_empty() {
            self.ui.cv.text(detail, rect(label.x, b.y + 26., w, 18.), &detail_st);
        }
        // Do not register another button over a clickable row.
        if self.ui.contains_mouse(label)
            && (self.ui.cv.measure(title, &title_st, f32::INFINITY).w > w || overflow)
        {
            let hover = pixo_ui::Response { id: mix(id("prefs.label"), id(name)), hovered: true, ..Default::default() };
            let full = if detail.is_empty() { title.to_owned() } else { format!("{title}\n{detail}") };
            self.ui.tip(&hover, label, &full);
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
            rect(b.x, b.y, b.w - 56., 50.),
        )
        .clicked
        {
            self.ui.st.control_cue = Some(if *v { "Off" } else { "On" });
            *v = !*v;
            self.changed = true;
        }
    }
    fn replies(&mut self, s: &mut Settings) {
        self.group(8, "Quick replies");
        let mut remove = None;
        for (i, line) in s.call_replies.iter_mut().enumerate() {
            let b = self.next();
            let key = mix(id("prefs.reply"), i as u64);
            self.ui.cv.text(
                &(i + 1).to_string(),
                rect(b.x + 8., b.y, 26., b.h),
                &self.th.number(12.).center().middle().color(self.th.dim),
            );
            let edit = field(self.ui, self.th, key,
                rect(b.x + 42., b.y + 8., b.w - 96., 34.), line, &t("Quick reply"));
            self.changed |= edit.changed;
            let trash = rect(b.right() - 46., b.y + 9., 32., 32.);
            let hit = pixo_kit::circle_button(self.ui, self.th, mix(key, 1), trash, "\u{E74D}", 14.);
            self.ui.tip(&hit, trash, &t("Remove quick reply"));
            if hit.clicked { remove = Some(i); }
        }
        if let Some(i) = remove {
            s.call_replies.remove(i);
            for index in i..=s.call_replies.len() {
                *self.ui.edit_state(mix(id("prefs.reply"), index as u64)) = Default::default();
            }
            self.ui.set_focus(0);
            self.ui.st.control_cue = Some("Eat");
            self.changed = true;
        }
        if s.call_replies.len() < 10 && self.action("Quick replies", "Add another response", "Add") {
            self.ui.set_focus(mix(id("prefs.reply"), s.call_replies.len() as u64));
            s.call_replies.push(String::new());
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
            "look" if name == "Face voice" => t("Follow theme"),
            "theme" if name == "Sound pack" => t("Follow theme"),
            "mp3" | "m4a" | "pdf" | "html" | "ai" => v.to_ascii_uppercase(),
            "chatgpt" => "ChatGPT".into(),
            "voice" if name == "Read aloud" => t("Voice input only"),
            "s" | "m" | "l" if name == "Lyrics size" => t(match v {
                "s" => "Small", "m" => "Medium", _ => "Large",
            }),
            "2160" | "1440" | "1080" | "720" | "480" if name == "Video quality" => format!("{v}p"),
            "beside" if name == "Save results" => t("Next to original"),
            "folder" if name == "Save results" => t("Custom folder"),
            "folder" if name.starts_with("After ") => t("Open folder"),
            "open" if name.starts_with("After ") => t("Open file"),
            "nothing" if name.starts_with("After ") => t("Do nothing"),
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
        let controls = rect(b.right() - 136., b.y + 10., 124., 30.);
        self.volume_tracks.push(self.ui.to_window(controls));
        let mut change = self.slider_steps(k, controls) as f64 * step;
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
        let next = (((n + change) * 100.).round() / 100.).clamp(min, max);
        let display = if name.contains("(%)") { format!("{next:.0}%") } else { next.to_string() };
        self.ui.cv.text(
            &display,
            rect(b.right() - 104., b.y, 60., b.h),
            &self.th.number(13.).middle().center(),
        );
        if change == 0. || next == n {
            None
        } else {
            self.changed = true;
            Some(next)
        }
    }
    fn pages(&mut self, s: &mut Settings) {
        let filtered = !self.query.is_empty();
        let matches = |p: usize| !matches!(p, pages::HOME | pages::SETTINGS)
            && self.visible(13, &format!("Show {} page", pages::NAMES[p]));
        let mut order = pages::order(&s.page_order);
        if filtered {
            order.retain(|&p| matches(p));
            if order.is_empty() { return; }
        }
        let neon = self.th.is_neon();
        let visible = pixo_page_settings::bar_pages(s, neon);
        if self.query.is_empty() {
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
        }
        let mut movement = None;
        for i in 0..order.len() {
            let page = order[i];
            let name = if page == 0 {
                "Home"
            } else {
                pages::NAMES[page]
            };

            let k = mix(id("prefs.page"), page as u64);
            let b = self.next();
            if !self.ui.visible(b) { continue; }
            self.ui.cv.text(
                pages::GLYPHS[page],
                rect(b.x + 8., b.y, 30., b.h),
                &TextStyle::icon(15., self.th.accent),
            );
            let room = if filtered { 52. } else { 182. };
            self.label(rect(b.x + 28., b.y, b.w - 28., b.h), name, if filtered { "Show page in Pixo" } else { "" }, room);
            for (off, delta, icon) in [(185., -1, "\u{E70E}"), (151., 1, "\u{E70D}")] {
                if filtered { break; }
                let dest = i.checked_add_signed(delta);
                if let Some(dest) = dest.filter(|j| i != 0 && *j != 0 && *j < order.len()) {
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
                        movement = Some((i, dest));
                    }
                }
            }
            if !filtered && !neon && page != 0 && !pixo_page_settings::page_hidden(s, page) {
                if capsule(
                    self.ui,
                    self.th,
                    mix(k, 1),
                    rect(b.right() - 114., b.y + 11., 52., 28.),
                    &t(if visible.contains(&page) { "Unpin" } else { "Pin" }),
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
        // Keep IDs stable for the entire frame, even when moving a row down.
        if let Some((from, to)) = movement {
            s.page_order = order.into_iter().map(|n| n as i32).collect();
            s.page_order.swap(from, to);
            self.changed = true;
        }
    }
}
