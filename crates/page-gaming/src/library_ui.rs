use super::*;
use pixo_kit::field;

pub(super) fn icon(ui: &mut Ui, th: &Theme, r: Rect, key: &str, glyph: &str, hint: &str) -> bool {
    let hit = circle_button(ui, th, id(key), r, glyph, 14.);
    ui.tip(&hit, r, hint);
    hit.clicked
}
pub(super) fn btn(ui: &mut Ui, th: &Theme, r: Rect, key: &str, s: &str, t: Tone) -> bool {
    capsule(ui, th, id(key), r, s, t).clicked
}

#[test]
fn compact_tiles_keep_the_edition() {
    assert_eq!(tile_name("Grand Theft Auto V"), "GTA V");
    assert_eq!(tile_name("Grand Theft Auto V Enhanced"), "GTA V Enhanced");
    assert_eq!(tile_name("Red Dead Redemption 2"), "RDR 2");
    assert_eq!(tile_name("VALORANT"), "VALORANT");
}

// Preserve the edition suffix on narrow tiles. Keep full launch names and
// original identifiers for details, matching, statistics and tooltips.
fn tile_name(name: &str) -> std::borrow::Cow<'_, str> {
    for (series, short) in [
        ("Grand Theft Auto", "GTA"),
        ("Red Dead Redemption", "RDR"),
        ("Call of Duty", "CoD"),
        ("Counter-Strike", "CS"),
        ("The Elder Scrolls", "TES"),
        ("Tom Clancy’s Rainbow Six", "Rainbow Six"),
        ("Tom Clancy's Rainbow Six", "Rainbow Six"),
    ] {
        if let Some(edition) = name
            .strip_prefix(series)
            .filter(|rest| rest.starts_with([' ', ':']))
        {
            return format!("{short}{edition}").into();
        }
    }
    name.into()
}

impl GamingPage {
    pub(super) fn filter(&mut self) {
        let q = self.query.trim().to_lowercase();
        let mut recency = HashMap::new();
        for s in self.sessions.iter().rev() {
            recency.insert(&s.id, s.ended);
        }
        let games = &self.db.games;
        self.order = (0..games.len())
            .filter(|&i| {
                let g = &games[i];
                self.db.hidden.contains(&g.id) == self.hidden_only
                    && (self.hidden_only
                        || match self.sort {
                            1 => self.db.pinned.contains(&g.id),
                            2 => g.installed,
                            3 => recency.contains_key(&g.id),
                            _ => true,
                        })
                    && (q.is_empty()
                        || g.name.to_lowercase().contains(&q)
                        || tile_name(&g.name).to_lowercase().contains(&q)
                        || g.store.to_lowercase().contains(&q))
            })
            .collect();
        self.order.sort_by_cached_key(|&i| {
            let g = &games[i];
            let rank = if self.sort == 4 {
                (false, 0, false)
            } else {
                (
                    !self.db.pinned.contains(&g.id),
                    u64::MAX - recency.get(&g.id).copied().unwrap_or(0),
                    !g.installed,
                )
            };
            (
                self.sort != 4 && !self.live.as_ref().is_some_and(|s| s.id == g.id),
                rank,
                g.name.to_lowercase(),
            )
        });
        self.refilter = false;
    }

    pub(super) fn sessions_view(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        if icon(
            ui,
            th,
            rect(r.x, r.y, 28., 26.),
            "games.session.back",
            "\u{E72B}",
            "Library",
        ) {
            self.view = View::Library;
            return;
        }
        ui.cv.text(
            "All sessions",
            rect(r.x + 36., r.y, r.w - 36., 26.),
            &th.title(15.).middle(),
        );
        let b = rect(r.x, r.y + 33., r.w, r.h - 33.);
        let sid = id("game.sessions");
        let o = ui.scroll_begin(sid, b);
        let start = (ui.st.scroll(sid).y / 38.) as usize;
        let mut picked = None;
        let n = self.sessions.len() + self.live.is_some() as usize;
        if n == 0 {
            ui.cv.text(
                "Your next game session will appear here.",
                b,
                &th.text_dim(12.).middle().center(),
            );
        }
        for (i, s) in self
            .live
            .iter()
            .chain(&self.sessions)
            .enumerate()
            .skip(start)
            .take(6)
        {
            let row = rect(o.x, o.y + 38. * i as f32, r.w - 9., 36.);
            let hit = pixo_kit::row_button(ui, th, mix(sid, i as u64), row);
            ui.cv.text(
                &s.name,
                rect(row.x + 6., row.y, row.w - 115., 19.),
                &th.title(12.).middle().trim(),
            );
            let t = pixo_core::time::local_from_unix(s.ended as i64);
            let when = if i == 0 && self.live.is_some() {
                "Live".into()
            } else {
                format!("{:02}/{:02}  {:02}:{:02}", t.day, t.month, t.hour, t.minute)
            };
            ui.cv.text(
                &format!("{}    ·    {}", when, details::duration(s.seconds)),
                rect(row.x + 6., row.y + 18., row.w - 115., 17.),
                &th.text_dim(10.5).middle(),
            );
            let fps = s
                .fps
                .map(|v| format!("{v:.0} FPS   ›"))
                .unwrap_or_else(|| "Details   ›".into());
            ui.cv
                .text(&fps, row.inset_xy(8., 0.), &th.title(12.).right().middle());
            if hit.clicked {
                picked = Some((s.id.clone(), s.ended))
            }
        }
        ui.scroll_end(sid, b, n as f32 * 38., &th.dim.a(0.45).into());
        if let Some((key, ended)) = picked {
            self.select(&key, View::Stats);
            self.session = self
                .records()
                .iter()
                .position(|s| s.ended == ended)
                .unwrap_or(0);
        }
    }
    pub(super) fn library(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect) {
        let th = cx.th;
        let at = |x, y, w, h| rect(r.x + x, r.y + y, w, h);
        let sid = id("games.grid");
        let filters = ["Library", "Favorites", "Installed", "Recent", "A – Z"];
        let filter = id("games.sort");
        if btn(
            ui,
            th,
            at(0., 0., 98., 27.),
            "games.sort",
            &format!(
                "{}  ▾",
                if self.hidden_only {
                    "Hidden"
                } else {
                    filters[self.sort]
                }
            ),
            Tone::Selected,
        ) {
            cx.menu.open(
                ui,
                filter,
                at(0., 0., 98., 27.),
                filters
                    .iter()
                    .chain(["Hidden"].iter())
                    .enumerate()
                    .map(|(i, s)| {
                        MenuItem::new(s).checked(if self.hidden_only {
                            i == 5
                        } else {
                            i == self.sort
                        })
                    })
                    .collect(),
            );
        }
        if let Some(i) = cx.menu.picked(filter) {
            self.hidden_only = i == 5;
            self.sort = i % 5;
            self.refilter = true;
            ui.st.scroll(sid).jump(0.);
        }
        let search = id("games.find");
        let edit = field(
            ui,
            th,
            search,
            at(105., 0., r.w - 208., 27.),
            &mut self.query,
            "Find a game",
        );
        self.focus = edit.focused;
        if edit.changed {
            self.refilter = true;
            ui.st.scroll(sid).jump(0.)
        }
        if edit.submitted {
            self.filter();
            if let Some(&i) = self.order.first() {
                let k = self.db.games[i].id.clone();
                self.select(&k, View::Details);
                ui.set_focus(0);
                return;
            }
        }
        if icon(
            ui,
            th,
            at(r.w - 96., 0., 28., 27.),
            "game.scan",
            "\u{E72C}",
            "Refresh library",
        ) {
            self.refresh()
        }
        if icon(
            ui,
            th,
            at(r.w - 63., 0., 28., 27.),
            "game.add",
            "\u{E710}",
            "Add games or shortcuts",
        ) {
            self.pick(Pick::Games)
        }
        let more = at(r.w - 29., 0., 29., 27.);
        if icon(ui, th, more, "game.more", "\u{E712}", "Import and settings") {
            cx.menu.open(
                ui,
                id("game.more"),
                more,
                [
                    "Import Steam library",
                    "Import Steam JSON",
                    "History & reports",
                    "FPS settings",
                    "All sessions",
                    "Scan a games folder",
                ]
                .iter()
                .map(|s| MenuItem::new(s))
                .collect(),
            );
        }
        match cx.menu.picked(id("game.more")) {
            Some(0) => self.view = View::Steam,
            Some(1) => self.pick(Pick::Json),
            Some(2) => self.view = View::Tracking,
            Some(3) => cx.cmds.push(Cmd::OpenPrefs("fps".into())),
            Some(4) => self.view = View::Sessions,
            Some(5) => self.pick(Pick::Folder),
            _ => {}
        }
        if self.refilter {
            self.filter()
        }
        let db = self.db.clone();
        let list = at(0., 34., r.w, r.h - 34.);
        if self.order.is_empty() {
            let loading = self.worker.is_some();
            ui.cv.text(
                "\u{E7FC}",
                at(0., 54., r.w, 39.),
                &th.icon(31.).color(th.accent).center().middle(),
            );
            ui.cv.text(
                if loading {
                    self.busy
                } else if db.games.is_empty() {
                    "Add your first game"
                } else {
                    "No matching games"
                },
                at(0., 97., r.w, 24.),
                &th.title(16.).center().middle(),
            );
            ui.cv.text(
                if db.games.is_empty() {
                    "Drop a game, shortcut or folder here"
                } else {
                    "Try another filter or refresh your library"
                },
                at(0., 123., r.w, 18.),
                &th.text_dim(12.).center().middle(),
            );
            if !loading {
                if btn(
                    ui,
                    th,
                    at(r.w / 2. - 111., 150., 107., 30.),
                    "game.empty",
                    "Add game",
                    Tone::Accent,
                ) {
                    self.pick(Pick::Games)
                }
                if btn(
                    ui,
                    th,
                    at(r.w / 2. + 4., 150., 107., 30.),
                    "game.import",
                    "Import Steam",
                    Tone::Plain,
                ) {
                    self.view = View::Steam
                }
            }
            return;
        }
        let featured = self.query.is_empty() && !self.hidden_only && self.sort != 4;
        let y0 = if featured { 71. } else { 0. };
        let count = self.order.len() - featured as usize;
        let rows = count.div_ceil(4);
        let height = y0 + rows as f32 * 55.;
        let w = r.w - if height > list.h { 9. } else { 0. };
        let o = ui.scroll_begin(sid, list);
        let offset = ui.st.scroll(sid).y;
        let mut action = None;
        if featured && offset < 68. {
            let i = self.order[0];
            let g = &db.games[i];
            let b = rect(o.x, o.y, w, 65.);
            let hit = ui.interact(id("games.hero"), rect(b.x, b.y, w - 87., 65.));
            self.art.banner(ui, th, g, b, self.wake.as_ref());
            let tint = self.art.tint(g, th);
            self.art.icon(
                ui,
                g,
                rect(b.x + 12., b.y + 11., 43., 43.),
                tint,
                self.wake.as_ref(),
            );
            let text = |y, h| rect(b.x + 66., b.y + y, w - 158., h);
            let last = self.sessions.iter().find(|s| s.id == g.id);
            let live = self.running(g);
            let label = if live {
                "PLAYING"
            } else if last.is_some() {
                "LAST PLAYED"
            } else if db.pinned.contains(&g.id) {
                "FAVORITE"
            } else {
                "LIBRARY"
            };
            ui.cv
                .text(label, text(5., 14.), &th.title(9.5).color(tint).middle());
            ui.cv
                .text(&g.name, text(18., 23.), &th.title(16.).middle().trim());
            let mut s = g.store.clone();
            if let Some(prev) = last {
                s.push_str(&format!("   ·   {}", details::duration(prev.seconds)));
                if let Some(f) = prev.fps {
                    s.push_str(&format!("   ·   {f:.0} FPS"))
                }
            }
            ui.cv
                .text(&s, text(41., 18.), &th.text_dim(11.).middle().trim());
            if hit.hovered {
                ui.cv.stroke_rrect(b.inset(0.6), 10., tint.a(0.65), 1.)
            }
            if hit.clicked || hit.right_clicked {
                action = Some((i, hit.right_clicked, b))
            }
            if btn(
                ui,
                th,
                rect(b.right() - 83., b.y + 17., 72., 31.),
                "games.play",
                if live {
                    "Resume"
                } else if g.installed {
                    "▶  Play"
                } else {
                    "Install"
                },
                Tone::Accent,
            ) {
                self.play(g)
            }
        }
        let first = ((offset - y0).max(0.) / 55.) as usize;
        for row in first..rows.min(first + 5) {
            for col in 0..4 {
                let Some(&i) = self.order.get(featured as usize + row * 4 + col) else {
                    break;
                };
                let g = &db.games[i];
                let b = rect(
                    o.x + col as f32 * w / 4.,
                    o.y + y0 + row as f32 * 55.,
                    w / 4.,
                    54.,
                )
                .inset_xy(2., 0.);
                let k = mix(id("game.tile"), id(&g.id));
                let hit = ui.interact(k, b);
                let t = ui.feedback(mix(k, 1), &hit, 1.);
                let press = ui.feedback(mix(k, 2), &hit, 0.);
                let lift = if ui.st.reduce_motion { 0. } else { (t - press).max(0.) };
                let c = self.art.tint(g, th);
                if t > 0. {
                    ui.cv.fill_rrect(b, 8., c.a(t * 0.105))
                }
                if lift > 0.01 {
                    ui.cv.fill_oval(rect(b.cx() - 12., b.y + 31., 24., 2.5), c.a(0.22 * lift));
                }
                let size = 29. + lift * 1.6;
                self.art.icon(
                    ui,
                    g,
                    Rect::centered(pt(b.cx(), b.y + 18. - lift * 1.6), size, size),
                    c,
                    self.wake.as_ref(),
                );
                let label = tile_name(&g.name);
                let font = if label.chars().count() > 14 { 10. } else { 11. };
                ui.cv.text(
                    &label,
                    rect(b.x, b.y + 34., b.w, 17.),
                    &th.text(font).medium().center().middle().trim(),
                );
                if !g.installed || db.pinned.contains(&g.id) {
                    ui.cv.text(
                        if !g.installed { "\u{E896}" } else { "\u{E735}" },
                        rect(b.right() - 18., b.y + 2., 16., 15.),
                        &th.icon(10.).middle().color(c),
                    );
                }
                ui.tip(&hit, b, &g.name);
                if hit.clicked || hit.right_clicked {
                    action = Some((i, hit.right_clicked, b))
                }
            }
        }
        ui.scroll_end(sid, list, height, &th.dim.a(0.4).into());
        if let Some((i, right, mut b)) = action {
            b.y -= offset;
            let g = &db.games[i];
            if right {
                self.context = g.id.clone();
                cx.menu.open(
                    ui,
                    id("games.context"),
                    b,
                    vec![
                        MenuItem::new(if self.running(g) {
                            "Resume"
                        } else if g.installed {
                            "Play"
                        } else {
                            "Install"
                        }),
                        MenuItem::new("Favorite").checked(db.pinned.contains(&g.id)),
                        MenuItem::new("Profile"),
                        MenuItem::new(if self.hidden_only {
                            "Show in library"
                        } else {
                            "Hide from library"
                        }),
                    ],
                );
            } else {
                self.select(&g.id, View::Details)
            }
        }
        if let Some(n) = cx.menu.picked(id("games.context")) {
            if let Some(g) = db.games.iter().find(|g| g.id == self.context) {
                match n {
                    0 => self.play(g),
                    1 => self.toggle_pin(&g.id),
                    2 => self.select(&g.id, View::Profile),
                    _ => {
                        let hidden = &mut Arc::make_mut(&mut self.db).hidden;
                        if !hidden.remove(&g.id) {
                            hidden.insert(g.id.clone());
                        }
                        self.save()
                    }
                }
            }
        }
    }
}
