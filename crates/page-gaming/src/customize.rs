use super::*;
use library_ui::{btn, icon};
use pixo_kit::{field, slider, SliderLook};

impl GamingPage {
    pub(super) fn customize(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect, g: &Game) {
        let th = cx.th;
        let at = |x, y, w, h| rect(r.x + x, r.y + y, w, h);
        let mut p = self.db.profiles.get(&g.id).cloned().unwrap_or_default();
        let old = p.clone();
        let half = r.w * 0.5 - 3.;
        for (i, (title, toggle)) in [
            ("Quiet alerts", &mut p.dnd),
            ("Hide notch", &mut p.hide_notch),
        ]
        .into_iter()
        .enumerate()
        {
            if btn(
                ui,
                th,
                at(i as f32 * (half + 6.), 33., half, 26.),
                title,
                &format!("{}   {}", title, if *toggle { "On" } else { "Off" }),
                if *toggle { Tone::Selected } else { Tone::Plain },
            ) {
                *toggle = !*toggle
            }
        }
        let b = at(0., 65., 108., 26.);
        if btn(
            ui,
            th,
            b,
            "games.fps",
            match p.fps {
                None => "FPS · Default",
                Some(true) => "FPS · On",
                Some(false) => "FPS · Off",
            },
            Tone::Plain,
        ) {
            p.fps = match p.fps {
                None => Some(true),
                Some(true) => Some(false),
                _ => None,
            }
        }
        let b = at(114., 65., 99., 26.);
        if btn(
            ui,
            th,
            b,
            "games.scale",
            &p.scale
                .map(|s| format!("Size {:.0}%", s * 100.))
                .unwrap_or("Size · Auto".into()),
            Tone::Plain,
        ) {
            cx.menu.open(
                ui,
                id("games.scale"),
                b,
                [
                    "Default", "70%", "85%", "100%", "115%", "130%", "145%", "160%",
                ]
                .iter()
                .map(|s| MenuItem::new(s))
                .collect(),
            )
        }
        if let Some(i) = cx.menu.picked(id("games.scale")) {
            p.scale = (i > 0).then(|| 0.55 + 0.15 * i as f32)
        }
        for (i, c) in [
            None,
            Some(0xF8F6FF),
            Some(0x78DEFF),
            Some(0x61EBB2),
            Some(0xFFE36B),
            Some(0xFF8DBA),
        ]
        .into_iter()
        .enumerate()
        {
            let b = at(
                222. + (r.w - 222.) * i as f32 / 6.,
                65.,
                (r.w - 222.) / 6.,
                26.,
            );
            let hit = ui.interact(mix(id("game.tint"), i as u64), b);
            let color = c.map(rgb).unwrap_or(th.accent);
            ui.cv.fill_ellipse(b.center(), 6., 6., color);
            if c.is_none() {
                ui.cv.fill_ellipse(b.center(), 3., 3., th.top)
            }
            if p.color == c || hit.hovered {
                ui.cv
                    .arc(b.center(), 9., 0., 359.9, th.ink, &Stroke::round(1.1))
            }
            ui.tip(
                &hit,
                b,
                if c.is_none() {
                    "Default FPS color"
                } else {
                    "FPS color"
                },
            );
            if hit.clicked {
                p.color = c
            }
        }
        ui.cv
            .text("Game volume", at(3., 97., 92., 26.), &th.text(12.).middle());
        let mut volume = self.volume_drag.or(p.volume).unwrap_or(100) as f32 / 100.;
        let slide = slider(
            ui,
            th,
            id("game.volume"),
            at(100., 97., r.w - 180., 26.),
            &mut volume,
            &th.accent.into(),
            SliderLook::Pill,
            true,
        );
        // Stage continuous input. A large imported catalog must not be copied on each pixel.
        if slide.changed {
            self.volume_drag = Some((volume * 100.).round() as u8)
        }
        if !slide.dragging || slide.committed {
            if let Some(value) = self.volume_drag.take() {
                p.volume = Some(value)
            }
        }
        if btn(
            ui,
            th,
            at(r.w - 74., 97., 74., 26.),
            "game.volume.reset",
            &self
                .volume_drag
                .or(p.volume)
                .map(|v| format!("{v}%   ↺"))
                .unwrap_or("Default".into()),
            Tone::Plain,
        ) {
            p.volume = None
        }
        let b = at(0., 129., half, 26.);
        if btn(
            ui,
            th,
            b,
            "game.break",
            &format!(
                "Break   ·   {}",
                if p.break_minutes == 0 {
                    "Off".into()
                } else {
                    format!("{} min", p.break_minutes)
                }
            ),
            Tone::Plain,
        ) {
            cx.menu.open(
                ui,
                id("game.break"),
                b,
                [
                    "Off", "15 min", "30 min", "45 min", "60 min", "90 min", "120 min",
                ]
                .iter()
                .map(|s| MenuItem::new(s))
                .collect(),
            )
        }
        if let Some(i) = cx.menu.picked(id("game.break")) {
            p.break_minutes = [0, 15, 30, 45, 60, 90, 120][i]
        }
        let b = at(half + 6., 129., half, 26.);
        let app = p
            .companion
            .as_ref()
            .and_then(|v| self.companions.iter().find(|a| &a.1 == v))
            .map(|a| a.0.as_str());
        if btn(
            ui,
            th,
            b,
            "game.companion",
            &format!(
                "Open   ·   {}",
                app.unwrap_or(if p.companion.is_some() {
                    "Saved app"
                } else {
                    "Choose app"
                })
            ),
            Tone::Plain,
        ) {
            if let Some(wake) = &self.wake {
                let launcher = self
                    .launcher
                    .get_or_init(|| LauncherIndex::new(wake.clone()));
                self.companions = profiles::companions(launcher);
                if self.companions.is_empty() {
                    self.flash("Finding apps. Try again in a moment.")
                }
                let mut items = vec![MenuItem::new("No companion app")];
                items.extend(self.companions.iter().map(|(name, target)| {
                    MenuItem::new(name).checked(Some(target) == p.companion.as_ref())
                }));
                cx.menu.open(ui, id("game.companion"), b, items)
            }
        }
        if let Some(i) = cx.menu.picked(id("game.companion")) {
            p.companion = i
                .checked_sub(1)
                .and_then(|j| self.companions.get(j))
                .map(|a| a.1.clone())
        }
        ui.cv.text(
            if p.hide_notch {
                "Notch and FPS overlay hidden during play"
            } else {
                "Volume and alerts restore when you switch away"
            },
            at(3., 159., r.w, 18.),
            &th.text_dim(11.).middle().trim(),
        );
        if btn(
            ui,
            th,
            at(0., 184., half, 27.),
            "game.mixer",
            "Windows mixer  ↗",
            Tone::Plain,
        ) && !self.demo
        {
            profiles::open_mixer()
        }
        if btn(
            ui,
            th,
            at(half + 6., 184., half, 27.),
            "game.reset",
            "Reset profile",
            Tone::Plain,
        ) {
            p = Profile::default()
        }
        if old != p {
            let db = Arc::make_mut(&mut self.db);
            if p == Profile::default() {
                db.profiles.remove(&g.id);
            } else {
                db.profiles.insert(g.id.clone(), p);
            }
            self.save()
        }
    }
    pub(super) fn settings(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let at = |x, y, w, h| rect(r.x + x, r.y + y, w, h);
        let steam = self.view == View::Steam;
        if icon(
            ui,
            th,
            at(0., 0., 26., 26.),
            "games.exit",
            "\u{E72B}",
            "Back",
        ) {
            self.view = View::Library;
            self.steam_id.clear();
            self.steam_key.clear();
            return;
        }
        ui.cv.text(
            if steam {
                "Import from Steam"
            } else {
                "History & reports"
            },
            at(34., 0., r.w - 34., 26.),
            &th.title(15.).middle(),
        );
        if steam {
            ui.cv.text("Include games you own but haven’t installed. Pixo sends your key only to Steam and doesn’t save it.",at(4.,35.,r.w-8.,40.),&th.text_dim(11.5).wrap().max_lines(3));
            self.focus = field(
                ui,
                th,
                id("game.steam.id"),
                at(0., 77., r.w, 29.),
                &mut self.steam_id,
                "SteamID64 · 17 digits",
            )
            .wants_keyboard();
            let key = at(0., 114., r.w, 29.);
            ui.cv.fill_rrect(key, 7., th.ink.a(0.065));
            let mut style = pixo_ui::EditStyle::new(th.text(12.))
                .secret()
                .placeholder("Steam Web API key");
            style.max_chars = 64;
            self.focus |= ui
                .edit(
                    id("game.key"),
                    key.inset_xy(8., 0.),
                    &mut self.steam_key,
                    &style,
                )
                .wants_keyboard();
            if btn(
                ui,
                th,
                at(0., 155., r.w * 0.4 - 4., 31.),
                "game.import.json",
                "Import JSON",
                Tone::Plain,
            ) {
                self.pick(Pick::Json)
            }
            if btn(
                ui,
                th,
                at(r.w * 0.4 + 4., 155., r.w * 0.6 - 4., 31.),
                "game.link",
                "Import games",
                Tone::Accent,
            ) && !self.demo
            {
                let steam = self.steam_id.clone();
                let key = std::mem::take(&mut self.steam_key);
                self.run("Contacting Steam", move || {
                    library::steam_owned(&steam, &key).map(Event::Imported)
                });
            }
        } else {
            for (i, (name, sub, flag)) in [
                (
                    "Record play sessions",
                    "Local only · Up to 30 sessions per game",
                    &mut cx.settings.gaming_history,
                ),
                (
                    "After-game summary",
                    "Show a short report when you exit",
                    &mut cx.settings.gaming_reports,
                ),
            ]
            .into_iter()
            .enumerate()
            {
                let y = 39. + i as f32 * 57.;
                ui.cv
                    .text(name, at(3., y, r.w - 86., 20.), &th.title(13.).middle());
                ui.cv.text(
                    sub,
                    at(3., y + 22., r.w - 86., 18.),
                    &th.text_dim(11.).middle().trim(),
                );
                if btn(
                    ui,
                    th,
                    at(r.w - 75., y + 6., 75., 27.),
                    name,
                    if *flag { "On" } else { "Off" },
                    if *flag { Tone::Selected } else { Tone::Plain },
                ) {
                    *flag = !*flag;
                    cx.cmds.push(Cmd::SettingsChanged)
                }
            }
            if btn(
                ui,
                th,
                at(0., 161., r.w, 31.),
                "game.fps.settings",
                "FPS settings",
                Tone::Plain,
            ) {
                cx.cmds.push(Cmd::OpenPrefs("fps".into()))
            }
        }
    }
}
