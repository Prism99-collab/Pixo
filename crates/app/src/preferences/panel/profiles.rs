//! Profiles share the normal live preferences, undo history and save path.
use super::*;
use crate::shape::{ClosedStyle, Sizes};
use pixo_core::profiles::{self as store, Profile};
use pixo_ui::{pt, stop, Cursor};

const STEP: f32 = 110.;
const TOP: f32 = 60.;

#[derive(Clone, Copy, PartialEq)]
enum Action {
    New,
    Rename(usize),
    Duplicate(usize),
    Update(usize),
    Delete(usize),
}

impl Action {
    fn has_name_field(self) -> bool {
        matches!(self, Self::New | Self::Rename(_) | Self::Duplicate(_))
    }

    fn index(self) -> Option<usize> {
        match self {
            Self::New => None,
            Self::Rename(i) | Self::Duplicate(i) | Self::Update(i) | Self::Delete(i) => Some(i),
        }
    }
}

#[derive(Default)]
pub(super) struct Gallery {
    pending: Option<Profile>,
    entered: Option<f64>,
    drag: Option<CardDrag>,
    edit: Option<Action>,
    target: Option<Profile>,
    name: String,
    error: Option<&'static str>,
    samples: Vec<Option<Box<Sample>>>,
}

struct CardDrag {
    row: usize,
    origin: pixo_ui::Point,
    moved: bool,
}

struct Sample {
    source: Profile,
    settings: Settings,
    size: Sizes,
}

impl Gallery {
    pub(super) fn request(&mut self, profile: &Profile) {
        self.pending = Some(profile.clone());
    }

    pub(super) fn prepare(&mut self, ui: &mut Ui, s: &Settings, height: f32) {
        self.entered.get_or_insert(ui.st.time);
        let Some(profile) = self.pending.take() else {
            return;
        };
        let Some(i) = s
            .profiles
            .items()
            .iter()
            .position(|p| p.same_snapshot(&profile) && p.name == profile.name)
        else {
            return;
        };
        let sc = ui.st.scroll(id("prefs.body"));
        sc.viewport = height;
        sc.content = TOP + STEP * s.profiles.items().len() as f32;
        sc.jump(TOP + STEP * i as f32 + (STEP - height) * 0.5);
        self.begin(ui, s, Action::Rename(i));
    }

    pub(super) fn cancel(&mut self) {
        self.drag = None;
        self.edit = None;
        self.target = None;
        self.name.clear();
        self.error = None;
    }

    fn begin(&mut self, ui: &mut Ui, s: &Settings, action: Action) {
        self.cancel();
        self.edit = Some(action);
        self.target = action
            .index()
            .and_then(|i| s.profiles.items().get(i).cloned());
        if action.has_name_field() {
            if let Some(p) = &self.target {
                if matches!(action, Action::Duplicate(_)) {
                    let base: String = p.name.chars().take(store::MAX_NAME - 3).collect();
                    for n in 2..=store::MAX_PROFILES + 1 {
                        self.name = format!("{} {n}", base.trim_end());
                        if !s
                            .profiles
                            .items()
                            .iter()
                            .any(|item| item.name.to_lowercase() == self.name.to_lowercase())
                        {
                            break;
                        }
                    }
                } else {
                    self.name.push_str(&p.name);
                }
            }
            let key = id("profiles.name");
            *ui.edit_state(key) = Default::default();
            ui.edit_state(key).select_all(&self.name);
            ui.set_focus(key);
        } else {
            ui.set_focus(0);
        }
        ui.animate();
    }

    // A deletion, reorder or external overwrite must invalidate a pending
    // confirmation, even if another profile now occupies the same row.
    fn valid(&self, s: &Settings, action: Action) -> bool {
        let Some(i) = action.index() else { return true };
        self.target
            .as_ref()
            .zip(s.profiles.items().get(i))
            .is_some_and(|(a, b)| a.same_snapshot(b) && a.name == b.name)
    }

    fn submit(&mut self, s: &mut Settings, action: Action) -> bool {
        if !self.valid(s, action) {
            self.cancel();
            return false;
        }
        let name = self.name.trim();
        let result = match action {
            Action::New => store::create(s, name),
            Action::Duplicate(i) => store::duplicate(s, i, name),
            Action::Rename(i) => store::rename(s, i, name),
            Action::Update(i) => store::overwrite(s, i),
            Action::Delete(i) => store::delete(s, i),
        };
        if let Err(reason) = result {
            self.error = Some(reason);
            return false;
        }
        self.cancel();
        true
    }

    fn editor(&mut self, f: &mut Form, s: &Settings, b: Rect, action: Action) -> bool {
        let (label, prompt) = match action {
            Action::New => ("Create", "Save current settings as"),
            Action::Duplicate(_) => ("Duplicate", "Profile name"),
            Action::Rename(_) => ("Rename", "Profile name"),
            Action::Update(_) => (
                "Replace",
                "Replace this profile with your current settings?",
            ),
            Action::Delete(_) => (
                "Delete",
                "Delete this profile? Your settings will stay as they are.",
            ),
        };
        let ui = &mut *f.ui;
        let th = f.th;
        let top = if matches!(action, Action::Rename(_)) {
            b.y + 28.
        } else {
            b.cy() - 4.
        };
        let mut submitted = false;
        let ink = th.c(theme::sys::RED);
        let title = if let Some(error) = self.error {
            tr(error)
        } else {
            tr(prompt)
        };
        ui.cv.text(
            title,
            rect(b.x, top - 24., b.w, 22.),
            &th.text(12.)
                .color(if self.error.is_some() { ink } else { th.dim })
                .middle()
                .trim(),
        );
        if action.has_name_field() {
            let key = id("profiles.name");
            let edit = field(
                ui,
                th,
                key,
                rect(b.x, top, b.w - 166., 31.),
                &mut self.name,
                tr("Profile name"),
            );
            if edit.changed {
                self.error = None;
            }
            submitted = edit.submitted;
        } else if let Some(profile) = &self.target {
            ui.cv.text(
                &profile.name,
                rect(b.x, top, b.w - 166., 31.),
                &th.text(14.).semibold().middle().trim(),
            );
        }
        if capsule(
            ui,
            th,
            id("profiles.cancel"),
            rect(b.right() - 160., top, 72., 31.),
            tr("Cancel"),
            Tone::Plain,
        )
        .clicked
        {
            self.cancel();
            ui.set_focus(0);
            ui.animate();
            return false;
        }
        let tone = if matches!(action, Action::Delete(_)) {
            Tone::Danger
        } else {
            Tone::Accent
        };
        let confirm = capsule(
            ui,
            th,
            id("profiles.confirm"),
            rect(b.right() - 82., top, 82., 31.),
            tr(label),
            tone,
        );
        if let Action::Rename(i) = action {
            let compact = b.w < 430.;
            let mut x = b.x;
            for (next, key, label, wide) in [
                (Action::Duplicate(i), "profiles.copy", "Duplicate", 88.),
                (
                    Action::Update(i),
                    "profiles.replace",
                    if compact {
                        "Replace"
                    } else {
                        "Replace with current settings"
                    },
                    196.,
                ),
                (Action::Delete(i), "profiles.remove", "Delete", 74.),
            ] {
                let remove = matches!(next, Action::Delete(_));
                if remove && i == 0 {
                    continue;
                }
                let w = if compact {
                    ((b.w - 12.) / 3.).min(104.)
                } else {
                    wide
                };
                let r = rect(
                    if remove { b.right() - w } else { x },
                    b.bottom() - 35.,
                    w,
                    28.,
                );
                let full = matches!(next, Action::Duplicate(_))
                    && s.profiles.items().len() >= store::MAX_PROFILES;
                ui.push_disabled(full);
                if full {
                    ui.push_alpha(0.4);
                }
                let hit = capsule(
                    ui,
                    th,
                    id(key),
                    r,
                    tr(label),
                    if remove { Tone::Danger } else { Tone::Plain },
                );
                if full {
                    ui.pop();
                }
                ui.pop();
                if compact && matches!(next, Action::Update(_)) {
                    ui.tip(&hit, r, tr("Replace with current settings"));
                }
                if hit.clicked && !full {
                    self.begin(ui, s, next);
                    return false;
                }
                x += w + 6.;
            }
        }
        confirm.clicked || submitted
    }

    fn header(
        &mut self,
        f: &mut Form,
        s: &Settings,
        header: Rect,
        changed: bool,
    ) -> Option<Action> {
        let active = s.profiles.active();
        let th = f.th;
        let current = &s.profiles.items()[active];
        if self.edit == Some(Action::New) {
            if self.editor(f, s, header, Action::New) {
                return Some(Action::New);
            }
        } else {
            let full = s.profiles.items().len() >= store::MAX_PROFILES;
            let status = if changed {
                tr("Modified")
            } else {
                tr("Current")
            };
            let title = format!("{}  ·  {}", status, current.name);
            let hint = if changed {
                "Update to keep these edits."
            } else if full {
                "Delete a profile to free a slot."
            } else {
                ""
            };
            let label = rect(
                header.x,
                if hint.is_empty() {
                    header.cy() - 12.
                } else {
                    header.y + 3.
                },
                header.w - if changed && !full { 204. } else { 124. },
                24.,
            );
            f.ui.cv
                .text(&title, label, &th.text(14.).semibold().middle().trim());
            f.ui.cv.text(
                tr(hint),
                label.offset(0., 23.),
                &th.text_dim(12.).middle().trim(),
            );
            let button = rect(header.right() - 114., header.cy() - 16., 114., 32.);
            if !full
                && capsule(
                    f.ui,
                    th,
                    id("profiles.new"),
                    button,
                    tr("Save as new"),
                    Tone::Accent,
                )
                .clicked
            {
                self.begin(f.ui, s, Action::New);
            }
            if changed {
                let update = if full {
                    button
                } else {
                    rect(button.x - 84., button.y, 78., 32.)
                };
                if capsule(
                    f.ui,
                    th,
                    id("profiles.update"),
                    update,
                    tr("Update"),
                    Tone::Plain,
                )
                .clicked
                {
                    self.begin(f.ui, s, Action::Update(active));
                    f.ui.st
                        .scroll(id("prefs.body"))
                        .go(TOP + STEP * active as f32);
                }
            }
        }
        None
    }

    fn card(&mut self, f: &mut Form, s: &Settings, b: Rect, i: usize, changed: bool) -> bool {
        let selected = i == s.profiles.active();
        let key = mix(id("profile"), i as u64);
        let menu = mix(key, 1);
        let th = f.th;
        let accent = th.accent.mix(th.ink, 0.24);
        let p = &s.profiles.items()[i];
        let cache = &mut self.samples[i];
        if cache
            .as_ref()
            .is_none_or(|sample| !sample.source.same_snapshot(p))
        {
            let settings = p.preview();
            *cache = Some(Box::new(Sample {
                source: p.clone(),
                size: Sizes::from(&settings),
                settings,
            }));
        }
        let Some(sample) = cache else { return false };
        let ui = &mut *f.ui;
        let r = rect(
            b.x + 12.,
            b.y + 10.,
            (b.w * 0.265).clamp(80., 176.),
            b.h - 20.,
        );
        let x = r.right() + 14.;
        let more = rect(b.right() - 40., b.y + 8., 32., 30.);
        let use_button = rect(more.x - 80., more.y, 78., 30.);
        let can_apply = !selected || changed;
        let name = rect(x, use_button.y, (use_button.x - x - 3.).max(1.), 30.);
        let hit = ui.interact(key, b);
        if hit.pressed {
            self.drag = Some(CardDrag {
                row: i,
                origin: ui.input.mouse,
                moved: false,
            });
        }
        // A quick flick may arrive entirely between frames. Check the release
        // position too, and never apply a card after a cancelled drag.
        let mut swipe = false;
        let mut moved = false;
        if let Some(drag) = self.drag.as_mut().filter(|d| d.row == i) {
            let dx = ui.input.mouse.x - drag.origin.x;
            let dy = ui.input.mouse.y - drag.origin.y;
            drag.moved |= dx.abs().max(dy.abs()) > 8.;
            moved = drag.moved;
            if hit.released {
                swipe = dx < -26. && -dx > dy.abs() * 1.4;
                self.drag = None;
            }
        }
        let lift = ui.feedback(key, &hit, 0.6);
        let shift = if !ui.st.reduce_motion && hit.held {
            (-hit.drag_total.x * 0.35).clamp(0., 10.)
        } else {
            0.
        };
        ui.cv.push_translate(-shift, 0.);
        sample.draw(ui, th, r, x, b, lift);
        ui.cv
            .text(&p.name, name, &th.text(15.).semibold().middle().trim());
        ui.cv.pop();
        if hit.hovered
            && ui
                .cv
                .measure(&p.name, &th.text(15.).semibold(), f32::INFINITY)
                .w
                > name.w
        {
            ui.tip(&hit, name, &p.name);
        }
        if can_apply {
            if hit.hovered {
                ui.cursor(Cursor::Hand);
            }
            let label = if selected { "Restore" } else { "Apply" };
            if capsule(ui, th, mix(key, 3), use_button, tr(label), Tone::Plain).clicked
                || (hit.clicked && !moved)
            {
                return true;
            }
        } else {
            ui.cv.text(
                tr("Active"),
                use_button,
                &th.text(12.).color(accent).semibold().middle().center(),
            );
        }
        let options = pixo_kit::circle_button_in(ui, th, menu, more, "\u{E70F}", 13., accent);
        ui.tip(&options, more, tr("Manage profile"));
        let touch_swipe = ui.contains_mouse(b) && ui.input.take_swipe() == 1;
        if options.clicked || hit.right_clicked || swipe || touch_swipe {
            self.begin(ui, s, Action::Rename(i));
            let sc = ui.st.scroll(id("prefs.body"));
            let y = b.y - f.area.y;
            sc.go(sc.y.clamp((y + b.h - sc.viewport).min(y), y));
        }
        false
    }

    pub(super) fn draw(&mut self, f: &mut Form, s: &mut Settings, save: &mut bool) {
        let header = rect(f.area.x, f.y, f.area.w - 10., TOP - 6.);
        f.y += TOP;
        let th = f.th;
        let active = s.profiles.active();
        if self.edit.is_some_and(|a| !self.valid(s, a)) {
            self.cancel();
            f.ui.set_focus(0);
        }
        let changed = !s.profiles.items()[active].matches(s);
        let mut submit = self.header(f, s, header, changed);
        let count = s.profiles.items().len();
        self.samples.resize_with(count, || None);
        let mut apply = None;
        for i in 0..count {
            let b = rect(header.x, f.y, header.w, STEP - 9.);
            f.y += STEP;
            let key = mix(id("profile"), i as u64);
            if !f.ui.visible(b) {
                continue;
            }
            let edit = self.edit.filter(|a| a.index() == Some(i));
            let now = f.ui.st.time;
            let age = (now - self.entered.unwrap_or(now)) as f32 - i.min(3) as f32 * 0.016;
            let rise = if f.ui.st.reduce_motion {
                0.
            } else {
                (1. - (age / 0.20).clamp(0., 1.)).powi(3)
            };
            if rise > 0. {
                f.ui.animate();
                f.ui.push_offset(0., 6. * rise);
                f.ui.push_alpha(1. - 0.45 * rise);
            }
            let selected = i == active;
            let level = f.ui.fade(mix(key, 2), selected, 0.16);
            let accent = th.accent.mix(th.ink, 0.24);
            f.ui.cv.fill_rrect(b, 12., th.ink.a(0.04));
            if level > 0. {
                f.ui.cv.fill_rrect(
                    b,
                    12.,
                    Paint::horizontal(&[
                        stop(0., accent.a(0.13 * level)),
                        stop(1., accent.a(0.02 * level)),
                    ]),
                );
                f.ui.cv.fill_rrect(
                    rect(b.x, b.cy() - 18. * level, 3., 36. * level),
                    1.5,
                    accent.a(level),
                );
            }
            let phase = f.ui.fade(mix(key, 4), edit.is_some(), 0.16);
            let dx = if edit.is_some() {
                20. * (1. - phase)
            } else {
                -12. * phase
            };
            if dx.abs() > 0.01 {
                f.ui.push_clip_rrect(b, 12.);
                f.ui.push_offset(dx, 0.);
                f.ui.push_alpha(1. - dx.abs() * 0.035);
            }
            if let Some(a) = edit {
                if f.ui.contains_mouse(b) && f.ui.input.take_swipe() == -1 {
                    self.cancel();
                    f.ui.set_focus(0);
                    f.ui.animate();
                } else if self.editor(f, s, b.inset_xy(15., 0.), a) {
                    submit = Some(a);
                }
            } else if self.card(f, s, b, i, changed) {
                apply = Some(i);
            }
            if dx.abs() > 0.01 {
                f.ui.pop();
                f.ui.pop();
                f.ui.pop();
            }
            if rise > 0. {
                f.ui.pop();
                f.ui.pop();
            }
        }
        // Save and Ctrl+S accept a name, but never confirm a deletion or overwrite.
        if *save && submit.is_none() {
            submit = self.edit.filter(|action| action.has_name_field());
        }
        if let Some(action) = submit {
            if self.submit(s, action) {
                f.changed = true;
                f.ui.set_focus(0);
                if matches!(action, Action::New | Action::Duplicate(_)) {
                    let scroll = f.ui.st.scroll(id("prefs.body"));
                    scroll.content = TOP + s.profiles.items().len() as f32 * STEP;
                    scroll.go(scroll.max());
                }
            } else if action.has_name_field() {
                *save = false;
                let scroll = f.ui.st.scroll(id("prefs.body"));
                let y = action.index().map_or(0., |i| TOP + i as f32 * STEP);
                scroll.go(scroll.y.clamp((y + STEP - scroll.viewport).min(y), y));
                f.ui.set_focus(id("profiles.name"));
            }
            f.ui.animate();
        } else if let Some(i) = apply {
            if store::apply(s, i).is_ok() {
                self.cancel();
                f.ui.set_focus(0);
                f.changed = true;
            }
        }
    }
}

impl Sample {
    fn draw(&self, ui: &mut Ui, th: &Theme, r: Rect, x: f32, b: Rect, lift: f32) {
        let s = &self.settings;
        let now = pixo_core::time::local_now();
        let saved = Theme::from_settings(s, now.hour);
        let shape = match self.size.style {
            ClosedStyle::Capsule => "Dynamic Island",
            ClosedStyle::Line => "Line",
            ClosedStyle::Notch => "Notch",
        };
        let line = self.size.style == ClosedStyle::Line;
        let size = if line { self.size.slim } else { self.size.idle };
        let scale = ((r.w - 18.) / size.w).min(36. / size.h).min(1.);
        let travel = (r.w - 18. - size.w * scale).max(0.);
        let left = r.x + 9. + travel * (0.5 + 0.5 * s.pos_x.clamp(-1., 1.) as f32);
        let top = if self.size.style == ClosedStyle::Notch {
            r.y
        } else {
            r.y + 22. - size.h * scale / 2.
        };
        let body = rect(left, top, size.w, size.h);

        let tint = saved.tint.unwrap_or(saved.signature);
        ui.push_zoom(
            if ui.st.reduce_motion {
                1.
            } else {
                1. + 0.02 * lift
            },
            r.center(),
        );
        ui.cv.fill_rrect(
            r,
            9.,
            Paint::diagonal(&[
                stop(0., saved.top.mix(saved.accent, 0.3)),
                stop(0.58, saved.top.mix(tint, 0.14)),
                stop(1., saved.top.mix(saved.signature, 0.28)),
            ]),
        );
        ui.push_zoom(scale, body.pos());
        let opacity = s.body_opacity.clamp(40, 100) as f32 / 100.;
        if line {
            crate::view::line::draw(
                &mut ui.cv,
                &saved,
                body,
                opacity,
                s.line_progress.then_some(0.52),
            );
        } else {
            let radius = body.h.min(body.w) * 0.5;
            let upper = if self.size.style == ClosedStyle::Notch {
                0.
            } else {
                radius
            };
            let corners = [upper, upper, radius, radius];
            ui.cv.fill_rrect4(body, corners, saved.top.a(opacity));
            ui.cv
                .stroke_rrect4(body, corners, saved.rim.mix(saved.ink, 0.22).a(0.4), 1.);
            if s.closed_face() {
                crate::face::preview(ui, &saved, body, s, &s.face_personality, None);
            }
            if s.idle_info() {
                let live = crate::view::Live {
                    battery: Some((0.82, false)),
                    cpu: Some(24.),
                    ..Default::default()
                };
                crate::idle::draw(
                    ui,
                    &saved,
                    body,
                    s,
                    &now,
                    &live,
                    &crate::idle::Data::sample(),
                    None,
                    false,
                );
            }
        }
        ui.pop();
        let colors = [
            saved.accent,
            tint,
            saved.clock,
            saved.pills.unwrap_or(saved.signature),
        ];
        for (i, color) in colors.into_iter().enumerate() {
            let c = pt(r.cx() + (i as f32 - 1.5) * 16., r.bottom() - 18.);
            ui.cv.fill_circle(c, 5.7, saved.ink.a(0.28));
            ui.cv.fill_circle(c, 5., color);
        }
        ui.pop();
        let label = rect(x, b.y + 36., b.right() - x - 10., 20.);
        let details = format!(
            "{}   ·   {}   ·   {:.0} × {:.0}",
            saved.name,
            tr(shape),
            size.w,
            size.h
        );
        ui.cv.text(&details, label, &th.text(12.).middle().trim());
        let timing = format!(
            "{} {:.2} s     {} {:.2} s",
            tr("Open"),
            s.notch_open_seconds,
            tr("Close"),
            s.notch_close_seconds
        );
        ui.cv.text(
            &timing,
            label.offset(0., 19.),
            &th.text_dim(11.5).middle().trim(),
        );
        let pack = match s.sound_kit.as_str() {
            "soft" => "Soft",
            "warm" => "Warm",
            "synth" => "Synth",
            "ripple" => "Ripple",
            _ => "Follow theme",
        };
        let enabled = s.ui_sounds && s.ui_volume > 0;
        let sound = if enabled {
            format!("{}   ·   {}%", tr(pack), s.ui_volume)
        } else {
            t("UI sounds off")
        };
        ui.cv.text(
            if enabled { "\u{E767}" } else { "\u{E74F}" },
            rect(x, b.y + 74., 13., 20.),
            &TextStyle::icon(11., th.dim),
        );
        ui.cv.text(
            &sound,
            rect(x + 19., b.y + 74., label.w - 19., 20.),
            &th.text_dim(11.5).middle().trim(),
        );
    }
}

#[test]
fn gallery_samples_are_read_only_and_sized_for_compact_windows() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let mut s = Settings::default();
    s.closed_style = "line".into();
    s.theme = "abyss".into();
    s.ui_sounds = false;
    s.notch_open_seconds = 0.18;
    s.notch_close_seconds = 0.15;
    store::create(&mut s, "Deep focus").unwrap();
    s.theme = "neon".into();
    s.closed_style = "notch".into();
    s.ui_sounds = true;
    s.ui_volume = 32;
    s.sound_kit = "synth".into();
    s.notch_open_seconds = 0.2;
    s.notch_close_seconds = 0.2;
    s.closed_parts = ["clock", "battery"].map(String::from).to_vec();
    store::create(&mut s, "Game night").unwrap();
    s.theme = "g6".into();
    s.closed_style = "capsule".into();
    s.sound_kit = "warm".into();
    s.ui_volume = 48;
    s.notch_open_seconds = 0.38;
    s.notch_close_seconds = 0.26;
    store::create(&mut s, "After hours").unwrap();
    let before = s.clone();
    for (width, height) in [(906, 710), (544, 360), (660, 560)] {
        let surface = g.offscreen(width, height, 1.).unwrap();
        let mut panel = Panel::default();
        panel.select("Profiles");
        let mut input = pixo_ui::Input::default();
        let mut st = pixo_ui::UiState::default();
        for frame in 0..5 {
            let mut ui = Ui::begin(surface.begin(&g), &mut input, &mut st, frame as f64 * 0.17);
            assert!(!panel.draw(&mut ui, &mut s, width as f32, height as f32, false));
            surface.end(&g, ui.end()).unwrap();
            input.end_frame();
        }
        assert_eq!(s, before);
        assert!(!st.animating);
        if let Some(dir) = std::env::var_os("PIXO_PROFILES_RENDER") {
            surface
                .save_png(
                    &g,
                    &std::path::PathBuf::from(dir).join(format!("profiles-{width}.png")),
                )
                .unwrap();
        }
    }
}

#[test]
fn create_switch_and_undo_from_preferences() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let surface = g.offscreen(906, 710, 1.).unwrap();
    let mut s = Settings::default();
    s.theme = "abyss".into();
    let mut panel = Panel::default();
    panel.select("Profiles");
    let mut input = pixo_ui::Input::default();
    input.mouse_in = true;
    input.focused = true;
    let mut st = pixo_ui::UiState::default();
    let mut time = 0.;
    let mut click = |panel: &mut Panel, s: &mut Settings, x, y, text: &str| {
        for frame in 0..5 {
            input.mouse = pt(x, y);
            input.down[0] = frame == 1;
            input.pressed[0] = frame == 1;
            input.released[0] = frame == 2;
            if frame == 0 {
                input.text = text.into();
            }
            let mut ui = Ui::begin(surface.begin(&g), &mut input, &mut st, time);
            panel.draw(&mut ui, s, 906., 710., false);
            surface.end(&g, ui.end()).unwrap();
            input.end_frame();
            time += 0.1;
        }
    };
    click(&mut panel, &mut s, 804., 162., "");
    assert!(panel.profiles.edit == Some(Action::New));
    click(&mut panel, &mut s, 832., 174., "Work");
    assert_eq!(s.profiles.items()[1].name, "Work");
    assert_eq!(s.profiles.active(), 1);
    click(&mut panel, &mut s, 780., 225., "");
    assert_eq!(s.profiles.active(), 0);
    assert_eq!(s.theme, Settings::default().theme);
    click(&mut panel, &mut s, 737., 32., "");
    assert_eq!(s.profiles.active(), 1);
    assert_eq!(s.theme, "abyss");
    s.theme = "coffee".into();
    click(&mut panel, &mut s, 708., 163., "");
    assert!(panel.profiles.edit == Some(Action::Update(1)));
    assert_eq!(s.profiles.items()[1].preview().theme, "abyss");
    click(&mut panel, &mut s, 820., 372., "");
    assert_eq!(s.profiles.items()[1].preview().theme, "coffee");
    click(&mut panel, &mut s, 737., 32., "");
    assert_eq!(s.profiles.items()[1].preview().theme, "abyss");
    assert_eq!(s.theme, "coffee");
}

#[test]
fn swipe_and_quick_edit_never_switch_the_active_setup() {
    pixo_ui::win::init_com();
    let g = pixo_ui::Gfx::new(true).unwrap();
    let surface = g.offscreen(906, 610, 1.).unwrap();
    let mut s = Settings::default();
    s.theme = "abyss".into();
    store::create(&mut s, "Deep focus").unwrap();
    s.theme = "neon".into();
    store::create(&mut s, "Game night").unwrap();
    let mut panel = Panel::default();
    panel.select("Profiles");
    let mut input = pixo_ui::Input::default();
    input.mouse_in = true;
    input.focused = true;
    let mut st = pixo_ui::UiState::default();
    let mut time = 0.;
    let mut draw = |panel: &mut Panel, s: &mut Settings, x, y, down, text: &str| {
        input.mouse = pt(x, y);
        input.pressed[0] = down && !input.down[0];
        input.released[0] = !down && input.down[0];
        input.down[0] = down;
        input.text = text.into();
        let mut ui = Ui::begin(surface.begin(&g), &mut input, &mut st, time);
        panel.draw(&mut ui, s, 906., 610., false);
        surface.end(&g, ui.end()).unwrap();
        input.end_frame();
        time += 0.12;
    };
    for (x, down) in [
        (620., false),
        (620., false),
        (620., true),
        (550., true),
        (550., false),
        (550., false),
        (550., false),
        (550., false),
    ] {
        draw(&mut panel, &mut s, x, 355., down, "");
    }
    assert!(panel.profiles.edit == Some(Action::Rename(1)));
    assert_eq!(s.profiles.active(), 2);
    if let Some(dir) = std::env::var_os("PIXO_PROFILES_RENDER") {
        surface
            .save_png(&g, &std::path::PathBuf::from(dir).join("profiles-edit.png"))
            .unwrap();
    }
    for down in [false, true, false, false, false] {
        draw(&mut panel, &mut s, 815., 344., down, "");
    }
    panel.edit_profile(&s.profiles.items()[0]);
    for _ in 0..4 {
        draw(&mut panel, &mut s, 500., 120., false, "");
    }
    assert!(panel.profiles.edit == Some(Action::Rename(0)));
    draw(&mut panel, &mut s, 820., 234., false, "Daily");
    for down in [true, false, false, false] {
        draw(&mut panel, &mut s, 820., 234., down, "");
    }
    assert_eq!(s.profiles.items()[0].name, "Daily");
    assert_eq!(s.profiles.active(), 2);
    for down in [false, true, false, false] {
        draw(&mut panel, &mut s, 848., 325., down, "");
    }
    assert!(panel.profiles.edit == Some(Action::Rename(1)));
    assert_eq!(s.profiles.active(), 2);
    draw(&mut panel, &mut s, 400., 340., false, "Daily");
    for down in [false, true, false, false] {
        draw(&mut panel, &mut s, 825., 32., down, "");
    }
    assert!(panel.profiles.error.is_some());
    assert_eq!(s.profiles.items()[1].name, "Deep focus");
    for down in [false, true, false, false] {
        draw(&mut panel, &mut s, 286., 380., down, "");
    }
    assert!(panel.profiles.edit == Some(Action::Duplicate(1)));
    assert_eq!(panel.profiles.name, "Deep focus 2");
    for down in [false, true, false, false] {
        draw(&mut panel, &mut s, 815., 369., down, "");
    }
    assert_eq!(s.profiles.items()[3].name, "Deep focus 2");
    assert_eq!(s.profiles.active(), 2);
    for (x, down) in [(610., false), (610., true), (520., false)] {
        draw(&mut panel, &mut s, x, 255., down, "");
    }
    assert!(panel.profiles.edit == Some(Action::Rename(0)));
    assert_eq!(s.profiles.active(), 2);
}

#[test]
fn a_pending_confirmation_cannot_replace_a_different_profile() {
    let mut s = Settings::default();
    store::create(&mut s, "First").unwrap();
    store::create(&mut s, "Second").unwrap();
    let mut gallery = Gallery {
        edit: Some(Action::Delete(1)),
        target: Some(s.profiles.items()[1].clone()),
        ..Default::default()
    };
    store::delete(&mut s, 1).unwrap();
    assert!(!gallery.submit(&mut s, Action::Delete(1)));
    assert_eq!(s.profiles.items()[1].name, "Second");
    assert!(gallery.edit.is_none());
}
