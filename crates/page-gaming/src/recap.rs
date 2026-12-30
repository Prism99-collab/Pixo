//! Persistent totals and per-game data controls. Platform awards are always read-only.
use super::*;
use details::duration;
use library::awards::{self, Awards};
use library_ui::btn;

#[derive(Default)]
pub(super) struct State {
    pub awards: Option<Result<Awards, String>>,
    pending: Option<(mpsc::Receiver<bool>, String, bool)>,
    scores_only: bool,
    pub online: bool,
    pub stats: bool,
}
fn league(g: &Game) -> bool {
    g.id.starts_with("riot:league_of_legends.") || g.name.eq_ignore_ascii_case("League of Legends")
}
fn progress(ui: &mut Ui, r: Rect, accent: Color, fraction: f32) {
    ui.cv.fill_rrect(r, r.h * 0.5, accent.a(0.16));
    let width = r.w * fraction.clamp(0., 1.);
    if width > 0. {
        ui.cv
            .fill_rrect(rect(r.x, r.y, width, r.h), width.min(r.h) * 0.5, accent)
    }
}
impl GamingPage {
    fn request_reset(&mut self, g: &Game) {
        if self.recap.pending.is_some() {
            return;
        }
        if self.running(g) {
            self.flash("Close the game before clearing its recap");
            return;
        }
        let Some(wake) = self.wake.clone() else {
            return;
        };
        let (reply, rx) = mpsc::channel();
        let scores_only = self.recap.scores_only;
        self.feed.borrow_mut().reset = Some(history::Reset {
            id: g.id.clone(),
            scores_only,
            reply,
            wake,
        });
        self.recap.pending = Some((rx, g.id.clone(), scores_only));
    }
    pub(super) fn poll_reset(&mut self) {
        let Some((rx, key, only)) = &self.recap.pending else {
            return;
        };
        match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Ok(true) => {
                let mut feed = self.feed.borrow_mut();
                for report in [&mut self.report, &mut feed.report, &mut self.live] {
                    if let Some(session) = report.as_mut().filter(|s| &s.id == key) {
                        if *only {
                            session.score = None
                        } else {
                            *report = None
                        }
                    }
                }
                drop(feed);
                if *only {
                    if let Some(play) = self.totals.get_mut(key) {
                        play.score = Default::default()
                    }
                    for s in self.sessions.iter_mut().filter(|s| &s.id == key) {
                        s.score = None
                    }
                } else {
                    self.totals.remove(key);
                    self.sessions.retain(|s| &s.id != key);
                }
                self.hist_rx = None;
                self.revision = None;
                self.refilter = true;
                if self.selected == *key && self.view == View::Reset {
                    self.view = View::Recap
                }
                self.flash(if *only {
                    "Scores cleared"
                } else {
                    "Recap cleared"
                });
            }
            _ => self.flash("Couldn’t clear. Close the game and try again."),
        }
        self.recap.pending = None;
    }
    fn load_awards(&mut self, g: &Game, link: bool) {
        if self.worker.is_some() {
            self.flash("Wait for the current task to finish");
            return;
        }
        let pick = self.picker;
        let game = g.clone();
        let file = self.db.award_files.get(&g.id).cloned();
        if !link {
            self.recap.awards = None
        }
        self.run(
            if link {
                "Select file"
            } else {
                "Reading achievements"
            },
            move || {
                let path = if link {
                    let Some(path) = pick.ok_or("File picker unavailable")?(Pick::Json)?
                        .into_iter()
                        .next()
                    else {
                        return Ok(Event::Cancelled);
                    };
                    Some(path)
                } else {
                    file
                };
                let data = awards::read_for(&game, path.as_deref());
                if link {
                    if let Err(err) = data {
                        return Err(err);
                    }
                }
                Ok(Event::Awards(game.id, if link { path } else { None }, data))
            },
        );
        self.picking = link && self.worker.is_some();
    }
    fn awards_view(&mut self, ui: &mut Ui, th: &Theme, r: Rect, g: &Game) {
        let at = |x, y, w, h| rect(r.x + x, r.y + y, w, h);
        let tint = self.art.tint(g, th);
        let linked = self.db.award_files.contains_key(&g.id);
        let sid = id("gaming.awards");
        let steam = g.id.starts_with("steam:");
        if steam && self.recap.online {
            ui.cv.text(
                "Check Steam online",
                at(7., 34., r.w - 14., 24.),
                &th.title(15.).middle(),
            );
            ui.cv.text("Uses the signed-in Steam account. Your key goes only to Steam for this check and isn’t saved.",at(7.,63.,r.w-14.,45.),&th.text_dim(11.5).wrap().max_lines(3));
            let field = at(3., 115., r.w - 6., 32.);
            ui.cv.fill_rrect(field, 7., th.ink.a(0.07));
            let mut style = pixo_ui::EditStyle::new(th.text(12.))
                .secret()
                .placeholder("Steam Web API key");
            style.max_chars = 32;
            self.focus = ui
                .edit(
                    id("awards.api"),
                    field.inset_xy(8., 0.),
                    &mut self.steam_key,
                    &style,
                )
                .focused;
            let cancel = btn(
                ui,
                th,
                at(0., 171., r.w * 0.4, 32.),
                "awards.cancel",
                "Cancel",
                Tone::Plain,
            );
            let send = btn(
                ui,
                th,
                at(r.w * 0.42, 171., r.w * 0.58, 32.),
                "awards.query",
                "Check once",
                Tone::Accent,
            );
            if cancel || send {
                ui.set_focus(0);
                self.focus = false;
                self.recap.online = false;
                let key = std::mem::take(&mut self.steam_key);
                if send && !self.demo {
                    let game = g.clone();
                    ui.st.scroll(sid).jump(0.);
                    self.run("Checking Steam", move || {
                        let results = awards::steam_online(&game, &key)?;
                        Ok(Event::Awards(game.id, None, Ok(results)))
                    });
                }
            }
            return;
        }
        if let Some(Ok(data)) = &self.recap.awards {
            let stats = !data.stats.is_empty() && (data.total == 0 || self.recap.stats);
            let rows = if stats { &data.stats } else { &data.highlights };
            let title = if stats {
                format!("{} game stats", rows.len())
            } else {
                format!("{} / {} unlocked", data.unlocked, data.total)
            };
            ui.cv.text(
                &title,
                at(5., 32., r.w * 0.48, 26.),
                &th.title(15.).middle().trim(),
            );
            ui.cv.text(
                data.source,
                at(r.w * 0.49, 32., r.w * 0.51 - 5., 26.),
                &th.text_dim(11.).right().middle().trim(),
            );
            let mut top = 64.;
            if !data.stats.is_empty() && data.total > 0 {
                for (i, label) in ["Unlocks", "Game stats"].iter().enumerate() {
                    if btn(
                        ui,
                        th,
                        at(i as f32 * r.w * 0.51, 61., r.w * 0.49, 23.),
                        label,
                        label,
                        if (i == 1) == stats {
                            Tone::Selected
                        } else {
                            Tone::Plain
                        },
                    ) {
                        self.recap.stats = i == 1;
                        ui.st.scroll(sid).jump(0.)
                    }
                }
                top = 91.;
            }
            if !stats {
                progress(
                    ui,
                    at(5., top, r.w - 10., 4.),
                    tint,
                    data.unlocked as f32 / data.total as f32,
                );
                top += 8.
            }
            let area = at(4., top, r.w - 8., 175. - top);
            if rows.is_empty() {
                ui.cv.text(
                    if data.unlocked == 0 {
                        "No unlocks yet"
                    } else {
                        "No highlights in this snapshot"
                    },
                    area,
                    &th.text_dim(12.).middle().center(),
                );
            } else {
                let origin = ui.scroll_begin(sid, area);
                let first = (ui.st.scroll(sid).y / 24.) as usize;
                for (i, (name, detail)) in rows.iter().enumerate().skip(first).take(6) {
                    let y = origin.y + i as f32 * 24.;
                    ui.cv
                        .fill_ellipse(pt(origin.x + 6., y + 12.), 2.5, 2.5, tint);
                    ui.cv.text(
                        name,
                        rect(origin.x + 18., y, area.w - 126., 24.),
                        &th.text(12.).middle().trim(),
                    );
                    ui.cv.text(
                        detail,
                        rect(origin.x + area.w - 104., y, 96., 24.),
                        &th.text_dim(11.)
                            .color(if stats { tint } else { th.dim })
                            .tabular()
                            .right()
                            .middle()
                            .trim(),
                    );
                }
                ui.scroll_end(sid, area, rows.len() as f32 * 24., &th.dim.a(0.45).into());
            }
        } else {
            let reason = self
                .recap
                .awards
                .as_ref()
                .and_then(|result| result.as_ref().err());
            ui.cv.text(
                "Local achievements",
                at(7., 42., r.w - 14., 28.),
                &th.title(16.).middle(),
            );
            ui.cv.text(
                reason.map_or("Checking for unlocks…", String::as_str),
                at(7., 73., r.w - 14., 22.),
                &th.text(12.).middle().trim(),
            );
            let hint = if steam && !linked {
                "Steam online can check this game once with your Web API key. Or link a SuccessStory file."
            } else {
                "For a portable Playnite library, link this game’s SuccessStory JSON. Pixo reads it each time you visit."
            };
            ui.cv.text(
                hint,
                at(7., 100., r.w - 20., 56.),
                &th.text_dim(11.5).wrap().max_lines(3),
            );
        }
        if self.worker.is_some() {
            return;
        }
        if btn(
            ui,
            th,
            at(
                0.,
                181.,
                r.w * if linked || steam { 0.32 } else { 0.54 },
                29.,
            ),
            "awards.link",
            if linked { "Change file" } else { "Link JSON" },
            Tone::Plain,
        ) {
            ui.st.scroll(sid).jump(0.);
            self.load_awards(g, true)
        }
        if linked
            && btn(
                ui,
                th,
                at(r.w * 0.34, 181., r.w * 0.34, 29.),
                "awards.unlink",
                "Unlink",
                Tone::Plain,
            )
        {
            Arc::make_mut(&mut self.db).award_files.remove(&g.id);
            self.save();
            ui.st.scroll(sid).jump(0.);
            self.load_awards(g, false)
        } else if steam
            && !linked
            && btn(
                ui,
                th,
                at(r.w * 0.34, 181., r.w * 0.34, 29.),
                "awards.web",
                "Steam online",
                Tone::Selected,
            )
        {
            self.steam_key.clear();
            self.recap.online = true;
        }
        let x = if linked || steam { 0.7 } else { 0.56 };
        if btn(
            ui,
            th,
            at(r.w * x, 181., r.w * (1. - x), 29.),
            "awards.refresh",
            "Scan local",
            Tone::Plain,
        ) {
            ui.st.scroll(sid).jump(0.);
            self.load_awards(g, false)
        }
    }
    fn matches_view(&mut self, ui: &mut Ui, th: &Theme, r: Rect, g: &Game) {
        let at = |x, y, w, h| rect(r.x + x, r.y + y, w, h);
        let totals = self.totals.get(&g.id).map(|v| &v.score);
        let outcome = match totals {
            Some(c) if c.wins + c.losses > 0 => format!("{} W    {} L", c.wins, c.losses),
            _ => "Recent matches".into(),
        };
        ui.cv.text(
            &outcome,
            at(6., 30., r.w * 0.40, 24.),
            &th.title(13.).color(self.art.tint(g, th)).middle().trim(),
        );
        ui.cv.text(
            "K / D / A",
            at(r.w * 0.4, 30., r.w * 0.26, 24.),
            &th.text_dim(11.).middle().center(),
        );
        ui.cv.text(
            "CS",
            at(r.w * 0.66, 30., r.w * 0.14, 24.),
            &th.text_dim(11.).middle().center(),
        );
        ui.cv.text(
            "Avg FPS",
            at(r.w * 0.8, 30., r.w * 0.2 - 8., 24.),
            &th.text_dim(11.).middle().right(),
        );
        let area = at(0., 57., r.w, 154.);
        let sid = id("game.matches");
        let origin = ui.scroll_begin(sid, area);
        let offset = (ui.st.scroll(sid).y / 38.) as usize;
        let mut selected = None;
        let mut count = 0;
        for (pos, s) in self.records().into_iter().enumerate() {
            let Some(line) = &s.score else { continue };
            let i = count;
            count += 1;
            if i < offset || i >= offset + 6 {
                continue;
            }
            let y = origin.y + 38. * i as f32;
            let row = rect(origin.x, y, r.w - 6., 36.);
            if pixo_kit::row_button(ui, th, mix(sid, i as u64), row).clicked {
                selected = Some(pos)
            }
            let (status, color) = match line.won {
                Some(true) => ("Win", rgb(0x4BD9AB)),
                Some(false) => ("Loss", rgb(0xFF8492)),
                None => ("Final", th.dim),
            };
            ui.cv
                .fill_rrect(rect(row.x + 1., y + 5., 3., 26.), 1.5, color);
            let local = pixo_core::time::local_from_unix(s.ended as i64);
            ui.cv.text(
                line.champion.as_deref().unwrap_or("League"),
                rect(row.x + 10., y, r.w * 0.40 - 12., 19.),
                &th.title(12.).middle().trim(),
            );
            ui.cv.text(
                &format!(
                    "{status}   {:02}/{:02}   {}",
                    local.day,
                    local.month,
                    duration(s.seconds)
                ),
                rect(row.x + 10., y + 18., r.w * 0.40 - 12., 16.),
                &th.text_dim(10.).middle().trim(),
            );
            ui.cv.text(
                &format!("{} / {} / {}", line.kills, line.deaths, line.assists),
                rect(row.x + r.w * 0.4, y, r.w * 0.26, 36.),
                &th.text(12.).tabular().medium().center().middle().trim(),
            );
            ui.cv.text(
                &line.creeps.map_or_else(|| "—".into(), |n| n.to_string()),
                rect(row.x + r.w * 0.66, y, r.w * 0.14, 36.),
                &th.text_dim(12.).tabular().center().middle().trim(),
            );
            ui.cv.text(
                &s.fps.map_or_else(|| "—".into(), |n| format!("{n:.0}")),
                rect(row.x + r.w * 0.8, y, r.w * 0.2 - 8., 36.),
                &th.title(12.).tabular().right().middle().trim(),
            );
        }
        ui.scroll_end(sid, area, count as f32 * 38., &th.dim.a(0.45).into());
        if count == 0 {
            ui.cv.text(
                "No recent final scores saved",
                area,
                &th.text_dim(12.).center().middle(),
            );
        }
        if let Some(pos) = selected {
            self.session = pos;
            self.view = View::Stats;
            self.from_matches = true;
            self.from_sessions = false;
        }
    }
    pub(super) fn recap_view(&mut self, ui: &mut Ui, cx: &mut Cx, r: Rect, g: &Game) {
        let th = cx.th;
        let at = |x, y, w, h| rect(r.x + x, r.y + y, w, h);
        if self.view == View::Matches {
            return self.matches_view(ui, th, r, g);
        }
        if self.view == View::Awards {
            return self.awards_view(ui, th, r, g);
        }
        if self.view == View::Reset {
            let only = self.recap.scores_only;
            ui.cv.text(
                if only {
                    "Clear match scores?"
                } else {
                    "Clear this game’s history?"
                },
                at(8., 49., r.w - 16., 26.),
                &th.title(17.).middle(),
            );
            ui.cv.text(if only{"Removes kills, deaths and assists. Keeps playtime and performance charts."}else{"Removes playtime, sessions and scores from Pixo. Your game saves and achievements stay intact."},at(8.,85.,r.w-16.,60.),&th.text(12.).wrap().max_lines(3));
            if btn(
                ui,
                th,
                at(0., 169., r.w * 0.48, 32.),
                "reset.cancel",
                "Cancel",
                Tone::Plain,
            ) {
                self.view = View::Recap
            }
            if btn(
                ui,
                th,
                at(r.w * 0.51, 169., r.w * 0.49, 32.),
                "reset.ok",
                if self.recap.pending.is_some() {
                    "Clearing…"
                } else {
                    "Clear permanently"
                },
                Tone::Selected,
            ) {
                self.request_reset(g)
            }
            return;
        }
        let tint = self.art.tint(g, th);
        let empty = history::Playtime::default();
        let p = self.totals.get(&g.id).unwrap_or(&empty);
        let live = self
            .live
            .as_ref()
            .filter(|s| s.id == g.id)
            .map_or(0, |s| s.seconds);
        let time = p.lifetime.saturating_add(live);
        let w = r.w / 3.;
        for (i, (label, value)) in [
            (
                if live > 0 {
                    "Playing now"
                } else {
                    "Time played"
                },
                duration(time),
            ),
            (
                "Sessions",
                p.count.saturating_add(u64::from(live > 0)).to_string(),
            ),
            ("Longest", duration(p.longest.max(live))),
        ]
        .iter()
        .enumerate()
        {
            let x = i as f32 * w + 7.;
            ui.cv
                .text(label, at(x, 32., w - 11., 18.), &th.text_dim(11.).middle());
            ui.cv.text(
                value,
                at(x, 50., w - 11., 27.),
                &th.title(19.)
                    .color(if i == 0 { tint } else { th.ink })
                    .tabular()
                    .middle()
                    .trim(),
            );
        }
        let is_league = league(g);
        let scores = &p.score;
        let has_scores = scores.matches > 0;
        let enabled = self.db.league_tracking.contains(&g.id);
        if is_league && (enabled || has_scores) {
            let summary = if has_scores {
                format!(
                    "{} kills    {} deaths    {} assists",
                    scores.kills, scores.deaths, scores.assists
                )
            } else {
                "Waiting for a final score".to_owned()
            };
            ui.cv.text(
                &summary,
                at(7., 83., r.w - 112., 22.),
                &th.title(13.).middle().trim(),
            );
            let detail = if has_scores {
                format!(
                    "{} matches   ·   Best  {} kills",
                    scores.matches, scores.best
                )
            } else {
                "Reads your score at game end".to_owned()
            };
            ui.cv.text(
                &detail,
                at(7., 107., r.w - 112., 18.),
                &th.text_dim(11.).middle().trim(),
            );
            if has_scores
                && btn(
                    ui,
                    th,
                    at(r.w - 100., 91., 100., 26.),
                    "recap.scores",
                    "Clear scores",
                    Tone::Plain,
                )
            {
                self.recap.scores_only = true;
                self.view = View::Reset;
            }
        } else {
            let hours = time / 3600;
            let next = [1, 5, 10, 25, 50, 100, 250, 500, 1000]
                .into_iter()
                .find(|n| *n > hours)
                .unwrap_or((hours / 500 + 1) * 500);
            ui.cv.text(
                "Pixo milestone",
                at(7., 82., 150., 22.),
                &th.title(12.).middle(),
            );
            ui.cv.text(
                &format!(
                    "{next}h   ·   {} left",
                    duration(next.saturating_mul(3600).saturating_sub(time))
                ),
                at(155., 82., r.w - 162., 22.),
                &th.text_dim(11.).right().middle().trim(),
            );
            progress(
                ui,
                at(7., 111., r.w - 14., 5.),
                tint,
                time as f32 / (next as f32 * 3600.),
            );
        }
        if !cx.settings.gaming_history {
            if btn(
                ui,
                th,
                at(0., 135., r.w, 30.),
                "recap.enable",
                "Enable session history for all games",
                Tone::Selected,
            ) {
                cx.settings.gaming_history = true;
                cx.cmds.push(Cmd::SettingsChanged)
            }
        } else if is_league {
            ui.cv.text(
                "League match scores",
                at(7., 135., r.w - 141., 30.),
                &th.text(12.).middle(),
            );
            if btn(
                ui,
                th,
                at(r.w - 132., 135., 132., 30.),
                "recap.track",
                if enabled {
                    "K / D / A   On"
                } else {
                    "Track K / D / A"
                },
                if enabled { Tone::Selected } else { Tone::Plain },
            ) {
                let db = Arc::make_mut(&mut self.db);
                if enabled {
                    db.league_tracking.remove(&g.id);
                } else {
                    db.league_tracking.insert(g.id.clone());
                }
                self.save()
            }
        } else {
            let msg = if g.id.starts_with("riot:valorant.") {
                "Playtime and performance only on this PC."
            } else {
                "Foreground playtime recorded on this PC."
            };
            ui.cv.text(
                msg,
                at(7., 132., r.w - 14., 32.),
                &th.text_dim(11.).middle().trim(),
            );
        }
        let show_awards = !g.id.starts_with("riot:") && !is_league;
        let show_matches = is_league && has_scores;
        if btn(
            ui,
            th,
            at(
                0.,
                180.,
                r.w * if show_awards || show_matches {
                    0.39
                } else {
                    0.76
                },
                30.,
            ),
            "recap.performance",
            "Performance",
            Tone::Selected,
        ) {
            self.session = 0;
            self.from_sessions = false;
            self.view = View::Stats
        }
        if show_matches
            && btn(
                ui,
                th,
                at(r.w * 0.4, 180., r.w * 0.37, 30.),
                "game.matches.show",
                "Matches   ›",
                Tone::Plain,
            )
        {
            ui.st.scroll(id("game.matches")).jump(0.);
            self.view = View::Matches;
        }
        if show_awards
            && btn(
                ui,
                th,
                at(r.w * 0.4, 180., r.w * 0.37, 30.),
                "recap.awards",
                "Achievements",
                Tone::Plain,
            )
        {
            if self.worker.is_some() {
                self.flash("Wait for the current task to finish");
                return;
            }
            ui.st.scroll(id("gaming.awards")).jump(0.);
            self.recap.stats = false;
            self.view = View::Awards;
            self.load_awards(g, false);
        }
        if btn(
            ui,
            th,
            at(r.w * 0.78, 180., r.w * 0.22, 30.),
            "recap.clear",
            "Clear",
            Tone::Plain,
        ) {
            self.recap.scores_only = false;
            self.view = View::Reset
        }
    }
}
