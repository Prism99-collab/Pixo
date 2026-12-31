use super::*;
use pixo_kit::field;
use pixo_ui::vk;

/// Tile positions are derived from the visible row, never from a full walk
/// through an imported library. The featured game counts as the first entry.
struct Grid {
    cols: usize,
    rows: usize,
    tile_w: f32,
    pitch: f32,
    lead: f32,
    height: f32,
}

impl Grid {
    fn new(list: Rect, n: usize, featured: bool, compact: bool) -> Self {
        let count = n.saturating_sub(featured as usize);
        let mut lead = if featured { 68. } else { 0. };
        let mut pitch = if compact {
            (list.h / 4.).clamp(42., 49.)
        } else {
            ((list.h - lead) / if featured { 2. } else { 3. }).clamp(51., 61.)
        };
        let min_w = if compact { 64. } else { 78. };
        let mut width = list.w;
        let mut cols = (width / min_w).floor().max(1.) as usize;
        if lead + count.div_ceil(cols) as f32 * pitch > list.h + 0.5 {
            width -= 10.;
            cols = (width / min_w).floor().max(1.) as usize;
        }
        // Fill out two short rows evenly instead of stranding a single title.
        if !compact && count <= cols * 2 {
            let balanced = if count <= cols {
                count
            } else {
                count.div_ceil(2)
            };
            cols = balanced.max(cols.min(3));
        }
        let rows = count.div_ceil(cols);
        if featured && rows <= 1 && list.h >= 150. {
            // Give smaller libraries larger art without pushing a second row
            // offscreen when the user imports another game.
            lead = (list.h * 0.5).min(91.);
            pitch = (list.h - lead).min(86.);
        }
        Self {
            cols,
            rows,
            tile_w: width / cols as f32,
            pitch,
            lead,
            height: lead + rows as f32 * pitch,
        }
    }
    fn visible(&self, offset: f32, viewport: f32) -> std::ops::Range<usize> {
        let first = ((offset - self.lead).max(0.) / self.pitch).floor() as usize;
        let end = ((offset + viewport - self.lead).max(0.) / self.pitch).ceil() as usize;
        first..self.rows.min(end)
    }
    fn anchor(&self, offset: f32) -> usize {
        if offset < self.lead {
            return 0;
        }
        ((offset - self.lead) / self.pitch).floor() as usize * self.cols
            + usize::from(self.lead > 0.)
    }
    fn offset_for(&self, anchor: usize) -> f32 {
        if anchor == 0 {
            return 0.;
        }
        self.lead + ((anchor - usize::from(self.lead > 0.)) / self.cols) as f32 * self.pitch
    }
}

#[test]
fn grids_fit_the_viewport_and_reach_the_final_title() {
    let list = rect(0., 34., 404., 182.);
    let normal = Grid::new(list, 6, true, false);
    assert_eq!((normal.cols, normal.rows), (5, 1));
    let regular = Grid::new(list, 1000, true, false);
    let compact = Grid::new(list, 1000, false, true);
    assert_eq!(compact.visible(0., list.h).len() * compact.cols, 24);
    let anchor = regular.anchor(730.);
    let first = compact.anchor(compact.offset_for(anchor));
    assert!(first <= anchor && anchor < first + compact.cols);
    for grid in [regular, compact, Grid::new(list, 1000, false, false)] {
        let visible = grid.visible(grid.height - list.h, list.h);
        assert_eq!(visible.end, grid.rows);
        assert!(visible.len() <= 5);
        assert!(grid.cols as f32 * grid.tile_w <= list.w - 9.);
    }
}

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

fn matches_query(name: &str, store: &str, lower: &str) -> bool {
    if lower.is_empty() { return true; }
    let contains = |s: &str| {
        if s.is_ascii() {
            s.as_bytes().windows(lower.len()).any(|w| w.eq_ignore_ascii_case(lower.as_bytes()))
        } else {
            s.to_lowercase().contains(lower)
        }
    };
    contains(name) || contains(store)
        || matches!(tile_name(name), std::borrow::Cow::Owned(alias) if contains(&alias))
}

#[test]
fn search_handles_abbreviations_stores_and_unicode() {
    assert!(matches_query("Grand Theft Auto V", "Epic", "gta v"));
    assert!(matches_query("Été", "Steam", "été"));
    assert!(matches_query("North", "Game Pass", "pass"));
    assert!(!matches_query("North", "Steam", "south"));
}

impl GamingPage {
    fn apply_query(&mut self) {
        let lower = self.query.trim().to_lowercase();
        self.order.clear();
        let games = &self.db.games;
        self.order.extend(self.ranked.iter().copied().filter(|&i| {
            let game = &games[i];
            matches_query(&game.name, &game.store, &lower)
        }));
    }

    pub(super) fn filter(&mut self) {
        let mut recency = HashMap::new();
        for s in self.sessions.iter().rev() {
            recency.insert(&s.id, s.ended);
        }
        let games = &self.db.games;
        self.ranked = (0..games.len())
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
            })
            .collect();
        self.ranked.sort_by_cached_key(|&i| {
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
        self.apply_query();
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
        let density_w = if r.w >= 370. { 56. } else { 29. };
        let density = at(r.w - 102. - density_w, 0., density_w, 27.);
        let mut field_w = r.w - 214. - density_w;
        let mut focus_search = cx.current && !cx.menu.is_open() && ui.take_key(70, true, false);
        if !self.query.is_empty() && field_w >= 95. {
            field_w -= 26.;
            if icon(ui, th, at(107. + field_w, 1., 24., 25.), "game.clear.query", "\u{E711}", "Clear search") {
                self.query.clear();
                if !self.refilter { self.apply_query(); }
                ui.st.scroll(sid).jump(0.);
                focus_search = true;
            }
        }
        if focus_search { ui.set_focus(search); }
        let edit = field(
            ui,
            th,
            search,
            at(105., 0., field_w, 27.),
            &mut self.query,
            "Find a game",
        );
        self.focus = edit.wants_keyboard() || focus_search;
        if edit.changed {
            if !self.refilter { self.apply_query(); }
            ui.st.scroll(sid).jump(0.)
        }
        if edit.submitted {
            if self.refilter { self.filter(); }
            if let Some(&i) = self.order.first() {
                let k = self.db.games[i].id.clone();
                self.select(&k, View::Details);
                ui.set_focus(0);
                self.focus = false;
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
        let n = self.order.len();
        let show_lead = self.query.trim().is_empty() && !self.hidden_only && self.sort != 4;
        let grid = |compact: bool| Grid::new(list, n, show_lead && !compact, compact);
        let toggle = ui.interact(id("games.density"), density);
        let mut anchor = None;
        if toggle.clicked {
            anchor = Some(grid(self.compact_grid).anchor(ui.st.scroll(sid).y));
            self.compact_grid = !self.compact_grid;
        }
        let compact = self.compact_grid;
        let hover = ui.feedback(id("games.density.hover"), &toggle, 0.75);
        let active = ui.fade(id("games.density.active"), compact, 0.14);
        let color = th
            .dim
            .mix(th.ink, hover)
            .mix(th.accent.mix(th.ink, 0.45), active);
        ui.cv
            .fill_rrect(density, 8., color.a(0.065 + hover * 0.08 + active * 0.07));
        let x = if density_w > 30. {
            density.x + 13.
        } else {
            density.cx()
        };
        for j in -1..=1 {
            for i in -1..=1 {
                let d = 4. + active * 0.55;
                ui.cv.fill_rrect(
                    Rect::centered(
                        pt(x + i as f32 * d, density.cy() + j as f32 * d),
                        2.65,
                        2.65,
                    ),
                    0.8,
                    color,
                );
            }
        }
        if density_w > 30. {
            let quantity = if n > 999 {
                "999+".into()
            } else {
                n.to_string()
            };
            ui.cv.text(
                &quantity,
                rect(density.x + 20., density.y, density.w - 22., 27.),
                &th.title(11.).color(color).center().middle(),
            );
        }
        if toggle.hovered {
            ui.cursor(pixo_ui::Cursor::Hand);
            let mode = if compact {
                "Show larger tiles"
            } else {
                "Show compact grid"
            };
            ui.tip(
                &toggle,
                density,
                &format!("{n} {} · {mode}", if n == 1 { "game" } else { "games" }),
            );
        }
        if self.order.is_empty() {
            let loading = self.worker.is_some();
            let offset = ((r.h - 216.) * 0.5).max(-16.);
            ui.cv.text(
                "\u{E7FC}",
                at(0., 54. + offset, r.w, 39.),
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
                at(0., 97. + offset, r.w, 24.),
                &th.title(16.).center().middle(),
            );
            ui.cv.text(
                if db.games.is_empty() {
                    "Drop a game, shortcut or folder here"
                } else {
                    "Try another filter or refresh your library"
                },
                at(0., 123. + offset, r.w, 18.),
                &th.text_dim(12.).center().middle(),
            );
            if !loading {
                if btn(
                    ui,
                    th,
                    at(r.w / 2. - 111., 150. + offset, 107., 30.),
                    "game.empty",
                    "Add game",
                    Tone::Accent,
                ) {
                    self.pick(Pick::Games)
                }
                if btn(
                    ui,
                    th,
                    at(r.w / 2. + 4., 150. + offset, 107., 30.),
                    "game.import",
                    "Import Steam",
                    Tone::Plain,
                ) {
                    self.view = View::Steam
                }
            }
            return;
        }
        let featured = show_lead && !compact;
        let grid = grid(compact);
        let w = grid.tile_w * grid.cols as f32;
        // Clamp the visible window before drawing, including the frame a scan
        // or filter shrinks the library. Keep the top game in view on a density change.
        let scroll = ui.st.scroll(sid);
        scroll.content = grid.height;
        scroll.viewport = list.h;
        if let Some(index) = anchor {
            scroll.jump(grid.offset_for(index));
        }
        if cx.current && !cx.menu.is_open() && !self.focus {
            let step = (list.h / grid.pitch).floor().max(1.) * grid.pitch;
            if ui.take_key(vk::PAGE_DOWN, false, false) {
                let sc = ui.st.scroll(sid);
                sc.go(sc.target + step);
            } else if ui.take_key(vk::PAGE_UP, false, false) {
                let sc = ui.st.scroll(sid);
                sc.go(sc.target - step);
            } else if ui.take_key(vk::HOME, false, false) {
                ui.st.scroll(sid).jump(0.);
            } else if ui.take_key(vk::END, false, false) {
                ui.st.scroll(sid).jump(grid.height);
            }
        }
        let o = ui.scroll_begin(sid, list);
        let offset = ui.st.scroll(sid).y;
        let mut action = None;
        if featured && offset < grid.lead {
            let i = self.order[0];
            let g = &db.games[i];
            let b = rect(o.x, o.y, w, grid.lead - 5.);
            let k = mix(id("games.hero"), id(&g.id));
            let hit = ui.interact(k, rect(b.x, b.y, w - 87., b.h));
            if hit.hovered {
                ui.cursor(pixo_ui::Cursor::Hand);
            }
            let hover = ui.feedback(k, &hit, 1.);
            self.art
                .banner(ui, th, g, b, self.wake.as_ref(), Some(hover));
            let tint = self.art.tint(g, th);
            let scale = ((b.h - 63.) * 0.60).max(0.);
            let size = 43.
                + scale
                + hover
                    * if ui.st.reduce_motion || th.quiet {
                        0.
                    } else {
                        2.
                    };
            self.art.icon(
                ui,
                g,
                Rect::centered(pt(b.x + 34. + scale / 2., b.cy()), size, size),
                tint,
                self.wake.as_ref(),
            );
            let text = |y, h| rect(b.x + 66. + scale, b.cy() - 31.5 + y, w - 158. - scale, h);
            let last = self.sessions.iter().find(|s| s.id == g.id);
            let live = self.running(g);
            let label = if live {
                "PLAYING"
            } else if last.is_some() && self.sessions.first().is_some_and(|s| s.id == g.id) {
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
            if hover > 0. {
                ui.cv
                    .stroke_rrect(b.inset(0.6), 10., tint.a(0.55 * hover), 1.);
                ui.tip(&hit, b, &g.name);
            }
            if hit.clicked || hit.right_clicked {
                action = Some((i, hit.right_clicked, b))
            }
            // A scan may re-sort the library between press and release.
            if capsule(
                ui,
                th,
                mix(id("games.play"), k),
                rect(b.right() - 83., b.cy() - 15.5, 72., 31.),
                if live {
                    "Resume"
                } else if g.installed {
                    "▶  Play"
                } else {
                    "Install"
                },
                Tone::Accent,
            )
            .clicked
            {
                self.play(g)
            }
        }
        for row in grid.visible(offset, list.h) {
            for col in 0..grid.cols {
                let Some(&i) = self.order.get(featured as usize + row * grid.cols + col) else {
                    break;
                };
                let g = &db.games[i];
                let b = rect(
                    o.x + col as f32 * grid.tile_w,
                    o.y + grid.lead + row as f32 * grid.pitch,
                    grid.tile_w,
                    grid.pitch - 2.,
                )
                .inset_xy(2., 0.);
                let k = mix(id("game.tile"), id(&g.id));
                let hit = ui.interact(k, b);
                if hit.hovered {
                    ui.cursor(pixo_ui::Cursor::Hand);
                }
                let t = ui.feedback(mix(k, 1), &hit, 1.);
                let press = ui.feedback(mix(k, 2), &hit, 0.);
                let lift = if ui.st.reduce_motion || th.quiet {
                    0.
                } else {
                    (t - press).max(0.)
                };
                let c = self.art.tint(g, th);
                let selected = g.id == self.selected;
                if selected || t > 0. {
                    ui.cv
                        .fill_rrect(b, 8., c.a(if selected { 0.09 } else { 0. } + t * 0.105))
                }
                if selected {
                    ui.cv
                        .fill_rrect(rect(b.cx() - 9., b.bottom() - 2., 18., 2.), 1., c.a(0.9));
                }
                let two_lines = b.h >= 76.;
                let art_h = b.h - if two_lines { 30. } else { 18. };
                let size = (art_h - 4.).min(if compact { 25. } else { 40. })
                    + if ui.st.reduce_motion || th.quiet {
                        0.
                    } else {
                        (lift - press) * 1.5
                    };
                let center = pt(b.cx(), b.y + art_h * 0.5 - lift);
                if lift > 0.01 {
                    ui.cv.fill_ellipse(
                        center,
                        size,
                        size * 0.76,
                        Paint::radial(&[stop(0., c.a(0.32 * lift)), stop(1., c.a(0.))]),
                    );
                }
                self.art.icon(
                    ui,
                    g,
                    Rect::centered(center, size, size),
                    c,
                    self.wake.as_ref(),
                );
                let label = tile_name(&g.name);
                let font = if compact || (!two_lines && label.chars().count() > 14) {
                    10.
                } else {
                    11.
                };
                let style = th
                    .text(font)
                    .medium()
                    .color(th.ink.mix(c, t * 0.36))
                    .center()
                    .trim();
                let (label_rect, style) = if two_lines {
                    (
                        rect(b.x, b.bottom() - 30., b.w, 28.),
                        style.wrap().max_lines(2),
                    )
                } else {
                    (rect(b.x, b.bottom() - 18., b.w, 16.), style.middle())
                };
                ui.cv.text(&label, label_rect, &style);
                if !g.installed || db.pinned.contains(&g.id) {
                    ui.cv.text(
                        if !g.installed { "\u{E896}" } else { "\u{E735}" },
                        rect(b.right() - 14., b.y + 1., 14., 14.),
                        &th.icon(10.).middle().center().color(c),
                    );
                }
                ui.tip(&hit, b, &g.name);
                if hit.clicked || hit.right_clicked {
                    action = Some((i, hit.right_clicked, b))
                }
            }
        }
        ui.scroll_end(sid, list, grid.height, &th.dim.a(0.7).into());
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
